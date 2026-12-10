//! The fake daemon's terminals (`rho/host/shell/*`): a real program under a
//! real pseudo-terminal here, as rho runs the user's shell on its machine,
//! so the app's terminal runs as it would against rho. The program is the
//! one a test names ([`super::FakeDaemon::set_shell`]), `sh` until then,
//! started without the login shell's `-l`, so it reads no files of the
//! user's.

use std::{
    collections::HashMap,
    io::{Read as _, Write as _},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use rho_protocol::{
    Caller, ConnectionId, ErrorCode, HostShellForegroundParams, HostShellForegroundResponse,
    HostShellInputParams, HostShellInputResponse, HostShellOpenParams, HostShellOpenResponse,
    HostShellResizeParams, HostShellResizeResponse, HostStreamId, HostStreamWriter, RpcError,
    ShellInputLimit, ShellService, StreamPacing, HOST_SHELL_INPUT_MAX_BYTES,
};
use tokio::sync::{mpsc, oneshot};

use super::{
    host::{failed, path},
    service::Fake,
};

/// How long the output of a shell that exited may go quiet before its
/// stream ends: a job it left in the background may hold the
/// pseudo-terminal open forever, and what the shell printed last is read
/// within a few milliseconds of its exit.
const LAST_OUTPUT: Duration = Duration::from_millis(100);

/// The fake's terminals: the program they run, and those running.
#[derive(Debug)]
pub(super) struct FakeShells {
    /// What a terminal runs.
    pub(super) program: PathBuf,
    /// Each running shell, by its connection and stream.
    running: Arc<Mutex<HashMap<(ConnectionId, HostStreamId), Running>>>,
    /// How many inputs to come it refuses as full.
    pub(super) refuse_input: usize,
}

impl Default for FakeShells {
    fn default() -> Self {
        Self {
            program: PathBuf::from(if cfg!(windows) { "cmd.exe" } else { "sh" }),
            running: Arc::default(),
            refuse_input: 0,
        }
    }
}

impl FakeShells {
    /// How many shells run.
    pub(super) fn running(&self) -> usize {
        lock(&self.running).len()
    }
}

/// A running shell's ends: where its input goes, and its pseudo-terminal.
struct Running {
    /// To the thread that writes to the pseudo-terminal.
    input: std::sync::mpsc::Sender<Vec<u8>>,
    master: Box<dyn MasterPty + Send>,
}

impl std::fmt::Debug for Running {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Running").finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .expect("no test panics holding the fake's shells")
}

fn size(columns: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols: columns,
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn couldnt(error: impl std::fmt::Display) -> RpcError {
    failed(format!("couldn't start a shell: {error}"))
}

fn not_open(shell: &HostStreamId) -> RpcError {
    RpcError::new(
        ErrorCode::InvalidParams,
        format!("no shell {shell} on this connection"),
    )
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the trait's open returns a future; starting a shell has nothing to await"
)]
impl ShellService for Fake {
    async fn open(
        &self,
        caller: Caller,
        params: HostShellOpenParams,
    ) -> Result<HostShellOpenResponse, RpcError> {
        let cwd = path(&params.cwd);
        if !cwd.is_absolute() {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                format!("{} isn't absolute", cwd.display()),
            ));
        }
        if !cwd.is_dir() {
            return Err(failed(format!("{} isn't a folder", cwd.display())));
        }
        let (program, running) = {
            let state = self.lock();
            let shells = &state.host.shells;
            (shells.program.clone(), Arc::clone(&shells.running))
        };
        let pair = native_pty_system()
            .openpty(size(params.columns.get(), params.rows.get()))
            .map_err(couldnt)?;
        let mut command = CommandBuilder::new(program);
        command.cwd(&cwd);
        command.env("TERM", &params.term);
        for (name, value) in params.variables {
            command.env(name, value);
        }
        let mut child = pair.slave.spawn_command(command).map_err(couldnt)?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(couldnt)?;
        let mut writer = pair.master.take_writer().map_err(couldnt)?;
        let mut killer = child.clone_killer();
        let stream = caller.open_stream_paced(StreamPacing::Interactive)?;
        let shell = stream.id().clone();

        let (printed, output) = mpsc::channel::<Vec<u8>>(16);
        std::thread::spawn(move || {
            let mut buffer = vec![0; 64 * 1024];
            while let Ok(read @ 1..) = reader.read(&mut buffer) {
                if printed.blocking_send(buffer[..read].to_vec()).is_err() {
                    return;
                }
            }
        });
        let (input, typed) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for bytes in typed {
                if writer.write_all(&bytes).is_err() {
                    return;
                }
            }
        });
        let (exited, exit) = oneshot::channel();
        std::thread::spawn(move || {
            let _ = exited.send(child.wait());
        });
        let key = (caller.connection, shell.clone());
        lock(&running).insert(
            key.clone(),
            Running {
                input,
                master: pair.master,
            },
        );
        tokio::spawn(async move {
            relay(stream, output, exit).await;
            // Hangs up on a shell still running, as rho kills what the
            // shell started once its stream closes.
            let _ = killer.kill();
            lock(&running).remove(&key);
        });
        Ok(HostShellOpenResponse::new(shell))
    }

    fn input(
        &self,
        caller: &Caller,
        params: HostShellInputParams,
    ) -> Result<HostShellInputResponse, RpcError> {
        let bytes = params
            .bytes()
            .map_err(|error| RpcError::new(ErrorCode::InvalidParams, error.to_string()))?;
        let mut state = self.lock();
        let shells = &mut state.host.shells;
        if shells.refuse_input > 0 {
            shells.refuse_input -= 1;
            let limit = ShellInputLimit::new(
                HOST_SHELL_INPUT_MAX_BYTES,
                u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            );
            return Err(
                RpcError::new(ErrorCode::ShellInputFull, "the shell's input is full")
                    .with_data(serde_json::to_value(limit).expect("a limit is plain JSON")),
            );
        }
        let running = lock(&shells.running);
        let shell = running
            .get(&(caller.connection, params.shell.clone()))
            .ok_or_else(|| not_open(&params.shell))?;
        // A shell that ended takes input and does nothing, as rho's.
        let _ = shell.input.send(bytes);
        Ok(HostShellInputResponse::default())
    }

    fn resize(
        &self,
        caller: &Caller,
        params: HostShellResizeParams,
    ) -> Result<HostShellResizeResponse, RpcError> {
        let state = self.lock();
        let running = lock(&state.host.shells.running);
        let shell = running
            .get(&(caller.connection, params.shell.clone()))
            .ok_or_else(|| not_open(&params.shell))?;
        let _ = shell
            .master
            .resize(size(params.columns.get(), params.rows.get()));
        Ok(HostShellResizeResponse::default())
    }

    fn foreground(
        &self,
        caller: &Caller,
        params: HostShellForegroundParams,
    ) -> Result<HostShellForegroundResponse, RpcError> {
        let running = Arc::clone(&self.lock().host.shells.running);
        let leader = {
            let running = lock(&running);
            let shell = running
                .get(&(caller.connection, params.shell.clone()))
                .ok_or_else(|| not_open(&params.shell))?;
            leader(shell)
        };
        // Named with no lock held: `ps` takes a while.
        Ok(HostShellForegroundResponse::new(leader.and_then(named)))
    }
}

/// The process leading the foreground job of `shell`'s terminal.
#[cfg(unix)]
fn leader(shell: &Running) -> Option<i32> {
    shell.master.process_group_leader()
}

/// None: Windows consoles have no foreground job, as rho says.
#[cfg(not(unix))]
fn leader(_: &Running) -> Option<i32> {
    None
}

/// The name of process `pid`, as `ps` says it: its executable's, without
/// the folder macOS gives.
fn named(pid: i32) -> Option<String> {
    let ps = std::process::Command::new("ps")
        .args(["-o", "comm=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let name = String::from_utf8(ps.stdout).ok()?;
    let name = name.trim();
    let name = name.rsplit('/').next().unwrap_or(name);
    // A login shell's name starts with `-`.
    Some(name.trim_start_matches('-').to_owned()).filter(|name| !name.is_empty())
}

/// Writes what the shell prints to `stream` until the shell exits and its
/// output is done or goes quiet for [`LAST_OUTPUT`], then ends the stream
/// as the shell ended; or until the client closes the stream.
async fn relay(
    mut stream: HostStreamWriter,
    mut output: mpsc::Receiver<Vec<u8>>,
    mut exit: oneshot::Receiver<std::io::Result<portable_pty::ExitStatus>>,
) {
    let status = loop {
        tokio::select! {
            () = stream.closed() => return,
            bytes = output.recv() => match bytes {
                Some(bytes) => {
                    if stream.write(bytes).await.is_err() {
                        return;
                    }
                }
                // Done printing: the shell's exit comes next.
                None => break (&mut exit).await,
            },
            status = &mut exit => break status,
        }
    };
    // timing-ok: a background job may hold the PTY open forever, so EOF can't end the drain; tests read what they need before exit
    while let Ok(Some(bytes)) = tokio::time::timeout(LAST_OUTPUT, output.recv()).await {
        if stream.write(bytes).await.is_err() {
            return;
        }
    }
    match status {
        Ok(Ok(status)) => match status.signal() {
            Some(signal) => stream.signaled(signal),
            None => stream.exited(status.exit_code()),
        },
        Ok(Err(error)) => stream.fail(format!("lost the shell: {error}")),
        Err(_) => stream.fail("lost the shell"),
    }
}
