//! Sessions across linked machines: the sidebar counts a remote worker
//! once however many daemons list it. Its row in search and the machine
//! picker show when its machine is asleep or the link is gone.

use rho_ui_core::{AwayReason, DaemonId, DaemonIdentity, LinkState};

use super::*;
use crate::{failure, store::Key, time};

/// This machine's daemon, where the lead runs.
fn workstation() -> DaemonId {
    DaemonId::new("00000000-0000-4000-8000-000000000001").expect("a UUID")
}

/// The mac's daemon, where the lead started its worker.
fn mac() -> DaemonId {
    DaemonId::new("00000000-0000-4000-8000-000000000002").expect("a UUID")
}

/// Unix seconds `ago` seconds before now.
fn ago(seconds: i64) -> u64 {
    u64::try_from(time::now_unix() - seconds).unwrap_or_default()
}

/// This machine's daemon, named the workstation, which lists the worker
/// its "s1" started on the mac, and its link to the mac in `state`.
fn this_machine(state: LinkState, detached_since: Option<u64>) -> FakeDaemon {
    let local = FakeDaemon::start(Script::default());
    keep(&local, &["s1", "old"]);
    local.set_identity(DaemonIdentity::new(workstation(), "workstation"));
    let mac = DaemonIdentity::new(mac(), "mac");
    let title = "Build and test the Swift app";
    local.hear_of(&mac, ("worker", "s1"), title, ago(0), detached_since);
    local.set_links(vec![(mac, state)]);
    local
}

/// Every entry for the worker and the starter it belongs to.
fn worker_rows(ui: &mut Harness) -> Vec<(SessionKey, Option<SessionKey>)> {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        app.read(cx)
            .listed_sessions(cx)
            .into_iter()
            .filter(|(id, _)| id.id.as_str() == "worker")
            .collect()
    })
}

/// The mac's own session takes precedence over what the starter last
/// heard: one agent, working as the mac says, searchable by title.
#[test]
fn a_worker_on_another_machine_counts_once() {
    let online = LinkState::Online {
        since: ago(3600),
        rtt_ms: Some(40),
    };
    let local = this_machine(online, None);
    let remote = FakeDaemon::start(Script::default());
    remote.set_identity(DaemonIdentity::new(mac(), "mac"));
    let lead = (&workstation(), "s1");
    remote.start_from(
        lead,
        "worker",
        "Build and test the Swift app",
        Started::Working,
    );
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("mac")];
    let mut ui = Harness::open_with(
        "cross-machine-family",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("mac".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    ui.use_docs_theme();
    ui.wait_for_label("session-local-s1-status", "Working");
    ui.shot("summary");
    ui.search_sidebar("Swift");
    ui.wait_until("the worker on the mac, working", |window, _, _| {
        is_visible(window, "session-mac-worker-machine")
            && label_of(window, "session-mac-worker-status")
                .is_some_and(|says| says.starts_with("Working"))
    });
    let worker = SessionKey::new(MachineId::remote("mac"), "worker".into());
    assert_eq!(
        worker_rows(&mut ui),
        [(worker, Some(SessionKey::local("s1")))],
        "one row"
    );
    ui.act(|window, _| {
        assert_eq!(
            label_of(window, "session-mac-worker-machine").as_deref(),
            Some("mac")
        );
    });
    ui.shot("search");

    // Its starter is on this machine, which Back crosses to.
    ui.click("session-mac-worker");
    ui.wait_for_session("the worker", |session| session.id().as_str() == "worker");
    ui.click("title-back");
    ui.wait_for_session("its starter", |session| session.id().as_str() == "s1");
}

/// A card names the child as its starter's machine knows it, even if the
/// app calls another machine that. The sender chip takes the reverse trip.
#[test]
fn session_links_cross_machines() {
    use rho_ui_core::{fake_daemon::Delivered, Entry, Origin};

    let local = FakeDaemon::start(Script::default());
    local.set_identity(DaemonIdentity::new(workstation(), "mac"));
    let child = DaemonIdentity::new(mac(), "lab:mac");
    local.hear_of(&child, ("worker", "s1"), "Old title", ago(0), None);
    local.set_links(vec![(
        child,
        LinkState::Online {
            since: ago(60),
            rtt_ms: None,
        },
    )]);
    local.deliver_messages(
        &"s1".into(),
        &[
            Delivered::Prompt("Build"),
            Delivered::Tell("new", ("lab:mac:worker", "Build"), "Build it", Ok(())),
        ],
        "Started.",
    );
    let remote = FakeDaemon::start(Script::default());
    remote.set_identity(DaemonIdentity::new(mac(), "mac"));
    remote.start_from(
        (&workstation(), "s1"),
        "worker",
        "Swift build",
        Started::Idle,
    );
    let parent = Origin::Session {
        id: "s1".into(),
        on: Some(workstation()),
        title: None,
    };
    remote.deliver_messages(
        &"worker".into(),
        &[Delivered::Message(parent, "Build it")],
        "Built.",
    );
    let DaemonTarget::Socket(socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("laptop")];
    let mut ui = Harness::open_with(
        "session-links",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("laptop".to_owned(), socket)],
            ..Machines::default()
        },
    );
    ui.wait_until("the starter", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("the call", |s| {
        s.entries().iter().any(|e| matches!(e, Entry::Child(_)))
    });
    let session = ui.session();
    let title = session.title().expect("starter title");
    let ix = session
        .entries()
        .iter()
        .position(|e| matches!(e, Entry::Child(_)))
        .expect("a child card");
    ui.wait_for_label(format!("child-{ix}").leak(), "Swift build");
    ui.wait_for_label(format!("child-{ix}-status").leak(), "Done");
    // What was said with it names it so too, and opens it.
    ui.click(format!("child-{ix}-messages").leak());
    ui.wait_for_label("messages-between", &format!("{title} and Swift build"));
    ui.click("messages-open-session");
    ui.wait_for_session("the worker", |s| {
        s.id().as_str() == "worker" && !s.is_replaying()
    });
    let worker = ui.session();
    let from = (worker.entries().iter())
        .position(|entry| matches!(entry, Entry::User(m) if m.origin().is_some()))
        .expect("the starter's message");
    let from = format!("from-{from}").leak();
    ui.wait_for_label(from, &format!("Message from {title}"));
    ui.click(from);
    ui.click("messages-open-session");
    ui.wait_until("the starter on this machine", |_, cx, app| {
        app.active_session()
            .is_some_and(|v| v.read(cx).key() == SessionKey::local("s1"))
    });
}

/// The mac's link, asleep since `since`, in Unix seconds.
fn asleep(since: u64) -> LinkState {
    LinkState::Asleep {
        since,
        reason: AwayReason::Sleep,
    }
}

/// `since`, in Unix seconds, as a machine's presence says it.
fn day_of(since: u64) -> String {
    time::day_of(web_time::UNIX_EPOCH + web_time::Duration::from_secs(since))
}

/// Opens the app on this machine and the mac, whose link from this
/// machine is in `state` and whose own socket no daemon answers. The mac
/// named its daemon the last time rho-ui reached it.
fn open_with_the_mac_away(name: &'static str, state: LinkState) -> Harness {
    let local = this_machine(state, None);
    let db = StateDb::in_memory();
    db.set(Key::MachineDaemons, &format!("mac\t{}", mac()));
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("mac")];
    Harness::open_on(
        name,
        local.target(),
        Some(local),
        Machines {
            settings,
            ..Machines::default()
        },
        db,
    )
}

/// A session a message links that isn't listed may be on a machine that is
/// away, and the notice says so. A link that names its machine is told of that
/// one alone, away or not. A notice of the same words replaces the one
/// before, so saying what each should have said adds none.
#[test]
fn a_mention_of_a_machine_that_is_away_says_so() {
    let mut ui = open_with_the_mac_away("mention-away", asleep(ago(3600)));
    let app = ui.app.clone();
    ui.wait_until("this machine's session", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its messages", |session| !session.is_replaying());
    ui.wait_until("the mac's state", |window, _, _| {
        is_visible(window, "machine-asleep-mac")
    });
    // Another name for this machine, which is connected.
    let online = LinkState::Online {
        since: ago(60),
        rtt_ms: None,
    };
    ui.fake().set_links(vec![
        (DaemonIdentity::new(mac(), "mac"), asleep(ago(3600))),
        (DaemonIdentity::new(workstation(), "here"), online),
    ]);
    advance_until(&mut ui, crate::app::LINKS_POLL, "the other name", |ui| {
        ui.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session");
            let known = view.read(cx).session_targets(cx)(&"here:gone".into());
            known.is_some()
        })
    });
    let follow = |ui: &mut Harness, url: &str| {
        ui.act(|_, cx| {
            let view = app.read(cx).active_session().expect("a session");
            view.update(cx, |view, cx| view.open_url(url.to_owned(), cx));
        });
    };
    let links = [
        ("gone", "It isn't in the session list: it may have been deleted, or be on a machine that isn't connected (mac)."),
        ("mac:gone", "Not connected to mac"),
        ("here:gone", "It isn't in the session list: it may have been deleted."),
    ];
    for (told, (id, why)) in links.into_iter().enumerate() {
        follow(&mut ui, &format!("rho:session/{id}"));
        assert_eq!(link_menu::notices(&mut ui), told + 1, "{id}");
        ui.act(|window, cx| failure::tell("Couldn't open the session", why, window, cx));
        assert_eq!(link_menu::notices(&mut ui), told + 1, "{id} says: {why}");
    }
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("said");
}

/// rho-ui can't reach the mac. While this machine's link says it is
/// asleep, the footer says so, quietly, with Retry, as nothing is wrong;
/// while it says the mac is unreachable, the footer's error stays.
#[test]
fn an_asleep_machine_is_no_error_in_the_footer() {
    let since = ago(600);
    let mut ui = open_with_the_mac_away("cross-machine-asleep-footer", asleep(since));
    let says = format!("mac is asleep since {}", day_of(since));
    ui.wait_until("the mac asleep, with Retry", |window, _, _| {
        label_of(window, "machine-asleep-mac").as_deref() == Some(says.as_str())
            && is_visible(window, "retry-mac")
            && !is_visible(window, "unreachable-mac")
    });
    ui.shot("footer");
    ui.toggle_pane("toggle-sidebar");
    ui.act(|window, _| {
        assert!(!is_visible(window, "rail-machines"), "nor in the rail");
    });
    drop(ui);

    let unreachable = LinkState::Unreachable { since };
    let mut ui = open_with_the_mac_away("cross-machine-unreachable-footer", unreachable);
    ui.wait_until("the error, with Retry", |window, _, _| {
        is_visible(window, "unreachable-mac")
            && is_visible(window, "retry-mac")
            && !is_visible(window, "machine-asleep-mac")
    });
    shots(&mut ui, "failed");
    scale_window(&mut ui, 150, (1800., 1200.));
    shots(&mut ui, "failed-large");
    scale_window(&mut ui, 100, (1200., 800.));
    ui.act(|window, _| {
        assert_eq!(
            label_of(window, "unreachable-mac").as_deref(),
            Some("Can't reach Rho on mac.")
        );
    });
    ui.click("unreachable-mac-output");
    ui.wait_until("connection details", |window, _, _| {
        is_visible(window, "unreachable-mac-printed")
    });
    shots(&mut ui, "details");
    ui.act(|window, cx| window.press("escape", cx));
    ui.toggle_pane("toggle-sidebar");
    ui.wait_until("the error in the rail", |window, _, _| {
        is_visible(window, "rail-machines")
    });
}

/// The mac is asleep, as this machine's link to it says: rho-ui can't
/// reach it, so the picker dims it, saying since when, and the worker the
/// lead started there shows as this machine heard of it, with a moon.
#[test]
fn an_asleep_machine_is_dimmed_in_the_picker_and_mooned_on_its_worker() {
    let since = ago(600);
    let mut ui = open_with_the_mac_away("cross-machine-asleep", asleep(since));
    ui.search_sidebar("Swift");
    ui.wait_until("the worker, its machine asleep", |window, _, _| {
        label_of(window, "session-mac-worker-machine").as_deref() == Some("mac, asleep")
    });
    let worker = SessionKey::new(MachineId::remote("mac"), "worker".into());
    assert_eq!(
        worker_rows(&mut ui),
        [(worker, Some(SessionKey::local("s1")))],
        "as this machine heard of it, on the mac"
    );

    ui.choose_new("Session");
    super::close_project_window(&mut ui);
    ui.click("draft-no-project");
    ui.click("project-machine");
    let expected = format!("Asleep since {}", day_of(since));
    ui.wait_until("the mac, asleep since when", |window, _, _| {
        label_of(window, "machine-mac-presence").as_deref() == Some(expected.as_str())
    });
    ui.act(|window, _| {
        let item = |label: &str| {
            window
                .find_all_by_role(gpui_kit::Role::MenuItem)
                .into_iter()
                .find(|item| item.label() == Some(label))
                .unwrap_or_else(|| panic!("a menu item labelled {label:?}"))
        };
        assert_eq!(item("mac").disabled(), Some(true), "not to be chosen");
        assert_ne!(item("local").disabled(), Some(true));
        assert_eq!(
            label_of(window, "machine-local-presence").as_deref(),
            Some("This machine")
        );
    });
    ui.shot("picker");
}

/// The two machines were unlinked: this machine's daemon hears no more of
/// the worker, which its tag says. rho-ui doesn't reach the mac, so the
/// tag names it as the link does, and its row opens nothing, as no daemon
/// rho-ui reaches has the session.
#[test]
fn a_detached_worker_says_so_on_a_machine_rho_ui_doesnt_reach() {
    let since = ago(60);
    let local = this_machine(LinkState::Unlinked { since }, Some(since));
    let target = local.target();
    let mut ui = Harness::open(
        "cross-machine-detached",
        target,
        Some(local),
        Projects::default(),
    );
    ui.search_sidebar("Swift");
    let row: &'static str =
        Box::leak(format!("session-{}-worker", MachineId::linked(&mac())).into_boxed_str());
    let tag = SharedString::from(format!("{row}-machine"));
    ui.wait_until("the worker, detached", move |window, _, _| {
        label_of(window, tag.clone()).as_deref() == Some("mac, detached")
    });
    ui.shot("worker");

    ui.click(row);
    ui.frame();
    let app = ui.app.clone();
    let opened = ui.cx.update(|cx| app.read(cx).active_session().is_some());
    assert!(!opened, "no daemon rho-ui reaches has the session");

    // On a phone its card is all it has to show.
    scale_window(&mut ui, 100, narrow_window::PHONE);
    ui.toggle_pane("toggle-sidebar");
    narrow_window::finger(&mut ui, row, Duration::from_millis(700));
    ui.wait_for_label("session-card-2", "mac, detached");
}

/// A link opens the session it names on its machine, whatever the settings
/// call that, though this machine has one of the same ID: from the first
/// page of a long list as the page loads, from the whole list in an open
/// page. One that isn't there, or whose machine isn't, says so, and the
/// address names the session on screen again. Each says it in its own words,
/// as a notice of the same words replaces the one before.
#[test]
fn a_link_opens_the_session_it_names_or_says_why_not() {
    let online = LinkState::Online {
        since: ago(3600),
        rtt_ms: None,
    };
    let local = this_machine(online, None);
    let remote = FakeDaemon::start(Script::default());
    remote.set_identity(DaemonIdentity::new(mac(), "mac"));
    keep(&remote, &["old"]);
    keep(&remote, &["s1"]);
    remote.page_sessions_by(1);
    remote.hold(Answers::SessionLists);
    let DaemonTarget::Socket(socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let db = StateDb::in_memory();
    let daemon = |last: u8| {
        DaemonId::new(format!("00000000-0000-4000-8000-00000000000{last}")).expect("a UUID")
    };
    let known = format!("laptop\t{}\noffline\t{}", mac(), daemon(3));
    db.set(Key::MachineDaemons, &known);
    let on_mac = |id: &str| SessionKey::new(MachineId::linked(&mac()), id.into());
    let (tab, browser) = page_update::browser_tab_at(StateDb::in_memory(), Some(on_mac("s1")));
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("laptop"), RemoteMachine::new("offline")];
    let machines = Machines {
        settings,
        remote_sockets: vec![
            ("laptop".to_owned(), socket),
            ("offline".to_owned(), "/nonexistent/rho.sock".into()),
        ],
        dir: Some(LaunchDir::Default(None)),
        tab: Some(tab),
        ..Machines::default()
    };
    let mut ui = Harness::open_on("session-link", local.target(), None, machines, db);
    let app = ui.app.clone();
    let follow = |ui: &mut Harness, link: SessionKey| {
        browser.address.replace(Some(link.clone()));
        ui.act(|_, cx| app.update(cx, |app, cx| app.open_link(Some(link), cx)));
    };
    let shows = |ui: &mut Harness, id: SessionKey, address: SessionKey| {
        ui.wait_until("the link's session", |_, cx, app| {
            let shown = app.active_session();
            shown.is_some_and(|view| view.read(cx).key() == id)
                && *browser.address.borrow() == Some(address.clone())
        });
    };
    let on_laptop = |id: &str| SessionKey::new(MachineId::remote("laptop"), id.into());

    ui.wait_until("its list asked for", |_, _, _| {
        remote.waiting(Answers::SessionLists) == 1
    });
    stale_lists::let_a_page_go(&mut ui, &remote);
    shows(&mut ui, on_laptop("s1"), on_mac("s1"));
    assert_eq!(remote.waiting(Answers::SessionLists), 1, "the rest to come");

    follow(&mut ui, on_mac("old"));
    remote.release(Answers::SessionLists);
    shows(&mut ui, on_laptop("old"), on_mac("old"));

    // By its name in the settings, as for a Rho that names itself nothing.
    follow(&mut ui, on_laptop("s1"));
    shows(&mut ui, on_laptop("s1"), on_mac("s1"));

    follow(&mut ui, SessionKey::local("s1"));
    shows(&mut ui, SessionKey::local("s1"), SessionKey::local("s1"));
    assert_eq!(link_menu::notices(&mut ui), 0);

    let on = |last| SessionKey::new(MachineId::linked(&daemon(last)), "s1".into());
    let (offline, unknown) = (on(3), on(4));
    for (link, said) in [(on_mac("gone"), 1), (offline, 2), (unknown, 3)] {
        follow(&mut ui, link);
        shows(&mut ui, SessionKey::local("s1"), SessionKey::local("s1"));
        assert_eq!(link_menu::notices(&mut ui), said);
    }
    ui.shot("away");
}
