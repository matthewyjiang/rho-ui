//! What one machine does on every machine linked with it (rho 3.19):
//! revoking a device everywhere, removing a machine from all of them, and
//! linking a new machine with each (`settings_view/machines/devices/
//! everywhere.rs`, `removal.rs`, `link_dialog/also.rs`), and whether a
//! machine takes the devices its linked machines vouch for (`devices/
//! vouched.rs`). A machine asleep makes what it owes as it wakes; until
//! then the machine that sent it says where it is pending, and the asleep
//! machine's node carries a clock.

use rho_ui_core::{
    fake_bridge::FakeBridge, fake_daemon::MeshMethods, redeem, AwayReason, BridgePaste,
    BridgeRoute, DeviceClientId, LinkState,
};

use super::devices::{redeem_as, TOKEN};
use super::join::scroll_to_foot_of;
use super::machine_graph::WIDE;
use super::machine_links::{handle, node, open_machines, to_details, to_graph, two_hours_ago};
use super::*;

/// A fake machine on rho 3.19 named `name`.
fn machine(name: &str) -> FakeDaemon {
    let fake = FakeDaemon::start(Script {
        mesh: MeshMethods::JoinOnce,
        ..Script::default()
    });
    fake.name_machine(name);
    fake
}

/// A link asleep since `since`, in Unix seconds.
fn asleep(since: u64) -> LinkState {
    LinkState::Asleep {
        since,
        reason: AwayReason::Sleep,
    }
}

fn online() -> LinkState {
    LinkState::Online {
        since: two_hours_ago(),
        rtt_ms: Some(1),
    }
}

/// What element `id` says.
fn says(window: &Window, id: impl Into<ElementId>) -> Option<String> {
    window
        .try_find(id)
        .and_then(|element| element.label().map(str::to_owned))
}

/// Presses the dialog's button labelled `ok`, past the dialog's fade.
fn confirm(ui: &mut Harness, ok: &str) {
    click_label(ui, ok);
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the dialog gone", |window, _, _| {
        window.try_find_by_label(ok).is_none()
    });
}

/// Waits for the dialog whose button is labelled `ok`, past its fade, then
/// saves `step`'s screenshots, light and dark.
fn dialog_shots(ui: &mut Harness, ok: &str, step: &str) {
    ui.wait_until(&format!("a dialog with {ok:?}"), |window, _, _| {
        window.try_find_by_label(ok).is_some()
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(ui, step);
}

/// Shows machine `id`'s details, picked on the graph.
fn inspect(ui: &mut Harness, id: &str) {
    let name = SharedString::from(format!("machine-name-{id}"));
    ui.wait_until(&format!("{id}'s node"), |window, _, _| {
        is_visible(window, node(id))
    });
    ui.act(|window, cx| window.click(node(id), cx));
    ui.wait_until(&format!("{id} in the inspector"), |window, _, _| {
        window.try_find(name.clone()).is_some()
    });
}

/// The Machines page on `local`, "workstation", with its own details in
/// the inspector, as `name`'s UI test.
fn open_local(name: &'static str, local: &FakeDaemon) -> Harness {
    let mut ui = open_machines(name, local, &[], WIDE, StateDb::in_memory());
    inspect(&mut ui, "local");
    ui
}

/// Revoke everywhere… asks, naming each machine, then revokes the phone
/// on workstation and lab-gpu-1 at once. mac, asleep, owes it: the row
/// says so and mac's node carries a clock, until mac wakes and revokes it.
#[test]
fn revoking_a_device_everywhere_waits_for_a_machine_asleep() {
    let local = machine("workstation");
    let bridge = FakeBridge::set_up(&local, TOKEN);
    let (mac, lab) = (machine("mac"), machine("lab-gpu-1"));
    local.link_with(&mac);
    local.link_with(&lab);
    // One reading of the clock: a second, past a minute's turn, would say
    // another "asleep since" than the page.
    let slept = two_hours_ago();
    local.set_link(&mac, &asleep(slept), None);
    redeem_as(
        &bridge.pairing_code(bridge.address().as_str(), "workstation"),
        "iPhone",
    );
    let mut ui = open_local("revoke-everywhere", &local);
    ui.wait_until("the phone's row", |window, _, _| {
        window.try_find("revoke-local=iPhone").is_some()
    });
    to_details(&mut ui);

    ui.click("revoke-local=iPhone");
    ui.wait_until("the menu", |window, _, _| {
        menu_labels(window) == ["Revoke on workstation", "Revoke everywhere…"]
    });
    shots(&mut ui, "menu");
    click_menu_item(&mut ui, "Revoke everywhere…");
    dialog_shots(&mut ui, "Revoke everywhere", "confirm");
    ui.act(|window, _| {
        assert!(
            window.try_find("device-local=iPhone").is_some(),
            "nothing is revoked before the user confirms"
        );
    });
    confirm(&mut ui, "Revoke everywhere");

    let pending = "revoke-pending-local=iPhone";
    let mac_owes = SharedString::from(format!("machine-owes-{}", mac.daemon_id()));
    let since = crate::time::day_of(web_time::UNIX_EPOCH + web_time::Duration::from_secs(slept));
    let expected = format!(
        "iPhone: Revoked on workstation and lab-gpu-1 · pending on mac (asleep since {since})"
    );
    ui.wait_until("the revoke pending on mac", |window, _, _| {
        says(window, pending).as_deref() == Some(expected.as_str())
    });
    ui.act(|window, _| {
        assert!(
            window.try_find("device-local=iPhone").is_none(),
            "workstation revoked it"
        );
        assert!(
            window.try_find(mac_owes.clone()).is_some(),
            "mac's node owes it"
        );
        let lab_owes = format!("machine-owes-{}", lab.daemon_id());
        assert!(
            window.try_find(SharedString::from(lab_owes)).is_none(),
            "lab-gpu-1 revoked it at once"
        );
    });
    // The graph above, then the row: the page doesn't fit both.
    to_graph(&mut ui);
    ui.settle();
    shots(&mut ui, "pending-graph");
    scroll_to_foot_of(&mut ui, &[pending]);
    ui.settle();
    shots(&mut ui, "pending");

    local.set_link(&mac, &online(), None);
    // The next read of workstation's devices and links finds it revoked.
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    ui.wait_until("mac revoked it as it woke", |window, _, _| {
        window.try_find(pending).is_none() && window.try_find(mac_owes.clone()).is_none()
    });
}

/// A machine unlinked before it made the revoke stays on the row, saying
/// to revoke it there, until a person dismisses it.
#[test]
fn a_revoke_a_machine_was_unlinked_before_making_stays_until_dismissed() {
    let local = machine("workstation");
    let bridge = FakeBridge::set_up(&local, TOKEN);
    let nas = machine("nas");
    local.link_with(&nas);
    local.set_link(&nas, &asleep(two_hours_ago()), None);
    redeem_as(
        &bridge.pairing_code(bridge.address().as_str(), "workstation"),
        "iPhone",
    );
    let mut ui = open_local("revoke-unlinked", &local);
    ui.wait_until("the phone's row", |window, _, _| {
        window.try_find("revoke-local=iPhone").is_some()
    });
    to_details(&mut ui);
    ui.click("revoke-local=iPhone");
    click_menu_item(&mut ui, "Revoke everywhere…");
    confirm(&mut ui, "Revoke everywhere");
    ui.wait_until("the revoke pending on nas", |window, _, _| {
        window.try_find("revoke-pending-local=iPhone").is_some()
    });

    let since = two_hours_ago();
    local.set_link(&nas, &LinkState::Unlinked { since }, None);
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    let unlinked = SharedString::from(format!("revoke-unlinked-local=iPhone={}", nas.daemon_id()));
    ui.wait_until("nas unlinked before it revoked", |window, _, _| {
        window.try_find(unlinked.clone()).is_some()
            && window.try_find("revoke-pending-local=iPhone").is_none()
    });
    ui.settle();
    ui.shot("unlinked");

    let dismiss = SharedString::from(format!("revoke-dismiss-local=iPhone={}", nas.daemon_id()));
    ui.act(|window, cx| window.click(dismiss.clone(), cx));
    ui.wait_until("the row dismissed", |window, _, _| {
        window.try_find(unlinked.clone()).is_none()
    });
    // Read again: workstation forgot it, not just the view.
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    ui.settle();
    ui.act(|window, _| {
        assert!(
            window.try_find(unlinked.clone()).is_none(),
            "workstation forgot it"
        );
    });
}

/// The vouch setting shows on, with the devices vouched for here; turning
/// it off has the machine refuse vouches, which its next read says.
#[test]
fn the_vouch_setting_turns_off_and_lists_the_devices_vouched_here() {
    let local = machine("mac");
    let bridge = FakeBridge::set_up(&local, TOKEN);
    let workstation = machine("workstation");
    local.link_with(&workstation);
    let client = DeviceClientId::new("matts-laptop").expect("a client id");
    let vouched = bridge.vouched_code(
        bridge.address().as_str(),
        "mac",
        workstation.daemon_id(),
        client.clone(),
    );
    let Ok(BridgePaste::Code { address, code, .. }) = BridgePaste::read(&vouched) else {
        panic!("a one-time pairing string: {vouched}");
    };
    futures::executor::block_on(redeem(
        BridgeRoute::new(address),
        code,
        "matts-laptop".to_owned(),
        client,
    ))
    .expect("mac's bridge takes the vouched code");
    let mut ui = open_local("vouch-setting", &local);
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.local_label = "mac".into();
        settings.apply(cx);
    });
    let row = "vouched-local=matts-laptop";
    ui.wait_until(
        "the setting, and the device vouched here",
        |window, _, _| {
            window.try_find("vouch-setting-local").is_some() && window.try_find(row).is_some()
        },
    );
    scroll_to_foot_of(&mut ui, &[row]);
    ui.act(|window, _| {
        assert_eq!(window.find("vouch-setting-local").checked(), Some(true));
        assert_eq!(
            says(window, row).as_deref(),
            Some("matts-laptop, via workstation · added just now")
        );
    });
    ui.settle();
    shots(&mut ui, "on");

    ui.click("vouch-setting-local");
    ui.wait_until("mac refusing vouches", |window, _, _| {
        window.find("vouch-setting-local").checked() == Some(false)
    });
}

/// "Remove nas from all machines" asks, then workstation unlinks nas and
/// tells lab-gpu-1, asleep, which owes it until it wakes.
#[test]
fn removing_a_machine_everywhere_waits_for_a_machine_asleep() {
    let local = machine("workstation");
    let (nas, lab) = (machine("nas"), machine("lab-gpu-1"));
    local.link_with(&nas);
    local.link_with(&lab);
    nas.link_with(&lab);
    local.set_link(&lab, &asleep(two_hours_ago()), None);
    let mut ui = open_machines(
        "remove-everywhere",
        &local,
        &[("nas", Some(&nas))],
        WIDE,
        StateDb::in_memory(),
    );
    inspect(&mut ui, "nas");
    ui.wait_until("nas's menu", |window, _, _| {
        is_visible(window, "machine-menu-nas")
    });
    ui.click("machine-menu-nas");
    click_menu_item(&mut ui, "Remove nas from all machines");
    dialog_shots(&mut ui, "Remove everywhere", "confirm");
    assert!(
        local.grant_to(&nas).is_some(),
        "nothing is removed before the user confirms"
    );
    confirm(&mut ui, "Remove everywhere");

    inspect(&mut ui, "local");
    let pending = SharedString::from(format!("removal-pending-local={}", nas.daemon_id()));
    let lab_owes = SharedString::from(format!("machine-owes-{}", lab.daemon_id()));
    ui.wait_until("the removal pending on lab-gpu-1", |window, _, _| {
        says(window, pending.clone()).as_deref()
            == Some("Removing nas from all machines · pending on lab-gpu-1")
            && window.try_find(lab_owes.clone()).is_some()
    });
    assert_eq!(local.grant_to(&nas), None, "workstation unlinked nas");
    to_graph(&mut ui);
    ui.settle();
    shots(&mut ui, "pending-graph");
    scroll_to_foot_of(&mut ui, &[&pending]);
    ui.settle();
    shots(&mut ui, "pending");

    local.set_link(&lab, &online(), None);
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    ui.wait_until("lab-gpu-1 unlinked nas as it woke", |window, _, _| {
        window.try_find(pending.clone()).is_none() && window.try_find(lab_owes.clone()).is_none()
    });
    assert_eq!(lab.grant_to(&nas), None, "lab-gpu-1 unlinked nas");
}

/// Linking nas, linked with none, with workstation offers to link it with
/// each machine workstation is linked with, ticked; vps, on a Rho before
/// 3.19, is listed but can't be. Link links nas with workstation, then
/// with mac; lab-gpu-1, asleep, once it wakes.
#[test]
fn a_new_machine_links_with_every_machine_another_is_linked_with() {
    let local = machine("workstation");
    let nas = machine("nas");
    let (mac, lab) = (machine("mac"), machine("lab-gpu-1"));
    let vps = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    vps.name_machine("vps");
    for other in [&mac, &lab, &vps] {
        local.link_with(other);
    }
    local.set_link(&lab, &asleep(two_hours_ago()), None);
    let mut ui = open_machines(
        "machine-join",
        &local,
        &[("nas", Some(&nas))],
        WIDE,
        StateDb::in_memory(),
    );
    ui.wait_until("both machines' nodes", |window, _, _| {
        is_visible(window, node("local")) && is_visible(window, node("nas"))
    });
    ui.act(|window, cx| window.drag_to(handle("nas"), node("local"), cx));
    ui.wait_until("the offer to link the rest", |window, _, _| {
        window.try_find("link-also-all").is_some()
    });
    ui.act(|window, _| {
        assert_eq!(
            window.find("link-also-all").label(),
            Some("Also link nas with lab-gpu-1 and mac")
        );
        for (row, checked, disabled) in [
            ("link-also-mac", true, false),
            ("link-also-lab-gpu-1", true, false),
            ("link-also-vps", false, true),
        ] {
            let element = window.find(row);
            assert_eq!(element.checked(), Some(checked), "{row}");
            assert_eq!(element.disabled().unwrap_or(false), disabled, "{row}");
        }
    });
    dialog_shots(&mut ui, "Link", "preview");

    ui.click("link-confirm");
    let toast = "link-all-nas";
    ui.wait_until("nas linked with mac", |window, _, _| {
        window.try_find(toast).is_some()
    });
    ui.act(|window, _| {
        assert_eq!(
            window.find(toast).label(),
            Some("Linked nas with mac lab-gpu-1 links once it's online.")
        );
    });
    assert!(
        nas.grant_to(&local).is_some(),
        "nas linked with workstation"
    );
    assert!(nas.grant_to(&mac).is_some(), "nas linked with mac");
    assert_eq!(nas.grant_to(&lab), None, "lab-gpu-1 is asleep");

    local.set_link(&lab, &online(), None);
    // The next read of workstation's links finds lab-gpu-1 online.
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    ui.wait_until("nas linked with lab-gpu-1 as it woke", |_, _, _| {
        nas.grant_to(&lab).is_some()
    });
    assert_eq!(nas.grant_to(&vps), None, "vps can't be yet");
}
