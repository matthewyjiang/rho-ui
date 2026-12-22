use super::*;
use rho_ui_core::fake_daemon::MeshMethods;

pub(super) fn machine() -> FakeDaemon {
    let daemon = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        replay_turns: 20,
        ..Script::default()
    });
    keep(&daemon, &["old"]);
    daemon
}

pub(super) fn launch(local: &FakeDaemon, remote: &FakeDaemon, state: &StateDb) -> Harness {
    let DaemonTarget::Socket(socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    Harness::open_on(
        "restore",
        local.target(),
        None,
        Machines {
            settings,
            remote_sockets: vec![("box".to_owned(), socket)],
            dir: Some(LaunchDir::Default(None)),
            ..Machines::default()
        },
        state.clone(),
    )
}

pub(super) fn saved(local: &FakeDaemon, remote: &FakeDaemon) -> StateDb {
    let state = StateDb::in_memory();
    let mut ui = launch(local, remote, &state);
    ui.click("session-box-old");
    ui.wait_for_session("remote history", |session| session.entries().len() > 20);
    state
}

/// The same ID can appear locally before the saved machine answers.
/// Only an explicit message may attach, and it waits for that attach.
#[test]
fn the_last_session_replays_without_joining() {
    let (local, remote) = (machine(), machine());
    let state = saved(&local, &remote);
    remote.hold(Answers::SessionLists);
    let mut ui = launch(&local, &remote, &state);
    ui.wait_until("local duplicate", |window, _, _| {
        is_visible(window, "session-local-old") && remote.waiting(Answers::SessionLists) != 0
    });
    ui.act(|window, _| assert!(!is_visible(window, "composer-send")));
    remote.release(Answers::SessionLists);
    ui.wait_for_session("restored history", |session| session.entries().len() > 20);
    ui.type_in("a deliberate follow-up");
    assert_eq!(ui.composer_text(), "a deliberate follow-up");
    ui.shot("replay");
    assert_eq!(local.attaches("old"), 0);
    assert_eq!(remote.attaches("old"), 1);
    remote.hold(Answers::Attaches);
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("joining", |_, _, _| remote.waiting(Answers::Attaches) == 1);
    assert_eq!(remote.prompts("old"), 0);
    remote.release(Answers::Attaches);
    ui.wait_until("sent once on the right machine", |_, _, _| {
        remote.prompts("old") == 1
    });
    assert_eq!(remote.attaches("old"), 2);
    assert_eq!(local.prompts("old"), 0);
}

/// A late listing must not replace a new draft, even if it has no text.
#[test]
fn a_draft_wins_over_late_restore() {
    let (local, remote) = (machine(), machine());
    let state = saved(&local, &remote);
    remote.hold(Answers::SessionLists);
    let mut ui = launch(&local, &remote, &state);
    ui.wait_until("waiting on box", |_, _, _| {
        remote.waiting(Answers::SessionLists) != 0
    });
    ui.act(|window, cx| window.press("secondary-n", cx));
    ui.wait_until("new draft", |_, _, app| app.draft().is_some());
    remote.release(Answers::SessionLists);
    ui.wait_until("remote list", |_, cx, app| {
        app.listed_sessions(cx)
            .iter()
            .any(|(key, _)| key.machine.as_str() == "box" && key.id.as_str() == "old")
    });
    ui.act(|window, _| assert!(is_visible(window, "draft-view")));
    assert_eq!(remote.attaches("old"), 1);
}

/// A first prompt awaiting acknowledgement must not follow a repointed
/// machine to a different daemon that also has a session called `old`.
#[test]
fn a_restored_prompt_stays_on_its_original_daemon() {
    let (local, remote) = (machine(), machine());
    let state = saved(&local, &remote);
    let mut ui = launch(&local, &remote, &state);
    ui.wait_for_session("restored history", |session| session.entries().len() > 20);
    remote.hold(Answers::Prompts);
    ui.paste(pasted_png(320, 180, RED));
    ui.send("original destination");
    ui.wait_until("unacknowledged", |_, _, _| {
        remote.waiting(Answers::Prompts) == 1
    });
    let replacement =
        rho_ui_core::DaemonIdentity::new(machine().daemon_id(), "replacement".to_owned());
    remote.set_identity(replacement);
    let lists = remote.detailed_lists();
    remote.restart();
    ui.wait_until("local recovery draft after replacement", |_, cx, app| {
        remote.detailed_lists() > lists
            && app.draft().is_some_and(|view| {
                let draft = view.read(cx);
                let message = draft.composer_prompt(cx);
                message.text() == "original destination"
                    && image_bytes(message.attachments()).len() == 1
                    && draft.session_key().is_none()
                    && draft.cwd().machine.is_local()
            })
    });
    assert_eq!(remote.attaches("old"), 2);
    let recovery = draft_row(&mut ui);
    ui.click("session-box-old");
    ui.wait_until("replacement opened explicitly", |window, _, _| {
        remote.attaches("old") == 3 && is_visible(window, recovery.clone())
    });
    assert_eq!(ui.composer_text(), "");
    ui.act(|window, _| assert_eq!(composer_attachments(window), Vec::<u64>::new()));
    assert_eq!(remote.prompts("old"), 0);
}
