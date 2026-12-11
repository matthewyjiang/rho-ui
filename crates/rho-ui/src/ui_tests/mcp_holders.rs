//! Sessions a linked machine started for an outside agent there, such as an
//! MCP client of its `rho mcp serve` (rho 3.18): on the machine they run
//! on, a session folds under nothing and says where it came from ("from
//! node0 · grok"), on its row and in its header; on the starting machine,
//! they fold under a row of the token the agent called with, as one row
//! each however many daemons list them (`session_list/remote.rs`,
//! `sidebar/holder.rs`, `sidebar/elsewhere.rs`).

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

/// Unix seconds `ago` seconds before now.
fn ago(seconds: i64) -> u64 {
    u64::try_from(time::now_unix() - seconds).unwrap_or_default()
}

/// Which rho a fake daemon answers as.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rho {
    /// One that names a session's starting machine and lists a holder's
    /// sessions.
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

/// The rows the sidebar lists for session `id`, with the session each
/// folds under.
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

/// rho-ui reaches only the mac: the agent's session there folds under
/// nothing, and its row and its header say node0 started it for "grok",
/// named as the mac's link to node0 names it.
#[test]
fn a_session_started_from_mcp_says_where_it_came_from() {
    let mac_daemon = the_mac();
    let target = mac_daemon.target();
    let mut ui = Harness::open(
        "mcp-holders-from",
        target,
        Some(mac_daemon),
        Projects::default(),
    );
    ui.wait_until(
        "the tag, naming node0, and the mac's other sessions",
        |window, _, _| {
            label_of(window, "session-local-w1-from").as_deref() == Some("from node0 · grok")
                && is_visible(window, "session-local-s1")
        },
    );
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

/// node0's daemon, linked with the mac, which lists the sessions its agent
/// started there: "w1", which the mac lists too, and "w2", which it
/// doesn't, then `held`, by ID and title. rho-ui reaches both; node0's
/// daemon answers as `rho` says.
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
    local.hear_of_held(&there, ("w2", "grok"), "Bump the deps", ago(120));
    for &(id, title) in held {
        local.hear_of_held(&there, (id, "grok"), title, ago(30));
    }
    local.set_links(vec![(there, online())]);
    let DaemonTarget::Socket(mac_socket) = mac_daemon.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("mac")];
    let target = local.target();
    Harness::open_with(
        name,
        target,
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("mac".to_owned(), mac_socket)],
            ..Machines::default()
        },
    )
}

/// On node0 the agent's sessions fold under its token's row: "w1" as the
/// mac's own row, working as the mac says, never twice, and "w2" as node0
/// heard of it. Under the holder, each says the machine it runs on, and
/// "w1"'s header where it came from.
#[test]
fn an_mcp_tokens_sessions_fold_under_its_row() {
    let mac_daemon = the_mac();
    // The mac's link names node0 otherwise than node0 names itself.
    mac_daemon.set_links(vec![(
        DaemonIdentity::new(node0(), "workstation"),
        online(),
    )]);
    let mut ui = open_node0_and_the_mac("mcp-holders-holder", &mac_daemon, Rho::Current, &[]);
    ui.wait_until("the holder's row", |window, _, _| {
        label_of(window, "holder-local-grok").as_deref() == Some("grok via MCP")
    });
    ui.click("holder-local-grok-fold");
    ui.wait_until("w1 under the holder, working on the mac", |window, _, _| {
        label_of(window, "session-mac-w1-machine").as_deref() == Some("on mac")
            && label_of(window, "session-mac-w1-busy")
                .is_some_and(|says| says.starts_with("Working"))
            && is_visible(window, "session-mac-w2")
    });
    let holder = SessionKey::new(MachineId::local(), "holder:grok".into());
    let w1 = SessionKey::new(MachineId::remote("mac"), "w1".into());
    assert_eq!(rows_of(&mut ui, "w1"), [(w1, Some(holder))], "one row");
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "session-mac-w1-from"),
            "its holder says where it came from"
        );
    });
    ui.shot("expanded");

    // node0 is this machine, which the settings call "local" and the
    // mac's link "workstation": named as its daemon names itself.
    ui.click("session-mac-w1");
    ui.wait_until("its header says where it came from", |window, _, _| {
        label_of(window, "title-from").as_deref() == Some("from node0 · grok")
    });
}

/// Both daemons are from before rho 3.18: the same sessions show as plain
/// rows, with no holder and no origin.
#[test]
fn before_rho_3_18_neither_shows() {
    let mac_daemon = the_mac();
    mac_daemon.predate_machine_starters();
    let mut ui = open_node0_and_the_mac("mcp-holders-before", &mac_daemon, Rho::Before3_18, &[]);
    ui.wait_until("both machines' sessions", |window, _, _| {
        is_visible(window, "session-mac-w1") && is_visible(window, "session-local-s1")
    });
    let w1 = SessionKey::new(MachineId::remote("mac"), "w1".into());
    assert_eq!(rows_of(&mut ui, "w1"), [(w1, None)]);
    ui.act(|window, _| {
        assert!(!is_visible(window, "session-mac-w1-from"));
        assert!(!is_visible(window, "holder-local-grok"));
    });
}

/// Settled while it's on screen, a session under the holder leaves the fold
/// for the settled line, held open over it until another session is: it
/// moves in view, as a settled session does, and stays where it is open.
/// The mark goes to the mac, whose session it is.
#[test]
fn settling_the_open_session_moves_it_under_the_settled_line() {
    let mac_daemon = the_mac();
    let title = "Print the system hostname";
    mac_daemon.start_for(for_grok(), "w3", title, Started::Idle);
    let mut ui = open_node0_and_the_mac(
        "mcp-holders-settle-open",
        &mac_daemon,
        Rho::Current,
        // As node0 last heard it titled, which tells its row from the mac's.
        &[("w3", "Print the hostname")],
    );
    ui.click("holder-local-grok-fold");
    // Only the mac's own row opens.
    ui.wait_until("w3 as the mac lists it", |window, _, _| {
        labels(window).iter().any(|label| label == title)
    });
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
    ui.wait_until("w3 under the settled line", |window, _, _| {
        label_of(window, "holder-local-grok-settled").as_deref() == Some("1 settled")
            && is_visible(window, "session-mac-w3")
    });
    // The fold line no longer counts it.
    ui.wait_for_label("holder-local-grok-fold", "2 agents · 1 working");
    let line = ui.bounds_of("holder-local-grok-settled");
    let row = ui.bounds_of("session-mac-w3");
    assert!(row.top() >= line.bottom(), "{row:?} under {line:?}");
    // Off the sidebar, so the shot shows the selection and no hover.
    ui.act(|window, cx| window.hover("session-view", cx));
    shots(&mut ui, "settled-open");

    ui.click("session-local-s1");
    ui.wait_until("w3 folded away with the line", |window, _, _| {
        !is_visible(window, "session-mac-w3") && is_visible(window, "holder-local-grok-settled")
    });
}
