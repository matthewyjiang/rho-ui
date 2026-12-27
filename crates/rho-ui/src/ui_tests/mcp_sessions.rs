//! Sessions started by MCP clients on linked machines (rho 3.18).
//! Each runs on its own machine, which owns its marks and live state.

use rho_ui_core::{DaemonId, DaemonIdentity, LinkState, MachineStarter};

use super::*;
use crate::time;

/// node0's daemon, whose MCP server the outside agent calls.
fn node0() -> DaemonId {
    DaemonId::new("00000000-0000-4000-8000-000000000001").expect("a UUID")
}

/// The mac's daemon, where node0 started sessions for the agent.
fn mac() -> DaemonId {
    DaemonId::new("00000000-0000-4000-8000-000000000002").expect("a UUID")
}

/// The daemon of the attic, linked with node0, which rho-ui doesn't reach.
fn attic() -> DaemonId {
    DaemonId::new("00000000-0000-4000-8000-000000000004").expect("a UUID")
}

/// The row of session "w2" on the attic, as node0's daemon heard of it.
const ATTIC_W2: &str = "session-daemon=00000000-0000-4000-8000-000000000004-w2";

/// Unix seconds `ago` seconds before now.
fn ago(seconds: i64) -> u64 {
    u64::try_from(time::now_unix() - seconds).unwrap_or_default()
}

/// Which rho a fake daemon answers as.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rho {
    /// One that names a session's starting machine and lists its clients' sessions.
    Current,
    /// One from before rho 3.18, which does neither.
    Before3_18,
}

/// A link that has been up an hour.
fn online() -> LinkState {
    LinkState::Online {
        since: ago(3600),
        rtt_ms: Some(40),
    }
}

/// What started the agent's sessions on the mac: node0, for its token
/// "grok".
fn for_grok() -> MachineStarter {
    MachineStarter::new(node0(), Some("grok".to_owned()))
}

/// The mac's daemon, linked with node0, where node0 started "w1" for the
/// agent, working.
fn the_mac() -> FakeDaemon {
    let mac_daemon = FakeDaemon::start(Script::default());
    keep(&mac_daemon, &["s1", "old"]);
    mac_daemon.retitle("s1", "Ship the Swift app");
    mac_daemon.retitle("old", "Fix the build cache");
    mac_daemon.set_identity(DaemonIdentity::new(mac(), "mac"));
    mac_daemon.set_links(vec![(DaemonIdentity::new(node0(), "node0"), online())]);
    mac_daemon.start_for(for_grok(), "w1", "Run the mesh e2e", Started::Working);
    mac_daemon
}

/// All entries for `id`, with their starting sessions, if any.
fn rows_of(ui: &mut Harness, id: &str) -> Vec<(SessionKey, Option<SessionKey>)> {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        app.read(cx)
            .listed_sessions(cx)
            .into_iter()
            .filter(|(key, _)| key.id.as_str() == id)
            .collect()
    })
}

/// Even without a connection to node0 the row identifies the client,
/// and the header names the starting machine as the mac's link names it.
#[test]
fn a_session_started_from_mcp_says_where_it_came_from() {
    let mac_daemon = the_mac();
    let target = mac_daemon.target();
    let mut ui = Harness::open(
        "mcp-sessions-from",
        target,
        Some(mac_daemon),
        Projects::default(),
    );
    let row = "session-local-w1";
    ui.wait_until("the session", |window, _, _| is_visible(window, row));
    let started = "Started from node0 · grok".to_owned();
    advance_until(&mut ui, Duration::from_secs(1), "who started it", |ui| {
        session_card::facts(ui, row).contains(&started)
    });
    assert_eq!(
        rows_of(&mut ui, "w1"),
        [(SessionKey::local("w1"), None)],
        "under nothing"
    );
    ui.shot("sidebar");

    ui.click("session-local-w1");
    ui.wait_until("the tag in the header", |window, _, _| {
        label_of(window, "title-from").as_deref() == Some("from node0 · grok")
    });
    ui.wait_for_session("its turn, loaded", |session| {
        session.state().is_busy() && !session.entries().is_empty()
    });
    ui.shot("header");
}

/// node0's daemon, linked with the mac and the attic, which lists the
/// sessions its agent started there: "w1" on the mac, which lists it too,
/// and "w2" on the attic, then `held` on the mac, by ID and title. rho-ui
/// reaches node0 and the mac; node0's daemon answers as `rho` says.
fn open_node0_and_the_mac(
    name: &'static str,
    mac_daemon: &FakeDaemon,
    rho: Rho,
    held: &[(&str, &str)],
) -> Harness {
    let local = FakeDaemon::start(Script::default());
    if rho == Rho::Before3_18 {
        local.predate_machine_starters();
    }
    keep(&local, &["s1", "old"]);
    local.retitle("s1", "Plan the mesh release");
    local.retitle("old", "Triage the flaky tests");
    local.set_identity(DaemonIdentity::new(node0(), "node0"));
    let there = DaemonIdentity::new(mac(), "mac");
    local.hear_of_held(&there, ("w1", "grok"), "e2e", ago(60));
    let unreached = DaemonIdentity::new(attic(), "attic");
    local.hear_of_held(&unreached, ("w2", "grok"), "Bump the deps", ago(120));
    for &(id, title) in held {
        local.hear_of_held(&there, (id, "grok"), title, ago(30));
    }
    local.set_links(vec![(there, online()), (unreached, online())]);
    with_remotes(name, local, &[("mac", mac_daemon)])
}

fn with_remotes(name: &'static str, local: FakeDaemon, owners: &[(&str, &FakeDaemon)]) -> Harness {
    let mut settings = Settings::default();
    let mut remote_sockets = Vec::new();
    for &(machine, daemon) in owners {
        let DaemonTarget::Socket(socket) = daemon.target() else {
            panic!("a fake daemon listens on a socket");
        };
        settings.machines.push(RemoteMachine::new(machine));
        remote_sockets.push((machine.to_owned(), socket));
    }
    Harness::open_with(
        name,
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets,
            ..Machines::default()
        },
    )
}

/// Node0 reports two sessions; the mac's own live row replaces the
/// first report. Each row names its client independently of the machine.
#[test]
fn an_mcp_clients_sessions_each_name_the_client_and_machine() {
    let mac_daemon = the_mac();
    // The mac's link names node0 otherwise than node0 names itself.
    mac_daemon.set_links(vec![(
        DaemonIdentity::new(node0(), "workstation"),
        online(),
    )]);
    let mut ui = open_node0_and_the_mac("mcp-sessions", &mac_daemon, Rho::Current, &[]);
    ui.wait_until(
        "w1 working on the mac, and node0's report of w2",
        |window, _, _| says(window, "session-mac-w1", "Working") && is_visible(window, ATTIC_W2),
    );
    // A search by the client's name has each say it.
    ui.search_sidebar("grok");
    ui.wait_for_label("session-mac-w1-client", "grok");
    ui.wait_for_label(format!("{ATTIC_W2}-client").leak(), "grok");
    ui.search_sidebar("");
    let card = session_card::facts(&mut ui, "session-mac-w1");
    assert!(card.contains(&"mac".to_owned()), "{card:?}");
    let w1 = SessionKey::new(MachineId::remote("mac"), "w1".into());
    let client = SessionKey::local("holder:grok");
    assert_eq!(rows_of(&mut ui, "w1"), [(w1, Some(client))], "one row");
    ui.act(|window, _| {
        assert!(
            says(window, "session-mac-w1", "Working"),
            "hover must not replace Working with shelf actions"
        );
    });
    ui.shot("rows");

    // node0 is this machine, which the settings call "local" and the
    // mac's link "workstation": named as its daemon names itself.
    ui.click("session-mac-w1");
    ui.wait_until("its header says where it came from", |window, _, _| {
        label_of(window, "title-from").as_deref() == Some("from node0 · grok")
    });
}

/// Neither daemon reports the client before rho 3.18.
#[test]
fn older_daemons_still_list_the_session_without_a_client() {
    let mac_daemon = the_mac();
    mac_daemon.predate_machine_starters();
    let mut ui = open_node0_and_the_mac("mcp-sessions-before", &mac_daemon, Rho::Before3_18, &[]);
    ui.wait_until("both machines' sessions", |window, _, _| {
        is_visible(window, "session-mac-w1") && is_visible(window, "session-local-s1")
    });
    let w1 = SessionKey::new(MachineId::remote("mac"), "w1".into());
    assert_eq!(rows_of(&mut ui, "w1"), [(w1, None)]);
}

/// Settling the open session on the mac moves it to Settled without
/// closing it or moving the client's other sessions.
#[test]
fn settling_an_open_mcp_session_leaves_its_siblings_active() {
    let mac_daemon = the_mac();
    let title = "Print the system hostname";
    mac_daemon.start_for(for_grok(), "w3", title, Started::Idle);
    let mut ui = open_node0_and_the_mac(
        "mcp-settle-open",
        &mac_daemon,
        Rho::Current,
        // As node0 last heard it titled, which tells its row from the mac's.
        &[("w3", "Print the hostname")],
    );
    // Only the mac's own row opens.
    ui.wait_for_label("session-mac-w3-title", title);
    ui.click("session-mac-w3");
    ui.wait_for_session("w3, loaded", |session| !session.is_replaying());
    ui.act(|window, cx| window.hover("session-mac-w3", cx));
    ui.click("settle");
    ui.poll(
        WAIT,
        "w3 settled on the mac",
        |_| matches!(mac_daemon.mark("w3"), Some(SessionMark::Done { .. })),
        Harness::labels_seen,
    );
    ui.wait_until("only w3 moved to Settled", |window, _, _| {
        is_visible(window, "toggle-settled")
            && !is_visible(window, "session-mac-w3")
            && is_visible(window, "session-mac-w1")
            && is_visible(window, ATTIC_W2)
    });
    assert_eq!(ui.session().id().as_str(), "w3");
    ui.click("toggle-settled");
    ui.wait_until("w3 on the shelf", |window, _, _| {
        is_visible(window, "session-mac-w3")
    });
    ui.act(|window, cx| window.hover("session-view", cx));
    shots(&mut ui, "settled-open");
}

/// Individual moves reach the workstation where the session runs, not
/// node0, whose client started it. An elapsed snooze brings it back.
#[test]
fn an_mcp_sessions_shelf_follows_its_owners_mark() {
    let workstation = FakeDaemon::start(Script::default());
    keep(&workstation, &["s1", "old"]);
    workstation.retitle("s1", "Ship the Swift app");
    workstation.retitle("old", "Fix the build cache");
    let there = DaemonIdentity::new(mac(), "workstation");
    let here = DaemonIdentity::new(node0(), "node0");
    workstation.set_identity(there.clone());
    workstation.set_links(vec![(here.clone(), online())]);
    let title = "Print the system hostname";
    workstation.start_for(
        MachineStarter::new(node0(), Some("grok2".to_owned())),
        "host",
        title,
        Started::Idle,
    );
    let node = FakeDaemon::start(Script::default());
    keep(&node, &["s1", "old"]);
    node.retitle("s1", "Plan the mesh release");
    node.retitle("old", "Triage the flaky tests");
    node.set_identity(here);
    node.hear_of_held(&there, ("host", "grok2"), "Print the hostname", ago(60));
    node.set_links(vec![(there, online())]);
    let mut ui = with_remotes("mcp-shelves", node, &[("workstation", &workstation)]);
    let row = "session-workstation-host";
    ui.wait_for_label("session-workstation-host-title", title);
    ui.click(row);
    ui.wait_for_label("title-from", "from node0 · grok2");
    ui.wait_for_session("hostname loaded", |session| !session.is_replaying());
    ui.act(|window, cx| window.hover(row, cx));
    shots(&mut ui, "active");
    ui.click("settle");
    ui.poll(
        WAIT,
        "settled on workstation",
        |_| matches!(workstation.mark("host"), Some(SessionMark::Done { .. })),
        Harness::labels_seen,
    );
    ui.wait_until("on the settled shelf", |window, _, _| {
        !is_visible(window, row) && is_visible(window, "toggle-settled")
    });
    ui.click("toggle-settled");
    ui.act(|window, cx| window.hover(row, cx));
    shots(&mut ui, "settled");
    ui.click("restore");
    ui.poll(
        WAIT,
        "restored on workstation",
        |_| matches!(workstation.mark("host"), Some(SessionMark::Kept { .. })),
        Harness::labels_seen,
    );
    ui.wait_until("an active row again", |window, _, _| {
        is_visible(window, "session-workstation-host-project-names")
    });
    ui.act(|window, cx| window.hover("session-view", cx));
    shots(&mut ui, "restored");
    ui.act(|window, cx| window.hover(row, cx));
    ui.click("snooze");
    shots(&mut ui, "choices");
    ui.click("snooze-4h");
    ui.poll(
        WAIT,
        "snoozed on workstation",
        |_| matches!(workstation.mark("host"), Some(SessionMark::Snoozed { .. })),
        Harness::labels_seen,
    );
    ui.click("toggle-snoozed");
    ui.act(|window, cx| window.hover(row, cx));
    shots(&mut ui, "snoozed");
    // A fresh mark with the snooze already elapsed, no wall-clock wait.
    workstation.set_mark("host", &NewSessionMark::Snoozed { until: ago(60) });
    ui.wait_until("an active row again", |window, _, _| {
        is_visible(window, "session-workstation-host-project-names")
    });
    ui.act(|window, cx| window.right_click(row, cx));
    shots(&mut ui, "menu");
    click_menu_item(&mut ui, "Settle");
    ui.poll(
        WAIT,
        "settled again on workstation",
        |_| matches!(workstation.mark("host"), Some(SessionMark::Done { .. })),
        Harness::labels_seen,
    );
    ui.wait_until("settled after the menu move", |window, _, _| {
        !is_visible(window, row) && is_visible(window, "toggle-settled")
    });
    ui.send("background");
    ui.wait_until("an active row again", |window, _, _| {
        is_visible(window, "session-workstation-host-project-names")
    });
    ui.wait_for_session("the next turn ended", |session| {
        session.state() == &RunState::Idle
    });
}

/// All via grok snoozes matching IDs on two owners together, leaving a
/// settled sibling alone. A report with no saved session can't be moved.
#[test]
fn snoozing_all_via_a_client_reaches_each_owner() {
    let node = FakeDaemon::start(Script::default());
    let here = DaemonIdentity::new(node0(), "node0");
    node.set_identity(here.clone());
    let laptop = FakeDaemon::start(Script::default());
    let desktop = FakeDaemon::start(Script::default());
    let lab = DaemonId::new("00000000-0000-4000-8000-000000000003").expect("a UUID");
    let mut links = Vec::new();
    for (owner, machine, name) in [(&laptop, mac(), "mac"), (&desktop, lab, "lab")] {
        let there = DaemonIdentity::new(machine, name);
        owner.set_identity(there.clone());
        owner.set_links(vec![(here.clone(), online())]);
        owner.start_for(for_grok(), "w1", name, Started::Idle);
        node.hear_of_held(&there, ("w1", "grok"), "Last heard", ago(60));
        links.push((there, online()));
    }
    laptop.start_for(for_grok(), "w2", "Done", Started::Idle);
    laptop.set_mark("w2", &NewSessionMark::Done);
    let there = DaemonIdentity::new(mac(), "mac");
    node.hear_of_held(&there, ("w2", "grok"), "Done", ago(60));
    let unreached = DaemonIdentity::new(attic(), "attic");
    node.hear_of_held(&unreached, ("w2", "grok"), "Only heard", ago(60));
    node.set_links(links);
    let mut ui = with_remotes("mcp-owners", node, &[("mac", &laptop), ("lab", &desktop)]);
    ui.wait_until(
        "both owners listed under grok and w2 off the inbox",
        |window, _, _| {
            label_of(window, "session-mac-w1-title").as_deref() == Some("mac")
                && label_of(window, "session-lab-w1-title").as_deref() == Some("lab")
                && is_visible(window, ATTIC_W2)
                && !is_visible(window, "session-mac-w2")
        },
    );
    ui.settle();
    ui.act(|window, cx| window.right_click("session-mac-w1", cx));
    click_menu_item(&mut ui, "All via grok");
    ui.shot("group");
    // The group menu opens on Snooze. Enter it with the keyboard so we
    // don't click the identically named action for the individual row.
    ui.act(|window, cx| window.press("right", cx));
    click_menu_item(&mut ui, "1 hour");
    ui.poll(
        WAIT,
        "saved on both owners",
        |_| {
            matches!(laptop.mark("w1"), Some(SessionMark::Snoozed { .. }))
                && laptop.mark("w1") == desktop.mark("w1")
        },
        Harness::labels_seen,
    );
    assert!(matches!(laptop.mark("w2"), Some(SessionMark::Done { .. })));
    ui.wait_until("only the reported session still active", |window, _, _| {
        is_visible(window, ATTIC_W2)
            && !is_visible(window, "session-mac-w1")
            && !is_visible(window, "session-lab-w1")
            && is_visible(window, "toggle-snoozed")
    });
    ui.act(|window, cx| window.hover(ATTIC_W2, cx));
    ui.act(|window, _| assert!(!is_visible(window, "settle") && !is_visible(window, "snooze")));
}
