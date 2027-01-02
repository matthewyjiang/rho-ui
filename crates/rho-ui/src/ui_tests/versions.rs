//! What rho-ui says of a daemon that is another build than its own, by the
//! Rho it says it runs (`machines/fit.rs`).

use super::*;
use crate::machines::{fit, Fit};
use rho_ui_core::fake_daemon::FakeCheck;

/// A Rho older than any rho-ui from now on needs.
const OLDER: &str = "3.29.0";

/// The next minor version of the Rho rho-ui needs.
fn newer() -> String {
    let needed = fit::needed();
    format!("{}.{}.0", needed.major, needed.minor + 1)
}

/// What the fake `rho update --check` says.
#[derive(Clone, Copy)]
enum Check {
    /// The Rho installed is the newest.
    UpToDate,
    /// This Rho is out.
    Out(&'static str),
    /// GitHub refuses it, until the test's folder has a file "answers":
    /// then this Rho is out.
    Refused(&'static str),
    /// It is from before `--check`, as clap refuses an unknown option.
    Unserved,
}

/// Opens the app on a daemon of another build that runs Rho `running`,
/// where Rho `installed` is installed and its check says `check`.
fn open(name: &'static str, dir: &Path, running: &str, installed: &str, check: Check) -> Harness {
    let (latest, available, exit) = match check {
        Check::UpToDate => (installed, false, 0),
        Check::Out(latest) => (latest, true, 0),
        Check::Refused(latest) => (latest, true, 1),
        Check::Unserved => ("", false, 2),
    };
    let rho = dir.join("rho");
    write_program(
        &rho,
        &format!(
            r#"#!/bin/sh
case $1 in
  --version) echo "rho {installed}" ;;
  update)
    if [ {exit} != 0 ] && [ ! -e {answers} ]; then
      echo "Error: could not check the latest rho release: HTTP status client error (403 Forbidden) for url (https://api.github.com/)" >&2
      exit {exit}
    fi
    echo '{{"current":"{installed}","latest":"{latest}","update_available":{available},"method":"script","command":"rho update","needs_terminal":false}}' ;;
esac
"#,
            answers = dir.join("answers").display(),
        ),
    );
    let daemon = FakeDaemon::start(Script::default());
    daemon.run_version(running);
    if let Check::Out(latest) | Check::Refused(latest) = check {
        daemon.answer_update_checks(FakeCheck::Latest(latest.to_owned()));
    }
    daemon.run_another_build(RestartCost {
        in_progress: 0,
        clients: 0,
    });
    let machines = Machines {
        rho: Some(rho),
        ..Machines::default()
    };
    Harness::open_with(name, daemon.target(), Some(daemon), machines)
}

/// Shoots `step` in each theme, then in a window 390 px wide.
fn shoot(ui: &mut Harness, step: &str) {
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(ui, step);
    scale_window(ui, 100, (390., 844.));
    shots(ui, &format!("{step}-narrow"));
    scale_window(ui, 100, (1200., 800.));
}

/// Shoots `step`, in the sidebar's footer, as [`shoot`] does, with the
/// sidebar opened over the page where the window is narrow.
fn shoot_sidebar(ui: &mut Harness, step: &str) {
    shots(ui, step);
    scale_window(ui, 100, (390., 844.));
    ui.click("toggle-sidebar");
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(ui, &format!("{step}-narrow"));
    ui.click("toggle-sidebar");
    scale_window(ui, 100, (1200., 800.));
}

fn warns(window: &Window) -> bool {
    is_visible(window, "skew-local") || is_visible(window, "newer-local")
}

/// A newer Rho goes without a word. An older one is Updates' to tell, never
/// the sidebar's too: as an update that is out, else as a restart into the
/// Rho installed, or an update by hand.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn updates_alone_says_that_rho_is_behind() {
    let local = MachineId::local();
    let row = UpdateItem::Rho(local.clone());
    let needed = fit::needed().to_string();
    let dir = tempfile::tempdir().expect("a folder for the fake rho");

    let mut ui = open("newer", dir.path(), &newer(), &newer(), Check::UpToDate);
    connected(&mut ui, &local);
    ui.act(|window, _| assert!(!warns(window) && !is_visible(window, "updates-entry")));
    drop(ui);

    let restart = RowState::Behind {
        installed: Some(needed.clone().into()),
    };
    let by_hand = RowState::Behind { installed: None };
    for (step, installed, check, state) in [
        (
            "behind-out",
            OLDER,
            Check::Out("99.0.0"),
            RowState::Available,
        ),
        ("behind-by-hand", OLDER, Check::Unserved, by_hand),
        ("behind-restart", needed.as_str(), Check::UpToDate, restart),
    ] {
        let mut ui = open(step, dir.path(), OLDER, installed, check);
        ui.wait_until("Updates says so", |window, cx, app| {
            row_state(app, &row, cx).as_ref() == Some(&state) && is_visible(window, "updates-entry")
        });
        ui.act(|window, _| assert!(!warns(window), "{step}"));
        shoot_sidebar(&mut ui, "sidebar");
        open_updates(&mut ui);
        shoot(&mut ui, "dialog");
        match state {
            RowState::Behind { installed: Some(_) } => {
                ui.click("update-restart-behind-local");
                shot_dialog(&mut ui, "Restart", "confirm");
                click_label(&mut ui, "Restart");
                ui.wait_for_daemon("the restart", |daemon| daemon.restarts() == 1);
                ui.wait_until("nothing left to say", |_, cx, app| {
                    row_state(app, &row, cx).is_none()
                });
            }
            RowState::Behind { installed: None } => {
                ui.act(|window, _| assert!(is_visible(window, "behind-local-update")));
            }
            _ => {}
        }
        close_dialogs(&mut ui);
        open_settings(&mut ui);
        search_settings(&mut ui, "About");
        ui.wait_until("About", |window, _, _| {
            is_visible(window, "about-stop-local")
        });
        shoot(&mut ui, "about");
    }
}

/// A check for a newer Rho that failed says why in Updates, with Retry in
/// place of a command or an update that would fail as it did, whether or not
/// the Rho there is older than rho-ui needs. Once GitHub answers, Retry
/// brings the update.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_failed_check_says_why_and_retries() {
    let local = MachineId::local();
    let row = UpdateItem::Rho(local);
    let needed = fit::needed().to_string();
    for (step, version, state, place) in [
        (
            "check-failed-behind",
            OLDER,
            RowState::Behind { installed: None },
            "behind-local-update",
        ),
        (
            "check-failed",
            needed.as_str(),
            RowState::CheckFailed,
            "unchecked-local-update",
        ),
    ] {
        let dir = tempfile::tempdir().expect("a folder for the fake rho");
        let check = Check::Refused("99.0.0");
        let mut ui = open(step, dir.path(), version, version, check);
        ui.wait_until("the failed check", |_, cx, app| {
            row_state(app, &row, cx).as_ref() == Some(&state)
        });
        // The footer says nothing of a failed check alone; About does.
        open_settings(&mut ui);
        search_settings(&mut ui, "About");
        shoot(&mut ui, "about");
        ui.click("about-updates");
        ui.wait_until("the Updates dialog", |window, _, _| {
            is_visible(window, "updates-dialog")
        });
        ui.act(|window, _| {
            assert!(is_visible(window, place), "{step}");
            assert!(!is_visible(window, "copy-rho-update-local"), "{step}");
        });
        shoot(&mut ui, "dialog");
        std::fs::write(dir.path().join("answers"), "").expect("GitHub answers");
        ui.click("retry-check-local");
        ui.wait_until("the update out", |_, cx, app| {
            row_state(app, &row, cx) == Some(RowState::Available)
        });
    }
}

/// A development build, whose version doesn't say which side is older,
/// warns until closed for good, and restarts into the Rho installed.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_development_build_warns_until_closed() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let installed = newer();
    let mut ui = open(
        "development",
        dir.path(),
        &fit::needed().to_string(),
        &installed,
        Check::UpToDate,
    );
    ui.wait_until("the warning, with a restart", |window, _, _| {
        is_visible(window, "skew-local") && is_visible(window, "restart-daemon-local")
    });
    shoot_sidebar(&mut ui, "warning");
    ui.click("skew-close-local");
    ui.wait_until("the warning hidden", |window, cx, _| {
        !is_visible(window, "skew-local") && !cx.global::<Settings>().warn_other_builds
    });
    open_settings(&mut ui);
    search_settings(&mut ui, "About");
    ui.wait_until("About", |window, _, _| {
        is_visible(window, "about-stop-local")
    });
    shoot(&mut ui, "about");
    ui.act(Window::close_all_dialogs);
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.warn_other_builds = true;
        settings.apply(cx);
    });
    ui.wait_until("the warning back", |window, _, _| {
        is_visible(window, "restart-daemon-local")
    });
    ui.click("restart-daemon-local");
    shot_dialog(&mut ui, "Restart", "confirm");
    click_label(&mut ui, "Restart");
    ui.wait_for_daemon("the restart in place", |daemon| daemon.restarts() == 1);
    ui.wait_until("back as rho-ui's build", |window, cx, app| {
        !warns(window)
            && matches!(
                app.machine_status(&MachineId::local(), cx),
                Some(MachineStatus::Ready { fit: Fit::Fits, .. })
            )
    });
}

/// A daemon's socket with a relay before it, which can send clients a line
/// the daemon never would.
#[cfg(unix)]
struct Relay {
    socket: PathBuf,
    clients: std::sync::Arc<std::sync::Mutex<Vec<std::os::unix::net::UnixStream>>>,
}

#[cfg(unix)]
impl Relay {
    fn before(daemon: &FakeDaemon, dir: &Path) -> Self {
        use std::io::{BufRead as _, BufReader, Write as _};
        use std::os::unix::net::{UnixListener, UnixStream};

        let DaemonTarget::Socket(behind) = daemon.target() else {
            panic!("a fake daemon listens on a socket");
        };
        let socket = dir.join("relay.sock");
        let listener = UnixListener::bind(&socket).expect("the relay's socket");
        let clients = std::sync::Arc::new(std::sync::Mutex::new(Vec::<UnixStream>::new()));
        let heard = std::sync::Arc::clone(&clients);
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let mut client = client.expect("a client");
                let mut up = UnixStream::connect(&behind).expect("the daemon");
                let down = BufReader::new(up.try_clone().expect("its other half"));
                let at = {
                    let mut clients = heard.lock().expect("the clients");
                    clients.push(client.try_clone().expect("its other half"));
                    clients.len() - 1
                };
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut client, &mut up);
                    let _ = up.shutdown(std::net::Shutdown::Both);
                });
                let heard = std::sync::Arc::clone(&heard);
                std::thread::spawn(move || {
                    // Whole lines, so one it adds never splits another.
                    for line in down.split(b'\n') {
                        let Ok(mut line) = line else { break };
                        line.push(b'\n');
                        let written = heard.lock().expect("the clients")[at].write_all(&line);
                        if written.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        Self { socket, clients }
    }

    /// Sends every client an event whose shape no Rho has yet.
    fn send_unreadable(&self) {
        use std::io::Write as _;
        for client in self.clients.lock().expect("the clients").iter_mut() {
            let _ = client.write_all(
                b"{\"jsonrpc\":\"2.0\",\"method\":\"rho/session/event\",\"params\":{}}\n",
            );
        }
    }
}

/// An event rho-ui can't read, as a newer Rho may send, ends the connection
/// with why, once, rather than as a crash: nothing goes on asking the
/// connection that ended.
#[cfg(unix)]
#[test]
fn an_unreadable_event_says_why_the_connection_ended() {
    let dir = tempfile::tempdir().expect("a folder for the relay");
    let daemon = FakeDaemon::start(Script::default());
    let relay = Relay::before(&daemon, dir.path());
    let target = DaemonTarget::Socket(relay.socket.clone());
    let mut ui = Harness::open_with("unreadable", target, Some(daemon), Machines::default());
    let local = MachineId::local();
    connected(&mut ui, &local);
    relay.send_unreadable();
    ui.wait_until("why it ended", |window, cx, app| {
        is_visible(window, "unreachable-local")
            && matches!(
                app.machine_status(&local, cx),
                Some(MachineStatus::Failed(crate::machines::Failure { why, .. })) if why != crate::app::EXITED
            )
    });
    shoot_sidebar(&mut ui, "ended");
    ui.cx.advance_clock(2 * crate::app::RELIST);
    ui.settle();
    ui.act(|window, _| {
        assert!(!is_visible(window, "sessions-error-local"));
        assert!(!is_visible(window, "jobs-error-local"));
    });
}
