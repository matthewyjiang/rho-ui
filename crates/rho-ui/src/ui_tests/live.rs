//! The app against a real rho daemon and model; see [`live_daemon`].

use std::{path::PathBuf, time::Duration};

use gpui_kit::test::TestWindowExt as _;
use rho_ui_core::{BackgroundStatus, DaemonTarget, Entry, RunState, Session, ToolStatus};

use super::{is_visible, labels, Harness};
use crate::projects::Projects;

/// The daemon of the rho home `RHO_UI_LIVE_HOME` names, run by the program
/// `RHO_UI_LIVE_RHO` names. It never falls back to `RHO_HOME` or `HOME`: a
/// shell that rho opens for an agent exports the user's own, whose sessions
/// and settings the test would use.
fn live_daemon_target() -> DaemonTarget {
    let home = std::env::var_os("RHO_UI_LIVE_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .expect("set RHO_UI_LIVE_HOME to a rho home made for this test; see docs/testing.md");
    assert!(
        home.is_absolute() && home.is_dir(),
        "RHO_UI_LIVE_HOME must be the absolute path of a folder, not {}",
        home.display()
    );
    let rho = std::env::var("RHO_UI_LIVE_RHO").expect("RHO_UI_LIVE_RHO names a rho 3 program");
    DaemonTarget::Home {
        home,
        rho: rho.into(),
    }
}

/// The app against a real rho daemon and model, not a pass/fail unit test:
/// it proves the wire works end to end, and saves screenshots. It starts
/// the daemon through `RHO_UI_LIVE_RHO` (a rho 3 binary) in the rho home
/// `RHO_UI_LIVE_HOME` names, runs a turn of its own through an approval,
/// then attaches to the session `RHO_UI_LIVE_ATTACH` names, one whose turn
/// rho's terminal UI started there and left waiting on an approval, answers
/// it, and steers the turn. docs/testing.md has the full recipe.
#[test]
#[ignore = "needs a real rho daemon and a signed-in model; see docs/testing.md"]
fn live_daemon() {
    /// A model turn with a tool call, with room for a slow provider.
    const TURN: Duration = Duration::from_secs(180);

    let mut ui = Harness::open("live", live_daemon_target(), None, Projects::default());
    ui.wait_within(TURN, "the daemon", |window, _, _| {
        is_visible(window, "new-session")
    });
    ui.shot("connected");

    ui.click("new-session");
    ui.wait_within(TURN, "the draft's settings", |window, _, _| {
        is_visible(window, "draft-view") && is_visible(window, "config-panel")
    });
    ui.act(|window, cx| {
        window.input(
            "Run `echo hello-from-rho-ui` with your bash tool, then reply with one short sentence.",
            cx,
        );
        window.press("enter", cx);
    });
    ui.wait_within(TURN, "the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.shot("approval");
    ui.click("approval-allow-once");
    ui.wait_within(TURN, "the turn to finish", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let session = view.read(cx).session();
            session.state() == &RunState::Idle
                && matches!(session.entries().last(), Some(Entry::Agent(_)))
        })
    });
    let session = ui.session();
    let ran = session.entries().iter().any(|entry| {
        matches!(entry, Entry::Tool(tool) if tool.status() == ToolStatus::Done
            && tool.title().contains("hello-from-rho-ui"))
    });
    assert!(ran, "the command ran: {:?}", session.entries());
    assert!(session.usage().is_some(), "the daemon reported usage");
    ui.shot("turn-done");

    let Ok(attach) = std::env::var("RHO_UI_LIVE_ATTACH") else {
        eprintln!("RHO_UI_LIVE_ATTACH is unset: skipping the attach half");
        return;
    };
    let row: &'static str = Box::leak(format!("session-local-{attach}").into_boxed_str());
    ui.wait_within(
        TURN,
        "the terminal UI's job in the sidebar",
        |window, _, _| is_visible(window, row),
    );
    ui.shot("job-listed");
    ui.click(row);
    ui.wait_within(TURN, "its open approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.shot("job-attached");
    ui.click("approval-allow-once");
    ui.wait_for_session_within(TURN, "the turn to run on", |session| {
        session.state() == &RunState::Running
    });
    ui.act(|window, cx| {
        window.input("When you answer, end with the word STEERED.", cx);
        window.press("enter", cx);
    });
    ui.shot("job-steered");
    ui.wait_within(TURN, "the steered turn to finish", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).session().state() == &RunState::Idle)
    });
    let session = ui.session();
    let steered = session
        .entries()
        .iter()
        .any(|entry| matches!(entry, Entry::User(message) if message.text().contains("STEERED")));
    assert!(steered, "the steer joined the conversation");
    let Some(Entry::Agent(reply)) = session.entries().last() else {
        panic!("the turn ends in a reply: {:?}", session.entries());
    };
    assert!(
        reply.text().contains("STEERED"),
        "the model read it: {}",
        reply.text()
    );
    ui.shot("job-done");
}

/// A real model's turn, with room for a slow provider.
const BACKGROUND_TURN: Duration = Duration::from_secs(240);

/// Background work against a real rho daemon and model, not a pass/fail
/// unit test: a turn starts two background processes and ends while they
/// run; the list shows them; stopping one lists it as stopped while the
/// daemon's own turn tells the model; a message sent during that turn is
/// taken without an error; the other process exits by itself, shows its
/// exit status, and leaves the list once the daemon's turns end, the last
/// in a reply. Runs as [`live_daemon`] does, in the rho home
/// `RHO_UI_LIVE_HOME` names; it takes a few minutes.
#[test]
#[ignore = "needs a real rho daemon and a signed-in model; see docs/testing.md"]
fn live_background() {
    let mut ui = Harness::open("live-bg", live_daemon_target(), None, Projects::default());
    let long = start_two_processes(&mut ui);
    stop_and_follow_the_daemons_turn(&mut ui, long);
    follow_the_exit(&mut ui);
}

fn idle(session: &Session) -> bool {
    session.state() == &RunState::Idle
}

fn prompts(session: &Session) -> usize {
    let users = session.entries().iter();
    users
        .filter(|entry| matches!(entry, Entry::User(_)))
        .count()
}

/// Runs a turn that starts `sleep 120 && echo first-done` and `sleep 600`,
/// approving whatever it asks. Returns the row of `sleep 600`.
fn start_two_processes(ui: &mut Harness) -> usize {
    ui.wait_within(BACKGROUND_TURN, "the daemon", |window, _, _| {
        is_visible(window, "new-session")
    });
    ui.click("new-session");
    ui.wait_within(BACKGROUND_TURN, "the draft's settings", |window, _, _| {
        is_visible(window, "draft-view") && is_visible(window, "config-panel")
    });
    ui.send(
        "Use your process tool to start two background processes: `sleep 120 && echo first-done` \
         and `sleep 600`. Don't wait for them or check on them. Then reply with one short \
         sentence and end your turn.",
    );
    ui.wait_within(BACKGROUND_TURN, "the prompt's turn", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let session = view.read(cx).session();
            session.state().is_busy() && !session.entries().is_empty()
        })
    });
    loop {
        ui.wait_within(
            BACKGROUND_TURN,
            "an approval or the turn's end",
            |window, cx, app| {
                is_visible(window, "approval-allow-once")
                    || app
                        .active_session()
                        .is_some_and(|view| idle(view.read(cx).session()))
            },
        );
        if ui.label("approval-allow-once").is_none() && idle(&ui.session()) {
            break;
        }
        ui.click("approval-allow-once");
    }
    let session = ui.session();
    let listed: Vec<_> = session
        .background()
        .iter()
        .map(|work| (work.title().to_owned(), work.status()))
        .collect();
    eprintln!("after the turn: {listed:?}");
    let running = listed
        .iter()
        .filter(|(_, status)| *status == BackgroundStatus::Running);
    assert_eq!(
        running.count(),
        2,
        "the turn ended with both running: {listed:?}"
    );
    ui.shot("turn-ended");
    listed
        .iter()
        .position(|(title, _)| title.contains("600"))
        .expect("the long process is listed")
}

/// Stops row `long`, sees it end as stopped and the daemon's own turn
/// begin, and sends a message during that turn.
fn stop_and_follow_the_daemons_turn(ui: &mut Harness, long: usize) {
    let stop: &'static str = Box::leak(format!("background-stop-{long}").into_boxed_str());
    let sent = prompts(&ui.session());
    ui.click(stop);
    ui.wait_within(BACKGROUND_TURN, "the stopped process", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| ended(view.read(cx).session(), "600", BackgroundStatus::Cancelled))
    });
    ui.click("background-history-button");
    eprintln!("stopped: {:?}", labels_of(ui, ": Stopped"));
    ui.act(|window, cx| window.press("escape", cx));
    ui.shot("stopped");
    // Sent as soon as the daemon's turn begins. Its wake row comes with
    // its first model output, which can come just before it ends.
    ui.wait_within(BACKGROUND_TURN, "the daemon's own turn", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).session().state().is_busy())
    });
    assert_eq!(
        prompts(&ui.session()),
        sent,
        "no prompt from here started it"
    );
    ui.shot("daemon-turn");
    ui.send("Also end your next reply with the word FOLLOWED.");
    ui.shot("sent-during-daemon-turn");
    ui.wait_within(BACKGROUND_TURN, "the daemon's turn to end", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let view = view.read(cx);
            idle(view.session()) && view.session().held().is_none()
        })
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "turn-error"), "no failed turn");
        assert!(!is_visible(window, "session-local-error"), "no error");
    });
    let session = ui.session();
    let followed = session
        .entries()
        .iter()
        .any(|entry| matches!(entry, Entry::User(message) if message.text().contains("FOLLOWED")));
    assert!(followed, "the message sent during the daemon's turn joined");
    let wakes = session
        .entries()
        .iter()
        .filter(|entry| matches!(entry, Entry::Wake(_)));
    assert!(wakes.count() >= 1, "the daemon's turn opened with a wake");
    ui.shot("stop-delivered");
}

/// Waits for `sleep 120` to exit by itself, then for the list to empty and
/// the session to go idle after a reply. It prints how many turns the
/// daemon started and what the last one replied, for a person to check
/// that a turn told the model of the exit: the wakes can't tell which
/// event started them.
fn follow_the_exit(ui: &mut Harness) {
    ui.wait_within(BACKGROUND_TURN, "the exited process", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            ended(
                view.read(cx).session(),
                "first-done",
                BackgroundStatus::Completed,
            )
        })
    });
    ui.click("background-history-button");
    eprintln!("exited: {:?}", labels_of(ui, ": Exited "));
    ui.shot("exited");
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_within(
        BACKGROUND_TURN,
        "the list to empty and the turn to end",
        |_, cx, app| {
            app.active_session().is_some_and(|view| {
                let session = view.read(cx).session();
                idle(session) && session.background().is_empty()
            })
        },
    );
    let session = ui.session();
    let wakes = session
        .entries()
        .iter()
        .filter(|entry| matches!(entry, Entry::Wake(_)));
    eprintln!("daemon-started turns: {}", wakes.count());
    let Some(Entry::Agent(reply)) = session.entries().last() else {
        panic!("the daemon's turn ends in a reply: {:?}", session.entries());
    };
    eprintln!("the daemon's last turn replied: {}", reply.text());
    ui.shot("done");
}

/// Whether `session` saw work titled with `part` end as `status`.
fn ended(session: &Session, part: &str, status: BackgroundStatus) -> bool {
    session
        .ended_background()
        .iter()
        .any(|work| work.title().contains(part) && work.status() == status)
}

/// Every drawn accessibility label holding `part`.
fn labels_of(ui: &mut Harness, part: &str) -> Vec<String> {
    ui.cx
        .update_window(ui.window, |_, window, _| labels(window))
        .expect("window is open")
        .into_iter()
        .filter(|label| label.contains(part))
        .collect()
}

/// A lead against a real rho daemon and model, not a pass/fail unit test:
/// a lead started from the sidebar makes its folder, starts a worker
/// session in the git repository `RHO_UI_LIVE_REPO` names and ends its
/// turn while the worker sleeps; when the worker's turn ends, the daemon's
/// own turn tells the lead, with no prompt from here. It prints the
/// entries of both turns, what the lead replied and the activity the
/// sidebar shows, for a person to check. Runs as [`live_daemon`] does, with
/// a rho that has the `lead` agent, in a rho home set to `bypass`; it takes
/// a few minutes.
#[test]
#[ignore = "needs a real rho daemon and a signed-in model; see docs/testing.md"]
fn live_lead() {
    /// A lead's turn and its worker's, with room for a slow provider: the
    /// whole test took two minutes when written, the worker's sleep
    /// included.
    const LEAD_TURN: Duration = Duration::from_mins(6);

    let target = live_daemon_target();
    let repo = std::env::var("RHO_UI_LIVE_REPO").expect("RHO_UI_LIVE_REPO names a git repository");
    let mut ui = Harness::open("live-lead", target, None, Projects::default());
    ui.wait_within(LEAD_TURN, "the daemon", |window, _, _| {
        is_visible(window, "new-lead")
    });
    ui.click("new-lead");
    ui.wait_within(LEAD_TURN, "the lead's draft", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).session_key().is_some())
    });
    ui.send(&format!(
        "Goal: in the git repository at {repo}, add a file HELLO.md whose only line is `hello \
         from a worker`, committed on a new branch. The repository has no remote: push nothing \
         and open no pull request. Use exactly one worker session and ask me nothing. Tell the \
         worker to run `sleep 90` before anything else, so that your turn ends while it works. \
         Once the worker has committed, reply with the name of its branch and stop."
    ));
    ui.wait_within(LEAD_TURN, "the lead's first turn to end", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let session = view.read(cx).session();
            idle(session) && matches!(session.entries().last(), Some(Entry::Agent(_)))
        })
    });
    let first = ui.session();
    let (sent, said) = (prompts(&first), first.entries().len());
    eprintln!("the lead's turn: {:?}", kinds(&first, 0));
    ui.shot("started");
    ui.wait_within(LEAD_TURN, "the daemon's own turn to end", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let session = view.read(cx).session();
            let entries = session.entries();
            entries.len() > said && idle(session) && matches!(entries.last(), Some(Entry::Agent(_)))
        })
    });
    let session = ui.session();
    eprintln!("the daemon's turn: {:?}", kinds(&session, said));
    assert_eq!(prompts(&session), sent, "no prompt from here started it");
    let Some(Entry::Agent(reply)) = session.entries().last() else {
        panic!("the daemon's turn ends in a reply: {:?}", session.entries());
    };
    eprintln!("the lead replied: {}", reply.text());
    eprintln!("the sidebar: {:?}", labels_of(&mut ui, " session"));
    ui.shot("told");
}

/// What each of `session`'s entries from `from` on is, to print.
fn kinds(session: &Session, from: usize) -> Vec<&'static str> {
    session.entries()[from..]
        .iter()
        .map(|entry| match entry {
            Entry::User(_) => "user",
            Entry::Agent(_) => "agent",
            Entry::Thought(_) => "thought",
            Entry::Tool(_) => "tool",
            Entry::Notice(_) => "notice",
            Entry::Compaction(_) => "compaction",
            Entry::Handoff(_) => "handoff",
            Entry::Surface(_) => "surface",
            Entry::Child(_) => "child",
            Entry::Wake(_) => "wake",
        })
        .collect()
}

/// A lead's `sessions` calls against a real rho daemon, not a pass/fail
/// unit test: a session started from the sidebar starts a worker, waits on
/// it, prompts it and waits again, through rho's real `sessions` tool,
/// with rho's fixture model making the calls. Each step names the worker,
/// and its link opens the worker. `RHO_UI_LIVE_RHO` names a rho with the
/// fixture model (`RHO_TUI_TEST_MODE=matrix`), a debug build; the test
/// gives its daemon a rho home and a workspace of their own, and stops it
/// at the end. docs/testing.md has the recipe.
#[cfg(unix)]
#[test]
#[ignore = "needs a rho with its fixture model; see docs/testing.md"]
fn live_sessions() {
    let root = tempfile::tempdir().expect("a temporary directory");
    let (target, rho) = fixture_daemon(root.path(), "");
    let _stops = StopsDaemon(rho);
    let mut ui = Harness::open("live-sessions", target, None, Projects::default());
    let (prompted, worker) = run_sessions_batch(&mut ui);
    open_from_step(&mut ui, prompted, &worker);
}

/// Stops the daemon the program it holds runs, when dropped: the test's
/// rho home goes with it, pass or fail.
#[cfg(unix)]
struct StopsDaemon(PathBuf);

#[cfg(unix)]
impl Drop for StopsDaemon {
    fn drop(&mut self) {
        let stopped = std::process::Command::new(&self.0)
            .args(["daemon", "stop"])
            .status();
        if !stopped
            .as_ref()
            .is_ok_and(std::process::ExitStatus::success)
        {
            eprintln!("could not stop the test's rho daemon: {stopped:?}");
        }
    }
}

/// The fixture's calls take well under a second each; the worker's turns,
/// which the fixture answers too, as long.
#[cfg(unix)]
const SESSIONS_TURN: Duration = Duration::from_secs(120);

/// The daemon of a rho home under `root` whose model is rho's fixture, and
/// the program that runs rho there: `RHO_UI_LIVE_RHO` with the fixture's
/// variables, which the daemon `rho daemon start` leaves running keeps.
/// `behavior`'s lines join the config's `[behavior]` table.
#[cfg(unix)]
fn fixture_daemon(root: &std::path::Path, behavior: &str) -> (DaemonTarget, PathBuf) {
    let rho = std::env::var("RHO_UI_LIVE_RHO").expect("RHO_UI_LIVE_RHO names a rho 3 program");
    let (home, workspace) = (root.join("home"), root.join("workspace"));
    std::fs::create_dir_all(&home).expect("the rho home");
    std::fs::create_dir_all(&workspace).expect("the workspace");
    std::fs::write(
        home.join("config.toml"),
        format!(
            "web_search.mode = \"off\"\n\n[model]\nprovider = \"openai\"\nmodel = \"gpt-5.5\"\n\
             auth = \"api-key\"\n\n[behavior]\ncredential_store = \"file\"\n{behavior}"
        ),
    )
    .expect("the rho home's config");
    let wrapper = root.join("rho");
    rho_ui_core::fake_daemon::write_program(
        &wrapper,
        &format!(
            "#!/bin/sh\nexport RHO_HOME='{}' RHO_TUI_TEST_MODE=matrix \
             RHO_TUI_FIXTURE_WORKSPACE='{}'\nexec '{rho}' \"$@\"\n",
            home.display(),
            workspace.display(),
        ),
    );
    let target = DaemonTarget::Home {
        home,
        rho: wrapper.clone(),
    };
    (target, wrapper)
}

/// Has a new session start a worker, wait on it, prompt it and wait again,
/// approving whatever it asks. Returns the prompt's entry and the worker,
/// which every call names.
#[cfg(unix)]
fn run_sessions_batch(ui: &mut Harness) -> (usize, rho_ui_core::SessionId) {
    ui.wait_within(SESSIONS_TURN, "the daemon", |window, _, _| {
        is_visible(window, "new-session")
    });
    ui.click("new-session");
    ui.wait_within(SESSIONS_TURN, "the draft", |window, _, _| {
        is_visible(window, "draft-view")
    });
    ui.send(
        r#"fixture sessions call [{"action":"new","workspace":"$WORKSPACE","prompt":"Find why the fold jumps when the window resizes."},{"action":"wait","session":"$NEW","timeout_secs":30},{"action":"prompt","session":"$NEW","prompt":"Now add a test for it."},{"action":"wait","session":"$NEW","timeout_secs":30}]"#,
    );
    let named = |session: &Session| -> Vec<(usize, rho_ui_core::SessionId)> {
        let entries = session.entries().iter().enumerate();
        entries
            .filter_map(|(ix, entry)| match entry {
                Entry::Tool(tool) => Some((ix, tool.session()?.clone())),
                _ => None,
            })
            .collect()
    };
    loop {
        ui.wait_within(
            SESSIONS_TURN,
            "an approval or the batch's end",
            |window, cx, app| {
                is_visible(window, "approval-allow-once")
                    || app.active_session().is_some_and(|view| {
                        let session = view.read(cx).session();
                        idle(session) && named(session).len() == 4
                    })
            },
        );
        if ui.label("approval-allow-once").is_none() {
            break;
        }
        ui.click("approval-allow-once");
    }
    let lead = ui.session();
    eprintln!("the lead's turn: {:?}", kinds(&lead, 0));
    let named = named(&lead);
    let worker = named[0].1.clone();
    assert!(named.iter().all(|(_, id)| *id == worker), "one worker");
    (named[2].0, worker)
}

/// Opens the lead's run of work holding step `step`, and clicks the
/// session that step names, which opens `worker`.
#[cfg(unix)]
fn open_from_step(ui: &mut Harness, step: usize, worker: &rho_ui_core::SessionId) {
    // The run's summary line is its first entry's, at or before the step.
    let run = |ui: &mut Harness| {
        let mut run = None;
        ui.act(|window, _| {
            run = (0..=step)
                .rev()
                .find(|start| is_visible(window, format!("work-{start}")));
        });
        run
    };
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
    let run = run(ui).or_else(|| {
        ui.toggle_turn("worked-0");
        ui.frame();
        run(ui)
    });
    let run = format!("work-{}", run.expect("the step's run of work shows"));
    let run: &'static str = Box::leak(run.into_boxed_str());
    ui.act(|window, cx| window.within(run).click("work-summary", cx));
    ui.frame();
    ui.cx.advance_clock(Duration::from_secs(1));
    let step: &'static str = Box::leak(format!("step-{step}").into_boxed_str());
    ui.wait_within(SESSIONS_TURN, "the prompt's step", |window, _, _| {
        is_visible(window, step)
    });
    ui.shot("steps");
    ui.act(|window, cx| window.within(step).click("session-link", cx));
    ui.wait_within(SESSIONS_TURN, "the worker open", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).session().id() == worker)
    });
    ui.wait_within(SESSIONS_TURN, "the worker's conversation", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| prompts(view.read(cx).session()) == 2)
    });
    ui.shot("worker");
}

/// A session's agents against rho's fixture model, through the real `agent`
/// and `sessions` tools, with an agent budget of one: two subagents in one
/// turn, one waiting for a slot, listed by its task, each waking its
/// parent with its result in a turn that names it; a started session that
/// starts a subagent of its own, so its turn waits for the slot again, and
/// is finished once it ends; and a follow-up in a finished subagent. Needs what
/// [`live_sessions`] does, from rho e3b7aa32c or later. docs/testing.md
/// has the recipe.
#[cfg(unix)]
#[test]
#[ignore = "needs a rho with its fixture model; see docs/testing.md"]
fn live_agents() {
    let root = tempfile::tempdir().expect("a temporary directory");
    let (target, rho) = fixture_daemon(root.path(), "agent_concurrency = 1\n");
    let _stops = StopsDaemon(rho);
    let mut ui = Harness::open("live-agents", target, None, Projects::default());
    ui.wait_within(SESSIONS_TURN, "the daemon", |window, _, _| {
        is_visible(window, "new-session")
    });
    ui.click("new-session");
    ui.wait_within(SESSIONS_TURN, "the draft", |window, _, _| {
        is_visible(window, "draft-view")
    });
    let gates = root.path();
    let first = two_subagents(&mut ui, &gates.join("two"));
    started_session(&mut ui, &gates.join("started"));
    follow_up(&mut ui, &first, &gates.join("follow-up"));
}

/// A call of `tool` with `arguments`, as a `fixture tools call` takes it.
#[cfg(unix)]
fn call(tool: &str, arguments: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({"tool": tool, "arguments": arguments})
}

/// A call of `bash` that runs until the file `gate` exists: the test
/// opens it ([`open_gate`]) once it has seen what shows while the call runs.
/// It gives up after [`SESSIONS_TURN`], so a test that failed first leaves
/// no call running.
#[cfg(unix)]
fn gated(gate: &std::path::Path) -> serde_json::Value {
    let tries = SESSIONS_TURN.as_secs() * 10;
    let command = format!(
        "n=0; until [ -e '{}' ] || [ $n -ge {tries} ]; do sleep 0.1; n=$((n+1)); done",
        gate.display()
    );
    call("bash", &serde_json::json!({ "command": command }))
}

/// Opens `gate`, ending the calls [`gated`] on it.
#[cfg(unix)]
fn open_gate(gate: &std::path::Path) {
    std::fs::write(gate, "").expect("the gate");
}

/// The prompt that has the fixture make `calls`, one or a list.
#[cfg(unix)]
fn tools_call(calls: &serde_json::Value) -> String {
    format!("fixture tools call {calls}")
}

/// A call of `agent` that runs a worker whose prompt makes `calls`.
#[cfg(unix)]
fn worker(calls: &serde_json::Value) -> serde_json::Value {
    call(
        "agent",
        &serde_json::json!({"agent_id": "worker", "prompt": tools_call(calls)}),
    )
}

/// The cards in `session`, by entry, with their child's session.
#[cfg(unix)]
fn cards(session: &Session) -> Vec<(usize, rho_ui_core::SessionId)> {
    let entries = session.entries().iter().enumerate();
    entries
        .filter_map(|(ix, entry)| match entry {
            Entry::Child(child) => Some((ix, child.link().session()?.clone())),
            _ => None,
        })
        .collect()
}

/// Whether a child's card whose state says `label` waits for a slot.
#[cfg(unix)]
fn says_queued(label: Option<&str>) -> bool {
    label.is_some_and(|label| label.starts_with("Queued"))
}

/// Whether the card of the child at entry `ix` says it waits for a slot.
#[cfg(unix)]
fn card_queued(window: &gpui_kit::Window, ix: usize) -> bool {
    let found = window.try_find(format!("child-{ix}-status"));
    says_queued(found.as_ref().and_then(|found| found.label()))
}

/// Runs two subagents in one turn: one waits for the other's slot, and its
/// card says what for; each result then wakes the parent in a turn of its
/// own, which names whose result it reads. Returns the first subagent.
/// Both runs wait on `gate`, so one holds the slot until the test has
/// seen the other wait.
#[cfg(unix)]
fn two_subagents(ui: &mut Harness, gate: &std::path::Path) -> rho_ui_core::SessionId {
    let agent = worker(&gated(gate));
    ui.send(&tools_call(&serde_json::json!([agent, agent])));
    // rho admits whichever launch reaches the budget first.
    ui.wait_within(SESSIONS_TURN, "one card waiting", |window, cx, app| {
        app.active_session().is_some_and(|view| {
            let cards = cards(view.read(cx).session());
            let waits = |ix: usize| card_queued(window, ix);
            cards.len() == 2 && cards.iter().filter(|&&(ix, _)| waits(ix)).count() == 1
        })
    });
    // rho lists a queued run by its task until the run titles itself; the
    // Agents tab's row says only what rho lists.
    let session = ui.session();
    let waiting = cards(&session)
        .into_iter()
        .find(|(ix, _)| says_queued(ui.label(format!("child-{ix}-status")).as_deref()))
        .expect("the waiting card");
    ui.toggle_panel_key();
    let row = format!("agents-item-local-{}", waiting.1);
    let task = tools_call(&gated(gate));
    ui.wait_within(SESSIONS_TURN, "the waiting run's row", |window, _, _| {
        window
            .try_find(row.clone())
            .is_some_and(|found| found.visible() && found.label() == Some(task.as_str()))
    });
    ui.shot("queued");
    open_gate(gate);

    ui.wait_for_session_within(SESSIONS_TURN, "both results back", |session| {
        let ended = cards(session).iter().all(|&(ix, _)| {
            matches!(&session.entries()[ix], Entry::Child(child) if child.result().is_some())
        });
        idle(session) && ended
    });
    let session = ui.session();
    let entries = session.entries();
    let woke: Vec<Vec<&rho_ui_core::SessionId>> = entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Wake(wake) => Some(
                wake.children(entries)
                    .filter_map(|child| child.link().session())
                    .collect(),
            ),
            _ => None,
        })
        .collect();
    let cards = cards(&session);
    let mut named: Vec<_> = woke.concat();
    named.sort();
    let mut want: Vec<_> = cards.iter().map(|(_, id)| id).collect();
    want.sort();
    assert_eq!(woke.len(), 2, "each result wakes the parent: {woke:?}");
    assert_eq!(named, want, "each wake names its subagent");
    ui.shot("returned");
    cards[0].1.clone()
}

/// Starts a session through `sessions`, which starts a subagent of its
/// own: the subagent takes the one slot, so the session's turn waits for
/// it again before its next model request, and its card says so. Once its
/// turn ends, the Agents tab has it finished with both subagents, folded
/// away until opened. Its subagent runs until `gate` opens.
#[cfg(unix)]
fn started_session(ui: &mut Harness, gate: &std::path::Path) {
    let new = serde_json::json!({
        "action": "new",
        "workspace": "$WORKSPACE",
        "prompt": tools_call(&worker(&gated(gate))),
    });
    ui.send(&format!("fixture sessions call {new}"));
    ui.wait_for_session_within(SESSIONS_TURN, "the started session's card", |session| {
        idle(session) && cards(session).len() == 3
    });
    let ix = cards(&ui.session())[2].0;
    ui.wait_within(
        SESSIONS_TURN,
        "the started session waiting again",
        |window, _, _| card_queued(window, ix),
    );
    ui.shot("started-waits");
    open_gate(gate);
    let rows: Vec<String> = cards(&ui.session())
        .into_iter()
        .map(|(_, id)| format!("agents-item-local-{id}"))
        .collect();
    ui.wait_within(SESSIONS_TURN, "every agent finished", |window, _, _| {
        let shown = rows.iter().any(|row| is_visible(window, row.clone()));
        is_visible(window, "agents-finished") && !is_visible(window, "agents-in-progress") && !shown
    });
    ui.click("agents-finished");
    ui.wait_within(
        SESSIONS_TURN,
        "the finished agents' rows",
        |window, _, _| rows.iter().all(|row| is_visible(window, row.clone())),
    );
    ui.shot("finished");
}

/// Opens the first subagent from the parent's Agents tab, as the sidebar
/// lists no subagent, and follows it up: its turn runs until `gate`
/// opens, then to the end.
#[cfg(unix)]
fn follow_up(ui: &mut Harness, first: &rho_ui_core::SessionId, gate: &std::path::Path) {
    ui.click(Box::leak(
        format!("agents-item-local-{first}").into_boxed_str(),
    ));
    // It takes a message once its replay is in and its run's observe ends.
    ui.wait_within(
        SESSIONS_TURN,
        "the subagent to take a message",
        |window, cx, app| {
            let ready = app.active_session().is_some_and(|view| {
                let session = view.read(cx).session();
                session.id() == first && !session.is_replaying() && prompts(session) == 1
            });
            ready && is_visible(window, "composer-attach")
        },
    );
    ui.send(&tools_call(&gated(gate)));
    assert_eq!(ui.composer_text(), "", "the follow-up is sent");
    ui.wait_for_session_within(SESSIONS_TURN, "the follow-up working", |session| {
        !idle(session) && prompts(session) == 2
    });
    ui.shot("following-up");
    open_gate(gate);
    ui.wait_for_session_within(SESSIONS_TURN, "the follow-up's end", |session| {
        idle(session) && prompts(session) == 2
    });
}
