//! Settings → Machines in a page, for the machines its `rho-ui serve`
//! reaches over their bridges: a real server in this process, whose
//! keychain is in memory, and a fake bridge to a fake daemon.

use rho_ui_core::{fake_bridge::FakeBridge, KeychainError, LocalNetwork};

use super::add_setup::leave_setup;
use super::bridge::{choose_reach, kept_address, paste_into, paste_over, wait_connected};
use super::machines::{open_add_machine, show_machine_list};
use super::narrow_window::is_in_settings;
use super::*;
use crate::serve::in_process::InProcess;

const TOKEN: &str = "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// As tall as the mockups, so the shots compare.
const WIDE: (f32, f32) = (1200., 1500.);

struct Rig {
    ui: Harness,
    server: InProcess,
    bridge: FakeBridge,
    remote: FakeDaemon,
}

/// The page on its Add machine form for a pairing code.
fn open(name: &'static str) -> Rig {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script {
        host: HostMethods::Served,
        ..Script::default()
    });
    let server = InProcess::start();
    let mut ui = Harness::open_with(
        name,
        local.target(),
        Some(local),
        Machines {
            server: Some(server.target.clone()),
            window: Some(size(px(WIDE.0), px(WIDE.1))),
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    show_machine_list(&mut ui);
    open_add_machine(&mut ui);
    choose_reach(&mut ui, "Pairing code");
    Rig {
        ui,
        server,
        bridge: FakeBridge::start(remote.socket(), TOKEN),
        remote,
    }
}

impl Rig {
    fn code(&self) -> String {
        let address = self.bridge.address();
        self.bridge.pairing_code(address.as_str(), "devbox")
    }

    /// Waits until the server's settings are as `ready` says, then shows
    /// them, as the page does when it hears of them.
    fn hear(&mut self, what: &str, ready: impl Fn(&str) -> bool) {
        let server = &self.server;
        self.ui.wait_until(what, |_, _, _| ready(&server.text()));
        let text = server.text();
        self.ui.cx.update(|cx| Settings::take_linked(&text, cx));
    }

    /// The ID of the one machine the server lists.
    fn listed(&self) -> String {
        let machines = crate::settings::machines(&self.server.text());
        let [machine] = machines.as_slice() else {
            panic!("one machine: {machines:?}");
        };
        machine.id.as_str().to_owned()
    }

    /// Shoots `step` in each theme, and on a phone.
    fn shots(&mut self, step: &str) {
        super::shots(&mut self.ui, step);
        scale_window(&mut self.ui, 100, (390., 844.));
        self.ui.shot(&format!("{step}-phone"));
        scale_window(&mut self.ui, 100, WIDE);
    }

    fn wait_note(&mut self, id: &str, says: &str) {
        let id = SharedString::from(id.to_owned());
        self.ui.wait_until(says, |window, _, _| {
            let note = window.try_find(id.clone());
            note.is_some_and(|note| note.label() == Some(says))
        });
    }
}

/// The element `control` of machine `id`.
fn of(control: &str, id: &str) -> &'static str {
    format!("{control}-{id}").leak()
}

/// A page adds a machine by its code, uses it, takes a new code for it and
/// removes it, as the desktop app does. Each thing that stops it says so
/// where the desktop app would, and names the server's keychain. The page
/// has the machine's address from its server.
#[test]
fn a_page_adds_uses_renews_and_removes_a_linked_machine() {
    let mut rig = open("page-linked");
    let whole = FakeBridge::pairing(rig.bridge.address().as_str(), TOKEN, "devbox");
    for no_code in [whole.as_str(), TOKEN] {
        paste_into(&mut rig.ui, "new-machine-paste", no_code);
        rig.wait_note(
            "new-machine-note",
            "Not a one-time pairing code. Run rho machines pair for one.",
        );
    }

    // The box still has the keyboard.
    let code = rig.code();
    paste_over(&mut rig.ui, &code);
    rig.ui.wait_until("the code read", |window, _, _| {
        !is_visible(window, "new-machine-note")
    });
    rig.shots("form");
    rig.server.keychain.fail_with(Some(KeychainError::Locked));
    rig.ui.click("add-machine");
    let server = rig.ui.cx.update(|cx| crate::machines::local_label(cx));
    rig.wait_note(
        "new-machine-note",
        &format!("The keychain on {server} is locked."),
    );
    rig.shots("locked");
    rig.server.keychain.fail_with(None);
    rig.ui.click("add-machine");
    rig.hear("the server lists it", |text| text.contains(".bridge = "));
    let id = rig.listed();
    leave_setup(&mut rig.ui);
    wait_connected(&mut rig.ui, &id);
    let address = rig.bridge.address().to_string();
    assert_eq!(kept_address(&mut rig.ui, &id), address);
    rig.shots("added");
    rig.ui.act(|window, _| {
        let right = |id: &'static str| window.find(id).bounds().right();
        let column = right(of("machine-address", &id));
        assert!(right(of("machine-token-replace", &id)) <= column);
    });

    // A new code moves it, as it is the same machine that answers there.
    let moved = FakeBridge::start(rig.remote.socket(), TOKEN);
    let field = of("machine-token", &id);
    rig.ui.click(of("machine-token-replace", &id));
    let expired = moved.pairing_code(moved.address().as_str(), "devbox");
    moved.expire_codes();
    paste_into(&mut rig.ui, field, &expired);
    rig.ui.click(of("machine-token-save", &id));
    rig.wait_note(&format!("machine-token-note-{id}"), "Pairing code expired");
    let code = moved.pairing_code(moved.address().as_str(), "devbox");
    paste_into(&mut rig.ui, field, &code);
    rig.ui.click(of("machine-token-save", &id));
    let address = moved.address().to_string();
    rig.hear("the server moves it", |text| text.contains(&address));
    drop(std::mem::replace(&mut rig.bridge, moved));
    wait_connected(&mut rig.ui, &id);
    assert_eq!(kept_address(&mut rig.ui, &id), address);

    // The machine never says whose the key is, so its server waits to end it.
    let account = MachineId::remote(&id).token_account(&rig.bridge.address());
    rig.bridge.swallow("rho/device/list");
    let remove = of("remove-machine", &id);
    rig.ui.click(remove);
    rig.ui.click("confirm-ok");
    rig.ui.wait_until("it is being removed", |window, _, _| {
        window.find(remove).label() == Some("Removing devbox…")
    });
    rig.shots("removing");
    let away = FakeBridge::start(rig.remote.socket(), TOKEN);
    drop(std::mem::replace(&mut rig.bridge, away));
    rig.hear("the server forgets it", |text| {
        text == crate::settings::EMPTY
    });
    let row = SharedString::from(format!("machine-row-{id}"));
    rig.ui.wait_until("the machine gone", |window, _, _| {
        !is_visible(window, row.clone())
    });
    assert_eq!(rig.server.keychain.token(&account), Ok(None));
    let title = "devbox still accepts its token";
    rig.ui.wait_until(title, |window, _, _| {
        window.try_find_by_label(title).is_some()
    });
    rig.ui.act(|window, _| {
        let elsewhere = "devbox was removed elsewhere";
        assert!(window.try_find_by_label(elsewhere).is_none());
    });
    rig.ui.cx.advance_clock(Duration::from_secs(1));
    rig.shots("key-stays");
}

/// A key crosses a private network over `ws://` only once the person
/// trusts that network: as they add a machine, before its code is spent, and
/// again where the machine is on another network later.
#[test]
fn a_page_trusts_a_network_before_a_key_crosses_it() {
    let network = |text| LocalNetwork::parse(text).expect("a network");
    let home = network("192.168.1.0/24 via 02:00:00:00:00:01");
    let cafe = network("192.168.1.0/24 via 02:00:00:00:00:02");
    let unencrypted = "ws:// is unencrypted on this network.";
    let mut rig = open("page-linked-trust");
    rig.bridge.stand_on(home.clone());
    let code = rig.code();
    paste_into(&mut rig.ui, "new-machine-paste", &code);
    rig.ui.click("add-machine");
    rig.wait_note("new-machine-note", unencrypted);
    assert!(rig.bridge.paired().is_empty(), "the code isn't spent");
    rig.shots("asks");
    rig.ui.click("new-machine-trust");
    rig.hear("the server trusts it", |text| {
        text.contains(&home.to_string())
    });
    let id = rig.listed();
    leave_setup(&mut rig.ui);
    wait_connected(&mut rig.ui, &id);

    let moved = FakeBridge::start(rig.remote.socket(), TOKEN);
    moved.stand_on(cafe.clone());
    let account = MachineId::remote(&id).token_account(&moved.address());
    (rig.server.keychain.keep_token(&account, TOKEN)).expect("a memory keychain");
    let there = moved.address().to_string();
    let text = rig.server.text();
    let text = text.replace(rig.bridge.address().as_str(), &there);
    std::fs::write(&rig.server.settings, text).expect("the server's settings");
    rig.hear("the machine moved", |text| text.contains(&there));
    rig.wait_note(&format!("machine-address-note-{id}"), unencrypted);
    assert_eq!(moved.connections(), 0, "no key went there");
    rig.shots("moved");
    // Where a write puts its text before it renames it into place.
    let blocked = rig.server.settings.with_extension("tmp");
    std::fs::create_dir(&blocked).expect("a folder in the way");
    rig.ui.click(of("machine-trust", &id));
    let server = rig.ui.cx.update(|cx| crate::machines::local_label(cx));
    rig.wait_note(
        &format!("machine-trust-note-{id}"),
        &format!("Couldn't save it on {server}."),
    );
    rig.wait_note(&format!("machine-address-note-{id}"), unencrypted);
    rig.shots("unsaved");
    std::fs::remove_dir(&blocked).expect("nothing in the way");
    rig.ui.click(of("machine-trust", &id));
    rig.hear("the server trusts that too", |text| {
        text.contains(&cafe.to_string())
    });
    wait_connected(&mut rig.ui, &id);
    assert!(rig.server.text().contains(&home.to_string()));
}

/// Where the server's keychain fails, the page says so by the server's name,
/// at length within the dialog.
#[test]
fn a_failing_keychain_is_said_to_be_the_servers() {
    let mut rig = open("page-linked-keychain");
    let why = format!("zbus error: {}", "it is not what it was, ".repeat(8));
    (rig.server.keychain).fail_with(Some(KeychainError::Failed(why.clone())));
    let line = format!("machine.box.bridge = {}\n", rig.bridge.address());
    std::fs::write(&rig.server.settings, line).expect("the server's settings");
    rig.hear("the machine listed", |text| text.contains("machine.box"));
    rig.ui.click("machine-inspector-close");
    rig.ui.click("machine-row-box");
    let server = rig.ui.cx.update(|cx| crate::machines::local_label(cx));
    let says = format!("The keychain on {server} failed: {why}");
    rig.wait_note("machine-token-note-box", &says);
    rig.shots("failed");
    rig.ui.act(|window, _| {
        assert!(is_in_settings(window, "machine-token-note-box"));
        let alert = window.find("machine-unreached-box");
        let alert = alert.label().expect("why it isn't reached");
        assert!(alert.contains(&says), "{alert}");
    });
}
