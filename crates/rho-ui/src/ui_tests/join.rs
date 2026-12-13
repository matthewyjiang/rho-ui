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
/// names those still coming; nas, to pair directly, isn't.
fn first_open(ui: &mut Harness) {
    let (workstation_id, _) = kept(ui, "workstation").expect("workstation was added");
    let toast = SharedString::from(format!("join-added-{workstation_id}"));
    ui.wait_until("the toast", |window, _, _| {
        window.try_find(toast.clone()).is_some()
    });
    ui.act(|window, _| {
        assert_eq!(
            window.find(toast.clone()).label(),
            Some(
                "Added mac through workstation lab-gpu-1 adds when it wakes. \
                 vps adds once it runs Rho 3.19."
            )
        );
    });
    super::machine_links::to_graph(ui);
    ui.cx.advance_clock(Duration::from_millis(500));
    shots(ui, "first-open");
}

/// Pasting workstation's one-time pairing string offers to add the
/// machines it is linked with, checked. Once paired, workstation's details
/// show each: mac added, with a token of its own from its own bridge;
/// lab-gpu-1 asleep; vps on a Rho that takes no vouch; nas, which accepts
/// none, to pair directly. lab-gpu-1 is added once workstation's links
/// show it online.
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
    choose_reach(&mut ui, "WebSocket bridge");
    let at = workstation.bridge.address().to_string();
    let pairing = workstation.bridge.pairing_code(&at, "workstation");
    paste_into(&mut ui, "new-machine-paste", &pairing);
    ui.act(|window, _| {
        let also = window.find("new-machine-also-add");
        assert_eq!(also.checked(), Some(true));
        assert_eq!(
            also.label(),
            Some("Also add the machines workstation is linked with")
        );
    });
    scroll_to_foot_of(&mut ui, &["new-machine-also-add"]);
    shots(&mut ui, "pair");

    ui.click("add-machine");
    let ids = [&mac, &lab, &vps, &nas].map(|machine| machine.fake.daemon_id().to_string());
    let [mac_id, lab_id, vps_id, nas_id] = ids.clone();
    ui.wait_until("each machine's outcome", move |window, _, _| {
        let says = |id: &str, end: &str| row_says(window, id).is_some_and(|row| row.ends_with(end));
        says("workstation", "Added")
            && says(&mac_id, "Added")
            && says(&lab_id, "Asleep. Adds when it wakes")
            && says(&vps_id, "Needs Rho 3.19. Update Rho on vps")
            && says(&nas_id, "Auto-pairing blocked")
    });
    ui.act(|window, _| {
        let count = window.find("join-count-workstation");
        assert_eq!(count.label(), Some("2 of 5 added"));
    });
    first_open(&mut ui);
    let (mac_machine, mac_address) = kept(&mut ui, "mac").expect("mac joined the settings");
    assert_eq!(mac_address, mac.bridge.address().to_string());
    let token = keychain
        .get(&mac_machine.token_account())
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
