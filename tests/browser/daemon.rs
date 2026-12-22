//! The daemon behind the browser test's page: rho-ui-core's fake one, run
//! as a program, with a session "tally" in the folder its argument names.
//! It prints the path of its socket, then answers each line of its input
//! with a line of JSON: what the daemon got from the page. It stops when
//! its input ends.

use std::{
    io::{self, BufRead as _, Write as _},
    path::Path,
};

use rho_ui_core::fake_daemon::{FakeDaemon, MeshMethods, Script};
use serde_json::{json, Value};

fn main() -> io::Result<()> {
    let folder = std::env::args_os().nth(1).expect("the session's folder");
    let fake = FakeDaemon::start(Script {
        // So it has an identity, which a reloaded page knows it again by.
        mesh: MeshMethods::Served,
        // "old" is long enough to scroll.
        replay_turns: 20,
        ..Script::default()
    });
    fake.enable_uploads();
    fake.save_session("tally", Path::new(&folder), "Count the words");
    let mut out = io::stdout().lock();
    writeln!(out, "{}", json!(fake.socket()))?;
    for question in io::stdin().lock().lines() {
        writeln!(out, "{}", answer(&fake, &question?))?;
    }
    Ok(())
}

/// The answer to `question`, a method's name and its arguments, as
/// `daemon.prompts("tally")` sends it (`rho.py`). A step that asks
/// something new adds it here.
fn answer(fake: &FakeDaemon, question: &str) -> Value {
    let words: Vec<&str> = question.split(' ').collect();
    match words[..] {
        // How many prompts session `id` got.
        ["prompts", id] => json!(fake.prompts(id)),
        // The session each upload was for.
        ["upload_sessions"] => json!(fake.upload_sessions()),
        // How many terminals' shells run.
        ["running_shells"] => json!(fake.running_shells()),
        _ => panic!("the browser test's daemon doesn't know {question:?}"),
    }
}
