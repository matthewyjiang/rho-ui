//! The Updates entry and dialog (`updates.rs`): rho-ui's own update and
//! each machine's Rho installed as one run, rho-ui restarting into its own
//! last, and a failure kept to its row; this machine's Rho updated through
//! its daemon. Each machine's rho is a fake: a POSIX sh script, or on
//! Windows, where only the tests whose fake rho [`write_updatable_rho`]
//! writes run, a batch file. Where a test's fake rho stands for `rho
//! update`, its daemon is from before rho 3.11 ([`older_daemon`]), which
//! can't update rho, so rho-ui runs that.

use futures::channel::mpsc::{self, UnboundedSender};

use std::{cell::Cell, rc::Rc};

use rho_ui_core::fake_daemon::{ConfiguredMethods, FakeCheck, FakeUpdate};

use crate::{
    app_update::FakeRelease,
    updates::{Hold, RESTART_COUNTDOWN},
};

use super::*;

/// Offers rho-ui 0.9.0 in `ui`, needing Rho `needs_rho`, as a release
/// build's check finds it. The returned sender says how each install of it
/// ends; the count is of the restarts into it.
pub(super) fn offer_app_update(
    ui: &mut Harness,
    needs_rho: Option<&str>,
) -> (UnboundedSender<Result<(), SharedString>>, Rc<Cell<usize>>) {
    let (outcomes, ends) = mpsc::unbounded();
    let release = FakeRelease::new(ends);
    let restarts = Rc::clone(&release.restarts);
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let app_update = app.read(cx).updates().read(cx).app_update().clone();
        app_update.update(cx, |app_update, cx| {
            app_update.pretend("0.9.0", needs_rho, release, cx);
        });
    });
    (outcomes, restarts)
}

/// The Updates entry takes its room from the list over it, whose shelves
/// stay whole above it though nothing else has the window drawn again.
#[test]
fn the_shelves_make_room_for_the_updates_entry() {
    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open(
        "updates-shelves",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.wait_until("the settled shelf", |window, _, _| {
        is_visible(window, "toggle-settled")
    });
    ui.settle();
    let alone = ui.bounds_of("toggle-settled");
    // No `frame` from here on: it draws whether or not the app asked to.
    let _offer = offer_app_update(&mut ui, None);
    let (shelf, entry) = (
        ui.bounds_of("toggle-settled"),
        ui.bounds_of("updates-entry"),
    );
    assert!(
        alone.bottom() > entry.top(),
        "the entry takes the shelf's place: {alone:?}, {entry:?}"
    );
    assert!(
        shelf.bottom() <= entry.top(),
        "the shelf is above the entry: {shelf:?}, {entry:?}"
    );
}

/// A fake daemon from before rho 3.11, which can't update rho.
pub(super) fn older_daemon() -> FakeDaemon {
    FakeDaemon::start(Script {
        host: HostMethods::Missing,
        ..Script::default()
    })
}

/// Writes a fake rho 3.1.0 in `dir` that offers 3.2.0 as `rho update`
/// installs it, as rho on Windows from 3.10 does too, until it updated,
/// and fails to while a file `fail` sits next to it. Returns the program.
pub(super) fn write_updatable_rho(dir: &Path) -> PathBuf {
    let rho = dir.join(if cfg!(windows) { "rho.cmd" } else { "rho" });
    if cfg!(windows) {
        let script = [
            "@echo off",
            "set \"dir=%~dp0\"",
            "if \"%1\"==\"--version\" goto version",
            "if \"%1\"==\"update\" goto update",
            "exit /b 0",
            ":version",
            "echo rho 3.1.0",
            "exit /b 0",
            ":update",
            "if \"%2\"==\"--check\" goto check",
            "if exist \"%dir%fail\" goto fail",
            "type nul > \"%dir%updated\"",
            "exit /b 0",
            ":fail",
            ">&2 echo downloading rho 3.2.0",
            ">&2 echo curl: (22) The requested URL returned error: 503",
            "exit /b 1",
            ":check",
            "set \"a=true\"",
            "if exist \"%dir%updated\" set \"a=false\"",
            "echo {\"current\":\"3.1.0\",\"latest\":\"3.2.0\",\"update_available\":%a%,\"method\":\"script\",\"command\":\"rho update\",\"needs_terminal\":false}",
            "exit /b 0",
        ];
        std::fs::write(&rho, script.join("\r\n")).expect("the fake rho");
        return rho;
    }
    write_program(
        &rho,
        r#"#!/bin/sh
dir=$(dirname "$0")
case $1 in
  --version) echo "rho 3.1.0" ;;
  update)
    if [ "$2" = --check ]; then
      if [ -e "$dir/updated" ]; then a=false; else a=true; fi
      printf '{"current":"3.1.0","latest":"3.2.0","update_available":%s,"method":"script","command":"rho update","needs_terminal":false}\n' "$a"
    elif [ -e "$dir/fail" ]; then
      echo "downloading rho 3.2.0" >&2
      echo "curl: (22) The requested URL returned error: 503" >&2
      exit 1
    else
      touch "$dir/updated"
    fi ;;
esac
"#,
    );
    rho
}

/// rho-ui and the Rho on two machines update as one run: one entry and
/// one dialog list them, and leaving one out says so in its row. Each Rho
/// restarts under rho-ui while it installs, which connects again by
/// itself; once every install ended, rho-ui counts down and restarts into
/// its own update.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn updates_install_together_and_rho_ui_restarts_last() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let rho = dir.path().join("rho");
    write_gated_rho(&rho);
    let local = older_daemon();
    let remote = older_daemon();
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let machines = Machines {
        settings,
        remote_sockets: vec![("box".to_owned(), remote_socket)],
        rho: Some(rho),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("updates", local.target(), Some(local), machines);
    let (installs, restarts) = offer_app_update(&mut ui, None);
    ui.wait_until("three updates out", |window, cx, app| {
        is_visible(window, "updates-entry")
            && entry(app, cx) == Some(UpdatesEntry::Available { count: 3 })
    });
    ui.shot("available");
    open_updates(&mut ui);
    ui.shot("choosing");
    ui.click("update-check-box");
    ui.wait_until("box left out", |_, cx, app| {
        app.updates()
            .read(cx)
            .left_out(&UpdateItem::Rho(MachineId::remote("box")))
    });
    ui.shot("left-out");
    ui.click("update-check-box");

    ui.click("updates-update");
    wait_for_file(&mut ui, &dir.path().join("updating"), "rho update to start");
    ui.wait_until("all three installing", |_, cx, app| {
        entry(app, cx)
            == Some(UpdatesEntry::Updating {
                at: 1,
                of: 3,
                on: "Rho UI".into(),
            })
    });
    ui.shot("installing");
    ui.click("updates-hide");
    close_dialogs(&mut ui);
    ui.shot("footer-installing");

    // Each Rho restarts into its update while `rho update` waits for it.
    let hellos = (ui.fake().hellos(), remote.hellos());
    ui.fake().restart();
    remote.restart();
    ui.wait_for_daemon("local back", |daemon| daemon.hellos() == hellos.0 + 1);
    ui.poll(
        WAIT,
        "box back",
        |ui| {
            ui.frame();
            remote.hellos() == hellos.1 + 1
        },
        Harness::labels_seen,
    );
    ui.wait_until("both back, with nothing to retry", |window, cx, app| {
        [MachineId::local(), MachineId::remote("box")]
            .iter()
            .all(|machine| {
                matches!(
                    app.machine_status(machine, cx),
                    Some(MachineStatus::Ready { .. })
                )
            })
            && !is_visible(window, "retry-local")
            && !is_visible(window, "retry-box")
    });
    std::fs::write(dir.path().join("go"), "").expect("the gate");
    installs.unbounded_send(Ok(())).expect("the install waits");
    ui.wait_until("the countdown", |window, cx, app| {
        is_visible(window, "updates-entry")
            && matches!(entry(app, cx), Some(UpdatesEntry::Restarting { .. }))
    });
    assert_eq!(restarts.get(), 0, "not before the countdown");
    open_updates(&mut ui);
    ui.shot("countdown");
    ui.cx.advance_clock(RESTART_COUNTDOWN);
    ui.frame();
    assert_eq!(restarts.get(), 1, "rho-ui restarted into its update, last");
}

/// A Rho whose update fails says so in its row, with what it said behind
/// Details, and stops rho-ui's own restart; Retry updates that Rho
/// alone. Not now puts off the restart, which the footer then offers.
#[test]
fn a_failed_update_stays_in_its_row_and_tries_again_alone() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let rho = write_updatable_rho(dir.path());
    std::fs::write(dir.path().join("fail"), "").expect("the failure");
    let daemon = older_daemon();
    let machines = Machines {
        rho: Some(rho),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("update-failed", daemon.target(), Some(daemon), machines);
    let (installs, restarts) = offer_app_update(&mut ui, None);
    ui.wait_until("two updates out", |_, cx, app| {
        entry(app, cx) == Some(UpdatesEntry::Available { count: 2 })
    });
    open_updates(&mut ui);
    ui.click("updates-update");
    installs.unbounded_send(Ok(())).expect("the install waits");
    let row = UpdateItem::Rho(MachineId::local());
    ui.wait_until("Rho's update failed", move |window, cx, app| {
        matches!(row_state(app, &row, cx), Some(RowState::Failed { .. }))
            && is_visible(window, "update-retry-local")
    });
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let updates = app.read(cx).updates().read(cx);
        assert_eq!(updates.seconds_left(cx), None, "no restart over a failure");
        assert_eq!(
            updates.entry(cx),
            Some(UpdatesEntry::NeedYou {
                count: 1,
                machines: true,
                one: "Rho on local".into(),
            })
        );
    });
    ui.shot("failed");
    ui.click("update-details-local");
    ui.wait_until("what rho said", |window, _, _| {
        is_visible(window, "update-said-local")
    });
    ui.shot("details");

    std::fs::remove_file(dir.path().join("fail")).expect("the failure");
    ui.click("update-retry-local");
    ui.wait_until("the countdown, once it worked", |window, _, _| {
        is_visible(window, "updates-not-now")
    });
    ui.click("updates-not-now");
    close_dialogs(&mut ui);
    ui.wait_until("the restart put off", |window, cx, app| {
        is_visible(window, "updates-entry") && entry(app, cx) == Some(UpdatesEntry::RestartToFinish)
    });
    ui.shot("restart-to-finish");
    open_updates(&mut ui);
    ui.shot("installed");
    ui.click("updates-restart-app");
    ui.frame();
    assert_eq!(restarts.get(), 1, "restarted on request");
}

/// rho-ui updated alone, with a Rho left out, and its restart put off:
/// the dialog, back on choosing for that Rho, still restarts rho-ui.
#[test]
fn a_put_off_restart_stays_in_reach_beside_a_left_out_rho() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let rho = write_updatable_rho(dir.path());
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        rho: Some(rho),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("update-left-out", daemon.target(), Some(daemon), machines);
    let (installs, restarts) = offer_app_update(&mut ui, None);
    ui.wait_until("two updates out", |_, cx, app| {
        entry(app, cx) == Some(UpdatesEntry::Available { count: 2 })
    });
    open_updates(&mut ui);
    ui.click("update-check-local");
    ui.click("updates-update");
    installs.unbounded_send(Ok(())).expect("the install waits");
    ui.wait_until("the countdown", |window, _, _| {
        is_visible(window, "updates-not-now")
    });
    ui.click("updates-not-now");
    ui.wait_until(
        "rho-ui to restart, beside the Rho left out",
        |window, cx, app| {
            entry(app, cx) == Some(UpdatesEntry::RestartToFinish)
                && is_visible(window, "update-check-local")
                && is_visible(window, "updates-restart-app")
        },
    );
    ui.shot("left-out-restart");
    ui.click("updates-restart-app");
    ui.frame();
    assert_eq!(restarts.get(), 1, "restarted on request");
}

/// rho-ui's update and each Rho older than the one it needs go together:
/// leaving that Rho out says what it costs, in its row, and a need no Rho
/// out meets yet is said in rho-ui's row.
#[test]
fn a_rho_older_than_rho_ui_needs_goes_with_it() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let rho = write_updatable_rho(dir.path());
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        rho: Some(rho),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("update-together", daemon.target(), Some(daemon), machines);
    offer_app_update(&mut ui, Some("3.2.0"));
    ui.wait_until("two updates out", |_, cx, app| {
        entry(app, cx) == Some(UpdatesEntry::Available { count: 2 })
    });
    open_updates(&mut ui);
    ui.wait_until("the Rho on local with rho-ui", |window, cx, app| {
        let updates = app.updates().read(cx);
        let together = updates.together(&updates.rows(cx), cx);
        is_visible(window, "updates-together")
            && together.is_some_and(|together| {
                together.includes(&UpdateItem::Rho(MachineId::local()))
                    && together.rho.len() == 1
                    && together.short.is_empty()
            })
    });
    ui.shot("together");
    ui.click("update-check-local");
    ui.wait_until("what leaving it out costs", |window, cx, app| {
        app.updates()
            .read(cx)
            .left_out(&UpdateItem::Rho(MachineId::local()))
            && is_visible(window, "update-need-local")
    });
    ui.shot("left-out");

    offer_app_update(&mut ui, Some("3.3.0"));
    ui.wait_until("a Rho that isn't out yet", |window, cx, app| {
        let updates = app.updates().read(cx);
        let together = updates.together(&updates.rows(cx), cx);
        is_visible(window, "update-need-app")
            && together.is_some_and(|together| together.short == [MachineId::local()])
    });
    ui.shot("short");
}

/// What `rho update --check` says on a Scoop install, which `rho update`
/// can't update: it runs from Scoop's folder, and Scoop skips an app while
/// a program runs from it.
const SCOOP_COMMAND: &str = "scoop update; scoop update rho";

/// Writes a fake rho 3.1.0 in `dir`, installed with Scoop: its check finds
/// 3.2.0, which it says needs a terminal ([`SCOOP_COMMAND`]); `rho update`
/// leaves a file `updated` beside it. Returns the program.
fn write_scoop_rho(dir: &Path) -> PathBuf {
    let rho = dir.join("rho");
    let check = format!(
        r#"{{"current":"3.1.0","latest":"3.2.0","update_available":true,"method":"scoop","command":"{SCOOP_COMMAND}","needs_terminal":true}}"#
    );
    write_program(
        &rho,
        &format!(
            r#"#!/bin/sh
dir=$(dirname "$0")
case $1 in
  --version) echo "rho 3.1.0" ;;
  update)
    if [ "$2" = --check ]; then
      echo '{check}'
    else
      touch "$dir/updated"
    fi ;;
esac
"#
        ),
    );
    rho
}

/// Opens rho-ui on a fake daemon that finds Rho 3.2.0 out, which it
/// installs unattended, and updates as `update` says, with this machine's
/// Rho a Scoop install ([`write_scoop_rho`]) in `dir`. Waits for the
/// Updates entry.
fn open_on_scoop(name: &'static str, dir: &Path, update: FakeUpdate) -> Harness {
    let rho = write_scoop_rho(dir);
    let daemon = FakeDaemon::start(Script::default());
    daemon.answer_update_checks(FakeCheck::Latest("3.2.0".to_owned()));
    daemon.answer_updates(update);
    let machines = Machines {
        rho: Some(rho),
        ..Machines::default()
    };
    let mut ui = Harness::open_with(name, daemon.target(), Some(daemon), machines);
    ui.wait_until("the update offer", |window, _, _| {
        is_visible(window, "updates-entry")
    });
    ui
}

/// This machine's Rho updates through its daemon, which installs
/// unattended what `rho update` can't, as on Scoop: the daemon's check
/// makes the offer Update rather than a command, the daemon runs the
/// update, whose newest line shows in its row, and rho-ui connects to the
/// daemon it restarts into. `rho update` never runs.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn this_machines_rho_updates_through_its_daemon() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let update = FakeUpdate::installs("3.2.0", &["Installing rho 3.2.0"]);
    let mut ui = open_on_scoop("update-local-daemon", dir.path(), update);
    let local = MachineId::local();
    let row = UpdateItem::Rho(local.clone());
    open_updates(&mut ui);
    ui.wait_until("Update, not a command", move |window, cx, app| {
        matches!(row_state(app, &row, cx), Some(RowState::Available))
            && !is_visible(window, "copy-rho-update-local")
    });
    ui.shot("offered");
    let restarts = ui.fake().restarts();
    ui.fake().hold(Answers::Updates);
    ui.click("updates-update");
    ui.wait_until("the updater's line", |window, _, _| {
        window
            .try_find("update-progress-local")
            .is_some_and(|line| line.label() == Some("Installing rho 3.2.0"))
    });
    ui.shot("updating");
    ui.fake().release(Answers::Updates);
    ui.wait_for_daemon("the daemon's update, and its restart", |daemon| {
        daemon.updates() == 1 && daemon.restarts() == restarts + 1
    });
    connected(&mut ui, &local);
    ui.wait_until("nothing more to update", |_, cx, app| {
        app.rho_offer(&MachineId::local(), cx).is_none()
    });
    assert!(!dir.path().join("updated").exists(), "rho update never ran");
    ui.shot("updated");
}

/// A busy daemon that ran the update waits for its tasks before it
/// restarts, which the row says at once: the daemon's status doesn't know
/// yet when the update ends.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_busy_daemon_that_updated_rho_waits_to_restart() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let update = FakeUpdate::installs_when_idle("3.2.0", 2);
    let mut ui = open_on_scoop("update-busy-daemon", dir.path(), update);
    let row = UpdateItem::Rho(MachineId::local());
    open_updates(&mut ui);
    let offered = row.clone();
    ui.wait_until("Update", move |_, cx, app| {
        matches!(row_state(app, &offered, cx), Some(RowState::Available))
    });
    ui.click("updates-update");
    let waiting = row.clone();
    ui.wait_until("it waits for 2 tasks", move |_, cx, app| {
        matches!(
            row_state(app, &waiting, cx),
            Some(RowState::Waits { tasks: 2 })
        )
    });
    let says = |ui: &mut Harness, words: &str| {
        ui.act(|window, _| {
            let state = window.find("update-state-local");
            assert_eq!(state.label(), Some(words));
        });
    };
    says(&mut ui, "Restarts when 2 tasks end");
    ui.shot("waits");

    // Its status knows by the time rho-ui asks again.
    ui.fake().replace_program("3.2.0", 1);
    ui.cx.advance_clock(Duration::from_secs(3));
    ui.wait_until("it waits for 1 task", move |_, cx, app| {
        matches!(row_state(app, &row, cx), Some(RowState::Waits { tasks: 1 }))
    });
    says(&mut ui, "Restarts when 1 task ends");
}

/// An update of Rho from Settings, which is no part of the run that updates
/// rho-ui, holds rho-ui's restart until Rho is installed, not until its
/// daemon's tasks end.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn the_restart_waits_for_rho_updated_from_settings() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let update = FakeUpdate::installs_when_idle("3.2.0", 2);
    let mut ui = open_on_scoop("update-holds-rho", dir.path(), update);
    ui.fake().hold(Answers::Updates);
    let (installs, restarts) = offer_app_update(&mut ui, None);
    open_updates(&mut ui);
    ui.wait_until("Rho's update out", |window, _, _| {
        is_visible(window, "update-check-local")
    });
    ui.click("update-check-local");
    ui.click("updates-update");
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let installs = app.read(cx).installs().clone();
        // As the Machines page's Update does.
        installs.update(cx, |installs, cx| installs.update(&MachineId::local(), cx));
    });
    installs.unbounded_send(Ok(())).expect("the install waits");
    ui.wait_until("the restart waiting", |_, cx, app| {
        entry(app, cx) == Some(UpdatesEntry::Held(Hold::Rho))
    });
    ui.cx.advance_clock(RESTART_COUNTDOWN * 2);
    ui.frame();
    assert_eq!(restarts.get(), 0);
    ui.shot("waiting");

    ui.fake().release(Answers::Updates);
    ui.poll(
        WAIT,
        "the countdown once Rho is installed",
        |ui| {
            ui.cx.advance_clock(Duration::from_secs(1));
            ui.frame();
            let app = ui.app.clone();
            ui.cx.update(|cx| {
                matches!(
                    entry(app.read(cx), cx),
                    Some(UpdatesEntry::Restarting { .. })
                )
            })
        },
        Harness::labels_seen,
    );
}

/// Update… beside a message that Rho there is too old opens the Updates
/// dialog on that machine: its row first, and back in the run it was left
/// out of, which then updates it.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_message_that_rho_is_too_old_opens_its_update() {
    const UPDATE: &str = "configured-too-old-update";
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let daemon = FakeDaemon::start(Script {
        configured: ConfiguredMethods::Unserved,
        ..Script::default()
    });
    daemon.answer_update_checks(FakeCheck::Latest("3.2.0".to_owned()));
    daemon.answer_updates(FakeUpdate::installs("3.2.0", &[]));
    let machines = Machines {
        rho: Some(write_scoop_rho(dir.path())),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("update-rho", daemon.target(), Some(daemon), machines);
    let _installs = offer_app_update(&mut ui, None);
    let local = UpdateItem::Rho(MachineId::local());
    ui.wait_until("both updates out", |_, cx, app| {
        entry(app, cx) == Some(UpdatesEntry::Available { count: 2 })
    });
    open_updates(&mut ui);
    ui.click("update-check-local");
    ui.click("updates-later");
    close_dialogs(&mut ui);

    open_settings(&mut ui);
    open_settings_page(&mut ui, "Tools");
    ui.wait_until("Update…", |window, _, _| is_usable(window, UPDATE));
    ui.shot("message");
    ui.click(UPDATE);
    ui.wait_until("the Updates dialog", |window, _, _| {
        is_visible(window, "updates-dialog")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
    ui.shot("dialog");
    ui.act(|window, _| {
        assert_eq!(
            window.find("update-check-local").checked(),
            Some(true),
            "back in the run"
        );
    });
    let (rho, rho_ui) = (
        ui.bounds_of("update-row-local"),
        ui.bounds_of("update-row-app"),
    );
    assert!(rho.top() < rho_ui.top(), "the machine asked about is first");

    ui.click("updates-update");
    ui.wait_for_daemon("its update", |daemon| daemon.updates() == 1);
    ui.wait_until("its row gone from what is out", move |_, cx, app| {
        row_state(app, &local, cx) != Some(RowState::Available)
    });
    ui.wait_until("nothing more to do beside the message", |window, _, _| {
        is_visible(window, "configured-too-old") && !is_visible(window, UPDATE)
    });
}

/// A machine whose Rho is too old to connect, where `rho update` can't
/// update it, shows the command that does, not `rho update`.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_machine_too_old_to_connect_shows_the_command_that_updates_it() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let daemon = FakeDaemon::start(Script::default());
    let cost = RestartCost {
        in_progress: 0,
        clients: 0,
    };
    daemon.speak_older_protocol(cost, &dir.path().join("never"));
    let machines = Machines {
        rho: Some(write_scoop_rho(dir.path())),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("update-too-old", daemon.target(), Some(daemon), machines);
    ui.wait_until("the older daemon", |window, _, _| {
        is_visible(window, "updates-entry")
    });
    open_updates(&mut ui);
    ui.click("update-restart-older-local");
    click_label(&mut ui, "Restart");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the installed Rho found older too", |_, cx, app| {
        app.machine_status(&MachineId::local(), cx)
            == Some(MachineStatus::OlderRho { needs_beta: false })
    });
    close_dialogs(&mut ui);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Advanced");
    ui.wait_until("the command", |window, _, _| {
        is_visible(window, "copy-rho-update-local")
    });
    ui.shot("command");
    ui.click("copy-rho-update-local");
    let copied = (ui.cx).update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(SCOOP_COMMAND));
}

/// An update this machine's daemon finds it can't run unattended, as while
/// a program runs from Scoop's folder, shows the command that installs it
/// in a terminal; `rho update` doesn't run in its place.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn an_update_this_machines_daemon_cant_run_shows_its_command() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let update = FakeUpdate::needs_terminal("3.2.0", SCOOP_COMMAND);
    let mut ui = open_on_scoop("update-local-terminal", dir.path(), update);
    open_updates(&mut ui);
    ui.click("updates-update");
    let row = UpdateItem::Rho(MachineId::local());
    ui.wait_until("the command to run", move |window, cx, app| {
        matches!(
            row_state(app, &row, cx),
            Some(RowState::InTerminal { command }) if command == SCOOP_COMMAND
        ) && is_visible(window, "copy-rho-update-local")
    });
    assert_eq!(ui.fake().updates(), 1, "the daemon was asked");
    assert!(!dir.path().join("updated").exists(), "rho update never ran");
    ui.shot("in-terminal");
}

/// A remote daemon that refused the Rho installed there for its older
/// protocol, as `rho daemon start --json` reports a busy one, is offered a
/// restart that asks first, saying what it costs, as this machine's is. The
/// restart runs `rho daemon restart` there over ssh, and rho-ui connects to
/// the daemon it starts.
#[cfg(unix)]
#[test]
fn a_busy_older_daemon_over_ssh_restarts_once_confirmed() {
    use rho_ui_core::{fake_daemon::refused_start, fake_sshd::FakeSshd};

    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let bin = home.join(".local/bin");
    std::fs::create_dir_all(&bin).expect("~/.local/bin");
    let daemon = FakeDaemon::start(Script::default());
    let cost = RestartCost {
        in_progress: 2,
        clients: 1,
    };
    // Refuses until `rho daemon restart` has run, then starts the daemon.
    write_program(
        &bin.join("rho"),
        &format!(
            r#"#!/bin/sh
dir=$(dirname "$0")
case "$*" in
  'daemon start --json')
    [ -e "$dir/restarted" ] && exit 0
    echo '{}'
    echo 'Error: the daemon is older and in use' >&2
    exit 1 ;;
  'daemon restart') touch "$dir/restarted" ;;
  'daemon status --json') printf '{{"pid": 7, "socket": "%s"}}\n' '{}' ;;
esac
"#,
            refused_start(cost),
            daemon.socket().display()
        ),
    );
    let sshd = FakeSshd::start(&home);
    let there = MachineId::remote("box");
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    // Has rho-ui manage each machine's rho: box's own, over ssh.
    let rho = dir.path().join("rho");
    write_fake_rho(&rho, "false");
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "older-remote",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_ssh: vec![("box".to_owned(), sshd.target())],
            rho: Some(rho),
            ..Machines::default()
        },
    );
    let refused = there.clone();
    ui.wait_until("box's older daemon", move |window, cx, app| {
        is_visible(window, "updates-entry")
            && app.machine_status(&refused, cx)
                == Some(MachineStatus::OlderDaemon { cost: Some(cost) })
    });
    open_updates(&mut ui);
    ui.wait_until("the restart offered", |window, _, _| {
        is_visible(window, "update-restart-older-box")
    });
    ui.shot("offer");
    ui.click("update-restart-older-box");
    shot_dialog(&mut ui, "Restart", "confirm");
    click_label(&mut ui, "Restart");
    ui.wait_until("box connected after the restart", move |_, cx, app| {
        matches!(
            app.machine_status(&there, cx),
            Some(MachineStatus::Ready { .. })
        )
    });
    assert!(
        bin.join("restarted").exists(),
        "rho daemon restart ran there"
    );
}

/// The countdown to rho-ui's restart waits while a message is held for a
/// turn to end, which the restart would leave unsent, then counts afresh.
#[test]
fn the_restart_waits_for_a_held_message() {
    let daemon = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    daemon.steer_with_text_alone();
    let mut ui = Harness::open(
        "update-held",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.wait_until("the job", |window, _, _| {
        is_visible(window, "session-local-tui-1")
    });
    ui.click("session-local-tui-1");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.paste(pasted_png(4, 3, [40, 40, 200, 255]));
    ui.wait_until("the image", |window, _, _| {
        composer_attachments(window).len() == 1
    });
    ui.send("look at this");
    ui.wait_until("it held", |window, _, _| is_visible(window, "unread-0"));

    let (installs, restarts) = offer_app_update(&mut ui, None);
    ui.wait_until("the update out", |_, cx, app| {
        matches!(entry(app, cx), Some(UpdatesEntry::Available { .. }))
    });
    open_updates(&mut ui);
    ui.click("updates-update");
    installs.unbounded_send(Ok(())).expect("the install waits");
    let waits = UpdatesEntry::Held(Hold::Message);
    ui.wait_until("the restart waiting", |_, cx, app| {
        entry(app, cx).as_ref() == Some(&waits)
    });
    ui.cx.advance_clock(RESTART_COUNTDOWN * 2);
    ui.frame();
    assert_eq!(restarts.get(), 0, "it waits however long");
    shots(&mut ui, "waiting");

    ui.fake().finish(TUI_SESSION);
    ui.poll(
        WAIT,
        "the countdown once the message went",
        |ui| {
            ui.settle();
            let app = ui.app.clone();
            ui.cx.update(|cx| {
                matches!(
                    entry(app.read(cx), cx),
                    Some(UpdatesEntry::Restarting { .. })
                )
            })
        },
        Harness::labels_seen,
    );
    assert_eq!(restarts.get(), 0, "it counts from the start");
    ui.cx.advance_clock(RESTART_COUNTDOWN);
    ui.frame();
    assert_eq!(restarts.get(), 1);
}
