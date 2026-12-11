//! A real session, recorded from a real rho daemon and model, replayed
//! through the fake daemon: the docs' README and Machines screenshots.
//!
//! `record_the_docs_session` records it (see docs/testing.md), into
//! `tests/fixtures/recorded/`: this machine's daemon, with the session it
//! ran, and a workstation's, whose sessions the sidebar lists beside it.

use std::time::Duration;

use rho_ui_core::{
    fake_daemon::{RecordedSession, Recorder, Recording},
    ToolFact, ToolKind,
};

use super::*;

/// The README's window, 16:9, in pixels.
const WIDE: (f32, f32) = (1600., 900.);
/// The Diff panel's width in the README's window, in pixels.
const PANEL: f32 = 600.;

/// This machine's daemon, as recorded.
const LOCAL: &str = include_str!("../../tests/fixtures/recorded/local.jsonl");
/// The workstation's daemon, as recorded.
const WORKSTATION: &str = include_str!("../../tests/fixtures/recorded/workstation.jsonl");

/// Scrolls the transcript of `entries` entries up to its first turn's
/// "Worked for" line, a page at a time over a reply or step whose middle is
/// on screen: the list measures the rows it scrolls to as it goes.
fn scroll_to_top(ui: &mut Harness, entries: usize) {
    // Replies first: an open step's diff scrolls by itself.
    let over: Vec<String> = ["reply", "work", "step"]
        .into_iter()
        .flat_map(|kind| (0..entries).map(move |ix| format!("{kind}-{ix}")))
        .collect();
    ui.poll(
        WAIT,
        "the transcript's top",
        |ui| {
            ui.act(|window, cx| {
                let height = window.viewport_size().height;
                let over = over
                    .iter()
                    .find(|id| {
                        window.try_find((*id).clone()).is_some_and(|element| {
                            let middle = element.bounds().center().y;
                            element.visible() && middle > px(0.) && middle < height
                        })
                    })
                    .expect("the transcript shows something");
                let up = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(2_000.)));
                window.scroll(over.clone(), up, cx);
            });
            ui.cx.advance_clock(Duration::from_secs(1));
            ui.frame();
            ui.cx
                .update_window(ui.window, |_, window, _| is_visible(window, "worked-0"))
                .expect("window is open")
        },
        Harness::labels_seen,
    );
}

/// The followed session of `recording`, the one with a turn.
fn followed(recording: &Recording) -> &RecordedSession {
    recording
        .sessions
        .iter()
        .find(|session| session.turn.is_some())
        .expect("the recording followed a session")
}

/// Lays each of `recording`'s sessions out under `root` as a git
/// repository on `main` holding its files, empty, and moves the session
/// there, so its branch shows and its paths link. The followed session's
/// changed files hold the text its turn found, committed, then the text it
/// left, so the Diff panel shows the turn's change.
fn lay_out(recording: &mut Recording, root: &Path) {
    let changes = recording.changes();
    for session in &mut recording.sessions {
        let name = session
            .cwd
            .file_name()
            .expect("a session's folder has a name");
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).expect("make the session's folder");
        for file in &session.files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().expect("a file is in a folder"))
                .expect("make the file's folder");
            std::fs::write(&path, "").expect("write the file");
        }
        let touched: Vec<_> = changes
            .iter()
            .filter(|_| session.turn.is_some())
            .filter_map(|change| {
                let file = change.path.strip_prefix(&session.cwd).ok()?;
                Some((dir.join(file), change))
            })
            .collect();
        for (path, change) in &touched {
            if let Some(before) = &change.before {
                std::fs::write(path, before).expect("write the file as the turn found it");
            }
        }
        let git = |args: &[&str]| crate::local::test::git(&dir, args);
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "."]);
        git(&["commit", "-q", "--allow-empty", "-m", "files"]);
        for (path, change) in &touched {
            std::fs::create_dir_all(path.parent().expect("a file is in a folder"))
                .expect("make the file's folder");
            std::fs::write(path, &change.after).expect("write the file as the turn left it");
        }
        session.cwd = dir;
    }
}

/// Opens the app at `size` on this machine's recorded daemon and the
/// workstation's, and waits for every recorded session's row. The
/// workstation's daemon runs while the returned one lives.
fn open_recorded(
    name: &'static str,
    root: &Path,
    size: Size<Pixels>,
) -> (Harness, FakeDaemon, Recording) {
    let mut local = Recording::parse(LOCAL).expect("the local recording reads");
    lay_out(&mut local, root);
    let workstation = Recording::parse(WORKSTATION).expect("the workstation recording reads");
    let (local_daemon, remote) = (
        FakeDaemon::replaying(&local),
        FakeDaemon::replaying(&workstation),
    );
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    let remote_sockets = vec![("workstation".to_owned(), remote_socket)];
    let mut ui = Harness::open_with(
        name,
        local_daemon.target(),
        Some(local_daemon),
        Machines {
            settings,
            remote_sockets,
            window: Some(size),
            ..Machines::default()
        },
    );
    let rows: Vec<String> = local
        .sessions
        .iter()
        .map(|session| format!("session-local-{}", session.id))
        .chain(
            workstation
                .sessions
                .iter()
                .map(|session| format!("session-workstation-{}", session.id)),
        )
        .collect();
    ui.wait_until("every recorded session's row", |window, _, _| {
        rows.iter().all(|row| is_visible(window, row.clone()))
    });
    (ui, remote, local)
}

/// A turn a real rho daemon ran, recorded as it streamed, replays whole
/// from the fake daemon: its work folds behind "Worked for" and opens to a
/// line per step, and its edit opens to the diff its live card had, which
/// rho's saved transcripts don't keep. The Diff panel shows the change the
/// turn left in its folder, and the sidebar lists both machines' sessions.
/// Its screenshots are the README's and the Machines guide's.
#[test]
fn a_recorded_session_replays_with_its_work() {
    let root = tempfile::tempdir().expect("a temporary directory");
    let root = rho_ui_core::platform::canonicalize(root.path()).expect("it resolves");
    let (mut ui, _workstation, local) =
        open_recorded("recorded", &root, size(px(WIDE.0), px(WIDE.1)));
    let session = followed(&local);
    let turn = session.turn.as_ref().expect("its turn");
    ui.click(Box::leak(
        format!("session-local-{}", session.id).into_boxed_str(),
    ));
    ui.wait_for_session("the recorded turn", |session| {
        !session.is_replaying() && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    // "Worked for" takes the daemon's times: they agree with how long the
    // turn ran, from its start to its end, to a second.
    let worked = turn_took(&mut ui, 0).expect("the recorded turn's time");
    let ran = Duration::from_millis(turn.took_ms);
    assert!(
        worked.abs_diff(ran) <= Duration::from_secs(1),
        "worked for {worked:?}; the turn ran {ran:?}"
    );
    let entries = ui.session().entries().to_vec();
    scroll_to_top(&mut ui, entries.len());
    ui.toggle_turn("worked-0");
    // The run of work opens from its first entry's summary line.
    let runs: Vec<String> = (0..entries.len()).map(|ix| format!("work-{ix}")).collect();
    ui.wait_until("the turn's work", |window, _, _| {
        runs.iter().any(|run| is_visible(window, run.clone()))
    });
    let mut run = String::new();
    ui.act(|window, _| {
        run = runs
            .iter()
            .find(|run| is_visible(window, (*run).clone()))
            .expect("a run shows")
            .clone();
    });
    ui.act(|window, cx| window.within(run).click("work-summary", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    // The first edit, as its live card drew it: lines added and removed.
    let edit = entries
        .iter()
        .position(|entry| matches!(entry, Entry::Tool(tool) if tool.kind() == ToolKind::Edit))
        .expect("the turn edits a file");
    let Entry::Tool(tool) = &entries[edit] else {
        unreachable!("found as a tool call");
    };
    let card = tool.card().expect("the edit's card");
    assert!(
        card.facts()
            .iter()
            .any(|fact| matches!(fact, ToolFact::Changed { .. })),
        "the replayed edit keeps its diff: {card:?}"
    );
    let step = format!("step-{edit}");
    ui.wait_until("the edit's step", |window, _, _| {
        is_visible(window, step.clone())
    });
    ui.act(|window, cx| window.within(step.clone()).click("step-line", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    let details = format!("details-{edit}");
    ui.wait_until("the edit's diff", |window, _, _| {
        is_visible(window, details.clone())
    });
    // Folded again: the Diff panel shows the whole change.
    scroll_to_top(&mut ui, entries.len());
    ui.act(|window, cx| window.within(step).click("step-line", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.toggle_panel_key();
    ui.click("open-surface-diff");
    ui.wait_until("the turn's change", |window, cx, app| {
        app.diff_paths(cx) == Some(vec!["src/count.rs".to_owned()])
            && is_visible(window, "diff-summary")
    });
    // Wider than its default, as a user drags its edge, so the diff's
    // lines fit.
    ui.act(|window, cx| {
        let panel = window.find("right-panel").bounds();
        let edge = gpui_kit::point(panel.left() + px(2.), panel.center().y);
        let to = gpui_kit::point(panel.right() - px(PANEL), edge.y);
        window.drag(edge, to, cx);
    });
    // Back to the top: the prompt, the work and the reply, with the
    // pointer off the transcript.
    scroll_to_top(&mut ui, entries.len());
    ui.act(|window, cx| {
        // The sidebar's empty space, under its rows and over its footer.
        let sidebar = window.find("sidebar").bounds();
        let empty = gpui_kit::point(sidebar.center().x, sidebar.bottom() - px(120.));
        window.pointer_move(empty, None, cx);
    });
    ui.shot("session");
    drop(ui);

    // The Machines guide: both machines' sessions.
    let (mut ui, _workstation, _) = open_recorded("recorded", &root, size(px(1200.), px(675.)));
    ui.shot("machines");
}

/// Records the docs' session from a real rho daemon and model, not a
/// pass/fail test: it runs `RHO_UI_RECORD_PROMPT` in a new session in
/// `RHO_UI_RECORD_WORKSPACE`, on the daemon of rho home `RHO_UI_RECORD_HOME`
/// through `RHO_UI_RECORD_RHO`, as the app sends it, and writes what that
/// daemon sent to `tests/fixtures/recorded/local.jsonl`, and the sessions of
/// the daemon of rho home `RHO_UI_RECORD_WORKSTATION`, which must run, to
/// `workstation.jsonl`. docs/testing.md has the recipe.
#[test]
#[ignore = "needs a real rho daemon and a signed-in model; see docs/testing.md"]
fn record_the_docs_session() {
    /// A model turn with several tool calls, with room for a slow provider.
    const TURN: Duration = Duration::from_mins(20);
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is set"));
    let home = PathBuf::from(var("RHO_UI_RECORD_HOME"));
    let target = DaemonTarget::Home {
        home: home.clone(),
        rho: var("RHO_UI_RECORD_RHO").into(),
    };
    let machines = Machines {
        dir: Some(LaunchDir::Given(var("RHO_UI_RECORD_WORKSPACE").into())),
        ..Machines::default()
    };
    let mut ui = Harness::open_on("record", target, None, machines, StateDb::in_memory());
    ui.wait_within(TURN, "the daemon", |window, _, _| {
        is_visible(window, "new-session")
    });
    ui.click("new-session");
    ui.wait_within(TURN, "the draft's session", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).session_key().is_some())
    });
    let id = ui.cx.update(|cx| {
        let draft = ui.app.read(cx).draft().expect("the draft");
        let key = draft.read(cx).session_key().expect("its session");
        key.id.to_string()
    });
    let recorder = Recorder::follow(home, &id);
    ui.send(&var("RHO_UI_RECORD_PROMPT"));
    ui.wait_within(TURN, "the turn to finish", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let session = view.read(cx).session();
            session.state() == &RunState::Idle
                && matches!(session.entries().last(), Some(Entry::Agent(_)))
        })
    });
    let recording = recorder.finish();
    let workstation = Recorder::list(Path::new(&var("RHO_UI_RECORD_WORKSTATION")));
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/recorded");
    std::fs::create_dir_all(&dir).expect("make the fixtures' folder");
    for (name, recording) in [("local", &recording), ("workstation", &workstation)] {
        let path = dir.join(format!("{name}.jsonl"));
        std::fs::write(&path, recording.to_jsonl()).expect("write the recording");
        eprintln!("wrote {}", path.display());
    }
    ui.shot("done");
}
