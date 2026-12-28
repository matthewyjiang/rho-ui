//! Runs a panel's program on this machine, for the app and for a page of
//! `rho-ui serve`: one process for each call, with no shell.

use std::{io, path::Path, pin::pin, process::Command, time::Duration};

use async_io::Timer;
use futures::{
    future::{select, try_join3, Either},
    AsyncRead, AsyncReadExt as _, AsyncWriteExt as _,
};
use rho_ui_core::panel::{PanelCall, PanelCode};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    compile,
    folder::{self, Here},
    tree::Tree,
};

/// The most bytes a program may print for one call.
const MAX_ANSWER_BYTES: usize = 2 << 20;
/// The most bytes of a `view.tsx`.
const MAX_VIEW_BYTES: u64 = 1 << 20;
/// How long what a program printed is waited for once it exited. All of it is
/// there by then, but a process it left behind may hold the pipe open.
const REST: Duration = Duration::from_secs(1);

/// What the panel `name` answers to `call`, or why it doesn't, for people.
/// Dropping the future ends its program.
pub(crate) async fn run(here: Here, name: String, call: PanelCall) -> Result<Value, String> {
    let panel = folder::find(&here.panels, &name)?;
    let at = here.panels.join(name);
    if call == PanelCall::View {
        let unread = |why| format!("view.tsx can't be read: {why}.");
        let code = view(&at.join("view.tsx")).map_err(unread)?;
        return serde_json::to_value(code).map_err(|why| why.to_string());
    }
    let command = command(&panel.config?.command, &at, &here);
    answer(command, &call, call.deadline()).await
}

/// The program `words` of the panel in `at`, to run there.
fn command(words: &[String], at: &Path, here: &Here) -> Command {
    let (program, args) = words.split_first().expect("`folder` read it");
    // `./tickets` is in `at`, and `python3` on the PATH.
    let mut command = if Path::new(program).components().count() > 1 {
        here.command(at.join(program))
    } else {
        here.command(program)
    };
    command.args(args).current_dir(at);
    command
}

/// The code of the view at `path`, or why that can't be used. It may be read
/// another time if not now: another program can have it open for a moment.
fn view(path: &Path) -> io::Result<Result<PanelCode, String>> {
    if std::fs::metadata(path)?.len() > MAX_VIEW_BYTES {
        return Ok(Err("view.tsx is over 1 MiB.".to_owned()));
    }
    Ok(compile::compile(&std::fs::read_to_string(path)?))
}

/// What a program prints.
#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    data: Value,
    error: Option<String>,
}

/// Runs `command` for `call` until `deadline`, and reads its answer.
pub(super) async fn answer(
    mut command: Command,
    call: &PanelCall,
    deadline: Duration,
) -> Result<Value, String> {
    let (verb, input) = match call {
        PanelCall::View | PanelCall::Show => ("show", json!({})),
        PanelCall::Read { name, args } => ("read", json!({ "name": name, "args": args })),
        PanelCall::Act { name, args } => ("act", json!({ "name": name, "args": args })),
    };
    command.arg(verb);
    let ended = ended(command, input.to_string(), deadline)
        .await
        .map_err(|why| format!("The panel's program can't run: {why}."))?;
    let Some((code, stdout, stderr)) = ended else {
        let secs = deadline.as_secs();
        return Err(call.cut_short(&format!("The panel's program took longer than {secs} s.")));
    };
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

/// A program's status, if it has one, with what it printed.
type Ended = (Option<i32>, Vec<u8>, Vec<u8>);

/// Runs `command`, which reads `input`, until it exits, or gives nothing
/// after `limit`. What it started ends too if it prints too much, takes too
/// long or the future is dropped.
pub(super) async fn ended(
    command: Command,
    input: String,
    limit: Duration,
) -> io::Result<Option<Ended>> {
    match select(pin!(exited(command, input)), Timer::after(limit)).await {
        Either::Left((ended, _)) => ended.map(Some),
        Either::Right(_) => Ok(None),
    }
}

async fn exited(command: Command, input: String) -> io::Result<Ended> {
    let (mut child, tree) = Tree::start(command)?;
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
            tree.leave();
            select(talk, Timer::after(REST)).await;
            status?.code()
        }
        Either::Right((Ok(_), exit)) => {
            let status = exit.await;
            tree.leave();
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
        let here = Here {
            panels: dir.path().to_owned(),
            path: None,
        };
        let ask = |call| block_on(run(here.clone(), "it".to_owned(), call));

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
