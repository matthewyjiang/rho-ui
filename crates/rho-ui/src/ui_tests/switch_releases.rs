//! Settings → About → Releases and the dialog it opens (`updates/switch.rs`):
//! rho-ui and each machine's Rho going to the 4.0 beta and back. Each keeps
//! its own choice, saved only once it switched.

use std::rc::Rc;

use futures::channel::mpsc::{self, UnboundedSender};
use rho_ui_core::{
    fake_daemon::{FakeCheck, FakeUpdate, UpdateMethod},
    NewerRelease, ReleaseChannel,
};

use crate::app_update::{AppUpdate, FakeRelease};

use super::*;

const BETA: &str = "4.0.0-beta.1";
const APP_BETA: &str = "0.99.0-beta.1";

/// A fake daemon that runs Rho `version`, installed by `method`, and finds
/// `newest` in the releases it is asked for.
fn daemon(version: &str, method: UpdateMethod, newest: &str) -> FakeDaemon {
    let daemon = FakeDaemon::start(Script::default());
    daemon.run_version(version);
    daemon.install_by(method);
    daemon.answer_update_checks(FakeCheck::Latest(newest.to_owned()));
    daemon.answer_updates(FakeUpdate::installs(newest, &[]));
    daemon
}

/// The app, updating as a release build does: each of its releases has
/// `app_to` as the newest, if any, and each install ends as the sender says.
fn open(
    name: &'static str,
    dir: &Path,
    local: FakeDaemon,
    machines: &[(&str, &FakeDaemon)],
    app_to: Option<&str>,
) -> (Harness, UnboundedSender<Result<(), SharedString>>) {
    // A Rho that finds nothing newer by itself.
    let rho = dir.join("rho");
    let check = r#"{"current":"3.46.0","latest":"3.46.0","update_available":false,"method":"script","command":null,"needs_terminal":false}"#;
    write_program(
        &rho,
        &format!("#!/bin/sh\n[ \"$1\" = --version ] && echo rho 3.46.0 || echo '{check}'\n"),
    );
    let mut settings = Settings::default();
    settings.machines = machines
        .iter()
        .map(|(name, _)| RemoteMachine::new(name))
        .collect();
    let remote_sockets = machines
        .iter()
        .map(|(name, daemon)| match daemon.target() {
            DaemonTarget::Socket(socket) => ((*name).to_owned(), socket),
            _ => panic!("a fake daemon listens on a socket"),
        })
        .collect();
    let machines = Machines {
        settings,
        remote_sockets,
        rho: Some(rho),
        ..Machines::default()
    };
    let mut ui = Harness::open_with(name, local.target(), Some(local), machines);
    let (outcomes, ends) = mpsc::unbounded();
    let release = FakeRelease::new(ends);
    *release.switches_to.borrow_mut() = Ok(app_to.map(newer));
    app_update(&mut ui, |update, cx| update.pretend_release(release, cx));
    (ui, outcomes)
}

fn newer(version: &str) -> NewerRelease {
    NewerRelease {
        version: version.to_owned(),
        needs_rho: Ok(None),
    }
}

/// What `with` does to, or finds of, rho-ui's own update.
pub(super) fn app_update<R>(
    ui: &mut Harness,
    with: impl FnOnce(&mut AppUpdate, &mut gpui_kit::Context<'_, AppUpdate>) -> R,
) -> R {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let update = app.read(cx).updates().read(cx).app_update().clone();
        update.update(cx, with)
    })
}

/// The version of rho-ui on offer, if one is.
fn offered(ui: &mut Harness) -> Option<String> {
    app_update(ui, |update, _| {
        update.offer().map(|offer| offer.latest.clone())
    })
}

fn show_about(ui: &mut Harness) {
    open_settings(ui);
    search_settings(ui, "About");
    ui.wait_until("the setting", |window, _, _| {
        is_visible(window, "about-releases")
    });
}

/// Chooses `label` in Settings → About → Releases, and waits for what the
/// switch would do.
fn ask(ui: &mut Harness, label: &str) {
    ui.click("about-releases");
    click_menu_item(ui, label);
    ui.wait_until("what the switch would do", |window, _, _| {
        is_usable(window, "switch-confirm")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
}

fn followed(ui: &mut Harness) -> ReleaseChannel {
    ui.cx.update(|cx| cx.global::<Settings>().releases)
}

/// What `id`'s element in the dialog says.
fn says(ui: &mut Harness, id: &'static str) -> String {
    ui.cx
        .update_window(ui.window, |_, window, _| {
            let texts = window.within(id);
            let mut all: Vec<String> = texts
                .elements()
                .iter()
                .filter_map(|element| element.label().map(str::to_owned))
                .collect();
            all.extend(label_of(window, id));
            all.join(" ")
        })
        .expect("window is open")
}

/// The switch takes rho-ui and each ticked machine, and each saves its
/// choice only then: not one left out, one whose package manager has only
/// Stable, or one too old to know of it. Their rows say what to do.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_switch_takes_what_is_ticked_and_can() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let workstation = daemon("3.46.0", UpdateMethod::Script, BETA);
    let laptop = daemon("3.46.0", UpdateMethod::Pacman, BETA);
    let server = daemon("3.46.0", UpdateMethod::Script, BETA);
    server.answer_update_checks(FakeCheck::Fails("GitHub is out of reach".to_owned()));
    let machines = [
        ("workstation", &workstation),
        ("laptop", &laptop),
        ("server", &server),
    ];
    let local = daemon("3.46.0", UpdateMethod::Script, BETA);
    let (mut ui, app_ends) = open("switch", dir.path(), local, &machines, Some(APP_BETA));
    for machine in ["workstation", "laptop", "server"] {
        connected(&mut ui, &MachineId::remote(machine));
    }
    show_about(&mut ui);
    for percent in [150, 100] {
        set_ui_scale(&mut ui, percent);
        ui.cx.advance_clock(Duration::from_secs(1));
        shots(&mut ui, &format!("setting-{percent}"));
        ui.click("about-releases");
        shots(&mut ui, &format!("menu-{percent}"));
        ui.act(|window, cx| window.press("escape", cx));
        ask(&mut ui, "4.0 beta");
        shots(&mut ui, &format!("dialog-{percent}"));
        ui.click("switch-cancel");
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.frame();
    }

    for percent in [150, 100] {
        set_ui_scale(&mut ui, percent);
        ask(&mut ui, "4.0 beta");
        ui.click("update-check-workstation");
        shots(&mut ui, &format!("left-out-{percent}"));
        if percent == 150 {
            ui.click("switch-cancel");
            ui.cx.advance_clock(Duration::from_secs(1));
            ui.frame();
        }
    }
    ui.act(|window, _| {
        assert!(is_visible(window, "updates-note"), "some stay behind");
        assert!(is_visible(window, "update-how-laptop"), "how to switch");
        assert!(is_visible(window, "update-why-server"), "can't check");
        assert!(!is_visible(window, "update-check-laptop"));
        assert!(!is_visible(window, "update-check-server"));
        assert!(!is_visible(window, "update-why-workstation"), "its choice");
    });
    ui.click("switch-confirm");
    ui.wait_for_daemon("this machine's switch", |daemon| {
        daemon.switches() == [ReleaseChannel::Beta]
    });
    assert_eq!(
        followed(&mut ui),
        ReleaseChannel::Stable,
        "still installing"
    );
    shots(&mut ui, "switching");
    app_ends.unbounded_send(Ok(())).expect("the install");
    ui.wait_until("rho-ui's choice", |_, cx, _| {
        cx.global::<Settings>().releases == ReleaseChannel::Beta
    });
    for left in [&workstation, &laptop, &server] {
        assert_eq!((left.updates(), left.switches()), (0, Vec::new()));
    }
}

/// With nothing newer out, the switch saves every choice at once and is
/// over: nothing installs or restarts.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_switch_with_nothing_newer_only_saves_the_choice() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let local = daemon("3.46.0", UpdateMethod::Script, "3.46.0");
    local.answer_updates(FakeUpdate::default());
    let (mut ui, _app_ends) = open("switch-none", dir.path(), local, &[], None);
    show_about(&mut ui);
    ask(&mut ui, "4.0 beta");
    shots(&mut ui, "asked");
    assert_eq!(says(&mut ui, "update-state-app"), "No newer beta yet");
    let restarts = ui.fake().restarts();
    ui.click("switch-confirm");
    // Past the dialog's exit transition.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the choice, and the dialog closed", |window, cx, _| {
        cx.global::<Settings>().releases == ReleaseChannel::Beta
            && !is_visible(window, "updates-dialog")
    });
    ui.wait_for_daemon("this machine's choice", |daemon| {
        daemon.switches() == [ReleaseChannel::Beta]
    });
    assert_eq!(ui.fake().restarts(), restarts);
}

/// A switch that fails saves nothing, and Retry switches again rather than
/// update within the releases followed.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_failed_switch_saves_nothing_and_retries_the_switch() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let local = daemon("3.46.0", UpdateMethod::Script, BETA);
    local.answer_updates(FakeUpdate::fails("the download broke", &[]));
    let (mut ui, app_ends) = open("switch-fails", dir.path(), local, &[], Some(APP_BETA));
    show_about(&mut ui);
    ask(&mut ui, "4.0 beta");
    ui.act(|window, _| assert!(!is_visible(window, "updates-note"), "all switch"));
    ui.click("switch-confirm");
    app_ends
        .unbounded_send(Err("the download broke".into()))
        .expect("the install");
    ui.wait_until("both failed", |window, _, _| {
        is_visible(window, "update-retry-app") && is_visible(window, "update-retry-local")
    });
    assert_eq!(followed(&mut ui), ReleaseChannel::Stable);

    // The hourly check finds nothing newer in Stable, and another switch
    // may be asked for.
    app_update(&mut ui, |update, cx| {
        update.checked(ReleaseChannel::Stable, Ok(None), cx);
    });
    close_dialogs(&mut ui);
    show_about(&mut ui);
    ask(&mut ui, "Stable");
    close_dialogs(&mut ui);
    show_about(&mut ui);
    ui.click("about-updates");
    ui.wait_until("the failed switch", |window, _, _| {
        is_usable(window, "update-retry-app") && is_usable(window, "update-retry-local")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();

    ui.fake().answer_updates(FakeUpdate::installs(BETA, &[]));
    ui.click("update-retry-local");
    ui.wait_for_daemon("the switch again", |daemon| {
        daemon.switches() == [ReleaseChannel::Beta; 2]
    });
    ui.click("update-retry-app");
    app_ends.unbounded_send(Ok(())).expect("the install");
    ui.wait_until("rho-ui's choice", |_, cx, _| {
        cx.global::<Settings>().releases == ReleaseChannel::Beta
    });
}

/// The release a beta of rho-ui led to brings it back to Stable; the next
/// beta doesn't.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn the_beta_ends_with_the_release_it_led_to() {
    for (latest, follows) in [
        ("0.99.0-beta.2", ReleaseChannel::Beta),
        ("0.99.0", ReleaseChannel::Stable),
    ] {
        let dir = tempfile::tempdir().expect("a folder for the fake rho");
        let local = daemon("3.46.0", UpdateMethod::Script, "3.46.0");
        let (mut ui, app_ends) = open("beta-ends", dir.path(), local, &[], None);
        ui.cx.update(|cx| {
            crate::settings::update(cx, |settings| settings.releases = ReleaseChannel::Beta);
        });
        app_update(&mut ui, |update, cx| {
            update.pretend_before(APP_BETA);
            update.checked(ReleaseChannel::Beta, Ok(Some(newer(latest))), cx);
            update.install(cx);
        });
        app_ends.unbounded_send(Ok(())).expect("the install");
        ui.wait_until("the install", |_, cx, app| {
            let update = app.updates().read(cx).app_update().read(cx);
            update.installed() == latest
        });
        assert_eq!(followed(&mut ui), follows, "{latest}");
    }
}

/// A machine left on the beta, whose newer daemon refuses this rho-ui, goes
/// back to an older Stable over the connection it refused, and connects.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_newer_daemon_that_refused_rho_ui_switches_back() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let local = daemon("4.0.0-beta.2", UpdateMethod::Script, "3.46.0");
    local.speak_newer_protocol();
    let (mut ui, _app_ends) = open("switch-refused", dir.path(), local, &[], None);
    let here = MachineId::local();
    ui.wait_until("the refusal", |_, cx, app| {
        matches!(
            app.machine_status(&MachineId::local(), cx),
            Some(MachineStatus::NewerDaemon)
        )
    });
    show_about(&mut ui);
    ask(&mut ui, "Stable");
    shots(&mut ui, "asked");
    ui.click("switch-confirm");
    connected(&mut ui, &here);
    ui.wait_for_daemon("the switch", |daemon| {
        daemon.switches() == [ReleaseChannel::Stable]
    });
    shots(&mut ui, "back");
}

/// A machine left on Stable, whose older daemon refuses this beta of rho-ui,
/// is offered the switch rather than a restart or an update, which wouldn't
/// help, in Updates and About; it switches over the connection it refused,
/// and connects.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_stable_daemon_too_old_for_a_beta_rho_ui_switches_to_it() {
    // Once rho-ui needs a full release, Stable has it: an update helps.
    if crate::machines::fit::needed().pre.is_empty() {
        return;
    }
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let local = daemon("3.46.0", UpdateMethod::Script, "4.0.0-beta.2");
    let cost = RestartCost {
        in_progress: 0,
        clients: 0,
    };
    local.speak_older_protocol(cost, &dir.path().join("never"));
    let (mut ui, _app_ends) = open("switch-older", dir.path(), local, &[], None);
    let here = MachineId::local();
    ui.wait_until("no restart to help", |_, cx, app| {
        app.machine_status(&MachineId::local(), cx)
            == Some(MachineStatus::OlderRho { needs_beta: true })
    });
    open_updates(&mut ui);
    ui.wait_until("the switch in its row", |window, _, _| {
        is_visible(window, "update-switch-local")
    });
    shots(&mut ui, "row");
    close_dialogs(&mut ui);
    show_about(&mut ui);
    ui.wait_until("the switch in About", |window, _, _| {
        is_usable(window, "about-local-update")
    });
    shots(&mut ui, "about");
    ui.click("about-local-update");
    ui.wait_until("what the switch would do", |window, _, _| {
        is_usable(window, "switch-confirm")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
    shots(&mut ui, "asked");
    ui.click("switch-confirm");
    connected(&mut ui, &here);
    ui.wait_for_daemon("the switch", |daemon| {
        daemon.switches() == [ReleaseChannel::Beta]
    });
}

/// Back to Stable, a machine is done first, and its older daemon refuses
/// the beta Rho UI that still runs: that holds no restart, which ends it.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_machine_back_on_stable_first_holds_no_restart() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let local = daemon(BETA, UpdateMethod::Script, "3.46.0");
    let (mut ui, app_ends) = open("switch-back", dir.path(), local, &[], Some("0.99.0"));
    show_about(&mut ui);
    ask(&mut ui, "Stable");
    ui.click("switch-confirm");
    let here = MachineId::local();
    ui.wait_until("this machine on Stable", {
        let here = here.clone();
        move |_, cx, app| {
            matches!(app.machine_status(&here, cx),
                Some(MachineStatus::Ready { version, .. }) if version == "3.46.0")
        }
    });
    let cost = RestartCost {
        in_progress: 0,
        clients: 0,
    };
    ui.fake()
        .speak_older_protocol(cost, &dir.path().join("never"));
    ui.fake().restart();
    ui.wait_until("the refusal", move |_, cx, app| {
        matches!(
            app.machine_status(&here, cx),
            Some(MachineStatus::OlderDaemon { .. } | MachineStatus::OlderRho { .. })
        )
    });
    app_ends.unbounded_send(Ok(())).expect("the install");
    ui.wait_until("the countdown", |window, _, _| {
        is_visible(window, "updates-not-now")
    });
}

/// A beta installed, but not restarted into, goes too: a switch compares
/// with what is on disk, not with what still runs.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_beta_not_restarted_into_switches_back() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let running = env!("CARGO_PKG_VERSION");
    let local = daemon("3.46.0", UpdateMethod::Script, "3.46.0");
    local.answer_updates(FakeUpdate::default());
    let (mut ui, app_ends) = open("switch-put-off", dir.path(), local, &[], Some(running));
    app_update(&mut ui, |update, cx| {
        update.offer_switch(newer(APP_BETA), ReleaseChannel::Beta);
        update.install(cx);
    });
    app_ends.unbounded_send(Ok(())).expect("the beta");
    ui.wait_until("the beta installed", |_, cx, _| {
        cx.global::<Settings>().releases == ReleaseChannel::Beta
    });
    show_about(&mut ui);
    ask(&mut ui, "Stable");
    ui.click("switch-confirm");
    app_ends.unbounded_send(Ok(())).expect("Stable");
    ui.wait_until("Stable on disk", |_, cx, _| {
        cx.global::<Settings>().releases == ReleaseChannel::Stable
    });
    assert_eq!(offered(&mut ui).as_deref(), Some(running));
}

/// Once rho-ui follows Stable, a beta is no longer on offer, and a check
/// that was under way puts none back.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_beta_on_offer_goes_with_the_choice() {
    // A beta build stays on the beta until Stable is installed.
    if env!("CARGO_PKG_VERSION").contains('-') {
        return;
    }
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let local = daemon("3.46.0", UpdateMethod::Script, "3.46.0");
    local.answer_updates(FakeUpdate::default());
    let (mut ui, _app_ends) = open("switch-offer", dir.path(), local, &[], None);
    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| settings.releases = ReleaseChannel::Beta);
    });
    let found = |update: &mut AppUpdate, cx: &mut gpui_kit::Context<'_, AppUpdate>| {
        update.checked(ReleaseChannel::Beta, Ok(Some(newer(APP_BETA))), cx);
    };
    app_update(&mut ui, found);
    assert_eq!(offered(&mut ui).as_deref(), Some(APP_BETA));
    show_about(&mut ui);
    ask(&mut ui, "Stable");
    ui.click("switch-confirm");
    ui.wait_until("the choice", |_, cx, _| {
        cx.global::<Settings>().releases == ReleaseChannel::Stable
    });
    assert_eq!(offered(&mut ui), None);
    app_update(&mut ui, found);
    assert_eq!(offered(&mut ui), None, "a late check");
}

/// Goes past a dialog's entrance or exit.
fn pass_transition(ui: &mut Harness) {
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
}

/// Writes a fake rho 3.2.0 at `rho` whose checks find a beta once a file
/// `go` is next to it, and each add a line to `checks` there.
fn write_rho_with_a_beta_out(rho: &Path) {
    write_program(
        rho,
        r#"#!/bin/sh
dir=$(dirname "$0")
[ "$1" = --version ] && { echo rho 3.2.0; exit; }
echo >> "$dir/checks"
while [ ! -e "$dir/go" ]; do sleep 0.01; done
echo '{"current":"3.2.0","latest":"4.0.0-beta.1","update_available":true,"method":"script","command":"rho update","needs_terminal":false}'
"#,
    );
}

/// Opening Updates asks for news: rho-ui and the machine's Rho are checked
/// then, once however often it opens meanwhile. A run that ended before
/// neither stands in for the answer nor lends it its versions, and what is
/// known stays, in the same room, while another check is under way, and
/// after one that failed.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn opening_updates_checks_then_and_shows_what_is_new() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let rho = super::updates::write_updatable_rho(dir.path());
    let daemon = super::updates::daemon_with(FakeUpdate::installs("3.2.0", &[]));
    let machines = Machines {
        rho: Some(rho.clone()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("updates-check", daemon.target(), Some(daemon), machines);
    let (finds, checks) = mpsc::unbounded();
    let release = FakeRelease::new(mpsc::unbounded().1);
    release.checks.replace(Some(checks));
    let checked = Rc::clone(&release.checked);
    app_update(&mut ui, |update, cx| update.pretend_release(release, cx));
    let row = UpdateItem::Rho(MachineId::local());
    let wait_for_row = |ui: &mut Harness, state: RowState| {
        let row = row.clone();
        ui.wait_until(&format!("{state:?}"), move |_, cx, app| {
            row_state(app, &row, cx) == Some(state.clone())
        });
    };
    wait_for_row(&mut ui, RowState::Available);
    open_updates(&mut ui);
    finds.unbounded_send(Ok(None)).expect("the first check");
    ui.wait_until("the first checks' end", |window, _, _| {
        !is_visible(window, "updates-checking")
    });
    ui.click("updates-update");
    wait_for_row(&mut ui, RowState::Done);
    close_dialogs(&mut ui);
    ui.cx.advance_clock(Duration::from_mins(5));
    ui.frame();

    // Since then a beta of each came out, which the checks find once told.
    write_rho_with_a_beta_out(&rho);
    ui.fake()
        .answer_update_checks(FakeCheck::Latest("4.0.0-beta.1".to_owned()));
    let before = checked.get();
    show_about(&mut ui);
    for _ in 0..2 {
        ui.click("about-updates");
        ui.wait_until("the dialog", |window, _, _| {
            is_visible(window, "updates-dialog")
        });
        pass_transition(&mut ui);
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            let updates = app.read(cx).updates().read(cx);
            assert_eq!(updates.rows(cx), [], "nothing of the run before");
            assert!(updates.checking(cx));
        });
        shots(&mut ui, "checking");
        ui.click("updates-close");
        pass_transition(&mut ui);
    }
    ui.click("about-updates");
    std::fs::write(dir.path().join("go"), "").expect("the gate");
    wait_for_row(&mut ui, RowState::Available);
    assert_eq!(checked.get(), before + 1, "one check, however often asked");
    let runs = std::fs::read_to_string(dir.path().join("checks")).expect("the checks");
    assert_eq!(runs.lines().count(), 1, "and one of Rho");
    finds
        .unbounded_send(Ok(Some(newer(APP_BETA))))
        .expect("the check under way");
    ui.wait_until("both on offer", |window, _, _| {
        is_visible(window, "update-check-app")
            && is_visible(window, "update-check-local")
            && !is_visible(window, "updates-checking")
    });
    pass_transition(&mut ui);
    let app = ui.app.clone();
    let versions = ui.cx.update(|cx| {
        let rows = app.read(cx).updates().read(cx).rows(cx);
        let rho = rows.into_iter().find(|found| found.item == row);
        rho.map(|rho| (rho.from, rho.to))
    });
    assert_eq!(
        versions,
        Some((Some("3.2.0".into()), Some("4.0.0-beta.1".into())))
    );
    shots(&mut ui, "offer");
    let size = ui.bounds_of("updates-dialog").size;

    write_program(
        &rho,
        "#!/bin/sh\n[ \"$1\" = --version ] && echo rho 3.2.0 || { echo 'Error: refused' >&2; exit 1; }\n",
    );
    ui.click("updates-later");
    pass_transition(&mut ui);
    ui.click("about-updates");
    ui.wait_until("what is known, while it checks", |window, _, _| {
        is_visible(window, "update-check-app")
            && is_visible(window, "update-check-local")
            && is_visible(window, "updates-checking")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "checking-again");
    assert_eq!(ui.bounds_of("updates-dialog").size, size);
    ui.wait_until("the failed check of Rho", |_, cx, app| {
        !app.installs().read(cx).checking(&MachineId::local())
    });
    wait_for_row(&mut ui, RowState::Available);
}

/// A machine without Rho gets one of the releases rho-ui follows: on the
/// beta, the Rho that the installer put there, which has only Stable,
/// switches itself before rho-ui connects.
#[cfg(unix)]
#[test]
fn an_install_gets_the_releases_rho_ui_follows() {
    use rho_ui_core::fake_sshd::FakeSshd;

    for releases in [ReleaseChannel::Stable, ReleaseChannel::Beta] {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let home = dir.path().join("home");
        std::fs::create_dir_all(home.join("bin")).expect("a bin folder");
        let remote = FakeDaemon::start(Script::default());
        write_program(
            &home.join("release"),
            &format!(
                r#"#!/bin/sh
case "$*" in
  --version) echo 'rho 3.46.0' ;;
  'daemon status --json') printf '{{"pid": 7, "socket": "%s"}}\n' '{}' ;;
  'update --check --json') echo '{{"current":"3.46.0","latest":"3.46.0","update_available":false,"command":null,"needs_terminal":false}}' ;;
  'update --help') echo '      --beta' ;;
  update*) echo "$*" >> "$HOME/updates" ;;
esac
"#,
                remote.socket().display()
            ),
        );
        // What fetches rho's install script.
        write_program(
            &home.join("bin/curl"),
            r#"#!/bin/sh
echo 'mkdir -p "$HOME/.local/bin" && cp "$HOME/release" "$HOME/.local/bin/rho"'
"#,
        );
        let sshd = FakeSshd::start(&home);
        let mut settings = Settings::default();
        settings.machines = vec![RemoteMachine::new("box")];
        settings.releases = releases;
        let rho = dir.path().join("rho");
        write_fake_rho(&rho, "false");
        let local = FakeDaemon::start(Script::default());
        let mut ui = Harness::open_with(
            "install-follows",
            local.target(),
            Some(local),
            Machines {
                settings,
                remote_ssh: vec![("box".to_owned(), sshd.target())],
                rho: Some(rho),
                ..Machines::default()
            },
        );
        ui.wait_until("box without Rho", |window, _, _| {
            is_usable(window, "install-rho-box")
        });
        ui.click("install-rho-box");
        connected(&mut ui, &MachineId::remote("box"));
        let ran = std::fs::read_to_string(home.join("updates")).ok();
        // A beta build follows the beta, whatever is chosen.
        let beta = ui.cx.update(|cx| crate::updates::followed(cx)) == ReleaseChannel::Beta;
        let updates = beta.then_some("update --beta\n");
        assert_eq!(ran.as_deref(), updates, "{releases:?}");
    }
}

/// Adding a machine whose Stable Rho is too old for a rho-ui on the beta:
/// Update there goes to the beta, which connects. A Rho from before the
/// beta updates within Stable first.
#[cfg(unix)]
#[test]
fn adding_a_machine_on_stable_updates_it_to_the_beta() {
    use rho_ui_core::{fake_daemon::refused_start, fake_sshd::FakeSshd};

    for (knows_beta, runs) in [
        (true, "update --beta\n"),
        (false, "update\nupdate --beta\n"),
    ] {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let home = dir.path().join("home");
        let bin = home.join(".local/bin");
        std::fs::create_dir_all(&bin).expect("~/.local/bin");
        if knows_beta {
            std::fs::write(home.join("knows"), "").expect("its version");
        }
        let remote = FakeDaemon::start(Script::default());
        let cost = RestartCost {
            in_progress: 0,
            clients: 0,
        };
        write_program(
            &bin.join("rho"),
            &format!(
                r#"#!/bin/sh
case "$*" in
  'daemon start --json')
    [ -e "$HOME/beta" ] && exit
    echo '{}'
    exit 1 ;;
  'daemon status --json')
    [ -e "$HOME/beta" ] || exit 1
    printf '{{"pid": 7, "socket": "%s"}}\n' '{}' ;;
  'update --help') [ ! -e "$HOME/knows" ] || echo '      --beta' ;;
  update) echo "$*" >> "$HOME/updates"; touch "$HOME/knows" ;;
  'update --beta')
    [ -e "$HOME/knows" ] || exit 2
    echo "$*" >> "$HOME/updates"
    touch "$HOME/beta" ;;
esac
"#,
                refused_start(cost),
                remote.socket().display()
            ),
        );
        let sshd = FakeSshd::start(&home);
        let mut settings = Settings::default();
        settings.releases = ReleaseChannel::Beta;
        // Has rho-ui manage each machine's rho.
        let rho = dir.path().join("rho");
        write_fake_rho(&rho, "false");
        let local = FakeDaemon::start(Script::default());
        let mut ui = Harness::open_with(
            "add-stable",
            local.target(),
            Some(local),
            Machines {
                settings,
                remote_ssh: vec![("box".to_owned(), sshd.target())],
                rho: Some(rho),
                ..Machines::default()
            },
        );
        open_settings(&mut ui);
        open_settings_page(&mut ui, "Machines");
        super::machines::open_add_machine(&mut ui);
        super::bridge::paste_into(&mut ui, "new-machine-host", "box");
        ui.click("add-machine");
        ui.wait_until("the restart offered", |window, _, _| {
            is_usable(window, "restart-before-add")
        });
        ui.click("restart-before-add");
        pass_transition(&mut ui);
        click_label(&mut ui, "Restart");
        pass_transition(&mut ui);
        ui.wait_until("the update offered", |window, _, _| {
            is_usable(window, "add-machine") && window.find("add-machine").label() == Some("Update")
        });
        ui.click("add-machine");
        ui.wait_until("box added", |_, cx, _| {
            cx.global::<Settings>().machine("box").is_some()
        });
        let ran = std::fs::read_to_string(home.join("updates")).expect("the updates");
        assert_eq!(ran, runs);
    }
}
