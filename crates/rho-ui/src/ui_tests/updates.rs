//! The Updates entry and dialog (`updates.rs`): rho-ui's own update and
//! each machine's Rho installed as one run, rho-ui restarting into its own
//! last, and a failure kept to its row. Each machine's rho is a fake: a
//! POSIX sh script, or on Windows, where only the tests whose fake rho
//! [`write_updatable_rho`] writes run, a batch file.

use futures::channel::mpsc::{self, UnboundedSender};

use std::{cell::Cell, rc::Rc};

use crate::{app_update::FakeRelease, updates::RESTART_COUNTDOWN};

use super::*;

/// Offers rho-ui 0.9.0 in `ui`, needing Rho `needs_rho`, as a release
/// build's check finds it. The returned sender says how each install of it
/// ends; the count is of the restarts into it.
fn offer_app_update(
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

/// Writes a fake rho 3.1.0 in `dir` that offers 3.2.0 as `rho update`
/// installs it, as rho on Windows from 3.10 does too, until it updated,
/// and fails to while a file `fail` sits next to it. Returns the program.
fn write_updatable_rho(dir: &Path) -> PathBuf {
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
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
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
                on: "rho-ui".into(),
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
/// Details, and stops rho-ui's own restart; Try again updates that Rho
/// alone. Not now puts off the restart, which the footer then offers.
#[test]
fn a_failed_update_stays_in_its_row_and_tries_again_alone() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let rho = write_updatable_rho(dir.path());
    std::fs::write(dir.path().join("fail"), "").expect("the failure");
    let daemon = FakeDaemon::start(Script::default());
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
