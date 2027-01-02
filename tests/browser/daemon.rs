//! The daemon behind the browser test's page: rho-ui-core's fake one, run
//! as a program, with a session "tally" in the folder its argument names.
//! It prints the path of its socket, then answers each line of its input
//! with a line of JSON: what the daemon got from the page, or null once it
//! did what the line says. It stops when its input ends.

use std::{
    io::{self, BufRead as _, Write as _},
    path::Path,
};

use rho_ui_core::fake_daemon::{Answers, BrowserCall, FakeDaemon, FakeUpdate, Pose, MCP_GITHUB};
use rho_ui_core::{BrowserInput, BrowserKeyAction, NewSessionMark, SessionBrowser, SessionId};
use serde_json::{json, Value};

fn main() -> io::Result<()> {
    let folder = std::env::args_os().nth(1).expect("the session's folder");
    let folder = Path::new(&folder);
    let fake = FakeDaemon::start_with_tally(folder);
    let mut out = io::stdout().lock();
    writeln!(out, "{}", json!(fake.socket()))?;
    for question in io::stdin().lock().lines() {
        writeln!(out, "{}", answer(&fake, folder, &question?))?;
    }
    Ok(())
}

/// The answer to `question`, a method's name and its arguments, as
/// `daemon.prompts("tally")` sends it (`rho.py`). A step that asks
/// something new adds it here.
fn answer(fake: &FakeDaemon, folder: &Path, question: &str) -> Value {
    // Session "tally"'s browser, as rho's own JSON says it.
    if let Some(browser) = question.strip_prefix("set_browser ") {
        let browser: SessionBrowser = serde_json::from_str(browser).expect("a browser");
        fake.set_browser(&SessionId::from("tally"), browser);
        return Value::Null;
    }
    // Has session "tally" run a turn that ends with this reply, as JSON.
    if let Some(reply) = question.strip_prefix("reply ") {
        let reply: String = serde_json::from_str(reply).expect("a reply");
        fake.deliver(&SessionId::from("tally"), &reply);
        return Value::Null;
    }
    // The next message rho suggests in session "tally", as JSON.
    if let Some(text) = question.strip_prefix("suggest ") {
        let text: String = serde_json::from_str(text).expect("a message");
        fake.suggest(&SessionId::from("tally"), Some(&text));
        return Value::Null;
    }
    let words: Vec<&str> = question.split(' ').collect();
    match words[..] {
        // How many prompts session `id` got.
        ["prompts", id] => json!(fake.prompts(id)),
        // How many times a client said a person saw session `id`.
        ["sights", id] => json!(fake.sights(id)),
        // The session each upload was for.
        ["upload_sessions"] => json!(fake.upload_sessions()),
        // The SHA-256 of each file uploaded whole.
        ["uploaded"] => json!(fake.uploaded()),
        // Starts a turn of session `id`, as another client would, and ends
        // it.
        ["start_turn", id] => {
            fake.pose(id, Pose::Working);
            Value::Null
        }
        ["finish_turn", id] => {
            fake.finish(id);
            Value::Null
        }
        // Has the machine sync its settings, as another client would.
        ["share_settings"] => {
            fake.share_settings();
            Value::Null
        }
        // Saves session `id`, as another client would, which a page hears of
        // once `list_sessions` lets it.
        ["save_session", id] => {
            fake.hold(Answers::SessionLists);
            fake.save_session(id, folder, "Just started");
            fake.set_mark(id, &NewSessionMark::Kept);
            Value::Null
        }
        ["list_sessions"] => {
            fake.release(Answers::SessionLists);
            Value::Null
        }
        ["hold_extensions"] => {
            fake.hold(Answers::ExtensionLists);
            Value::Null
        }
        ["send_extensions"] => {
            fake.release(Answers::ExtensionLists);
            Value::Null
        }
        // Has the machine keep a bot, as another client would.
        ["keep_bot"] => {
            fake.keep_bot(folder);
            Value::Null
        }
        // How many terminals' shells run.
        ["running_shells"] => json!(fake.running_shells()),
        // Whether an export waits for `send_export`, which answers it with
        // the file named, in the session's folder.
        ["export_requested"] => json!(fake.export_requested()),
        ["send_export", file] => {
            let bytes = std::fs::read(file).expect("the export to send");
            fake.send_export(&bytes);
            json!(null)
        }
        // Has an update install Rho `to`, once `finish_update` lets it.
        ["update_to", to] => {
            fake.answer_updates(FakeUpdate::installs(to, &["Downloading rho"]));
            fake.hold(Answers::Updates);
            Value::Null
        }
        ["finish_update"] => {
            fake.release(Answers::Updates);
            Value::Null
        }
        ["updates"] => json!(fake.updates()),
        // Where a browser goes once its person approves the MCP sign-in
        // under way.
        ["mcp_return"] => json!(fake.mcp_login_return()),
        ["mcp_signed_in"] => json!(fake.mcp_signed_in(MCP_GITHUB)),
        // What the person typed into the agent's browser: each text, and
        // the name of each key pressed.
        ["typed_in_browser"] => json!(fake
            .browser_calls()
            .into_iter()
            .filter_map(|call| match call {
                BrowserCall::Input(_, BrowserInput::Text { text }) => Some(text),
                BrowserCall::Input(
                    _,
                    BrowserInput::Key {
                        action: BrowserKeyAction::Down,
                        key,
                        ..
                    },
                ) => Some(key),
                _ => None,
            })
            .collect::<Vec<_>>()),
        _ => panic!("the browser test's daemon doesn't know {question:?}"),
    }
}
