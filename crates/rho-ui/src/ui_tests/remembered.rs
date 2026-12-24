//! The sidebar as the app opens again on a daemon too busy to list its
//! sessions: the list it last answered shows at once, and the next one
//! corrects it.

use rho_ui_core::{fake_daemon::MeshMethods, DaemonIdentity, JobFeed};

use super::*;

/// A lead at rest over a worker, a pinned, two plain and a settled session,
/// and the session one of its own started on a linked machine.
fn daemon() -> FakeDaemon {
    let daemon = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    daemon.save_session("pinned", Path::new("/w/plain"), "Pinned");
    daemon.save_lead("lead", Path::new("/w/lead"), "Ship the parser", &[]);
    daemon.start_session("lead", "worker", "Write the parser", Started::Idle);
    daemon.save_session("settled", Path::new("/w/plain"), "Settled");
    daemon.save_session("older", Path::new("/w/plain"), "Older");
    daemon.save_session("newer", Path::new("/w/plain"), "Newer");
    keep(&daemon, &["lead", "worker", "older", "newer"]);
    daemon.set_mark("pinned", &NewSessionMark::Pinned);
    daemon.set_mark("settled", &NewSessionMark::Done);
    let mac = DaemonIdentity::new(other_daemon(), "mac".to_owned());
    daemon.hear_of(&mac, ("far", "lead"), "Test on a mac", 5, None);
    daemon
}

fn other_daemon() -> rho_ui_core::DaemonId {
    rho_ui_core::DaemonId::new("00000000-0000-4000-8000-0000000000aa").expect("a UUID")
}

/// The app on `daemon`, which it leaves running, and the state `state`.
fn open(name: &'static str, daemon: &FakeDaemon, state: &StateDb) -> Harness {
    let machines = Machines {
        dir: Some(LaunchDir::Default(None)),
        ..Machines::default()
    };
    Harness::open_on(name, daemon.target(), None, machines, state.clone())
}

/// State that has `daemon`'s list, as an app that ran before leaves it.
fn listed(daemon: &FakeDaemon) -> StateDb {
    let state = StateDb::in_memory();
    let mut ui = open("remembers", daemon, &state);
    ui.wait_until("the list and the jobs read", |window, _, app| {
        is_visible(window, "session-local-newer") && !app.reads_sessions()
    });
    state
}

/// The app opened again on `daemon` with `state`, once its jobs are listed
/// and it waits for the sessions, which the daemon holds.
fn open_held(name: &'static str, daemon: &FakeDaemon, state: &StateDb) -> Harness {
    daemon.hold(Answers::SessionLists);
    let mut ui = open(name, daemon, state);
    ui.wait_until("the jobs read, and the list asked for", |_, _, app| {
        app.jobs_read() && daemon.waiting(Answers::SessionLists) > 0
    });
    ui
}

/// The sidebar's rows from the top, by element, and every listed session
/// with the one it folds under.
fn places(ui: &mut Harness) -> (Vec<String>, Vec<(String, Option<String>)>) {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let app = app.read(cx);
        let mut listed: Vec<_> = (app.listed_sessions(cx).into_iter())
            .map(|(id, under)| (id.to_string(), under.map(|id| id.to_string())))
            .collect();
        listed.sort();
        (app.sidebar_items(cx), listed)
    })
}

fn posted(ui: &Harness) -> usize {
    ui.notifications.borrow().len()
}

fn delete(ui: &mut Harness, id: &'static str) {
    let (target, deleted) = (ui.target.clone(), Rc::new(Cell::new(false)));
    let done = Rc::clone(&deleted);
    ui.cx.update(|cx| {
        cx.spawn(async move |_| {
            let (daemon, _events) = Daemon::connect(target).await.expect("another client");
            let gone = daemon.delete_session(&SessionId::from(id)).await;
            gone.expect("the other client deletes it");
            done.set(true);
        })
        .detach();
    });
    ui.wait_until("the session deleted", |_, _, _| deleted.get());
}

/// Before the daemon lists anything, each session is where it was: under
/// its section, its starter or its shelf. None says a turn or calls the
/// user, and the list then changes only what another client did meanwhile.
#[test]
fn the_last_list_shows_in_place_before_the_next() {
    let daemon = daemon();
    let state = StateDb::in_memory();
    let mut ui = open("remembered-first", &daemon, &state);
    ui.wait_until("the list read", |window, _, app| {
        is_visible(window, "session-local-newer") && !app.reads_sessions()
    });
    let before = places(&mut ui);
    drop(ui);

    let mut ui = open_held("remembered", &daemon, &state);
    ui.blur();
    ui.shot("held");
    assert_eq!(places(&mut ui), before);
    for id in ["lead", "pinned", "older", "newer"] {
        let busy = format!("session-local-{id}-busy");
        assert_eq!(ui.label(busy), None, "{id} rests");
    }
    daemon.retitle("older", "Renamed meanwhile");
    daemon.save_session("begun", Path::new("/w/plain"), "Begun meanwhile");
    keep(&daemon, &["begun"]);
    // Its job names a starter that only the next list has.
    daemon.save_lead("lead-2", Path::new("/w/lead"), "Begun lead", &[]);
    daemon.start_session("lead-2", "worker-2", "Its worker", Started::Working);
    let worker = SessionKey::local("worker-2");
    advance_until(&mut ui, JobFeed::POLL, "its job", |ui| {
        let app = ui.app.clone();
        ui.cx.update(|cx| app.read(cx).listed_busy(&worker, cx))
    });
    assert_eq!(
        ui.label("session-local-worker-2"),
        None,
        "waits for its lead"
    );
    delete(&mut ui, "newer");
    daemon.release(Answers::SessionLists);
    advance_until(&mut ui, crate::app::RELIST, "what changed", |ui| {
        ui.label("session-local-older").as_deref() == Some("Renamed meanwhile")
            && ui.label("session-local-begun").is_some()
            && ui.label("session-local-newer").is_none()
            && ui.label("session-local-lead-2").is_some()
    });
    ui.shot("listed");
    let count = ui.cx.update(|cx| ui.app.read(cx).attention_count());
    assert_eq!((count, posted(&ui)), (0, 0), "nothing calls the user");
}

/// Another daemon at the machine's address has sessions of its own, though
/// it is as slow to list them: none of the first one's shows, nor is kept
/// once it answers.
#[test]
fn another_daemon_at_the_address_shows_none_of_the_rows() {
    let first = daemon();
    let state = listed(&first);
    first.set_identity(DaemonIdentity::new(other_daemon(), "other".to_owned()));
    let mut ui = open_held("remembered-other", &first, &state);
    assert_eq!(places(&mut ui).1, []);
    first.release(Answers::SessionLists);
    ui.wait_until("its own list", |window, _, app| {
        is_visible(window, "session-local-newer") && !app.reads_sessions()
    });
    let daemons = state.query("SELECT DISTINCT daemon FROM listed_sessions", [], |row| {
        row.get::<_, String>(0)
    });
    assert_eq!(daemons, [other_daemon().to_string()]);
}

/// In a run that saw the first daemon's list too, its rows go as the other
/// one connects.
#[test]
fn a_daemon_that_takes_anothers_place_clears_its_rows() {
    let daemon = daemon();
    let mut ui = open("replaced", &daemon, &StateDb::in_memory());
    ui.wait_until("the first daemon's list", |window, _, app| {
        is_visible(window, "session-local-newer") && !app.reads_sessions()
    });
    daemon.set_identity(DaemonIdentity::new(other_daemon(), "other".to_owned()));
    let lists = daemon.detailed_lists();
    daemon.restart();
    daemon.hold(Answers::SessionLists);
    ui.wait_until("the other daemon asked", |_, _, _| {
        daemon.detailed_lists() > lists && daemon.waiting(Answers::SessionLists) > 0
    });
    assert_eq!(ui.label("session-local-newer"), None);
}

/// A machine gone from the settings while the app was closed leaves none of
/// its sessions behind.
#[test]
fn a_machine_gone_from_the_settings_is_forgotten() {
    let (local, remote) = (restore::machine(), restore::machine());
    let state = restore::saved(&local, &remote);
    let machines = |state: &StateDb| {
        state.query("SELECT DISTINCT machine FROM listed_sessions", [], |row| {
            row.get::<_, String>(0)
        })
    };
    assert_eq!(machines(&state), ["box", "local"]);
    let _ui = open("machine-gone", &local, &state);
    assert_eq!(machines(&state), ["local"]);
}

/// The session last on screen opens before the daemon lists anything. Once
/// it was deleted elsewhere, the app that opened it by itself shows nothing
/// of it, a click on its row says why it can't open, and the row goes with
/// the list.
#[test]
fn a_session_deleted_meanwhile_opens_kindly() {
    let had = daemon();
    // The same daemon later, by its ID, without the session.
    let later = restore::machine();
    later.set_identity(DaemonIdentity::new(had.daemon_id(), "same".to_owned()));
    let (state, own) = (StateDb::in_memory(), StateDb::in_memory());
    let page = |name, daemon: &FakeDaemon| {
        let machines = Machines {
            dir: Some(LaunchDir::Default(None)),
            tab: Some(page_update::browser_tab(own.clone()).0),
            ..Machines::default()
        };
        Harness::open_on(name, daemon.target(), None, machines, state.clone())
    };
    let mut ui = page("reopens", &had);
    ui.click("session-local-newer");
    ui.wait_for_session("its history", |session| session.id().as_str() == "newer");
    ui.wait_until("the list kept", |_, _, app| !app.reads_sessions());
    drop(ui);

    had.hold(Answers::SessionLists);
    let mut ui = page("reopens-held", &had);
    ui.wait_for_session("its history before the list", |session| {
        session.id().as_str() == "newer" && !session.entries().is_empty()
    });
    assert!(had.waiting(Answers::SessionLists) > 0, "not listed yet");
    ui.shot("history");
    drop(ui);

    later.hold(Answers::SessionLists);
    later.hold(Answers::Attaches);
    let mut ui = page("gone", &later);
    ui.wait_until("it opened by itself", |_, _, app| {
        app.active_session().is_some() && later.waiting(Answers::Attaches) == 1
    });
    later.release(Answers::Attaches);
    ui.wait_until("nothing of it", |_, _, app| app.active_session().is_none());
    ui.click("session-local-newer");
    ui.wait_until("why it can't open", |window, _, _| {
        is_visible(window, "attach-error-notice")
    });
    ui.shot("clicked");
    later.release(Answers::SessionLists);
    ui.wait_until("the row gone", |_, _, app| !app.reads_sessions());
    let listed = places(&mut ui).1;
    assert!(
        !listed.iter().any(|(id, _)| id == "local-newer"),
        "{listed:?}"
    );
}

/// A list the daemon goes on refusing leaves the remembered rows, beside
/// why they may be old.
#[test]
fn a_refused_list_keeps_the_remembered_rows() {
    let daemon = daemon();
    let state = listed(&daemon);
    daemon.fail_session_lists(usize::MAX);
    let mut ui = open("remembered-refused", &daemon, &state);
    advance_until(&mut ui, JobFeed::POLL, "why", |ui| {
        let mut shown = false;
        ui.act(|window, _| shown = is_visible(window, "sessions-error-local"));
        shown
    });
    ui.shot("refused");
    assert!(ui.label("session-local-newer").is_some());
    assert!(ui.label("session-local-lead").is_some());
}

/// What the user just did to a session stands after a reload, though the
/// daemon hadn't listed it anew: settled it, renamed it or deleted it.
#[test]
fn a_change_made_here_outlasts_a_reload_before_the_next_list() {
    let daemon = daemon();
    let state = listed(&daemon);
    let mut ui = open_held("changed-here", &daemon, &state);
    ui.act(|window, cx| window.hover("session-local-newer", cx));
    ui.click("settle");
    ui.act(|window, cx| window.right_click("session-local-older", cx));
    click_label(&mut ui, "Rename…");
    ui.act(|window, cx| {
        window.input("Renamed here", cx);
        window.press("enter", cx);
    });
    ui.act(|window, cx| window.right_click("session-local-pinned", cx));
    click_menu_item(&mut ui, "Delete…");
    click_label(&mut ui, "Delete");
    let kept = |id: &str| {
        let entry = "SELECT entry FROM listed_sessions WHERE machine = 'local' AND session = ?1";
        let entries = state.query(entry, [id], |row| row.get::<_, String>(0));
        entries.concat()
    };
    ui.wait_until("all three answered", |_, _, _| {
        kept("older").contains("Renamed here")
            && kept("newer").contains("\"done\"")
            && kept("pinned").is_empty()
    });
    drop(ui);

    let mut ui = open_held("changed-here-again", &daemon, &state);
    assert_eq!(
        ui.label("session-local-older").as_deref(),
        Some("Renamed here")
    );
    assert_eq!(ui.label("session-local-newer"), None, "settled");
    assert_eq!(ui.label("session-local-pinned"), None, "deleted");
    assert!(ui.label("session-local-lead").is_some());
}
