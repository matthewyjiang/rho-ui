//! A page's link to its own server's machine, which it tries until the
//! daemon there answers. Unix only, as `rho-ui serve` is.

#![cfg(unix)]

use super::*;
use crate::{app::RESTART_RETRY, serve::in_process::InProcess};
use rho_ui_core::{REDIAL_WAIT, RESTART_DEADLINE};

/// The server's machine, whose `rho` a test has find no daemon.
struct ServerMachine {
    server: InProcess,
    dir: tempfile::TempDir,
}

impl ServerMachine {
    /// One whose `rho` names `fake`'s socket, and finds the daemon again
    /// once it started it.
    fn start(fake: &FakeDaemon) -> Self {
        let dir = tempfile::tempdir().expect("a folder");
        rho_ui_core::fake_daemon::write_program(
            &dir.path().join("rho"),
            &format!(
                r#"#!/bin/sh
dir=$(dirname "$0")
echo "$2" >>"$dir/ran"
case "$*" in
  'daemon start'*) rm -f "$dir/down" ;;
  'daemon status --json')
    if mv "$dir/hold" "$dir/held" 2>/dev/null; then
      while [ -e "$dir/held" ]; do sleep 0.01; done
    fi
    if [ -e "$dir/down" ]; then
      echo lost >>"$dir/ran"
      [ -e "$dir/mute" ] || echo 'Error: rho daemon is not running' >&2
      exit 1
    fi
    socket={}
    ! rm "$dir/hang-up" 2>/dev/null || socket=$dir/hangs-up.sock
    printf '{{"pid": 7, "socket": "%s"}}\n' "$socket" ;;
esac
"#,
                fake.socket().display()
            ),
        );
        Self {
            server: InProcess::start(),
            dir,
        }
    }

    fn target(&self) -> DaemonTarget {
        let rho = self.dir.path().join("rho").display().to_string();
        DaemonTarget::Server(self.server.target.clone().with_rho(rho))
    }

    /// Has its `rho` find no daemon, until it starts one.
    fn lose_daemon(&self) {
        std::fs::write(self.dir.path().join("down"), "").expect("a mark");
    }

    /// Has its `rho` find no daemon without saying that none runs.
    fn mute_daemon(&self) {
        std::fs::write(self.dir.path().join("mute"), "").expect("a mark");
    }

    fn find_daemon(&self) {
        std::fs::remove_file(self.dir.path().join("down")).expect("the mark");
    }

    /// Has the next try reach a daemon that hangs up on it, which the thread
    /// waits for.
    fn hang_up_once(&self) -> std::thread::JoinHandle<()> {
        let socket = self.dir.path().join("hangs-up.sock");
        let daemon = std::os::unix::net::UnixListener::bind(socket).expect("a socket");
        std::fs::write(self.dir.path().join("hang-up"), "").expect("a mark");
        std::thread::spawn(move || drop(daemon.accept().expect("the try")))
    }

    /// Ends the daemon's connections, and has its `rho` not answer the
    /// first try after, until [`Self::let_go`].
    fn hold_first_try(&self, ui: &mut Harness) {
        std::fs::write(self.dir.path().join("hold"), "").expect("a mark");
        ui.fake().crash();
        let held = self.dir.path().join("held");
        ui.wait_until("a try that waits", |_, _, _| held.exists());
    }

    fn let_go(&self) {
        std::fs::remove_file(self.dir.path().join("held")).expect("the mark");
    }

    /// How often `rho daemon` ran there with `command`, or, for "lost",
    /// found no daemon.
    fn ran(&self, command: &str) -> usize {
        let ran = std::fs::read_to_string(self.dir.path().join("ran")).unwrap_or_default();
        ran.lines().filter(|ran| *ran == command).count()
    }

    /// Moves the clock on until `rho` was asked for its daemon `times` more.
    /// Each has the whole wait: it starts a few programs, slow on a busy
    /// machine.
    fn wait_for_tries(&self, times: usize, ui: &mut Harness) {
        let before = self.ran("status");
        for tries in 1..=times {
            advance_until(ui, REDIAL_WAIT, "another try", |_| {
                self.ran("status") >= before + tries
            });
        }
    }
}

/// The app as a page of a server, with session "old" open.
fn open_page(name: &'static str) -> (ServerMachine, Harness) {
    let fake = FakeDaemon::start(Script::default());
    keep(&fake, &["old"]);
    let machine = ServerMachine::start(&fake);
    let mut ui = Harness::open(name, machine.target(), Some(fake), Projects::default());
    ui.wait_until("the session", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("the replayed history", |session| !session.is_replaying());
    (machine, ui)
}

fn status(ui: &mut Harness) -> Option<MachineStatus> {
    let app = ui.app.clone();
    ui.cx
        .update(|cx| app.read(cx).machine_status(&MachineId::local(), cx))
}

/// Has the page come back from behind another tab.
fn come_back(ui: &mut Harness) {
    let app = ui.app.clone();
    ui.act(|window, cx| app.update(cx, |app, cx| app.try_now(window, cx)));
}

/// Has the page come back until it is connected, the clock standing: one
/// return leaves a try that just began to finish.
fn come_back_connected(ui: &mut Harness) {
    ui.poll(
        WAIT,
        "connected again",
        |ui| {
            come_back(ui);
            is_connected(ui)
        },
        Harness::labels_seen,
    );
}

/// Moves the clock on until the page shows `id`, which it may say only once
/// the machine has been away for a while.
fn advance_until_visible(ui: &mut Harness, id: &'static str) {
    advance_until(ui, REDIAL_WAIT, id, |ui| {
        let mut shows = false;
        ui.act(|window, _| shows = is_visible(window, id));
        shows
    });
}

fn is_connected(ui: &mut Harness) -> bool {
    let mut waits = false;
    ui.act(|window, _| waits = is_visible(window, "link-notice"));
    !waits && matches!(status(ui), Some(MachineStatus::Ready { .. }))
}

/// A page whose daemon went goes on trying, though each try says nothing
/// answers there, and its session carries on once one does, with what was
/// typed. The tries start no daemon. Coming back to the page tries without
/// waiting for the next one's time, and Reconnect starts the daemon.
#[test]
fn a_page_tries_its_server_until_the_daemon_answers() {
    let (machine, mut ui) = open_page("server-link");
    ui.type_in("half a thought");
    let starts = machine.ran("start");

    machine.lose_daemon();
    ui.fake().crash();
    machine.wait_for_tries(2, &mut ui);
    advance_until_visible(&mut ui, "link-notice");
    assert_eq!(status(&mut ui), Some(MachineStatus::Connecting));
    let label = ui.label("link-notice").unwrap_or_default();
    assert!(label.starts_with("Rho isn't running on "), "{label}");
    assert!(label.ends_with(": Reconnect starts it."), "{label}");
    ui.shot("trying");
    // It says so for no other failure than that.
    machine.mute_daemon();
    advance_until(&mut ui, REDIAL_WAIT, "it is only offline", |ui| {
        let label = ui.label("link-notice").unwrap_or_default();
        label.contains(" has been offline for ")
    });
    machine.find_daemon();
    come_back_connected(&mut ui);
    ui.poll(
        WAIT,
        "following again",
        |ui| ui.fake().attaches("old") == 2,
        Harness::labels_seen,
    );
    assert_eq!(ui.composer_text(), "half a thought");
    assert_eq!(machine.ran("start"), starts, "no try started a daemon");

    machine.lose_daemon();
    ui.fake().crash();
    machine.wait_for_tries(2, &mut ui);
    advance_until_visible(&mut ui, "link-reconnect");
    ui.click("link-reconnect");
    ui.poll(
        WAIT,
        "the daemon started",
        is_connected,
        Harness::labels_seen,
    );
    assert_eq!(machine.ran("start"), starts + 1);
    assert_eq!(ui.composer_text(), "half a thought");
}

/// A try cut off in its handshake, as by a tunnel that drops one connection,
/// is followed by another.
#[test]
fn a_try_cut_off_in_its_handshake_is_followed_by_another() {
    let (machine, mut ui) = open_page("server-link-hang-up");
    let hung_up = machine.hang_up_once();
    ui.fake().crash();
    advance_until(&mut ui, REDIAL_WAIT, "the hang-up", |_| {
        hung_up.is_finished()
    });
    hung_up.join().expect("it hung up on one");
    advance_until(&mut ui, REDIAL_WAIT, "following again", |ui| {
        ui.fake().attaches("old") == 2
    });
}

/// Coming back to the page while a try waits, as on a link that died in a
/// laptop's sleep or on a slow server, begins another beside it, and the
/// first of them to get through is the one.
#[test]
fn coming_back_tries_beside_a_try_that_waits() {
    let (machine, mut ui) = open_page("server-link-beside");
    machine.hold_first_try(&mut ui);
    ui.cx.advance_clock(REDIAL_WAIT);
    come_back(&mut ui);
    ui.poll(WAIT, "the later", is_connected, Harness::labels_seen);
    machine.let_go();

    machine.hold_first_try(&mut ui);
    machine.lose_daemon();
    ui.cx.advance_clock(REDIAL_WAIT);
    come_back(&mut ui);
    ui.wait_until("another try", |_, _, _| machine.ran("lost") == 1);
    machine.find_daemon();
    machine.let_go();
    ui.poll(WAIT, "the first", is_connected, Harness::labels_seen);
}

/// A daemon that takes longer to restart than rho-ui waits before it says
/// so is followed again once it answers, all the same.
#[test]
fn a_daemon_that_comes_back_late_is_followed_again() {
    let (machine, mut ui) = open_page("server-link-late");
    let starts = machine.ran("start");
    machine.lose_daemon();
    ui.fake().restart();
    ui.wait_until("the restart", |window, _, _| {
        is_visible(window, "link-notice")
    });
    ui.cx.advance_clock(RESTART_DEADLINE);
    advance_until(&mut ui, RESTART_RETRY, "it isn't back", |ui| {
        matches!(status(ui), Some(MachineStatus::NotBack(_)))
    });
    machine.wait_for_tries(2, &mut ui);
    machine.find_daemon();
    advance_until(&mut ui, REDIAL_WAIT, "following again", |ui| {
        ui.fake().attaches("old") == 2
    });
    assert_eq!(machine.ran("start"), starts, "nothing started another");
}

/// A page that opened with its server out of reach, which it tries less and
/// less often, connects as soon as the user comes back to it. That doesn't
/// start a daemon the user stopped.
#[test]
fn coming_back_to_the_page_tries_at_once() {
    let fake = FakeDaemon::start(Script::default());
    let machine = ServerMachine::start(&fake);
    machine.server.cut_off();
    let mut ui = Harness::open(
        "server-link-back",
        machine.target(),
        Some(fake),
        Projects::default(),
    );
    ui.wait_until("out of reach", |_, cx, app| {
        let status = app.machine_status(&MachineId::local(), cx);
        matches!(status, Some(MachineStatus::Offline(_)))
    });
    let turned_away = machine.server.turned_away();
    advance_until(&mut ui, REDIAL_WAIT, "another try", |_| {
        machine.server.turned_away() > turned_away
    });
    machine.server.reconnect();
    come_back_connected(&mut ui);

    let hellos = ui.fake().hellos();
    ui.fake().stop();
    ui.wait_until("the stop", |_, cx, app| {
        app.machine_status(&MachineId::local(), cx) == Some(MachineStatus::Stopped)
    });
    come_back(&mut ui);
    ui.cx.advance_clock(RESTART_DEADLINE);
    ui.frame();
    assert_eq!(status(&mut ui), Some(MachineStatus::Stopped));
    assert_eq!(ui.fake().hellos(), hellos, "it stays stopped");
}

/// A code's key that stays on a machine is said on the page, though what was
/// pasted it in has closed before the server answers.
#[test]
fn a_page_says_that_a_key_stays_though_its_form_closed() {
    use crate::machines::PageServer;
    use rho_ui_core::{fake_bridge::FakeBridge, fake_daemon::MeshMethods, server::wire::LinkedAsk};

    const TOKEN: &str =
        "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
    let server = InProcess::start();
    let devbox = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    // Its Rho can't say whose a key is.
    let other = FakeDaemon::start(Script::default());
    let devbox = FakeBridge::set_up(&devbox, TOKEN);
    let other = FakeBridge::start(other.socket(), TOKEN);
    let code = |bridge: &FakeBridge, name| bridge.pairing_code(bridge.address().as_str(), name);
    let add = LinkedAsk::Add {
        pairing: code(&devbox, "devbox"),
        trust: None,
    };
    let added = gpui_kit::block_on(server.target.ask_linked(add)).expect("the code adds it");

    let mut ui = Harness::start("page-key-stays", Script::default());
    ui.cx.update(|cx| {
        PageServer::note(&DaemonTarget::Server(server.target.clone()), cx);
        let renew = LinkedAsk::Renew {
            id: added.id,
            pairing: code(&other, "other"),
            trust: None,
        };
        drop(PageServer::ask(renew, cx).expect("a page's server"));
    });
    ui.wait_until("that the key stays", |window, _, _| {
        window
            .try_find("notice-words")
            .is_some_and(|words| words.label() == Some("other still accepts its token"))
    });
}
