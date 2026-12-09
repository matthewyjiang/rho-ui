//! Sessions across linked machines (rho 3.16): a worker the lead on this
//! machine started on the mac folds under the lead, as one row however
//! many daemons list it, with an "on mac" pill that says when the mac is
//! asleep or the two were unlinked; and the new-session picker dims an
//! asleep machine (`session_list/remote.rs`, `sidebar/elsewhere.rs`,
//! `machines/presence.rs`).

use rho_ui_core::{AwayReason, DaemonId, DaemonIdentity, LinkState};

use super::*;
use crate::time;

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

/// The rows the sidebar lists for the worker, with the session each folds
/// under.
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

/// The worker the lead started on the mac, which rho-ui reaches too, folds
/// under the lead with an "on mac" pill: this machine's daemon lists it as
/// it last heard, the mac's own daemon as it runs, and the two are one row,
/// the mac's, working as the mac says.
#[test]
fn a_worker_on_another_machine_folds_under_its_lead_as_one_row() {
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
    ui.wait_until("the lead's fold", |window, _, _| {
        is_visible(window, "session-local-s1-fold")
    });
    ui.click("session-local-s1-fold");
    ui.wait_until("the worker under the lead, working", |window, _, _| {
        is_visible(window, "session-mac-worker-machine")
            && label_of(window, "session-mac-worker-busy")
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
            Some("on mac")
        );
    });
    ui.shot("folded");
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
    time::day_of(web_time::UNIX_EPOCH + std::time::Duration::from_secs(since))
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

/// rho-ui can't reach the mac. While this machine's link says it is
/// asleep, the footer says so, quietly, with Retry, as nothing is wrong;
/// while it says the mac is unreachable, or its daemon stopping, the
/// footer's error stays.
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
    drop(ui);

    // A daemon that stopped won't wake on its own, as an asleep one will.
    let stopping = LinkState::Asleep {
        since,
        reason: AwayReason::Stopping,
    };
    for (name, state) in [
        (
            "cross-machine-unreachable-footer",
            LinkState::Unreachable { since },
        ),
        ("cross-machine-stopping-footer", stopping),
    ] {
        let mut ui = open_with_the_mac_away(name, state);
        ui.wait_until("the error, with Retry", |window, _, _| {
            is_visible(window, "unreachable-mac")
                && is_visible(window, "retry-mac")
                && !is_visible(window, "machine-asleep-mac")
        });
    }
}

/// The mac is asleep, as this machine's link to it says: rho-ui can't
/// reach it, so the picker dims it, saying since when, and the worker the
/// lead started there folds under the lead as this machine heard of it,
/// its pill with a moon.
#[test]
fn an_asleep_machine_is_dimmed_in_the_picker_and_mooned_on_its_worker() {
    let since = ago(600);
    let mut ui = open_with_the_mac_away("cross-machine-asleep", asleep(since));
    ui.wait_until("the lead's fold", |window, _, _| {
        is_visible(window, "session-local-s1-fold")
    });
    ui.click("session-local-s1-fold");
    ui.wait_until("the worker, its machine asleep", |window, _, _| {
        label_of(window, "session-mac-worker-machine").as_deref() == Some("on mac, asleep")
    });
    let worker = SessionKey::new(MachineId::remote("mac"), "worker".into());
    assert_eq!(
        worker_rows(&mut ui),
        [(worker, Some(SessionKey::local("s1")))],
        "as this machine heard of it, on the mac"
    );

    ui.click("new-session");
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
/// the worker, which its pill says. rho-ui doesn't reach the mac, so the
/// pill names it as the link does, and its row opens nothing, as no daemon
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
    ui.wait_until("the lead's fold", |window, _, _| {
        is_visible(window, "session-local-s1-fold")
    });
    ui.click("session-local-s1-fold");
    let row: &'static str =
        Box::leak(format!("session-{}-worker", MachineId::linked(&mac())).into_boxed_str());
    let pill = SharedString::from(format!("{row}-machine"));
    ui.wait_until("the worker, detached", move |window, _, _| {
        label_of(window, pill.clone()).as_deref() == Some("on mac, detached")
    });

    ui.click(row);
    ui.frame();
    let app = ui.app.clone();
    let opened = ui.cx.update(|cx| app.read(cx).active_session().is_some());
    assert!(!opened, "no daemon rho-ui reaches has the session");
}
