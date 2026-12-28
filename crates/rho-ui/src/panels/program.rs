//! Runs a panel's program on this machine, for the app and for a page of
//! `rho-ui serve`: one process for each call, with no shell.

use std::{
    io,
    path::{Path, PathBuf},
    pin::pin,
    time::Duration,
};

use async_io::Timer;
use async_process::{Command, Stdio};
use futures::{
    future::{select, try_join3, Either},
    AsyncRead, AsyncReadExt as _, AsyncWriteExt as _,
};
use rho_ui_core::{panel::PanelCall, platform};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{compile, folder};

/// The most bytes a program may print for one call.
const MAX_ANSWER_BYTES: usize = 2 << 20;
/// The most bytes of a `view.tsx`.
const MAX_VIEW_BYTES: u64 = 1 << 20;
/// How long what a program printed is waited for once it exited. All of it is
/// there by then, but a process it left behind may hold the pipe open.
const REST: Duration = Duration::from_secs(1);

/// What the panel `name` in the folder `panels` answers to `call`, or why it
/// doesn't, for people. Dropping the future ends its program.
pub(crate) async fn run(panels: PathBuf, name: String, call: PanelCall) -> Result<Value, String> {
    let listed = folder::read(&panels).unwrap_or_default();
    let panel = listed.into_iter().find(|panel| panel.name == name);
    let panel = panel.ok_or("This panel is no longer there.")?;
    let at = panels.join(name);
    if call == PanelCall::View {
        let code = compile::compile(&view(&at.join("view.tsx"))?)?;
        return serde_json::to_value(code).map_err(|why| why.to_string());
    }
    answer(&at, &panel.config?.command, &call, call.deadline()).await
}

fn view(path: &Path) -> Result<String, String> {
    let unreadable = |why| format!("view.tsx can't be read: {why}.");
    let bytes = std::fs::metadata(path).map_err(unreadable)?.len();
    if bytes > MAX_VIEW_BYTES {
        return Err("view.tsx is over 1 MiB.".to_owned());
    }
    std::fs::read_to_string(path).map_err(unreadable)
}

/// What a program prints.
#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    data: Value,
    error: Option<String>,
}

/// Runs `command` in the folder `at` for `call` until `deadline`, and reads
/// its answer.
pub(super) async fn answer(
    at: &Path,
    command: &[String],
    call: &PanelCall,
    deadline: Duration,
) -> Result<Value, String> {
    let ended = match select(pin!(ended(at, command, call)), Timer::after(deadline)).await {
        Either::Left((ended, _)) => ended,
        Either::Right(_) => {
            let secs = deadline.as_secs();
            return Err(call.cut_short(&format!("The panel's program took longer than {secs} s.")));
        }
    };
    let (code, stdout, stderr) =
        ended.map_err(|why| format!("The panel's program can't run: {why}."))?;
    if stdout.len().max(stderr.len()) > MAX_ANSWER_BYTES {
        return Err(call.cut_short("The panel's program printed more than 2 MiB."));
    }
    match (serde_json::from_slice::<Answer>(&stdout), code) {
        (
            Ok(Answer {
                error: Some(why), ..
            }),
            _,
        ) => Err(why),
        (Ok(answer), Some(0)) => Ok(answer.data),
        (Err(why), Some(0)) => Err(format!("The panel's program gave no answer: {why}.")),
        (_, None) => Err(call.cut_short("The panel's program was stopped.")),
        (_, Some(code)) => {
            let stderr = String::from_utf8_lossy(&stderr);
            let last = stderr.lines().map(str::trim).rfind(|line| !line.is_empty());
            Err(last.map_or_else(
                || format!("The panel's program exited with status {code}."),
                str::to_owned,
            ))
        }
    }
}

/// Runs `command` in `at` for `call` until it exits, and says its status, if
/// it has one, with what it printed. Its process group ends if it prints too
/// much or the future is dropped.
async fn ended(
    at: &Path,
    command: &[String],
    call: &PanelCall,
) -> io::Result<(Option<i32>, Vec<u8>, Vec<u8>)> {
    let (verb, input) = match call {
        PanelCall::View | PanelCall::Show => ("show", json!({})),
        PanelCall::Read { name, args } => ("read", json!({ "name": name, "args": args })),
        PanelCall::Act { name, args } => ("act", json!({ "name": name, "args": args })),
    };
    let input = input.to_string();
    let [program, args @ ..] = command else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    // `./tickets` is in `at`, and `python3` on the PATH.
    let mut command = if Path::new(program).components().count() > 1 {
        platform::background_command(at.join(program))
    } else {
        platform::background_command(program)
    };
    command.args(args).arg(verb).current_dir(at);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // `Command::from` forgets a stdin, stdout and stderr set before it.
    let mut child = Command::from(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut group = Group(Some(child.id()));
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        unreachable!("all three are piped");
    };
    let feed = async move {
        // A program needn't read it.
        let _ = stdin.write_all(input.as_bytes()).await;
        // On Windows another thread writes it, and dropping this would stop
        // that one before it has.
        let _ = stdin.close().await;
        Ok(())
    };
    let (mut printed, mut said) = (Vec::new(), Vec::new());
    let talk = try_join3(feed, read(stdout, &mut printed), read(stderr, &mut said));
    let code = match select(pin!(child.status()), pin!(talk)).await {
        Either::Left((status, talk)) => {
            group.exited();
            select(talk, Timer::after(REST)).await;
            status?.code()
        }
        Either::Right((Ok(_), exit)) => {
            let status = exit.await;
            group.exited();
            status?.code()
        }
        Either::Right((Err(TooMuch), _)) => None,
    };
    Ok((code, printed, said))
}

/// A program printed more than it may.
struct TooMuch;

/// Reads `from` to its end, or to one byte more than a program may print.
async fn read(from: impl AsyncRead + Unpin, into: &mut Vec<u8>) -> Result<(), TooMuch> {
    let most = u64::try_from(MAX_ANSWER_BYTES + 1).unwrap_or(u64::MAX);
    let _ = from.take(most).read_to_end(into).await;
    if into.len() > MAX_ANSWER_BYTES {
        return Err(TooMuch);
    }
    Ok(())
}

/// The group of the program with this ID, which ends once this is dropped,
/// unless the program exited: its ID may be another's by then. Windows has
/// none.
struct Group(Option<u32>);

impl Group {
    fn exited(&mut self) {
        self.0 = None;
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(Ok(leader)) = self.0.map(libc::pid_t::try_from) {
            // SAFETY: it takes no pointer. The group is the program's own.
            unsafe { libc::killpg(leader, libc::SIGKILL) };
        }
    }
}

#[cfg(test)]
mod tests {
    use futures::executor::block_on;

    use super::*;

    /// A program gets all it is asked, also more than a pipe holds.
    #[test]
    fn a_program_reads_what_it_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let echo = "import json, sys\n\
                    print(json.dumps({'data': [sys.argv[-1], sys.stdin.read()]}))\n";
        let python = if cfg!(windows) { "py" } else { "python3" };
        let config = json!({ "title": "It", "command": [python, "-c", echo] });
        let it = dir.path().join("it");
        std::fs::create_dir(&it).unwrap();
        std::fs::write(it.join("panel.json"), config.to_string()).unwrap();
        let ask = |call| block_on(run(dir.path().to_owned(), "it".to_owned(), call));

        // Windows lost what one call in eight was asked, before the program's
        // input was closed.
        for _ in 0..20 {
            assert_eq!(ask(PanelCall::Show), Ok(json!(["show", "{}"])));
        }
        let (name, args) = ("T-1".to_owned(), json!("x".repeat(1 << 20)));
        let asked = json!({ "name": name, "args": args }).to_string();
        let act = PanelCall::Act {
            name: name.clone(),
            args: args.clone(),
        };
        assert_eq!(ask(act), Ok(json!(["act", asked])));
        assert_eq!(
            ask(PanelCall::Read { name, args }),
            Ok(json!(["read", asked]))
        );
    }
}
