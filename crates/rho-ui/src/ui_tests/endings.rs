//! How rho-ui answers each way a machine's daemon ends
//! (`RhoApp::disconnected`), which a daemon from rho 3.8 on says before it
//! closes the connection, though no open session would hear it.

use rho_ui_core::{ServiceState, REDIAL_WAIT, RESTART_DEADLINE};

use crate::app::{EXITED, REPLACE_WAIT, RESTART_RETRY, SERVICE_WAIT};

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

/// Where Rho's service keeps the daemon running, Stop says it starts again,
/// the machine shows as stopped until it has, and rho-ui then connects by
/// itself. One that doesn't come back is given up on.
#[test]
fn a_stopped_daemon_its_service_starts_connects_by_itself() {
    let fake = FakeDaemon::start(Script::default());
    fake.set_service(Some(ServiceState::On));
    fake.set_in_progress(1);
    let mut ui = Harness::open(
        "stop-service",
        fake.target(),
        Some(fake),
        Projects::default(),
    );
    let local = MachineId::local();
    connected(&mut ui, &local);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "About");
    ui.wait_until("the daemon's controls", |window, _, _| {
        is_visible(window, "about-stop-local")
    });
    ui.click("about-stop-local");
    shot_dialog(&mut ui, "Stop", "confirm");
    scale_window(&mut ui, 100, (390., 844.));
    ui.shot("confirm-phone");
    // Only in a short window does a dialog name what it says.
    scale_window(&mut ui, 100, (667., 320.));
    ui.wait_until("what Stop says", |window, _, _| {
        window
            .try_find("confirm-says")
            .and_then(|says| says.label().map(|says| says.contains("within a minute")))
            .unwrap_or(false)
    });

    let hellos = ui.fake().hellos();
    let tries = 3;
    ui.fake().turn_away(tries);
    ui.click("confirm-ok");
    let stopped = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx
            .update(|cx| app.read(cx).machine_status(&MachineId::local(), cx))
            == Some(MachineStatus::Stopped)
    };
    ui.wait_until("the stop", |_, cx, app| {
        app.machine_status(&MachineId::local(), cx) == Some(MachineStatus::Stopped)
    });
    advance_until(&mut ui, REDIAL_WAIT, "a try while it is down", |ui| {
        ui.fake().turning_away() < tries
    });
    assert!(stopped(&mut ui), "it says so until the service started it");
    advance_until(&mut ui, REDIAL_WAIT, "the service's daemon", |ui| {
        ui.fake().hellos() == hellos + 1
    });
    connected(&mut ui, &local);

    // As where the service was turned off since rho-ui last asked.
    ui.fake().turn_away(usize::MAX);
    ui.fake().stop();
    ui.wait_until("the stop", |_, cx, app| {
        app.machine_status(&MachineId::local(), cx) == Some(MachineStatus::Stopped)
    });
    let waited_for = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx.update(|cx| app.read(cx).is_tried_again(&local))
    };
    assert!(waited_for(&mut ui), "it is waited for");
    ui.cx.advance_clock(SERVICE_WAIT);
    advance_until(&mut ui, REDIAL_WAIT, "the last try", |ui| !waited_for(ui));
    assert!(stopped(&mut ui), "it stays stopped until started");
}
