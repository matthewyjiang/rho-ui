//! How rho-ui answers each way a machine's daemon ends
//! (`RhoApp::disconnected`), which a daemon from rho 3.8 on says before it
//! closes the connection, though no open session would hear it.

use rho_ui_core::RESTART_DEADLINE;

use crate::app::{EXITED, REPLACE_WAIT, RESTART_RETRY};

use super::*;

/// Waits for the fake daemon's next hello after `hellos`, and for rho-ui
/// to show the machine connected, with nothing to retry.
fn back(ui: &mut Harness, hellos: usize, what: &str) {
    ui.wait_for_daemon(what, |daemon| daemon.hellos() == hellos + 1);
    connected(ui, &MachineId::local());
    ui.wait_until("nothing to retry", |window, _, _| {
        !is_visible(window, "retry-local")
    });
}

/// Moves the clock past the longest wait that connects again, then checks
/// nothing did.
fn stays_down(ui: &mut Harness, hellos: usize) {
    ui.cx
        .advance_clock(RESTART_DEADLINE.max(REPLACE_WAIT) + RESTART_RETRY);
    ui.frame();
    assert_eq!(ui.fake().hellos(), hellos, "nothing connected by itself");
}

/// With no session open: a restart, an upgrade and a replacement are
/// followed again by themselves, the replacement after its daemon turned
/// connections away; a crash waits for Retry and a stop for Start. A daemon
/// from before 3.8 says nothing, so its restart waits for Retry, and isn't
/// taken for a crash. The collapsed sidebar shows a crash too.
#[test]
fn each_way_the_daemon_ends_is_answered_as_it_says() {
    let fake = FakeDaemon::start(Script::default());
    let mut ui = Harness::open("endings", fake.target(), Some(fake), Projects::default());
    let local = MachineId::local();
    connected(&mut ui, &local);

    let hellos = ui.fake().hellos();
    ui.fake().restart();
    back(&mut ui, hellos, "back from a restart");

    let hellos = ui.fake().hellos();
    ui.fake().replace_program("9.9.10", 0);
    ui.fake().restart();
    back(&mut ui, hellos, "back from an upgrade");

    let hellos = ui.fake().hellos();
    ui.fake().turn_away(3);
    ui.fake().replace();
    ui.wait_until("the replacement", |_, cx, app| {
        app.machine_status(&MachineId::local(), cx) == Some(MachineStatus::Connecting)
    });
    advance_until(&mut ui, RESTART_RETRY, "a few tries", |ui| {
        ui.fake().hellos() == hellos + 1
    });
    back(&mut ui, hellos, "back from a replacement");
    assert_eq!(ui.fake().turning_away(), 0, "it waited for the replacement");

    let hellos = ui.fake().hellos();
    ui.fake().crash();
    ui.wait_until("the crash", |window, cx, app| {
        is_visible(window, "retry-local")
            && app.machine_status(&MachineId::local(), cx)
                == Some(MachineStatus::Failed(EXITED.into()))
    });
    stays_down(&mut ui, hellos);
    ui.shot("crashed");
    // Collapsed, the sidebar still shows it, and leads to Retry.
    ui.act(|window, _| assert!(!is_visible(window, "rail-machines")));
    ui.toggle_pane("toggle-sidebar");
    shots(&mut ui, "crashed-rail");
    ui.toggle_pane("rail-machines");
    ui.click("retry-local");
    back(&mut ui, hellos, "back on Retry");

    let hellos = ui.fake().hellos();
    ui.fake().stop();
    ui.wait_until("the stop", |window, cx, app| {
        is_visible(window, "start-daemon-local")
            && app.machine_status(&MachineId::local(), cx) == Some(MachineStatus::Stopped)
    });
    stays_down(&mut ui, hellos);
    let app = ui.app.clone();
    let refused = ui
        .cx
        .update(|cx| app.read(cx).refused_listings(&MachineId::local(), cx));
    assert_eq!(refused, [], "the stop is no failed listing");
    ui.shot("stopped");
    ui.click("start-daemon-local");
    back(&mut ui, hellos, "back on Start");

    // A connection made once the daemon says nothing.
    ui.fake().say_nothing_of_how_it_ends();
    ui.fake().crash();
    ui.wait_until("the crash", |window, _, _| {
        is_visible(window, "retry-local")
    });
    let hellos = ui.fake().hellos();
    ui.click("retry-local");
    back(&mut ui, hellos, "back on Retry");
    let hellos = ui.fake().hellos();
    ui.fake().restart();
    ui.wait_until("an earlier daemon's restart", |window, cx, app| {
        is_visible(window, "retry-local")
            && matches!(
                app.machine_status(&MachineId::local(), cx),
                Some(MachineStatus::Failed(crate::machines::Failure { why, .. })) if why != EXITED
            )
    });
    stays_down(&mut ui, hellos);
}
