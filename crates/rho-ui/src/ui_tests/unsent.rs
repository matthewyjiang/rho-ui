//! What the user typed and hasn't sent comes back after rho-ui ends:
//! dropping a [`Harness`] quits its app, as [`Harness::reopen`] does.

use rho_ui_core::{DaemonId, DaemonIdentity, Prompt};

use super::*;
use crate::unsent::Unsent;

/// The text the state database keeps for `session`, as a rho-ui started
/// after a crash would read it.
fn kept(ui: &Harness, session: &str) -> Option<String> {
    let key = SessionKey::new(MachineId::local(), session.into());
    let kept = Unsent::load(ui.state.clone()).session(&key)?;
    Some(kept.message.text)
}

/// Waits for the database to keep `text` for `session`.
fn wait_for_kept(ui: &mut Harness, session: &str, text: Option<&str>) {
    ui.poll(
        WAIT,
        "the database to follow the composer",
        |ui| {
            ui.settle();
            kept(ui, session).as_deref() == text
        },
        Harness::labels_seen,
    );
}

fn draft_prompt(ui: &mut Harness) -> Prompt {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let draft = app.read(cx).draft().expect("the draft is on screen");
        draft.read(cx).composer_prompt(cx)
    })
}

fn session_prompt(ui: &mut Harness) -> Prompt {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).composer_prompt(cx)
    })
}

fn attach(ui: &mut Harness, files: &[PathBuf]) {
    ui.paste_entry(ClipboardEntry::ExternalPaths(ExternalPaths(
        files.iter().cloned().collect(),
    )));
}

fn open_session(ui: &mut Harness, row: &'static str) {
    ui.wait_until("saved sessions", |window, _, _| is_visible(window, row));
    ui.click(row);
    ui.wait_for_session("its history", |session| !session.is_replaying());
}

/// Hovers what is labelled `label`, as a draft's row before its id is known.
fn hover_label(ui: &mut Harness, label: &str) {
    ui.wait_until(label, |window, _, _| {
        window.try_find_by_label(label).is_some()
    });
    ui.act(|window, cx| {
        let row = window.try_find_by_label(label).expect("it is there");
        window.pointer_move(row.bounds().center(), None, cx);
    });
}

/// A draft is as it was after a quit: its message, what is attached, its
/// folder and the model picked. It opens no session, which would start its
/// project's MCP servers, until it is shown, and stays through a discard
/// undone and another quit before that. One discarded stays gone, even with
/// its Undo still on offer at the quit.
#[test]
fn a_draft_comes_back_as_it_was_left() {
    let dir = tempfile::tempdir().expect("a folder for the files");
    let (notes, report) = notes_and_report(dir.path());
    let projects = || {
        let mut projects = Projects::default();
        projects.add(Place::local("/w/a"));
        projects.add(Place::local("/w/b"));
        projects
    };
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1", "old"]);
    let mut ui = Harness::open("unsent", daemon.target(), Some(daemon), projects());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    let (discarded, _) = leave_a_draft(&mut ui, "never mind");
    ui.act(|window, cx| window.hover(discarded.clone(), cx));
    ui.click("discard-draft");

    ui.choose_new("Session");
    ui.wait_until("the new session", |window, _, _| {
        is_visible(window, "draft-view")
    });
    pick_project(&mut ui, "project-local:/w/b");
    ui.wait_until("its folder", draft_at(MachineId::local(), "/w/b"));
    ui.click("config-panel");
    ui.click("model-fake/large");
    let picked = |window: &Window| {
        label_of(window, "config-panel").is_some_and(|label| label.starts_with("Large"))
    };
    ui.wait_until("the model picked", |window, _, _| picked(window));
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    ui.type_in("fix the flaky test\nand say why");
    ui.paste(pasted_png(4, 3, [200, 40, 40, 255]));
    attach(&mut ui, &[notes, report]);
    ui.wait_until("all three attached", |window, _, _| {
        composer_attachments(window).len() == 3
    });
    let left = draft_prompt(&mut ui);
    assert_eq!(left.attachments().len(), 3);

    let mut ui = ui.reopen_with("unsent-undone", projects());
    hover_label(&mut ui, "fix the flaky test");
    ui.click("discard-draft");
    ui.settle();
    ui.click("undo-discard");
    let mut ui = ui.reopen_with("unsent-back", projects());
    ui.fake().hold(Answers::NewSessions);
    ui.wait_until("the draft listed", |window, _, _| {
        is_visible(window, "session-local-s1")
            && window.try_find_by_label("fix the flaky test").is_some()
    });
    ui.act(|window, _| assert!(window.try_find_by_label("never mind").is_none()));
    ui.settle();
    assert_eq!(ui.fake().waiting(Answers::NewSessions), 0);
    click_label(&mut ui, "fix the flaky test");
    ui.wait_for_daemon("its session asked for once shown", |fake| {
        fake.waiting(Answers::NewSessions) == 1
    });
    ui.fake().release(Answers::NewSessions);
    ui.wait_until("its folder", draft_at(MachineId::local(), "/w/b"));
    ui.wait_until("its model and files", |window, _, _| {
        picked(window) && composer_attachments(window).len() == 3
    });
    assert_eq!(draft_prompt(&mut ui), left);
    shots(&mut ui, "draft");
    scale_window(&mut ui, 100, (480., 800.));
    shots(&mut ui, "narrow");
}

/// What is typed in a session is on disk soon after, with no quit to write
/// it, and off it once sent.
#[test]
fn text_in_a_session_is_kept_without_a_quit_until_it_is_sent() {
    let mut ui = Harness::start("unsent-crash", Script::default());
    open_session(&mut ui, "session-local-old");
    ui.type_in("list files");
    wait_for_kept(&mut ui, "old", Some("list files"));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("it sent", |fake| fake.prompts("old") == 1);
    wait_for_kept(&mut ui, "old", None);
}

/// A steer that Rho lists before it answers is Rho's to keep: closing the app
/// in between leaves no second copy in the composer.
#[test]
fn a_steer_listed_before_its_answer_comes_back_once() {
    let mut ui = Harness::start("unsent-listed", Script::default());
    open_session(&mut ui, "session-local-s1");
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.wait_for_answer();
    ui.type_in("Wait for the review");
    wait_for_kept(&mut ui, "s1", Some("Wait for the review"));
    ui.fake().hold(Answers::PromptAnswers);
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("it listed", |window, _, _| {
        is_visible(window, "edit-unread-0")
    });
    wait_for_kept(&mut ui, "s1", None);

    let mut ui = ui.reopen("unsent-listed-back");
    open_session(&mut ui, "session-local-s1");
    ui.wait_until("it still waiting", |window, _, _| {
        is_visible(window, "edit-unread-0")
    });
    assert_eq!(ui.composer_text(), "");
    assert_eq!(ui.session().queue().messages.len(), 1);
}

/// A late read of the first steer must not bring the second one back in
/// the composer after Rho has confirmed both in its queue.
#[test]
fn a_late_queue_read_does_not_restore_the_next_steer() {
    let mut ui = Harness::start("unsent-late-read", Script::default());
    open_session(&mut ui, "session-local-s1");
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.wait_for_answer();

    let first = "Wait for the review";
    let second = "Wait for the tests";
    ui.fake().hold(Answers::QueueRead(0));
    ui.fake().hold(Answers::PromptAnswers);
    ui.send(first);
    ui.wait_for_daemon("the first read and answer held", |fake| {
        fake.waiting(Answers::QueueRead(0)) == 1 && fake.waiting(Answers::PromptAnswers) == 1
    });
    let app = ui.app.clone();
    let first_send = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).sent_prompt().expect("the first send")
    });
    ui.fake().release(Answers::PromptAnswers);
    ui.wait_for_answer();

    ui.fake().hold(Answers::PromptAnswers);
    ui.type_in(second);
    wait_for_kept(&mut ui, "s1", Some(second));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("the second answer held", |fake| {
        fake.waiting(Answers::PromptAnswers) == 1
    });
    ui.wait_for_session("both steers listed", |session| {
        session.queue().messages.len() == 2
    });
    wait_for_kept(&mut ui, "s1", None);
    assert_eq!(ui.fake().waiting(Answers::QueueRead(0)), 1);
    // The late read holds the first send through its UI callback. Wait for
    // that callback, not just for the daemon to put the answer on the wire.
    assert!(first_send.upgrade().is_some());
    ui.fake().release(Answers::QueueRead(0));
    ui.wait_until("the first read handled", |_, _, _| {
        first_send.upgrade().is_none()
    });

    let mut ui = ui.reopen("unsent-late-read-back");
    open_session(&mut ui, "session-local-s1");
    ui.wait_until("both steers waiting", |window, _, _| {
        is_visible(window, "edit-unread-1")
    });
    let session = ui.session();
    let waiting: Vec<_> = (session.queue().messages.iter())
        .map(|message| message.text.as_str())
        .collect();
    assert_eq!(waiting, [first, second]);
    assert_eq!(ui.composer_text(), "");
}

/// A new session's first message, which the daemon hasn't taken, is a draft
/// again: the daemon saved nothing of the session to open it in.
#[test]
fn a_first_message_not_taken_yet_comes_back_as_its_draft() {
    let mut ui = Harness::start("unsent-first", Script::default());
    ui.open_draft();
    ui.fake().hold(Answers::Prompts);
    ui.send("fix the flaky test");
    ui.wait_for_daemon("it sent", |fake| fake.waiting(Answers::Prompts) == 1);

    let mut ui = ui.reopen("unsent-first-back");
    click_label(&mut ui, "fix the flaky test");
    ui.wait_until("its draft, which warns", |window, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).composer_prompt(cx).text() == "fix the flaky test")
            && is_visible(window, "composer-refusal")
    });
}

/// A message held for a turn to end goes with rho-ui, not with Rho: it
/// comes back in its session's composer, above what was typed since. A file
/// attached by its path that is gone says so, and costs nothing else.
#[test]
fn a_held_message_comes_back_to_its_composer() {
    let dir = tempfile::tempdir().expect("a folder for the files");
    let (_, report) = notes_and_report(dir.path());
    let daemon = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    daemon.steer_with_text_alone();
    let mut ui = Harness::open(
        "unsent-held",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    open_session(&mut ui, "session-local-tui-1");
    ui.paste(pasted_png(4, 3, [40, 40, 200, 255]));
    ui.wait_until("the image", |window, _, _| {
        composer_attachments(window).len() == 1
    });
    ui.send("look at this");
    ui.wait_until("it held", |window, _, _| is_visible(window, "unread-0"));
    ui.type_in("and this");
    attach(&mut ui, std::slice::from_ref(&report));
    ui.wait_until("the report", |window, _, _| {
        composer_attachments(window).len() == 1
    });
    std::fs::remove_file(report).expect("the report goes");

    let mut ui = ui.reopen("unsent-held-back");
    open_session(&mut ui, "session-local-tui-1");
    ui.wait_until("the missing file said", |window, _, _| {
        is_visible(window, "composer-refusal")
    });
    let back = session_prompt(&mut ui);
    assert_eq!(back.text(), "look at this\n\nand this");
    assert_eq!(image_bytes(back.attachments()).len(), 1);
    assert_eq!(back.attachments().len(), 1);
    assert_eq!(ui.fake().prompts(TUI_SESSION), 0);
    shots(&mut ui, "back");
}

/// What was typed in a session another client deleted goes too, and not
/// what was in one whose folder is only missing for now: the daemon lists
/// neither.
#[test]
fn text_typed_in_a_session_deleted_elsewhere_is_forgotten() {
    let daemon = FakeDaemon::start(Script::default());
    let id = DaemonId::new("00000000-0000-4000-8000-000000000001").expect("a UUID");
    daemon.set_identity(DaemonIdentity::new(id, "here"));
    daemon.save_session("away", Path::new("/w/away"), "On a drive");
    keep(&daemon, &["s1", "old", "away"]);
    let mut ui = Harness::open(
        "unsent-deleted",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    open_session(&mut ui, "session-local-old");
    ui.type_in("list files");
    open_session(&mut ui, "session-local-away");
    ui.type_in("back up the drive");
    open_session(&mut ui, "session-local-s1");

    // Opens on s1, with the other session's text only on disk.
    let mut ui = ui.reopen("unsent-deleted-elsewhere");
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    assert_eq!(kept(&ui, "old").as_deref(), Some("list files"));
    delete_elsewhere(&mut ui, "old");
    ui.fake().take_folder("away");
    let mut ui = ui.reopen("unsent-deleted-back");
    wait_for_kept(&mut ui, "old", None);
    ui.settle();
    assert_eq!(kept(&ui, "away").as_deref(), Some("back up the drive"));
}
