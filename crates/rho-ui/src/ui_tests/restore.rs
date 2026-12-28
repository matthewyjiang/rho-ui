use super::*;
use rho_ui_core::fake_daemon::MeshMethods;

use crate::app::SessionLink;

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

/// The state of an app that quit while a turn in "old" asks for approval.
pub(super) fn left_asking(local: &FakeDaemon, remote: &FakeDaemon) -> StateDb {
    let state = saved(local, remote);
    let mut ui = launch(local, remote, &state);
    ui.click("session-box-old");
    ui.send("list files");
    asks(&mut ui);
    state
}

pub(super) fn asks(ui: &mut Harness) {
    ui.wait_until("the approval", |window, _, _| {
        is_visible(window, "approval-allow-once") && is_visible(window, "composer-stop")
    });
}

/// A turn that ran on while the app was closed is joined without a click, to
/// be answered and stopped at once.
#[test]
fn a_turn_that_runs_on_is_joined_at_once() {
    let (local, remote) = (machine(), machine());
    let state = left_asking(&local, &remote);
    let attaches = remote.attaches("old");

    let mut ui = launch(&local, &remote, &state);
    asks(&mut ui);
    ui.shot("runs-on");
    ui.type_in("and then");
    ui.click("approval-allow-once");
    ui.wait_for_session("its end", |session| session.state() == &RunState::Idle);
    ui.act(|window, cx| window.press("enter", cx));
    asks(&mut ui);
    assert_eq!(remote.prompts("old"), 2);
    ui.click("composer-stop");
    ui.wait_for_session("the stop", |session| !session.state().is_busy());
    assert_eq!(remote.attaches("old"), attaches + 1);
}

/// The app's own join goes no further than its connection: attaching on the
/// next would carry on the turn that rho's restart cut short. A click does.
#[test]
fn a_restart_during_the_apps_own_join_carries_on_no_turn() {
    let (local, remote) = (machine(), machine());
    let state = left_asking(&local, &remote);
    let attaches = remote.attaches("old");

    remote.hold(Answers::Attaches);
    let mut ui = launch(&local, &remote, &state);
    ui.wait_until("the join", |_, _, _| remote.waiting(Answers::Attaches) == 1);
    let hellos = remote.hellos();
    // It ends the attach held.
    remote.restart();
    ui.wait_until("its history again", |window, _, _| {
        remote.hellos() > hellos && is_visible(window, "composer-send")
    });
    ui.settle();
    assert_eq!(remote.attaches("old"), attaches);
    ui.shot("cut-short");

    ui.click("session-box-old");
    ui.wait_until("the click's join", |_, _, _| {
        remote.attaches("old") == attaches + 1
    });
}

/// Refused, the app doesn't ask again by itself.
#[test]
fn a_refused_join_of_the_apps_own_isnt_repeated() {
    let (local, remote) = (machine(), machine());
    let state = left_asking(&local, &remote);
    let old = SessionId::from("old");
    remote.refuse_attaches(&old);
    let mut ui = launch(&local, &remote, &state);
    ui.wait_until("the refusal", |_, _, _| remote.refused_attaches("old") == 1);
    ui.settle();
    assert_eq!(remote.refused_attaches("old"), 1);
    ui.act(|window, _| assert!(!is_visible(window, "session-error")));
    remote.take_attaches(&old);
    ui.click("session-box-old");
    asks(&mut ui);
}

/// A page of the tab `own` is the database of, on `daemon`.
fn page(daemon: &FakeDaemon, own: &StateDb, shared: &StateDb) -> Harness {
    page_at(daemon, own, shared, None).0
}

/// The same, whose address names session `asked`.
fn page_at(
    daemon: &FakeDaemon,
    own: &StateDb,
    shared: &StateDb,
    asked: Option<&str>,
) -> (Harness, page_update::Browser) {
    let (tab, browser) = page_update::browser_tab_at(own.clone(), asked.map(link));
    let machines = Machines {
        dir: Some(LaunchDir::Default(None)),
        tab: Some(tab),
        ..Machines::default()
    };
    let ui = Harness::open_on("reload", daemon.target(), None, machines, shared.clone());
    (ui, browser)
}

/// Closes `ui`, a page of the tab `own` with session `old` on screen, once
/// its daemon knows that nothing follows that session.
fn close_page(mut ui: Harness, daemon: &FakeDaemon, own: &StateDb) {
    let last = own.get(Key::LastSession).expect("the session on screen");
    ui.click("session-local-s1");
    ui.wait_until("nothing follows it", |_, _, _| daemon.followers("old") == 0);
    drop(ui);
    own.set(Key::LastSession, &last);
}

/// Has another page delete session `old`, which nothing follows.
fn delete_in_another_page(daemon: &FakeDaemon, shared: &StateDb) {
    let mut other = page(daemon, &StateDb::in_memory(), shared);
    delete_elsewhere(&mut other, "old");
}

/// A page that reloads is as it was, from its tab's own database: with the
/// session on screen and what was typed there, before the sessions are
/// listed, then with the draft on screen. Nothing of it is sent, reaches the
/// database the page shares, or shows in another tab.
#[test]
fn a_page_that_reloads_is_as_it_was() {
    let daemon = machine();
    keep(&daemon, &["s1"]);
    let (shared, tab) = (StateDb::in_memory(), StateDb::in_memory());
    let page = |own: &StateDb| page(&daemon, own, &shared);
    let mut ui = page(&tab);
    ui.click("session-local-old");
    ui.wait_for_session("its history", |session| session.entries().len() > 20);
    ui.type_in("typed in a session");
    drop(ui);

    daemon.hold(Answers::SessionLists);
    let mut ui = page(&tab);
    ui.wait_for_session("its history again", |session| session.entries().len() > 20);
    ui.wait_until("the list still to come", |_, _, app| {
        daemon.waiting(Answers::SessionLists) != 0 && app.reads_sessions()
    });
    assert_eq!(ui.composer_text(), "typed in a session");
    ui.shot("before-the-list");
    daemon.release(Answers::SessionLists);
    ui.wait_until("the list", |window, _, app| {
        !app.reads_sessions() && is_visible(window, "session-local-s1")
    });
    assert_eq!(ui.composer_text(), "typed in a session");
    assert_eq!(daemon.attaches("old"), 2, "it goes on in the session, once");
    ui.click("new-session");
    ui.wait_until("a draft", |_, _, app| app.draft().is_some());
    ui.type_in("typed in a draft");
    drop(ui);

    let mut ui = page(&tab);
    ui.wait_until("the draft again", |_, _, app| app.draft().is_some());
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let draft = app.read(cx).draft().expect("the draft is on screen");
        assert_eq!(
            draft.read(cx).composer_prompt(cx).text(),
            "typed in a draft"
        );
    });
    drop(ui);
    assert_eq!(daemon.prompts("old"), 0);

    let mut other = page(&StateDb::in_memory());
    other.wait_until("the sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    let app = other.app.clone();
    other.cx.update(|cx| {
        let app = app.read(cx);
        assert!(app.draft().is_none() && app.active_session().is_none());
    });
    let kept = shared.query("SELECT owner FROM unsent", [], |row| {
        row.get::<_, String>(0)
    });
    assert_eq!(kept, Vec::<String>::new());
    assert_eq!(shared.get(Key::LastSession), None);
}

/// A link to session `id` of the server's machine.
fn link(id: &str) -> SessionLink {
    SessionLink {
        session: id.into(),
        machine: None,
    }
}

/// Whether session `id` of this machine is on screen.
fn shows(app: &RhoApp, id: &str, cx: &App) -> bool {
    let shown = app.active_session();
    shown.is_some_and(|view| view.read(cx).key() == SessionKey::local(id))
}

/// A link opens its session as the page loads, in place of what the tab had
/// on screen, though a key was pressed while the list was still to come, and
/// without the rest of a list whose first page has it.
#[test]
fn a_page_loads_with_the_session_its_address_names() {
    let daemon = machine();
    keep(&daemon, &["s1"]);
    let (shared, tab) = (StateDb::in_memory(), StateDb::in_memory());
    let mut ui = page(&daemon, &tab, &shared);
    ui.click("session-local-old");
    ui.wait_for_session("its history", |session| session.entries().len() > 20);
    drop(ui);

    daemon.page_sessions_by(1);
    daemon.hold(Answers::SessionLists);
    let (mut ui, browser) = page_at(&daemon, &tab, &shared, Some("s1"));
    ui.wait_until("the list asked for", |_, _, _| {
        daemon.waiting(Answers::SessionLists) != 0
    });
    ui.act(|window, cx| window.press("escape", cx));
    stale_lists::let_a_page_go(&mut ui, &daemon);
    ui.wait_until("the link's session", |_, cx, app| shows(app, "s1", cx));
    assert_eq!(daemon.waiting(Answers::SessionLists), 1, "the rest to come");
    daemon.release(Answers::SessionLists);
    assert_eq!(*browser.address.borrow(), Some(link("s1")));
    assert_eq!(daemon.attaches("old"), 1);
}

/// In an open page a link opens a session the sidebar hasn't heard of yet.
/// One that isn't there leaves the page as it was, says so, and has the
/// address name the session on screen again, as it does whatever is opened.
#[test]
fn a_new_address_opens_its_session_or_says_why_not() {
    let daemon = machine();
    keep(&daemon, &["s1"]);
    let (shared, tab) = (StateDb::in_memory(), StateDb::in_memory());
    let (mut ui, browser) = page_at(&daemon, &tab, &shared, None);
    ui.click("session-local-old");
    ui.wait_for_session("its history", |session| session.entries().len() > 20);
    let named = |id: &str| *browser.address.borrow() == Some(link(id));
    assert!(named("old"));
    let app = ui.app.clone();
    let follow = |ui: &mut Harness, id: &str| {
        let link = Some(link(id));
        browser.address.replace(link.clone());
        ui.act(|window, cx| {
            app.update(cx, |app, cx| app.open_link(link, window, cx));
        });
    };

    ui.wait_until("the list", |_, _, app| !app.reads_sessions());
    daemon.hold(Answers::SessionLists);
    daemon.start_session("s1", "new", "Just started", Started::Idle);
    follow(&mut ui, "new");
    daemon.release(Answers::SessionLists);
    ui.wait_until("the new session", |_, cx, app| shows(app, "new", cx));
    assert!(named("new"));
    assert_eq!(link_menu::notices(&mut ui), 0);

    follow(&mut ui, "gone");
    ui.wait_until("the address as it was", |_, _, _| named("new"));
    assert_eq!(link_menu::notices(&mut ui), 1);
    ui.wait_until("the page as it was", |_, cx, app| shows(app, "new", cx));
    ui.shot("no-such-session");

    ui.click("new-session");
    ui.wait_until("a draft", |_, _, app| app.draft().is_some());
    assert_eq!(*browser.address.borrow(), None);
}

/// A page that reloads opens nothing, and says nothing of it, once its
/// session is gone, its folder is, or another daemon answers.
#[test]
fn a_page_leaves_a_session_it_should_not_reopen() {
    for case in ["deleted", "no folder", "another daemon"] {
        let daemon = machine();
        keep(&daemon, &["s1"]);
        let (shared, tab) = (StateDb::in_memory(), StateDb::in_memory());
        let mut ui = page(&daemon, &tab, &shared);
        ui.click("session-local-old");
        ui.wait_for_session("its history", |session| session.entries().len() > 20);
        close_page(ui, &daemon, &tab);
        if case == "deleted" {
            delete_in_another_page(&daemon, &shared);
        }
        if case == "no folder" {
            daemon.take_folder("old");
        }
        if case == "another daemon" {
            daemon.set_identity(rho_ui_core::DaemonIdentity::new(
                machine().daemon_id(),
                "replacement".to_owned(),
            ));
        }

        daemon.hold(Answers::SessionLists);
        let mut ui = page(&daemon, &tab, &shared);
        ui.wait_until(case, |window, _, app| {
            daemon.waiting(Answers::SessionLists) != 0
                && app.active_session().is_none()
                && !is_visible(window, "session-local-old")
        });
        daemon.release(Answers::SessionLists);
        ui.wait_until("the list", |window, _, app| {
            !app.reads_sessions() && is_visible(window, "session-local-s1")
        });
        let app = ui.app.clone();
        ui.cx
            .update(|cx| assert!(app.read(cx).active_session().is_none(), "{case}"));
        let attaches = usize::from(case != "deleted");
        assert_eq!(daemon.attaches("old"), attaches, "{case}");
    }
}

/// A session its daemon refuses to load, but lists, opens and says why once
/// the list is in, as a click on its row would.
#[test]
fn a_page_says_why_a_listed_session_cannot_reopen() {
    let daemon = machine();
    keep(&daemon, &["s1"]);
    let (shared, tab) = (StateDb::in_memory(), StateDb::in_memory());
    let mut ui = page(&daemon, &tab, &shared);
    ui.click("session-local-old");
    ui.wait_for_session("its history", |session| session.entries().len() > 20);
    close_page(ui, &daemon, &tab);

    daemon.hold(Answers::Attaches);
    daemon.hold(Answers::SessionLists);
    let mut ui = page(&daemon, &tab, &shared);
    ui.wait_until("both asked", |_, _, _| {
        daemon.waiting(Answers::Attaches) == 1 && daemon.waiting(Answers::SessionLists) != 0
    });
    // The list under way was read before, so it still has the session.
    daemon.take_folder("old");
    daemon.release(Answers::Attaches);
    ui.wait_until("the refusal", |_, _, app| app.active_session().is_none());
    daemon.release(Answers::SessionLists);
    ui.wait_until("why it can't open", |window, _, _| {
        is_visible(window, "attach-error-notice")
    });
}

/// A key pressed before the machine connects keeps the page as it is, though
/// the session could open at once.
#[cfg(unix)]
#[test]
fn a_key_pressed_before_the_connection_keeps_a_page_as_it_is() {
    let (local, remote) = (machine(), machine());
    let home = tempfile::tempdir().expect("the box's home");
    reconnect::install_rho(home.path(), &remote);
    let sshd = rho_ui_core::fake_sshd::FakeSshd::start(home.path());
    let (shared, tab) = (StateDb::in_memory(), StateDb::in_memory());
    let page = || {
        let mut settings = Settings::default();
        settings.machines = vec![RemoteMachine::new("box")];
        let machines = Machines {
            settings,
            remote_ssh: vec![("box".to_owned(), sshd.target())],
            dir: Some(LaunchDir::Default(None)),
            tab: Some(page_update::browser_tab(tab.clone()).0),
            ..Machines::default()
        };
        Harness::open_on("reload-key", local.target(), None, machines, shared.clone())
    };
    let mut ui = page();
    ui.click("session-box-old");
    ui.wait_for_session("its history", |session| session.entries().len() > 20);
    drop(ui);
    for pressed in [false, true] {
        sshd.hold_sessions();
        let mut ui = page();
        if pressed {
            ui.act(|window, cx| window.press("escape", cx));
        }
        sshd.confirm_sessions();
        ui.wait_until("the box's list", |window, _, app| {
            !app.reads_sessions() && is_visible(window, "session-box-old")
        });
        let app = ui.app.clone();
        let opened = ui.cx.update(|cx| app.read(cx).active_session().is_some());
        assert_eq!(opened, !pressed);
    }
}

/// What was typed in a session deleted meanwhile isn't lost with it as the
/// page reloads: the session stays, says why, and has the text.
#[test]
fn a_page_keeps_what_was_typed_in_a_session_deleted_meanwhile() {
    let daemon = machine();
    keep(&daemon, &["s1"]);
    let (shared, tab) = (StateDb::in_memory(), StateDb::in_memory());
    let mut ui = page(&daemon, &tab, &shared);
    ui.click("session-local-old");
    ui.wait_for_session("its history", |session| session.entries().len() > 20);
    ui.type_in("not sent yet");
    close_page(ui, &daemon, &tab);
    delete_in_another_page(&daemon, &shared);

    let mut ui = page(&daemon, &tab, &shared);
    ui.wait_until("why it can't open", |window, _, _| {
        is_visible(window, "attach-error-notice")
    });
    assert_eq!(ui.composer_text(), "not sent yet");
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

/// The draft that takes a restored session's place comes unasked, so what
/// was typed outside the message doesn't go on in it, and with Limits open
/// the search keeps the keyboard.
#[test]
fn a_recovered_draft_takes_no_keyboard_from_elsewhere() {
    for limits in [false, true] {
        let (local, remote) = (machine(), machine());
        let state = saved(&local, &remote);
        let mut ui = launch(&local, &remote, &state);
        ui.wait_for_session("restored history", |session| session.entries().len() > 20);
        ui.type_in("kept");
        let app = ui.app.clone();
        if limits {
            ui.click("open-limits");
            ui.search_sidebar("ol");
        } else {
            ui.act(|window, cx| {
                let view = app.read(cx).active_session().expect("a session");
                let quiet = view.read(cx).view_focus_handle();
                window.focus(&quiet, cx);
            });
        }
        let replacement =
            rho_ui_core::DaemonIdentity::new(machine().daemon_id(), "replacement".to_owned());
        remote.set_identity(replacement);
        remote.restart();
        ui.wait_until("the recovered draft", |_, _, app| app.draft().is_some());
        ui.act(|window, cx| {
            window.press("d->d", cx);
            let app = app.read(cx);
            let draft = app.draft().expect("the draft").read(cx);
            assert_eq!(draft.composer_prompt(cx).text(), "kept", "limits: {limits}");
            let searching = app.sidebar_search(cx).is_focused(window);
            assert_eq!(searching, limits, "the search has the keyboard");
        });
    }
}
