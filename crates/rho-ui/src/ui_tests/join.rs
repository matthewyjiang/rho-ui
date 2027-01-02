//! Pairing with one machine adds the machines it is linked with
//! (`machines/joins.rs`, `settings_view/machines/join.rs`): each fake
//! daemon sits behind a fake bridge of its own, as rho 3.19's do, and the
//! machine paired with vouches for this app to each of the others, whose
//! codes this app redeems at their own bridges. A toast says what was
//! added.

use rho_ui_core::{
    fake_bridge::FakeBridge, fake_daemon::MeshMethods, AwayReason, LinkState, VouchSetting,
};

use super::bridge::{choose_reach, paste_into};
use super::machine_graph::WIDE;
use super::machine_links::{linking, two_hours_ago};
use super::machines::open_add_machine;
use super::*;
use crate::machines::Reach;

const TOKEN: &str = "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A fake machine named `name`, behind a bridge set up for it.
struct Bridged {
    fake: FakeDaemon,
    bridge: FakeBridge,
}

fn bridged(name: &str, mesh: MeshMethods) -> Bridged {
    let fake = FakeDaemon::start(Script {
        mesh,
        ..Script::default()
    });
    fake.name_machine(name);
    let bridge = FakeBridge::set_up(&fake, TOKEN);
    Bridged { fake, bridge }
}

/// What the join's row for `id`, a machine's id or a daemon's, says.
fn row_says(window: &Window, id: &str) -> Option<String> {
    window
        .try_find(SharedString::from(format!("join-row-{id}")))
        .and_then(|row| row.label().map(str::to_owned))
}

/// Scrolls the graph's view until the lowest of elements `ids` sits a rem
/// above the view's foot, as a person scrolls the details into sight.
pub(super) fn scroll_to_foot_of(ui: &mut Harness, ids: &[&str]) {
    let by = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            let view = window.find("machine-graph-view").bounds();
            let foot = ids
                .iter()
                .map(|id| {
                    window
                        .find(SharedString::from(id.to_string()))
                        .bounds()
                        .bottom()
                })
                .fold(view.top(), Pixels::max);
            view.bottom() - foot - px(16.)
        })
        .expect("window is open");
    let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), by));
    ui.act(|window, cx| window.scroll("machine-graph-view", delta, cx));
    ui.frame();
}

/// The bridge machine the settings list by `label`, and its address.
fn kept(ui: &mut Harness, label: &str) -> Option<(MachineId, String)> {
    ui.cx.update(|cx| {
        cx.global::<Settings>()
            .machines
            .iter()
            .find(|machine| machine.label == label)
            .and_then(|machine| match &machine.reach {
                Reach::Bridge { address, .. } => Some((machine.id(), address.as_str().to_owned())),
                Reach::Ssh { .. } => None,
            })
    })
}

/// The toast as the join ends counts only the machine it added, then
/// names those still coming; nas, blocked by policy, isn't.
fn first_open(ui: &mut Harness) {
    let (workstation_id, _) = kept(ui, "workstation").expect("workstation was added");
    let toast = SharedString::from(format!("join-added-{workstation_id}"));
    ui.wait_until("the toast", |window, _, _| {
        window.try_find(toast.clone()).is_some()
    });
    super::machine_links::to_graph(ui);
    ui.cx.advance_clock(Duration::from_millis(500));
    shots(ui, "first-open");
}

/// Pasting workstation's one-time pairing string offers to add the
/// machines it is linked with, checked. Once paired, workstation's details
/// show each: mac added, with a token of its own from its own bridge;
/// lab-gpu-1 asleep; vps on a Rho that takes no vouch; nas blocked.
/// The app adds lab-gpu-1 when it wakes and nas when it accepts vouches.
#[test]
fn pairing_with_one_machine_adds_the_others() {
    let local = FakeDaemon::start(linking());
    let workstation = bridged("workstation", MeshMethods::JoinOnce);
    let mac = bridged("mac", MeshMethods::JoinOnce);
    let lab = bridged("lab-gpu-1", MeshMethods::JoinOnce);
    let vps = bridged("vps", MeshMethods::Served);
    let nas = bridged("nas", MeshMethods::JoinOnce);
    for other in [&mac, &lab, &vps, &nas] {
        workstation.fake.link_with(&other.fake);
    }
    let asleep = LinkState::Asleep {
        since: two_hours_ago(),
        reason: AwayReason::Sleep,
    };
    workstation.fake.set_link(&lab.fake, &asleep, None);
    nas.fake.set_vouch_setting(VouchSetting::Refuse);
    let keychain = Keychain::memory();
    let mut settings = Settings::default();
    settings.local_label = "laptop".into();
    let mut ui = Harness::open_with(
        "join-pair",
        local.target(),
        None,
        Machines {
            settings,
            keychain: TestKeychain(keychain.clone()),
            window: Some(WIDE),
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    open_add_machine(&mut ui);
    choose_reach(&mut ui, "Pairing code");
    let at = workstation.bridge.address().to_string();
    let pairing = workstation.bridge.pairing_code(&at, "workstation");
    paste_into(&mut ui, "new-machine-paste", &pairing);
    ui.act(|window, _| {
        let also = window.find("new-machine-also-add");
        assert_eq!(also.checked(), Some(true));
    });
    shots(&mut ui, "pair");

    ui.click("add-machine");
    super::add_setup::leave_setup(&mut ui);
    let ids = [&mac, &lab, &vps, &nas].map(|machine| machine.fake.daemon_id().to_string());
    let [mac_id, lab_id, vps_id, nas_id] = ids.clone();
    ui.wait_until("each machine's outcome", move |window, _, _| {
        [&mac_id, &lab_id, &vps_id, &nas_id]
            .iter()
            .all(|id| row_says(window, id).is_some())
            && window
                .try_find(SharedString::from(format!("join-pair-{nas_id}")))
                .is_some()
    });
    first_open(&mut ui);
    let (mac_machine, mac_address) = kept(&mut ui, "mac").expect("mac joined the settings");
    assert_eq!(mac_address, mac.bridge.address().to_string());
    let token = keychain
        .token(&mac_machine.token_account(&mac.bridge.address()))
        .expect("a memory keychain");
    assert!(token.is_some_and(|token| token != TOKEN), "mac's own token");
    assert_eq!(mac.bridge.paired().len(), 1, "one redeem at mac's bridge");
    for (name, machine) in [("vps", &vps), ("nas", &nas), ("lab-gpu-1", &lab)] {
        assert!(kept(&mut ui, name).is_none(), "{name} isn't added");
        assert!(machine.bridge.paired().is_empty(), "{name} paired nothing");
    }
    show_progress(&mut ui, &ids);

    let online = LinkState::Online {
        since: two_hours_ago(),
        rtt_ms: Some(1),
    };
    workstation.fake.set_link(&lab.fake, &online, None);
    nas.fake.set_vouch_setting(VouchSetting::Accept);
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    let [_, lab_id, _, nas_id] = ids;
    ui.wait_until("lab-gpu-1 added as it wakes", move |window, _, _| {
        row_says(window, &lab_id).is_some_and(|row| row.ends_with("Added"))
    });
    assert!(
        kept(&mut ui, "lab-gpu-1").is_some(),
        "lab-gpu-1 joined the settings"
    );
    ui.wait_until("nas accepts workstation’s vouch", move |window, _, _| {
        row_says(window, &nas_id).is_some_and(|row| row.ends_with("Added"))
    });
    assert_eq!(nas.bridge.paired().len(), 1);
    drop((local, workstation, mac, lab, vps, nas));
}

fn show_progress(ui: &mut Harness, ids: &[String]) {
    let rows: Vec<String> = std::iter::once("workstation")
        .chain(ids.iter().map(String::as_str))
        .map(|id| format!("join-row-{id}"))
        .collect();
    scroll_to_foot_of(ui, &rows.iter().map(String::as_str).collect::<Vec<_>>());
    ui.settle();
    shots(ui, "progress");
}

/// Consent covers the named machines only. A new link while the question is
/// open must not get a key, even when the user selected Add all.
#[test]
fn a_linked_machine_not_in_rho_ui_needs_consent() {
    use crate::settings_view::{graph_element_id, GraphItem};
    let local = FakeDaemon::start(Script {
        mesh: MeshMethods::JoinOnce,
        ..Script::default()
    });
    local.vouch_on_socket();
    let _listener = FakeBridge::set_up(&local, TOKEN);
    let mac = bridged("mac", MeshMethods::JoinOnce);
    let nas = bridged("nas", MeshMethods::JoinOnce);
    let late = bridged("lab", MeshMethods::JoinOnce);
    local.link_with(&mac.fake);
    local.link_with(&nas.fake);
    let mut ui =
        super::machine_links::open_machines("join-linked", &local, &[], WIDE, StateDb::in_memory());
    let peer = graph_element_id(GraphItem::Peer(mac.fake.daemon_id()));
    ui.wait_until("mac on the graph", |window, _, _| {
        is_visible(window, peer.clone())
    });
    ui.settle();
    ui.act(|window, cx| window.click(peer, cx));
    ui.wait_until("add mac", |window, _, _| is_usable(window, "peer-add"));
    shots(&mut ui, "graph");
    ui.cx.update(|cx| cx.set_global(crate::keys::AsPage));
    ui.frame();
    ui.act(|window, _| assert!(!is_usable(window, "peer-add")));
    ui.cx.update(|cx| {
        cx.remove_global::<crate::keys::AsPage>();
    });
    ui.frame();
    ui.click("peer-add");
    ui.settle();
    shots(&mut ui, "question");
    ui.click("confirm-cancel");
    super::configured::wait_gone(&mut ui, "confirm-cancel");
    open_add_machine(&mut ui);
    shots(&mut ui, "add");
    ui.click("add-all-linked");
    ui.settle();
    shots(&mut ui, "all");
    local.link_with(&late.fake);
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    let lab = SharedString::from(format!("add-linked-{}", late.fake.daemon_id()));
    ui.wait_until("lab linked after asking", |window, _, _| {
        window.try_find(lab.clone()).is_some()
    });
    assert!(mac.bridge.paired().is_empty(), "cancel paired nothing");
    ui.click("confirm-ok");
    ui.wait_until("mac and nas in settings", |_, cx, _| {
        cx.global::<Settings>().machines.len() == 2
    });
    assert!(kept(&mut ui, "mac").is_some());
    assert!(kept(&mut ui, "nas").is_some());
    assert!(late.bridge.paired().is_empty(), "lab wasn't confirmed");
    super::configured::wait_gone(&mut ui, "confirm-ok");
    ui.click("machine-inspector-close");
    ui.click("machines-view-list");
    let add = SharedString::from(format!("list-add-{}", late.fake.daemon_id()));
    ui.wait_until("lab in list", |window, _, _| is_usable(window, add.clone()));
    ui.act(|window, cx| window.click(add, cx));
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_until("lab in settings", |_, cx, _| {
        cx.global::<Settings>().machines.len() == 3
    });
    for peer in [mac, nas, late] {
        assert_eq!(peer.bridge.paired().len(), 1);
    }
}

/// A pre-update Rho on this computer doesn't know this client. Another
/// route over ssh can still add the same machine.
#[test]
fn add_through_ssh_when_local_rho_needs_an_update() {
    let local = FakeDaemon::start(Script {
        mesh: MeshMethods::JoinOnce,
        ..Script::default()
    });
    let host = FakeDaemon::start(Script {
        mesh: MeshMethods::JoinOnce,
        ..Script::default()
    });
    let mac = bridged("mac", MeshMethods::JoinOnce);
    local.link_with(&mac.fake);
    let mut ui = super::machine_links::open_machines(
        "join-ssh",
        &local,
        &[("lab", Some(&host))],
        WIDE,
        StateDb::in_memory(),
    );
    ui.click("machines-add");
    let id = mac.fake.daemon_id();
    let add = SharedString::from(format!("add-linked-{id}"));
    ui.wait_until("linked through workstation", |window, _, _| {
        is_usable(window, add.clone())
    });
    ui.act(|window, cx| window.click(add.clone(), cx));
    ui.settle();
    ui.click("confirm-ok");
    let update = SharedString::from(format!("join-update-{id}"));
    super::configured::wait_gone(&mut ui, "confirm-ok");
    ui.wait_until("update workstation", |window, _, _| {
        is_usable(window, update.clone())
    });
    assert!(kept(&mut ui, "mac").is_none());
    host.vouch_on_socket();
    let _listener = FakeBridge::set_up(&host, TOKEN);
    host.link_with(&mac.fake);
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    ui.wait_until("linked through lab", |window, _, _| {
        is_usable(window, add.clone())
    });
    ui.act(|window, cx| window.click(add, cx));
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_until("added through ssh", |_, cx, _| {
        cx.global::<Settings>().machines.len() == 2
    });
    assert_eq!(mac.bridge.paired().len(), 1);
}

/// Adding a linked machine does not consent to starting a listener.
#[test]
fn accepting_connections_requires_separate_consent_then_resumes_the_join() {
    let local = FakeDaemon::start(Script {
        mesh: MeshMethods::JoinOnce,
        host: HostMethods::Served,
        ..Script::default()
    });
    local.vouch_on_socket();
    let listener = FakeBridge::set_up_by_listen(&local, TOKEN);
    let mac = bridged("mac", MeshMethods::JoinOnce);
    local.link_with(&mac.fake);
    let mut ui = super::machine_links::open_machines(
        "join-listener",
        &local,
        &[],
        WIDE,
        StateDb::in_memory(),
    );
    ui.click("machines-add");
    let id = mac.fake.daemon_id();
    let add = SharedString::from(format!("add-linked-{id}"));
    ui.wait_until("linked", |window, _, _| is_usable(window, add.clone()));
    ui.act(|window, cx| window.click(add, cx));
    ui.settle();
    ui.click("confirm-ok");
    let turn = SharedString::from(format!("join-turn-on-{id}"));
    super::configured::wait_gone(&mut ui, "confirm-ok");
    ui.wait_until("connections off", |window, _, _| {
        is_usable(window, turn.clone())
    });
    ui.act(|window, cx| window.click(turn.clone(), cx));
    ui.settle();
    ui.click("confirm-cancel");
    super::configured::wait_gone(&mut ui, "confirm-cancel");
    assert!(mac.bridge.paired().is_empty(), "no key before consent");
    ui.act(|window, cx| window.click(turn, cx));
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_until("added through this computer", |_, cx, _| {
        cx.global::<Settings>().machines.len() == 1
    });
    assert_eq!(mac.bridge.paired().len(), 1);
    assert!(listener.paired().is_empty(), "no key on this computer");
}

/// A machine that can't be added because the one paired with has the older
/// Rho says to update that one, not itself.
#[test]
fn a_join_names_the_older_machine_it_goes_through() {
    let local = FakeDaemon::start(linking());
    let workstation = bridged("workstation", MeshMethods::JoinOnce);
    let mac = bridged("mac", MeshMethods::JoinOnce);
    workstation.fake.link_with(&mac.fake);
    let newer = LinkState::NeedsUpdate {
        version: "999.0.0".to_owned(),
    };
    workstation.fake.set_link(&mac.fake, &newer, None);
    let mut settings = Settings::default();
    settings.local_label = "laptop".into();
    let mut ui = Harness::open_with(
        "join-outdated",
        local.target(),
        None,
        Machines {
            settings,
            window: Some(WIDE),
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    open_add_machine(&mut ui);
    choose_reach(&mut ui, "Pairing code");
    let at = workstation.bridge.address().to_string();
    let pairing = workstation.bridge.pairing_code(&at, "workstation");
    paste_into(&mut ui, "new-machine-paste", &pairing);
    ui.click("add-machine");
    super::add_setup::leave_setup(&mut ui);
    let mac_id = mac.fake.daemon_id().to_string();
    ui.wait_until("the machine to update", |window, _, _| {
        row_says(window, &mac_id).is_some_and(|row| row.ends_with("Update Rho on workstation"))
    });
    ui.settle();
    ui.shot("row");
}
