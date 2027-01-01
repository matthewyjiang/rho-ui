//! The fake daemon's terminals (`rho/host/shell/*`): a real program under a
//! real pseudo-terminal here, as rho runs the user's shell on its machine,
//! so the app's terminal runs as it would against rho. The program is the
//! one a test names ([`super::FakeDaemon::set_shell`]), `sh` until then,
//! started without the login shell's `-l`, so it reads no files of the
//! user's. Kept shells instead run a test script (see [`super::FakeDaemon::enable_kept_shells`]).

mod kept;

use std::{
    collections::HashMap,
    io::{Read as _, Write as _},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use rho_protocol::{
    Caller, ConnectionId, ErrorCode, HostShellAttachParams, HostShellAttachResponse,
    HostShellEndParams, HostShellEndResponse, HostShellForegroundParams,
    HostShellForegroundResponse, HostShellInputParams, HostShellInputResponse, HostShellListParams,
    HostShellListResponse, HostShellOpenParams, HostShellOpenResponse, HostShellResizeParams,
    HostShellResizeResponse, HostStreamId, HostStreamWriter, RpcError, ShellInputLimit,
    ShellService, StreamPacing, HOST_SHELL_INPUT_MAX_BYTES,
};
use tokio::sync::{mpsc, oneshot};

use super::{
    host::{failed, path},
    service::Fake,
};

/// What the fake writes to a shell's pseudo-terminal once the shell
/// exited, after all it printed: where its output ends, even while a job it
/// left in the background holds the terminal open. An escape sequence no
/// program prints, kept out of the stream.
const END: &[u8] = b"\x1b_rho-ui fake shell: end of output\x1b\\";

/// When the fake takes what a shell prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TakeOutput {
    /// As it comes.
    AsPrinted,
    /// Once the shell exited
    /// ([`super::FakeDaemon::take_shell_output_after_exit`]).
    AfterExit,
}

/// The fake's terminals: the program they run, and those running.
#[derive(Debug)]
pub(super) struct FakeShells {
    pub(super) kept: Option<kept::Shells>,
    /// What a terminal runs.
    pub(super) program: PathBuf,
    /// Each running shell, by its connection and stream.
    running: Arc<Mutex<HashMap<(ConnectionId, HostStreamId), Running>>>,
    /// How many inputs to come it refuses as full.
    pub(super) refuse_input: usize,
    /// When it takes the output of a shell it opens.
    pub(super) take_output: TakeOutput,
}

impl Default for FakeShells {
    fn default() -> Self {
        Self {
            kept: None,
            program: PathBuf::from(if cfg!(windows) { "cmd.exe" } else { "sh" }),
            running: Arc::default(),
            refuse_input: 0,
            take_output: TakeOutput::AsPrinted,
        }
    }
}

impl FakeShells {
    /// How many shells run.
    pub(super) fn running(&self) -> usize {
        lock(&self.running).len() + self.kept.as_ref().map_or(0, kept::Shells::len)
    }
}

/// A running shell's ends: where its input goes, and its pseudo-terminal.
struct Running {
    /// To the thread that writes to the pseudo-terminal.
    input: std::sync::mpsc::Sender<Vec<u8>>,
    /// None once the shell exited, on Windows ([`Tty::end_output`]).
    master: Option<Box<dyn MasterPty + Send>>,
}

/// A shell's terminal, to end its output with once the shell exited.
struct Tty {
    /// The program's end of the pseudo-terminal.
    #[cfg(unix)]
    file: std::fs::File,
    #[cfg(not(unix))]
    running: Arc<Mutex<HashMap<(ConnectionId, HostStreamId), Running>>>,
    #[cfg(not(unix))]
    key: (ConnectionId, HostStreamId),
}

impl Tty {
    /// Ends the output of the shell, which exited: [`END`] follows all it
    /// printed. macOS takes the terminal from everyone as its shell exits,
    /// so the write fails there, and the output ends by itself.
    #[cfg(unix)]
    fn end_output(mut self) {
        // On its own thread: a full terminal takes it once it is read.
        std::thread::spawn(move || {
            let _ = self.file.write_all(END);
        });
    }

    /// Ends the output of the shell, which exited: closing its console
    /// writes out what the console still holds, then ends it.
    #[cfg(not(unix))]
    fn end_output(self) {
        let master = lock(&self.running)
            .get_mut(&self.key)
            .and_then(|shell| shell.master.take());
        // On its own thread: closing waits until the output is read.
        std::thread::spawn(move || drop(master));
    }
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
        if params.keep {
            if let Some(kept) = &mut self.lock().host.shells.kept {
                return kept.open(caller, params);
            }
        }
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
        let (program, running, take_output) = {
            let state = self.lock();
            let shells = &state.host.shells;
            (
                shells.program.clone(),
                Arc::clone(&shells.running),
                shells.take_output,
            )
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
        #[cfg(unix)]
        let file = open_tty(pair.master.as_ref()).map_err(couldnt)?;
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
                master: Some(pair.master),
            },
        );
        let tty = Tty {
            #[cfg(unix)]
            file,
            #[cfg(not(unix))]
            running: Arc::clone(&running),
            #[cfg(not(unix))]
            key: key.clone(),
        };
        tokio::spawn(async move {
            relay(stream, output, take_output, exit, tty).await;
            // Hangs up on a shell still running, as rho kills what the
            // shell started once its stream closes.
            let _ = killer.kill();
            lock(&running).remove(&key);
        });
        Ok(HostShellOpenResponse::new(shell))
    }

    async fn attach(
        &self,
        caller: Caller,
        params: HostShellAttachParams,
    ) -> Result<HostShellAttachResponse, RpcError> {
        self.lock()
            .host
            .shells
            .kept
            .as_mut()
            .ok_or_else(kept::unsupported)?
            .attach(caller, &params)
    }

    async fn list(
        &self,
        _: Caller,
        _: HostShellListParams,
    ) -> Result<HostShellListResponse, RpcError> {
        Ok(self
            .lock()
            .host
            .shells
            .kept
            .as_ref()
            .ok_or_else(kept::unsupported)?
            .list())
    }

    async fn end(
        &self,
        _: Caller,
        params: HostShellEndParams,
    ) -> Result<HostShellEndResponse, RpcError> {
        self.lock()
            .host
            .shells
            .kept
            .as_mut()
            .ok_or_else(kept::unsupported)?
            .end(&params.id);
        Ok(HostShellEndResponse::new())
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
        if let Some(shell) = kept::attached(shells, caller, &params.shell) {
            shell.input.extend(bytes);
            return Ok(HostShellInputResponse::default());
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
        let mut state = self.lock();
        if let Some(shell) = kept::attached(&mut state.host.shells, caller, &params.shell) {
            shell.info.columns = params.columns.get();
            shell.info.rows = params.rows.get();
            return Ok(HostShellResizeResponse::default());
        }
        let running = lock(&state.host.shells.running);
        let shell = running
            .get(&(caller.connection, params.shell.clone()))
            .ok_or_else(|| not_open(&params.shell))?;
        if let Some(master) = &shell.master {
            let _ = master.resize(size(params.columns.get(), params.rows.get()));
        }
        Ok(HostShellResizeResponse::default())
    }

    fn foreground(
        &self,
        caller: &Caller,
        params: HostShellForegroundParams,
    ) -> Result<HostShellForegroundResponse, RpcError> {
        if let Some(shell) = kept::attached(&mut self.lock().host.shells, caller, &params.shell) {
            return Ok(HostShellForegroundResponse::new(shell.program.clone()));
        }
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

/// Opens the program's end of `master`'s pseudo-terminal, without making it
/// this process's own terminal.
#[cfg(unix)]
fn open_tty(master: &(dyn MasterPty + Send)) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;

    let path = master
        .tty_name()
        .ok_or_else(|| std::io::Error::other("the pseudo-terminal has no name"))?;
    std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(path)
}

/// The process leading the foreground job of `shell`'s terminal.
#[cfg(unix)]
fn leader(shell: &Running) -> Option<i32> {
    shell.master.as_ref()?.process_group_leader()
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

/// Writes what the shell prints to `stream` until the shell exits, with all
/// it printed before that, then ends the stream as the shell ended; or
/// until the client closes the stream.
async fn relay(
    mut stream: HostStreamWriter,
    mut output: mpsc::Receiver<Vec<u8>>,
    take_output: TakeOutput,
    mut exit: oneshot::Receiver<std::io::Result<portable_pty::ExitStatus>>,
    tty: Tty,
) {
    let status = loop {
        tokio::select! {
            () = stream.closed() => return,
            bytes = output.recv(), if take_output == TakeOutput::AsPrinted => match bytes {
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
    tty.end_output();
    // At most what the terminal and the channel held, so kept whole: `END`
    // may come split over two reads.
    let mut last = Vec::new();
    let end = loop {
        let bytes = tokio::select! {
            () = stream.closed() => return,
            bytes = output.recv() => bytes,
        };
        let Some(bytes) = bytes else {
            break last.len();
        };
        // `END` can start in what came before by all but its last byte.
        let from = last.len().saturating_sub(END.len() - 1);
        last.extend(bytes);
        let found = last[from..]
            .windows(END.len())
            .position(|window| window == END);
        if let Some(at) = found {
            break from + at;
        }
    };
    last.truncate(end);
    if stream.write(last).await.is_err() {
        return;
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
