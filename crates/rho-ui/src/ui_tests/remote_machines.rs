//! Remote machines rho-ui can't reach: they come back by themselves where
//! that can work, say why where it can't, and search names those it left
//! out.

use rho_ui_core::fake_daemon::FakeDaemon;

use super::machines::inspect_machine;
use rho_ui_core::HookTrust;

use super::*;

fn status(ui: &mut Harness, id: &str) -> Option<MachineStatus> {
    let (app, id) = (ui.app.clone(), MachineId::remote(id));
    ui.cx.update(|cx| app.read(cx).machine_status(&id, cx))
}

fn ready(ui: &mut Harness, id: &str) -> bool {
    matches!(status(ui, id), Some(MachineStatus::Ready { .. }))
}

/// Where `daemon` listens.
pub(super) fn socket(daemon: &FakeDaemon) -> PathBuf {
    let DaemonTarget::Socket(socket) = daemon.target() else {
        panic!("a fake daemon listens on a socket");
    };
    socket
}

/// A machine the network keeps rho-ui from reaching as the app opens, as
/// before the VPN is up, connects by itself once it answers. One that
/// refuses rho-ui's key isn't tried again until Reconnect, which Settings →
/// Machines has beside the reason.
#[cfg(unix)]
#[test]
fn a_machine_out_of_reach_at_launch_connects_once_it_answers() {
    use rho_ui_core::fake_sshd::{ClientKey, FakeSshd, HostKey};

    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let remote = FakeDaemon::start(Script::default());
    keep(&remote, &["old"]);
    super::reconnect::install_rho(&home, &remote);
    let (away, refusing) = (FakeSshd::start(&home), FakeSshd::start(&home));
    away.unreachable();
    let mut settings = Settings::default();
    settings.machines = ["box", "vps"].map(RemoteMachine::new).into();
    let refused = refusing.target_with(HostKey::Known, &[ClientKey::Refused]);
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "remote-launch",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_ssh: vec![
                ("box".to_owned(), away.target()),
                ("vps".to_owned(), refused),
            ],
            ..Machines::default()
        },
    );
    ui.wait_until("neither reached", |window, cx, app| {
        let status = |id| app.machine_status(&MachineId::remote(id), cx);
        is_visible(window, "retry-box")
            && is_visible(window, "retry-vps")
            && matches!(status("box"), Some(MachineStatus::Offline(_)))
            && matches!(status("vps"), Some(MachineStatus::Failed(_)))
    });
    ui.shot("down");
    let offers = refusing.key_offers();

    away.reachable();
    advance_until(&mut ui, Duration::from_secs(1), "box back", |ui| {
        ready(ui, "box")
    });
    ui.wait_until("box's sessions", |window, _, _| {
        is_visible(window, "session-box-old")
    });
    // Longer than any wait between tries.
    ui.cx.advance_clock(2 * rho_ui_core::RETRY_WAIT_MOST);
    ui.settle();
    assert!(matches!(
        status(&mut ui, "vps"),
        Some(MachineStatus::Failed(_))
    ));
    assert_eq!(refusing.key_offers(), offers, "vps waits for the user");

    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    inspect_machine(&mut ui, "vps");
    ui.wait_until("why, on its page", |window, _, _| {
        is_visible(window, "machine-unreached-vps")
    });
    ui.act(|window, _| assert!(is_visible(window, "machine-use-code")));
    ui.shot("settings");
    ui.click("machine-connect-vps");
    ui.wait_until("another try", |_, _, _| refusing.key_offers() > offers);
}

/// Makes `host` the ssh host of the machine `box`, open in the inspector.
pub(super) fn type_host(ui: &mut Harness, host: &str) {
    click_label(ui, "SSH host on box");
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input(host, cx);
        window.press("enter", cx);
    });
    ui.settle();
}

/// An ssh machine's host changes under the same ID: rho-ui reaches the
/// new host, whose sessions are then the machine's. A host another machine
/// has is refused, and the machine keeps its own. Trust in the projects'
/// hooks there was given to the machine at the host it had.
#[test]
fn an_ssh_machines_host_changes_under_the_same_id() {
    let (local, remote) = (
        FakeDaemon::start(Script::default()),
        FakeDaemon::start(Script::default()),
    );
    keep(&remote, &["old"]);
    let mut settings = Settings::default();
    settings.machines = ["box", "vps"].map(RemoteMachine::new).into();
    settings.machines[0].hook_trust = HookTrust::Trusted;
    let mut ui = Harness::open_with(
        "remote-host",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("me@devbox".to_owned(), socket(&remote))],
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    inspect_machine(&mut ui, "box");
    let host = |ui: &mut Harness| {
        ui.cx.update(|cx| {
            let settings = cx.global::<Settings>();
            let machine = settings.machine("box").expect("the machine");
            (machine.host(), machine.hook_trust)
        })
    };
    type_host(&mut ui, "vps");
    ui.act(|window, _| assert!(is_visible(window, "machine-host-problem")));
    ui.shot("taken");
    assert_eq!(host(&mut ui), ("box".to_owned(), HookTrust::Trusted));

    type_host(&mut ui, "me@devbox");
    ui.act(|window, _| assert!(!is_visible(window, "machine-host-problem")));
    let moved = ("me@devbox".to_owned(), HookTrust::Untrusted);
    assert_eq!(host(&mut ui), moved);
    ui.poll(
        WAIT,
        "box, reached at its new host",
        |ui| {
            ui.frame();
            ready(ui, "box")
        },
        Harness::labels_seen,
    );
    ui.shot("moved");
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("its sessions", |window, _, _| {
        is_visible(window, "session-box-old")
    });
}

/// Conversation search names the machine it couldn't search beside what
/// the others found, and with none connected says so rather than that
/// nothing matches.
#[test]
fn search_names_the_machines_it_left_out() {
    let local = FakeDaemon::start(Script::default());
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let mut ui = Harness::open_with(
        "remote-search",
        local.target(),
        Some(local),
        Machines {
            settings,
            ..Machines::default()
        },
    );
    ui.wait_until("this machine alone", |window, cx, app| {
        is_visible(window, "retry-box")
            && matches!(
                app.machine_status(&MachineId::local(), cx),
                Some(MachineStatus::Ready { .. })
            )
    });
    let search = |ui: &mut Harness| {
        ui.act(|window, cx| window.press("secondary-shift-f", cx));
        ui.act(|window, cx| window.input("walk", cx));
        // Past the wait for typing to settle.
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.settle();
    };
    search(&mut ui);
    let left_out = ui.label("search-skipped").unwrap_or_default();
    assert!(left_out.starts_with("box "), "{left_out}");
    ui.shot("one-away");
    ui.act(|window, cx| {
        window.press("escape", cx);
        window.press("escape", cx);
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();

    ui.fake().crash();
    ui.wait_until("this machine gone too", |window, _, _| {
        is_visible(window, "retry-local")
    });
    search(&mut ui);
    ui.act(|window, _| {
        assert!(is_visible(window, "search-none-connected"));
        assert!(!is_visible(window, "search-skipped"), "it is said once");
    });
    ui.shot("none");
}
