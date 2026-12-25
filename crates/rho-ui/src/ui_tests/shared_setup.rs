//! Settings → Experimental → Sync settings (`settings_view/shared_setup.rs`):
//! comparing machines, having them sync, stopping and restoring. The rules
//! behind it are tested in rho-ui-core (`tests/shared_setup.rs`).

use gpui_kit::{point, ScrollDelta};
use rho_ui_core::{
    agent_settings::SettingValue,
    fake_daemon::{FileTrouble, MeshMethods, SharedSettings, COMPACT_THRESHOLD},
    shared_setup::{sync, Answer, Comparison, Daemons, Machine, Overview, Reach},
    AwayReason, Daemon, Folders, Grant, LinkState, MachineId,
};

use super::configured::{scroll_page, End};
use super::remote_machines::socket;
use super::short_dialogs::{is_in_dialog, STRIP};
use super::*;
use crate::{
    machines::DaemonAction,
    session_settings::BYPASS_ALLOWS,
    shared_setup::{SharedSetup, ANSWER_LIMIT},
};

pub(super) const PERMISSION_MODE: &str = "behavior.permission_mode";

pub(super) fn mode(mode: &str) -> SettingValue {
    SettingValue::Text(mode.to_owned())
}

/// A machine that links others, and syncs settings if `shared` says so.
pub(super) fn machine(shared: SharedSettings) -> FakeDaemon {
    FakeDaemon::start(Script {
        mesh: MeshMethods::JoinOnce,
        shared_settings: shared,
        ..Script::default()
    })
}

/// The app on `workstation`, with `others` reached at their sockets, or
/// asleep without a daemon.
pub(super) fn open(
    name: &'static str,
    local: FakeDaemon,
    others: &[(&str, Option<&FakeDaemon>)],
) -> Harness {
    let db = if others.iter().any(|(at, _)| *at == "mac") {
        asleep(&local, &machine(SharedSettings::Served))
    } else {
        StateDb::in_memory()
    };
    open_knowing(name, local, others, db)
}

/// What rho-ui remembers of `mac`, whose daemon told `local` that it was
/// going to sleep.
fn asleep(local: &FakeDaemon, mac: &FakeDaemon) -> StateDb {
    local.link_with(mac);
    let asleep = LinkState::Asleep {
        since: 1_750_000_000,
        reason: AwayReason::Sleep,
    };
    local.set_link(mac, &asleep, None);
    let db = StateDb::in_memory();
    db.set(Key::MachineDaemons, &format!("mac\t{}", mac.daemon_id()));
    db
}

/// As [`open`], with what rho-ui remembers in `db`.
fn open_knowing(
    name: &'static str,
    local: FakeDaemon,
    others: &[(&str, Option<&FakeDaemon>)],
    db: StateDb,
) -> Harness {
    let mut settings = Settings::default();
    settings.local_label = "workstation".into();
    settings.smooth_scroll = SmoothScroll::Off;
    settings.machines = others
        .iter()
        .map(|(at, _)| RemoteMachine::new(at))
        .collect();
    let sockets = others
        .iter()
        .filter_map(|(at, daemon)| Some(((*at).to_owned(), socket((*daemon)?))));
    let machines = Machines {
        settings,
        remote_sockets: sockets.collect(),
        ..Machines::default()
    };
    Harness::open_on(name, local.target(), Some(local), machines, db)
}

/// What another app reads of `first` and `second`.
async fn read_both(first: &FakeDaemon, second: &FakeDaemon) -> (Daemons, Overview) {
    let (mut daemons, mut read) = (Daemons::new(), Vec::new());
    for (name, fake) in [("first", first), ("second", second)] {
        let id = MachineId::remote(name);
        let (daemon, _) = Daemon::connect(fake.target()).await.expect("it connects");
        let reading = daemon.shared_setup().await.expect("the fake reads");
        read.push(Machine {
            id: id.clone(),
            name: name.to_owned(),
            daemon: None,
            reach: Reach::Read(reading),
        });
        daemons.insert(id, daemon);
    }
    (daemons, Overview::new(read))
}

/// Has another app sync `first` and `second`; where they differ, both get
/// what `second` has.
async fn sync_both(first: &FakeDaemon, second: &FakeDaemon) {
    let (daemons, read) = read_both(first, second).await;
    let named = |machine: &Machine| (machine.id.clone(), machine.name.clone());
    let machines: Vec<_> = read.machines().iter().map(named).collect();
    let mut agreed = Comparison::new(&read);
    for difference in &mut agreed.differences {
        difference.answer = Answer::Use(1);
    }
    let synced = sync(&machines, &daemons, &agreed).await;
    assert_eq!(synced, Ok(Vec::new()));
}

fn open_experimental(ui: &mut Harness) {
    open_settings(ui);
    open_settings_page(ui, "Experimental");
}

/// Whether the checkbox of machine `id` is ticked and can change.
fn tick(window: &Window, id: &'static str) -> (Option<bool>, bool) {
    let found = window.try_find(id);
    let ticked = found.and_then(|element| element.checked());
    (ticked, is_usable(window, id))
}

/// Picks `choice` for the setting whose control is `id`.
fn pick(ui: &mut Harness, id: &'static str, choice: &'static str) {
    ui.click(id);
    ui.settle();
    click_label(ui, choice);
    ui.settle();
}

fn setting(fake: &FakeDaemon, key: &str) -> Option<SettingValue> {
    fake.agent_setting(key)
}

/// Machines are listed as they are and only those that can sync are ticked,
/// a restricted one not by itself; nothing changes until the list of changes
/// is confirmed; then they sync, and stopping leaves what they have.
#[test]
fn machines_are_compared_then_sync_then_stop() {
    let local = machine(SharedSettings::Served);
    let (node0, lab) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    let old = machine(SharedSettings::Missing);
    local.edit_agent_setting(PERMISSION_MODE, mode("bypass"));
    for fake in [&node0, &lab] {
        fake.edit_agent_setting(PERMISSION_MODE, mode("supervised"));
        local.link_with(fake);
    }
    node0.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(70));
    let limited = Grant {
        folders: Folders::Only(vec!["/srv".into()]),
        ..Grant::default()
    };
    lab.allow(&local, &limited);
    let mut ui = open(
        "shared-setup",
        local,
        &[
            ("node0", Some(&node0)),
            ("lab-gpu", Some(&lab)),
            ("old-nuc", Some(&old)),
            ("mac", None),
        ],
    );
    open_experimental(&mut ui);
    ui.act(|window, _| assert!(!is_visible(window, "sync-settings-open")));
    ui.click("experimental-sync");
    ui.settle();
    shots(&mut ui, "on");
    ui.click("sync-settings-open");
    ui.wait_until("the machines compared", |window, _, _| {
        tick(window, "sync-machine-node0") == (Some(true), true)
            && tick(window, "sync-machine-lab-gpu") == (Some(false), true)
            && [
                ("sync-machine-old-nuc", "old-nuc, Rho update required"),
                ("sync-machine-mac", "mac, Asleep"),
            ]
            .into_iter()
            .all(|(gone, says)| {
                tick(window, gone) == (Some(false), false)
                    && label_of(window, gone).as_deref() == Some(says)
            })
    });
    ui.settle();
    shots(&mut ui, "compare");
    pick(&mut ui, "sync-setting-behavior.permission_mode", "Bypass");
    ui.click("sync-settings-matching");
    ui.settle();
    shots(&mut ui, "compare-open");
    ui.click("sync-settings-matching");
    scale_window(&mut ui, 100, (390., 844.));
    shots(&mut ui, "compare-phone");
    scale_window(&mut ui, 175, (1200., 800.));
    shots(&mut ui, "compare-175");
    scale_window(&mut ui, 100, (1200., 800.));

    scroll_page(&mut ui, End::Bottom);
    ui.click("sync-settings-sync");
    ui.settle();
    shots(&mut ui, "confirm");
    let changes = "Permission mode: Supervised → Bypass";
    ui.act(|window, _| assert!(labels(window).iter().any(|label| label == changes)));
    let says = format!("Permission mode for all machines: Bypass. {BYPASS_ALLOWS}");
    assert_eq!(ui.label("sync-bypass"), Some(says));
    ui.click("sync-settings-cancel");
    ui.settle();
    assert_eq!(setting(&node0, PERMISSION_MODE), Some(mode("supervised")));
    assert!(!node0.shares_settings());

    ui.click("sync-settings-sync");
    ui.settle();
    scale_window(&mut ui, 100, (390., 844.));
    shots(&mut ui, "confirm-phone");
    scale_window(&mut ui, 100, (1200., 800.));
    ui.click("sync-settings-confirm");
    ui.wait_until("the machines synced", |window, _, _| {
        label_of(window, "sync-settings-status").as_deref() == Some("Synced: workstation, node0")
    });
    ui.settle();
    shots(&mut ui, "synced");
    assert_eq!(setting(&node0, PERMISSION_MODE), Some(mode("bypass")));
    assert_eq!(
        setting(&node0, COMPACT_THRESHOLD),
        Some(SettingValue::Integer(70)),
        "kept separate"
    );
    assert!(!lab.shares_settings());
    scale_window(&mut ui, 100, (390., 844.));
    shots(&mut ui, "synced-phone");
    scale_window(&mut ui, 100, (1200., 800.));

    ui.click("experimental-sync");
    ui.settle();
    shots(&mut ui, "stop");
    ui.click("confirm-ok");
    ui.wait_until("both stopped", |window, _, _| {
        !is_visible(window, "sync-settings-status")
    });
    assert!(!node0.shares_settings() && !ui.fake().shares_settings());
    assert_eq!(setting(&node0, PERMISSION_MODE), Some(mode("bypass")));
}

/// A machine whose network went is dialed again for as long as that lasts:
/// the list says that it is away, not that it is being read.
#[cfg(unix)]
#[test]
fn a_machine_whose_network_went_is_listed_as_away() {
    let (local, there) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    let (_dir, _there, sshd, mut ui) =
        super::reconnect::open_box_beside("shared-setup-network", local, there);
    open_experimental(&mut ui);
    ui.click("experimental-sync");
    ui.settle();
    ui.click("sync-settings-open");
    ui.wait_until("box read", |window, _, _| {
        tick(window, "sync-machine-box").1
    });
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("box lost", |_, cx, app| super::reconnect::is_down(app, cx));
    ui.cx.advance_clock(super::reconnect::PAST_A_MOMENT);
    ui.wait_until("box away", |window, _, _| {
        label_of(window, "sync-machine-box").as_deref() == Some("box, Unreachable")
    });
}

/// A machine that syncs but sleeps isn't in the list of changes, so the
/// question names it, with the settings it takes or asks about once it wakes.
#[test]
fn a_sleeping_machine_that_syncs_is_named_before_a_change() {
    let (local, mac, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    futures::executor::block_on(sync_both(&local, &mac));
    local.link_with(&node0);
    node0.edit_agent_setting(PERMISSION_MODE, mode("bypass"));
    node0.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(70));
    let db = asleep(&local, &mac);
    mac.pass_settings_to(&local);
    let others = [("node0", Some(&node0)), ("mac", None)];
    let mut ui = open_knowing("shared-setup-later", local, &others, db);
    open_experimental(&mut ui);
    ui.wait_until("the switch on", |window, _, _| {
        is_usable(window, "sync-settings-open")
    });
    ui.click("sync-settings-open");
    ui.wait_until("node0 read", |window, _, _| {
        tick(window, "sync-machine-node0") == (Some(false), true)
    });
    ui.click("sync-machine-node0");
    ui.settle();
    pick(&mut ui, "sync-setting-behavior.permission_mode", "Bypass");
    pick(
        &mut ui,
        "sync-setting-compaction.compact_threshold_percent",
        "70%",
    );
    scroll_page(&mut ui, End::Bottom);
    ui.click("sync-settings-sync");
    ui.settle();
    shots(&mut ui, "confirm");
    scale_window(&mut ui, 100, (390., 844.));
    shots(&mut ui, "confirm-phone");
    ui.act(|window, _| {
        let labels = labels(window);
        for says in [
            "Sync 3 machines?",
            "When mac wakes, it also gets: Compact threshold.",
            "When mac wakes, it asks for approval: Permission mode.",
        ] {
            assert!(labels.iter().any(|label| label == says), "{says}");
        }
    });
}

/// While only a machine that sleeps still syncs, the switch stays on, and
/// says why it can't stop that one now. One that hasn't been read since is
/// named too.
#[test]
fn a_machine_asleep_still_syncs_after_a_stop() {
    let (local, mac, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    futures::executor::block_on(sync_both(&local, &mac));
    let db = asleep(&local, &mac);
    mac.pass_settings_to(&local);
    let others = [("mac", None), ("node0", Some(&node0))];
    let mut ui = open_knowing("shared-setup-still", local, &others, db);
    open_experimental(&mut ui);
    let says =
        |window: &Window, says| label_of(window, "sync-settings-status").as_deref() == Some(says);
    ui.wait_until("both syncing", |window, _, _| {
        says(window, "Synced: workstation, mac")
    });
    node0.hold(Answers::SharedReads);
    ui.click("experimental-sync");
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_until("node0 being read", |window, _, _| {
        says(window, "mac is asleep and still syncs. node0: Reading…")
    });
    node0.release(Answers::SharedReads);
    ui.wait_until("mac alone syncing", |window, _, _| {
        says(window, "mac is asleep and still syncs")
    });
    ui.settle();
    ui.click("experimental-sync");
    ui.settle();
    ui.act(|window, _| {
        assert!(!is_visible(window, "confirm-ok"));
        let why = label_of(window, "notice-words");
        assert_eq!(
            why.as_deref(),
            Some("mac is asleep. Try again when it wakes.")
        );
        let switch = window.try_find("experimental-sync");
        assert_eq!(switch.and_then(|switch| switch.checked()), Some(true));
    });
    shots(&mut ui, "asleep");
}

/// node0 is lost during the stop, so it still syncs, and may stop yet, as its
/// answer is lost too.
fn lose_node0_during_the_stop(name: &'static str) -> (Harness, FakeDaemon) {
    let (local, node0) = two_in_bypass();
    node0.pass_settings_to(&local);
    let mut ui = open(name, local, &[("node0", Some(&node0))]);
    open_experimental(&mut ui);
    // One names the other, but only a machine that was read is asked to stop.
    ui.wait_until("both read", |window, cx, _| {
        label_of(window, "sync-settings-status").as_deref() == Some("Synced: workstation, node0")
            && all_read(cx)
    });
    node0.hold(Answers::SharedStops);
    ui.click("experimental-sync");
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_until("node0 asked to stop", |_, _, _| {
        node0.waiting(Answers::SharedStops) == 1
    });
    stop_node0(&mut ui, &node0);
    ui.wait_until("node0 alone syncing", |window, _, _| {
        label_of(window, "sync-settings-status").as_deref()
            == Some("node0 is stopped and still syncs")
    });
    ui.settle();
    assert_eq!(
        ui.label("sync-settings-left-node0").as_deref(),
        Some("node0 didn't answer. It may still stop syncing.")
    );
    (ui, node0)
}

/// Once it hears of the stop from another machine, nothing is left to say,
/// though Rho UI hasn't reached it since.
#[test]
fn a_machine_lost_during_the_stop_stops_later() {
    let (mut ui, node0) = lose_node0_during_the_stop("shared-setup-during");
    ui.fake().pass_settings_to(&node0);
    assert!(!node0.shares_settings());
    node0.pass_settings_to(ui.fake());
    ui.wait_until("no machine syncing", |window, _, _| {
        !is_visible(window, "sync-settings-status")
    });
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "sync-settings-left-node0")));
}

/// One that is gone for good leaves nothing to say once it is unlinked and
/// removed.
#[test]
fn a_machine_lost_during_the_stop_can_be_given_up() {
    let (mut ui, node0) = lose_node0_during_the_stop("shared-setup-given-up");
    ui.fake().unlink_from(&node0);
    ui.wait_until("only why it wasn't stopped", |window, _, _| {
        !is_visible(window, "sync-settings-status")
            && is_visible(window, "sync-settings-left-node0")
    });
    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| settings.machines.clear());
    });
    ui.wait_until("nothing left to say", |window, _, _| {
        !is_visible(window, "sync-settings-left-node0")
    });
}

/// Above a phone's keyboard the question scrolls to what sharing Bypass
/// does, and on to its buttons.
#[test]
fn a_question_before_a_sync_scrolls_to_its_warning_and_buttons() {
    let (local, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    local.edit_agent_setting(PERMISSION_MODE, mode("supervised"));
    node0.edit_agent_setting(PERMISSION_MODE, mode("bypass"));
    local.link_with(&node0);
    let mut ui = open("shared-setup-short", local, &[("node0", Some(&node0))]);
    open_experimental(&mut ui);
    ui.click("experimental-sync");
    ui.settle();
    ui.click("sync-settings-open");
    ui.wait_until("node0 compared", |window, _, _| {
        tick(window, "sync-machine-node0") == (Some(true), true)
    });
    pick(&mut ui, "sync-setting-behavior.permission_mode", "Bypass");
    scroll_page(&mut ui, End::Bottom);
    ui.click("sync-settings-sync");
    ui.settle();
    scale_window(&mut ui, 100, STRIP);
    shots(&mut ui, "strip");

    let mut seen = [false; 2];
    for _ in 0..20 {
        for (seen, id) in seen
            .iter_mut()
            .zip(["sync-bypass", "sync-settings-confirm"])
        {
            *seen |= is_in_dialog(&mut ui, id);
        }
        let down = ScrollDelta::Pixels(point(px(0.), px(-15.)));
        // Settings is the dialog under it.
        ui.act(|window, cx| window.within("dialog-1").scroll("surface", down, cx));
        ui.settle();
    }
    shots(&mut ui, "strip-end");
    assert_eq!(seen, [true; 2], "the warning, then the button");
}

/// A machine that was away when the others stopped still syncs until it
/// hears of it from them, and the page says so. Then what it said before is
/// no part of a later setup.
#[test]
fn a_machine_stopped_in_its_sleep_is_not_in_the_next_setup() {
    let (local, node0, lab) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    // The mode they all have is shared too, so the question says what it does.
    for fake in [&local, &node0, &lab] {
        fake.edit_agent_setting(PERMISSION_MODE, mode("bypass"));
    }
    for (first, second) in [(&local, &node0), (&local, &lab)] {
        first.link_with(second);
        futures::executor::block_on(sync_both(first, second));
    }
    node0.link_with(&lab);
    for (from, to) in [(&lab, &local), (&lab, &node0), (&node0, &local)] {
        from.pass_settings_to(to);
    }
    let others = [("node0", Some(&node0)), ("lab-gpu", Some(&lab))];
    let mut ui = open("shared-setup-again", local, &others);
    open_experimental(&mut ui);
    ui.wait_until("all three read", |window, cx, _| {
        label_of(window, "sync-settings-status").as_deref()
            == Some("Synced: workstation, node0, lab-gpu")
            && all_read(cx)
    });
    lab.stop();
    ui.wait_until("lab-gpu stopped", |_, cx, app| {
        app.machine_status(&MachineId::remote("lab-gpu"), cx) == Some(MachineStatus::Stopped)
    });
    ui.click("experimental-sync");
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_until("lab-gpu alone syncing", |window, _, _| {
        label_of(window, "sync-settings-status").as_deref()
            == Some("lab-gpu is stopped and still syncs")
    });
    ui.fake().pass_settings_to(&lab);
    assert!(!lab.shares_settings());
    for (from, to) in [(&lab, ui.fake()), (&lab, &node0), (&node0, ui.fake())] {
        from.pass_settings_to(to);
    }
    ui.wait_until("no machine syncing", |window, _, _| {
        !is_visible(window, "sync-settings-status")
    });
    ui.settle();

    ui.click("experimental-sync");
    ui.settle();
    ui.click("sync-settings-open");
    ui.wait_until("node0 compared", |window, _, _| {
        tick(window, "sync-machine-node0") == (Some(true), true)
    });
    scroll_page(&mut ui, End::Bottom);
    ui.click("sync-settings-sync");
    ui.settle();
    shots(&mut ui, "confirm-bypass");
    let says = format!("These machines are already in Bypass. {BYPASS_ALLOWS}");
    assert_eq!(ui.label("sync-bypass"), Some(says));
    ui.click("sync-settings-confirm");
    ui.wait_until("the two synced again", |window, _, _| {
        label_of(window, "sync-settings-status").as_deref() == Some("Synced: workstation, node0")
    });
}

/// The switch shows on while machines sync that another app set up, and asks
/// before it stops them; restoring puts back what each had and names what
/// changed since.
#[test]
fn machines_another_app_set_up_show_the_switch_on() {
    let (local, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    local.link_with(&node0);
    for (key, theirs) in [
        (PERMISSION_MODE, mode("plan")),
        (COMPACT_THRESHOLD, SettingValue::Integer(70)),
    ] {
        node0.edit_agent_setting(key, theirs);
    }
    let mut ui = open("shared-setup-off", local, &[("node0", Some(&node0))]);
    open_experimental(&mut ui);
    ui.click("experimental-sync");
    // The comparison opens too when a search that it doesn't match found it.
    ui.act(|window, cx| {
        window.press("secondary-f", cx);
        window.input("share", cx);
    });
    ui.settle();
    ui.click("sync-settings-open");
    ui.wait_until("node0 compared", |window, _, _| {
        tick(window, "sync-machine-node0") == (Some(true), true)
    });
    ui.settle();
    pick(&mut ui, "sync-setting-behavior.permission_mode", "Auto");
    pick(
        &mut ui,
        "sync-setting-compaction.compact_threshold_percent",
        "85%",
    );
    scroll_page(&mut ui, End::Bottom);
    ui.click("sync-settings-sync");
    ui.settle();
    ui.click("sync-settings-confirm");
    ui.wait_until("the machines synced", |window, _, _| {
        label_of(window, "sync-settings-status").as_deref() == Some("Synced: workstation, node0")
            && is_usable(window, "sync-settings-restore")
    });

    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| {
            settings.switch_off(&crate::experimental::SYNC_SETTINGS);
        });
    });
    ui.settle();
    ui.act(|window, _| {
        let switch = window.try_find("experimental-sync");
        assert_eq!(switch.and_then(|switch| switch.checked()), Some(true));
    });
    ui.click("experimental-sync");
    ui.settle();
    ui.click("confirm-cancel");
    ui.settle();

    // Changed on node0 alone since.
    node0.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(60));
    ui.click("sync-settings-restore");
    ui.settle();
    shots(&mut ui, "restore");
    let says = format!("A machine that was in Bypass goes back to it. {BYPASS_ALLOWS}");
    assert_eq!(ui.label("confirm-warning"), Some(says));
    let title = "Restore previous settings on workstation and node0?";
    ui.act(|window, _| assert!(labels(window).iter().any(|label| label == title)));
    ui.click("confirm-ok");
    ui.wait_until("what wasn't restored", |window, _, _| {
        label_of(window, "sync-settings-left").as_deref()
            == Some(
                "Previous settings restored on workstation and node0, \
                 except Compact threshold on node0",
            )
    });
    ui.settle();
    shots(&mut ui, "restored");
    assert_eq!(setting(&node0, PERMISSION_MODE), Some(mode("plan")));
    assert_eq!(
        setting(&node0, COMPACT_THRESHOLD),
        Some(SettingValue::Integer(60))
    );
}

/// Whether every machine has said if it syncs, or can't, once Settings has
/// opened.
pub(super) fn all_read(cx: &App) -> bool {
    SharedSetup::opened(cx).is_some_and(|setup| {
        let overview = setup.overview(cx);
        let mut machines = overview.machines().iter();
        machines.all(|machine| machine.reach != Reach::Loading)
    })
}

/// Whether restoring may turn Bypass on, once Settings has opened: also while
/// a machine is being read.
fn may_restore_bypass(cx: &App) -> Option<bool> {
    SharedSetup::opened(cx).map(|setup| setup.may_restore_bypass(cx))
}

/// The page of workstation and `node0`, of [`two_in_bypass`], with the
/// question before a restore open. It doesn't warn of Bypass.
fn open_restore_question(name: &'static str, local: FakeDaemon, node0: &FakeDaemon) -> Harness {
    let mut ui = open(name, local, &[("node0", Some(node0))]);
    open_experimental(&mut ui);
    ui.wait_until("both read", |window, cx, _| {
        label_of(window, "sync-settings-status").as_deref() == Some("Synced: workstation, node0")
            && is_usable(window, "sync-settings-restore")
            && may_restore_bypass(cx) == Some(false)
    });
    ui.click("sync-settings-restore");
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "confirm-warning")));
    ui
}

/// Two machines that sync, and were in Bypass before too.
fn two_in_bypass() -> (FakeDaemon, FakeDaemon) {
    let (local, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    for fake in [&local, &node0] {
        fake.edit_agent_setting(PERMISSION_MODE, mode("bypass"));
    }
    local.link_with(&node0);
    futures::executor::block_on(sync_both(&local, &node0));
    (local, node0)
}

fn stop_node0(ui: &mut Harness, node0: &FakeDaemon) {
    node0.stop();
    ui.wait_until("node0 stopped", |_, cx, app| {
        app.machine_status(&MachineId::remote("node0"), cx) == Some(MachineStatus::Stopped)
    });
}

/// A machine that goes away while the restore question is open would stop
/// without its previous settings, which the question didn't say: it comes
/// again, as it is now.
#[test]
fn a_restore_asks_again_once_a_machine_is_lost() {
    let (local, node0) = two_in_bypass();
    let mut ui = open_restore_question("shared-setup-fewer", local, &node0);
    stop_node0(&mut ui, &node0);
    ui.click("confirm-ok");
    let title = "Restore previous settings on workstation?";
    ui.wait_until("the question without node0", |window, _, _| {
        labels(window).iter().any(|label| label == title)
    });
    ui.settle();
    shots(&mut ui, "restore");
    assert!(node0.shares_settings() && ui.fake().shares_settings());
    ui.click("confirm-ok");
    ui.wait_until("workstation stopped", |window, _, _| {
        !is_visible(window, "sync-settings-status")
    });
    assert!(!ui.fake().shares_settings());
}

/// Has Rho UI connect to node0 again, and waits until it is being read, which
/// it holds up.
fn reconnect_node0_unread(ui: &mut Harness, node0: &FakeDaemon) {
    node0.hold(Answers::SharedReads);
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let machines = app.read(cx).machine_list().clone();
        let connect = DaemonAction::Connect(MachineId::remote("node0"));
        crate::machines::ask(&machines, connect, cx);
    });
    ui.wait_until("node0 being read", |_, cx, _| {
        SharedSetup::opened(cx).is_some_and(|setup| setup.is_unread(&MachineId::remote("node0")))
    });
}

/// Only node0 can restore, and it is gone as the question about it is
/// confirmed: nothing is sent, and the page says so. It is back then, but not
/// read yet.
fn lose_the_only_restore(name: &'static str) -> (Harness, FakeDaemon) {
    let (local, node0) = two_in_bypass();
    local.end_restore_window();
    let mut ui = open_restore_question(name, local, &node0);
    stop_node0(&mut ui, &node0);
    ui.click("confirm-ok");
    ui.wait_until("that nothing was restored", |window, _, _| {
        label_of(window, "sync-settings-left").as_deref()
            == Some("Nothing restored. Previous settings can't be restored on node0")
    });
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "confirm-ok")));
    assert!(node0.shares_settings() && ui.fake().shares_settings());
    reconnect_node0_unread(&mut ui, &node0);
    (ui, node0)
}

/// A machine that wakes while the question is open might restore too, which
/// nobody knows until it is read: a yes stops none, or it would stop without
/// its previous settings.
#[test]
fn a_restore_waits_for_a_machine_that_woke_since() {
    let (local, node0) = two_in_bypass();
    // Restoring turns Bypass on again, so the question warns already.
    local.edit_agent_setting(PERMISSION_MODE, mode("plan"));
    local.pass_settings_to(&node0);
    node0.pass_settings_to(&local);
    let mut ui = open("shared-setup-woke", local, &[("node0", Some(&node0))]);
    open_experimental(&mut ui);
    ui.wait_until("both read", |window, cx, _| {
        is_usable(window, "sync-settings-restore") && all_read(cx)
    });
    stop_node0(&mut ui, &node0);
    ui.click("sync-settings-restore");
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "confirm-warning")));
    reconnect_node0_unread(&mut ui, &node0);
    ui.click("confirm-ok");
    wait_for_notice(&mut ui, "node0 can't be read now. Try again later.");
    assert!(node0.shares_settings() && ui.fake().shares_settings());
}

/// Once the machine can restore, there is nothing left to say, also when it
/// goes away again: nobody asked for another restore since.
#[test]
fn a_lost_restore_is_forgotten_once_it_is_possible() {
    let (mut ui, node0) = lose_the_only_restore("shared-setup-lost");
    shots(&mut ui, "restore");
    node0.release(Answers::SharedReads);
    ui.wait_until("nothing left to say", |window, _, _| {
        !is_visible(window, "sync-settings-left")
    });
    stop_node0(&mut ui, &node0);
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "sync-settings-left")));
}

/// A machine that answers but can't restore any more is still named, until it
/// is removed.
#[test]
fn a_lost_restore_is_told_while_it_is_impossible() {
    let (mut ui, node0) = lose_the_only_restore("shared-setup-gone");
    node0.end_restore_window();
    node0.release(Answers::SharedReads);
    ui.wait_until("node0 read", |_, cx, _| all_read(cx));
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "sync-settings-left")));
    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| settings.machines.clear());
    });
    ui.wait_until("nothing left to say", |window, _, _| {
        !is_visible(window, "sync-settings-left")
    });
}

/// A machine changed while the restore question was open, and hasn't said yet
/// whether it left Bypass, which restoring would turn on again: the question
/// is asked again, with what Bypass allows.
#[test]
fn a_restore_asks_again_once_it_may_turn_bypass_on() {
    let (local, node0) = two_in_bypass();
    let mut ui = open_restore_question("shared-setup-anew", local, &node0);

    node0.hold(Answers::SharedReads);
    node0.edit_agent_setting(PERMISSION_MODE, mode("plan"));
    ui.wait_until("node0 being read", |_, cx, _| {
        may_restore_bypass(cx) == Some(true)
    });
    ui.click("confirm-ok");
    ui.wait_until("the question with its warning", |window, _, _| {
        is_visible(window, "confirm-warning")
    });
    ui.settle();
    assert!(node0.shares_settings() && ui.fake().shares_settings());
    node0.release(Answers::SharedReads);
    ui.click("confirm-ok");
    ui.wait_until("both stopped", |window, _, _| {
        !is_visible(window, "sync-settings-status")
    });
    assert!(!node0.shares_settings() && !ui.fake().shares_settings());
}

/// A change of the permission mode that no machine has answered yet may have
/// it leave Bypass, which restoring would turn on again, so the question
/// says what that allows.
#[test]
fn a_restore_warns_of_bypass_while_the_mode_is_changing() {
    let (local, node0) = two_in_bypass();
    let mut ui = open("shared-setup-changing", local, &[("node0", Some(&node0))]);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Rho");
    let plan = "setting-behavior.permission_mode-plan";
    ui.wait_until("the mode of all machines", |window, cx, _| {
        is_visible(window, "setting-behavior.permission_mode-menu")
            && is_usable(window, plan)
            && may_restore_bypass(cx) == Some(false)
    });
    for fake in [ui.fake(), &node0] {
        fake.hold(Answers::SharedWrites);
    }
    ui.click(plan);
    open_settings_page(&mut ui, "Experimental");
    ui.wait_until("both syncing", |window, _, _| {
        is_usable(window, "sync-settings-restore")
    });
    ui.settle();
    for fake in [ui.fake(), &node0] {
        assert_eq!(fake.agent_setting(PERMISSION_MODE), Some(mode("bypass")));
    }
    ui.click("sync-settings-restore");
    ui.settle();
    let warning = ui.label("confirm-warning").unwrap_or_default();
    assert!(warning.ends_with(BYPASS_ALLOWS), "{warning:?}");
    for fake in [ui.fake(), &node0] {
        fake.release(Answers::SharedWrites);
    }
}

/// What the page says of the machines that sync.
fn wait_for_status(ui: &mut Harness, says: &'static str) {
    ui.wait_until(says, |window, _, _| {
        label_of(window, "sync-settings-status").as_deref() == Some(says)
    });
    ui.settle();
}

/// What a click says in place of asking, once it does.
fn wait_for_notice(ui: &mut Harness, says: &'static str) {
    ui.wait_until(says, |window, _, _| {
        label_of(window, "notice-words").as_deref() == Some(says)
    });
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "confirm-ok")));
}

/// Has the ticked machines sync, all in Bypass before, and those of `slow`
/// not say after whether they do.
fn sync_unread(ui: &mut Harness, slow: &[&FakeDaemon]) {
    sync_unread_after(ui, slow, |_| {});
}

/// [`sync_unread`], with `meanwhile` done while the mode is on its way.
fn sync_unread_after(ui: &mut Harness, slow: &[&FakeDaemon], meanwhile: impl FnOnce(&mut Harness)) {
    scroll_page(ui, End::Bottom);
    ui.click("sync-settings-sync");
    ui.settle();
    // The mode is shared once all were read, so what is read after is what
    // the page asks for at the end.
    for fake in slow {
        fake.hold(Answers::SharedWrites);
    }
    ui.click("sync-settings-confirm");
    // One of them has it first, then the others.
    ui.wait_until("the mode on its way", |_, _, _| {
        slow.iter()
            .any(|fake| fake.waiting(Answers::SharedWrites) > 0)
    });
    for fake in slow {
        fake.hold(Answers::SharedReads);
    }
    meanwhile(ui);
    for fake in slow {
        fake.release(Answers::SharedWrites);
    }
}

/// The page with workstation and node0, both in Bypass and ticked, about to
/// sync.
fn open_compared(name: &'static str) -> (Harness, FakeDaemon) {
    let (local, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    for fake in [&local, &node0] {
        fake.edit_agent_setting(PERMISSION_MODE, mode("bypass"));
    }
    local.link_with(&node0);
    let mut ui = open(name, local, &[("node0", Some(&node0))]);
    open_experimental(&mut ui);
    ui.click("experimental-sync");
    ui.settle();
    ui.click("sync-settings-open");
    ui.wait_until("node0 compared", |window, _, _| {
        tick(window, "sync-machine-node0") == (Some(true), true)
    });
    (ui, node0)
}

/// What a machine said before it was made to sync is over: until it answers
/// anew it is being read, not missing from those that sync.
#[test]
fn a_machine_slow_to_answer_after_a_sync_is_not_left_out() {
    let (mut ui, node0) = open_compared("shared-setup-slow");
    sync_unread(&mut ui, &[&node0]);
    wait_for_status(&mut ui, "node0: Reading…");
    shots(&mut ui, "reading");
    node0.release(Answers::SharedReads);
    wait_for_status(&mut ui, "Synced: workstation, node0");
}

/// The switch doesn't go off as if none synced while those just made to sync
/// are unread, and the one that was read has never heard of them.
#[test]
fn machines_just_synced_are_not_forgotten_while_unread() {
    let (local, node0, lab) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    for fake in [&local, &node0, &lab] {
        fake.edit_agent_setting(PERMISSION_MODE, mode("bypass"));
    }
    node0.link_with(&lab);
    let others = [("node0", Some(&node0)), ("lab-gpu", Some(&lab))];
    let mut ui = open("shared-setup-apart", local, &others);
    open_experimental(&mut ui);
    ui.click("experimental-sync");
    ui.settle();
    ui.click("sync-settings-open");
    // workstation is linked to neither, so only the person ticks machines.
    for (id, wanted) in [
        ("sync-machine-local", false),
        ("sync-machine-node0", true),
        ("sync-machine-lab-gpu", true),
    ] {
        ui.wait_until("it compared", |window, _, _| tick(window, id).1);
        ui.settle();
        let mut ticked = None;
        ui.act(|window, _| ticked = tick(window, id).0);
        if ticked != Some(wanted) {
            ui.click(id);
            ui.settle();
        }
    }
    sync_unread(&mut ui, &[&node0, &lab]);
    wait_for_status(&mut ui, "node0 and lab-gpu: Reading…");
    ui.click("experimental-sync");
    wait_for_notice(
        &mut ui,
        "node0 and lab-gpu can't be read now. Try again later.",
    );
    for fake in [&node0, &lab] {
        fake.release(Answers::SharedReads);
    }
    wait_for_status(&mut ui, "Synced: node0, lab-gpu");
}

/// The page of workstation and node0, which both sync, once node0 hangs as
/// both are asked to stop.
fn hang_in_the_stop(name: &'static str) -> (Harness, FakeDaemon) {
    let (local, node0) = two_in_bypass();
    node0.pass_settings_to(&local);
    let mut ui = open(name, local, &[("node0", Some(&node0))]);
    open_experimental(&mut ui);
    ui.wait_until("both read", |window, cx, _| {
        is_usable(window, "experimental-sync") && all_read(cx)
    });
    node0.hold(Answers::SharedStops);
    node0.hold(Answers::SharedReads);
    ui.click("experimental-sync");
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_until("node0 asked to stop", |_, _, _| {
        node0.waiting(Answers::SharedStops) == 1
    });
    ui.settle();
    (ui, node0)
}

/// A machine that hangs as it is asked to stop doesn't keep the switch, or
/// what the others answered, for good. It isn't said to have failed, until
/// it is read, and may stop after all.
#[test]
fn a_machine_that_hangs_during_the_stop_ends_it() {
    let (mut ui, node0) = hang_in_the_stop("shared-setup-stuck");
    ui.act(|window, _| assert!(!is_usable(window, "experimental-sync")));
    wait_for_status(&mut ui, "Stopping…");
    shots(&mut ui, "waiting");
    ui.cx.advance_clock(ANSWER_LIMIT);
    wait_for_status(&mut ui, "node0: Reading…");
    ui.act(|window, _| assert!(is_usable(window, "experimental-sync")));
    assert_eq!(
        ui.label("sync-settings-left-node0").as_deref(),
        Some("node0 didn't answer. It may still stop syncing.")
    );
    assert!(node0.shares_settings() && !ui.fake().shares_settings());
    shots(&mut ui, "ended");

    node0.release(Answers::SharedReads);
    wait_for_status(&mut ui, "Synced: node0");
    assert_eq!(ui.label("sync-settings-left-node0"), None);
    node0.release(Answers::SharedStops);
    ui.wait_until("no machine syncing", |window, _, _| {
        !is_visible(window, "sync-settings-status")
    });
    assert!(!node0.shares_settings());
}

/// Losing a machine that was to stop is no answer: it may still have done it.
#[test]
fn what_a_lost_machine_may_still_do_stays_said() {
    let (mut ui, node0) = hang_in_the_stop("shared-setup-cut");
    ui.cx.advance_clock(ANSWER_LIMIT);
    wait_for_status(&mut ui, "node0: Reading…");
    stop_node0(&mut ui, &node0);
    wait_for_status(&mut ui, "node0 is stopped and still syncs");
    assert_eq!(
        ui.label("sync-settings-left-node0").as_deref(),
        Some("node0 didn't answer. It may still stop syncing.")
    );
}

/// A restore that a machine hangs in ends too. It may still put its settings
/// back, and the page says so until it has.
#[test]
fn a_machine_that_hangs_during_the_restore_ends_it() {
    let (local, node0) = two_in_bypass();
    node0.pass_settings_to(&local);
    let mut ui = open_restore_question("shared-setup-undo", local, &node0);
    node0.hold(Answers::SharedStops);
    node0.hold(Answers::SharedReads);
    ui.click("confirm-ok");
    ui.wait_until("node0 asked to restore", |_, _, _| {
        node0.waiting(Answers::SharedStops) == 1
    });
    ui.settle();
    wait_for_status(&mut ui, "Restoring…");
    shots(&mut ui, "waiting");
    ui.cx.advance_clock(ANSWER_LIMIT);
    let left = "sync-settings-left-node0";
    ui.wait_until("what node0 may still do", |window, _, _| {
        label_of(window, left).as_deref()
            == Some("node0 didn't answer. It may still restore its previous settings.")
    });
    // Nobody passes the stop on: node0 would hear of it without its restore.
    ui.fake().pass_settings_to(&node0);
    ui.settle();
    assert!(node0.shares_settings() && !ui.fake().shares_settings());
    shots(&mut ui, "ended");

    node0.release(Answers::SharedStops);
    ui.wait_for_daemon("node0 restored late", |_| !node0.shares_settings());
    node0.release(Answers::SharedReads);
    ui.wait_until("nothing left to say", |window, _, _| {
        !is_visible(window, left)
    });
}

/// Has the ticked machines sync, and node0 hang as it is read first.
fn hang_in_first_read(ui: &mut Harness, node0: &FakeDaemon) {
    scroll_page(ui, End::Bottom);
    ui.click("sync-settings-sync");
    ui.settle();
    node0.hold(Answers::SharedReads);
    ui.click("sync-settings-confirm");
    ui.wait_until("node0 asked", |_, _, _| {
        node0.waiting(Answers::SharedReads) > 0
    });
    ui.settle();
}

const SYNC_UNFINISHED: &str =
    "node0 didn't answer. The sync isn't finished. Check the settings again.";

/// A sync that a machine hangs in ends, says so, and doesn't go on once that
/// machine does: the person has to sync again.
#[test]
fn a_machine_that_hangs_during_the_sync_ends_it() {
    let (mut ui, node0) = open_compared("shared-setup-half");
    hang_in_first_read(&mut ui, &node0);
    wait_for_status(&mut ui, "Syncing…");
    shots(&mut ui, "waiting");
    ui.cx.advance_clock(ANSWER_LIMIT);
    wait_for_status(&mut ui, "node0: Reading…");
    assert_eq!(
        ui.label("sync-settings-left").as_deref(),
        Some(SYNC_UNFINISHED)
    );
    shots(&mut ui, "ended");

    node0.release(Answers::SharedReads);
    ui.wait_until("node0 read", |_, cx, _| all_read(cx));
    ui.settle();
    assert!(!node0.shares_settings() && !ui.fake().shares_settings());
    ui.act(|window, _| assert!(is_usable(window, "sync-settings-open")));
    assert_eq!(
        ui.label("sync-settings-left").as_deref(),
        Some(SYNC_UNFINISHED)
    );
}

/// The switch goes off after a sync that asked no machine to start, though
/// one of them hangs.
#[test]
fn a_sync_that_never_began_can_be_switched_off() {
    let (mut ui, node0) = open_compared("shared-setup-never");
    hang_in_first_read(&mut ui, &node0);
    ui.cx.advance_clock(ANSWER_LIMIT);
    ui.wait_until("workstation read", |window, cx, _| {
        is_usable(window, "experimental-sync")
            && SharedSetup::opened(cx).is_some_and(|setup| !setup.is_unread(&MachineId::local()))
    });
    ui.settle();
    ui.click("experimental-sync");
    ui.wait_until("the switch off", |window, _, _| {
        tick(window, "experimental-sync").0 == Some(false)
    });
    ui.settle();
    assert_eq!(ui.label("notice-words"), None);
    assert_eq!(ui.label("sync-settings-left"), None);
}

/// Machines are stopped again where one changed as they started. One that
/// hangs then may go on syncing, so the page doesn't say that nothing synced.
#[test]
fn a_machine_that_hangs_as_a_sync_is_undone_may_sync() {
    let (mut ui, node0) = open_compared("shared-setup-undone");
    scroll_page(&mut ui, End::Bottom);
    ui.click("sync-settings-sync");
    ui.settle();
    node0.hold(Answers::SharedStarts);
    node0.hold(Answers::SharedStops);
    ui.click("sync-settings-confirm");
    ui.wait_until("node0 asked to start", |_, _, _| {
        node0.waiting(Answers::SharedStarts) == 1
    });
    ui.fake().edit_agent_setting(PERMISSION_MODE, mode("plan"));
    node0.release(Answers::SharedStarts);
    ui.wait_until("node0 asked to stop again", |_, _, _| {
        node0.waiting(Answers::SharedStops) == 1
    });
    ui.settle();
    ui.cx.advance_clock(ANSWER_LIMIT);
    wait_for_status(&mut ui, "Synced: node0");
    ui.act(|window, _| {
        let labels = labels(window);
        assert!(labels.iter().any(|label| label == SYNC_UNFINISHED));
        assert!(!labels
            .iter()
            .any(|label| label.starts_with("Nothing synced")));
    });
}

/// Another app stops node0, which Rho UI hasn't read since, and node0 hangs
/// after it refused what `button` asks of it.
fn refuse_and_hang(name: &'static str, button: &'static str) -> Harness {
    let (local, node0) = two_in_bypass();
    let mut ui = open(name, local, &[("node0", Some(&node0))]);
    open_experimental(&mut ui);
    ui.wait_until("both read", |window, cx, _| {
        is_usable(window, "sync-settings-restore") && all_read(cx)
    });
    futures::executor::block_on(async {
        let (daemons, read) = read_both(&node0, ui.fake()).await;
        let (first, mut stop) = read.stops(&[]).swap_remove(0);
        stop.stop_others.clear();
        node0.hold(Answers::SharedReads);
        let stopped = daemons[&first].stop_sharing(&stop).await;
        stopped.expect("node0 stops");
    });
    ui.wait_until("node0 being read", |_, _, _| {
        node0.waiting(Answers::SharedReads) == 1
    });
    ui.click(button);
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_until("node0 asked why it refused", |_, _, _| {
        node0.waiting(Answers::SharedReads) == 2
    });
    ui.settle();
    ui.cx.advance_clock(ANSWER_LIMIT);
    ui.wait_until("the run ended", |window, _, _| {
        is_visible(window, "sync-settings-left-node0")
    });
    ui.settle();
    ui
}

/// Rho refuses a restore once the machine has stopped, which puts nothing
/// back whatever it says after.
#[test]
fn a_refused_restore_that_hangs_put_nothing_back() {
    let mut ui = refuse_and_hang("shared-setup-refused", "sync-settings-restore");
    assert_eq!(
        ui.label("sync-settings-left-node0").as_deref(),
        Some("node0 keeps its current settings")
    );
}

/// A refused stop leaves nothing that may still happen, and nobody knows
/// whether the machine syncs.
#[test]
fn a_refused_stop_that_hangs_only_did_not_answer() {
    let mut ui = refuse_and_hang("shared-setup-refused-stop", "experimental-sync");
    let says = Some("node0 didn't answer.");
    assert_eq!(ui.label("sync-settings-left-node0").as_deref(), says);
}

/// Turning the switch on forgets what the last run left, and so does another
/// sync, but not what a machine that is still unread may do.
#[test]
fn what_a_machine_may_still_do_stays_said_as_the_switch_goes_on() {
    let (node0, lab) = two_in_bypass();
    lab.pass_settings_to(&node0);
    let local = machine(SharedSettings::Served);
    local.edit_agent_setting(PERMISSION_MODE, mode("bypass"));
    local.link_with(&lab);
    let others = [("node0", Some(&node0)), ("lab-gpu", Some(&lab))];
    let mut ui = open("shared-setup-again", local, &others);
    open_experimental(&mut ui);
    ui.wait_until("all read", |window, cx, _| {
        is_usable(window, "experimental-sync") && all_read(cx)
    });
    for fake in [&node0, &lab] {
        fake.hold(Answers::SharedStops);
        fake.hold(Answers::SharedReads);
    }
    ui.click("experimental-sync");
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_until("both asked to stop", |_, _, _| {
        let mut fakes = [&node0, &lab].into_iter();
        fakes.all(|fake| fake.waiting(Answers::SharedStops) == 1)
    });
    ui.settle();
    ui.cx.advance_clock(ANSWER_LIMIT);
    // workstation never heard of them, so nothing shows the switch on.
    ui.wait_until("the switch off", |window, _, _| {
        tick(window, "experimental-sync") == (Some(false), true)
    });
    ui.settle();
    ui.click("experimental-sync");
    ui.wait_until("the switch on", |window, _, _| {
        tick(window, "experimental-sync").0 == Some(true)
    });
    ui.settle();
    let says = Some("node0 didn't answer. It may still stop syncing.");
    assert_eq!(ui.label("sync-settings-left-node0").as_deref(), says);

    for answers in [Answers::SharedStops, Answers::SharedReads] {
        lab.release(answers);
    }
    ui.wait_for_daemon("lab-gpu stopped late", |_| !lab.shares_settings());
    ui.click("sync-settings-open");
    for id in ["sync-machine-local", "sync-machine-lab-gpu"] {
        ui.wait_until("it compared", |window, _, _| tick(window, id).1);
        ui.settle();
        let mut ticked = None;
        ui.act(|window, _| ticked = tick(window, id).0);
        if ticked != Some(true) {
            ui.click(id);
            ui.settle();
        }
    }
    scroll_page(&mut ui, End::Bottom);
    ui.click("sync-settings-sync");
    ui.settle();
    ui.click("sync-settings-confirm");
    ui.wait_until("the other two synced", |_, cx, _| {
        let is_over = |setup: &SharedSetup| setup.running().is_none();
        lab.shares_settings() && SharedSetup::opened(cx).is_some_and(is_over)
    });
    ui.settle();
    assert!(ui.fake().shares_settings());
    assert_eq!(ui.label("sync-settings-left-node0").as_deref(), says);
}

/// An answer from before a change doesn't show once the change is known: the
/// machine is unread until it answers anew.
#[test]
fn an_answer_from_before_a_change_is_dropped() {
    let (local, node0) = two_in_bypass();
    node0.hold(Answers::SharedReadAnswers);
    let mut ui = open("shared-setup-stale", local, &[("node0", Some(&node0))]);
    open_experimental(&mut ui);
    ui.wait_until("node0 being read", |_, _, _| {
        node0.waiting(Answers::SharedReadAnswers) == 1
    });
    node0.hold(Answers::SharedReads);
    node0.edit_agent_setting(PERMISSION_MODE, mode("plan"));
    let id = MachineId::remote("node0");
    // As node0's own notice does, which may come only after the answer.
    ui.cx.update(|cx| SharedSetup::changed(&id, cx));
    node0.release(Answers::SharedReadAnswers);
    ui.wait_until("node0 read again", |_, _, _| {
        node0.waiting(Answers::SharedReads) == 1
    });
    ui.settle();
    ui.act(|_, cx| {
        let is_unread = SharedSetup::opened(cx).is_some_and(|setup| setup.is_unread(&id));
        assert!(is_unread, "the old answer counts");
    });
}

/// The switch another app's sync shows on stays on while the machines are
/// read again after a sync made here.
#[test]
fn a_sync_that_hangs_keeps_the_switch_of_another_app_on() {
    let (local, node0) = two_in_bypass();
    node0.pass_settings_to(&local);
    let mut ui = open("shared-setup-other", local, &[("node0", Some(&node0))]);
    open_experimental(&mut ui);
    ui.wait_until("both read", |window, cx, _| {
        is_usable(window, "sync-settings-open") && all_read(cx)
    });
    ui.click("sync-settings-open");
    ui.wait_until("node0 compared", |window, _, _| {
        tick(window, "sync-machine-node0").0 == Some(true)
    });
    ui.fake().hold(Answers::SharedReads);
    hang_in_first_read(&mut ui, &node0);
    ui.cx.advance_clock(ANSWER_LIMIT);
    ui.wait_until("the sync ended", |window, _, _| {
        is_usable(window, "experimental-sync")
    });
    ui.act(|window, _| {
        assert_eq!(tick(window, "experimental-sync").0, Some(true));
    });

    // They all sync, as before, but nothing of this sync was done.
    for fake in [ui.fake(), &node0] {
        fake.release(Answers::SharedReads);
    }
    wait_for_status(&mut ui, "Synced: workstation, node0");
    let left = ui.label("sync-settings-left").unwrap_or_default();
    assert!(left.contains("The sync isn't finished."), "{left:?}");
}

/// Once each machine the sync was for says that it syncs, nothing is left
/// unfinished, though one of them hung on the way.
#[test]
fn an_unfinished_sync_is_over_once_all_sync() {
    let (mut ui, node0) = open_compared("shared-setup-later");
    sync_unread_after(&mut ui, &[&node0], |ui| ui.cx.advance_clock(ANSWER_LIMIT));
    ui.wait_until("the sync ended", |window, _, _| {
        label_of(window, "sync-settings-left").as_deref() == Some(SYNC_UNFINISHED)
    });
    node0.release(Answers::SharedReads);
    wait_for_status(&mut ui, "Synced: workstation, node0");
    assert_eq!(ui.label("sync-settings-left"), None);
}

/// The limit is for each answer: machines that are slow, but answer, get all
/// the time their sync takes.
#[test]
fn a_sync_with_a_slow_machine_is_not_cut_off() {
    let (mut ui, node0) = open_compared("shared-setup-patient");
    let nearly = ANSWER_LIMIT.mul_f32(0.75);
    scroll_page(&mut ui, End::Bottom);
    ui.click("sync-settings-sync");
    ui.settle();
    node0.hold(Answers::SharedReads);
    node0.hold(Answers::SharedWrites);
    ui.click("sync-settings-confirm");
    for (answers, asked) in [
        (Answers::SharedReads, "node0 being read"),
        (Answers::SharedWrites, "the mode on its way"),
    ] {
        ui.wait_until(asked, |_, _, _| node0.waiting(answers) > 0);
        ui.settle();
        ui.cx.advance_clock(nearly);
        ui.settle();
        node0.release(answers);
    }
    wait_for_status(&mut ui, "Synced: workstation, node0");
    assert_eq!(ui.label("sync-settings-left"), None);
}

/// A machine that hangs keeps nobody from stopping: it hears of it from the
/// others, as one that is asleep does. Restoring waits for it, as nobody can
/// say what that does there.
#[test]
fn a_stop_reaches_an_unread_machine_through_the_others() {
    let (local, node0) = two_in_bypass();
    node0.pass_settings_to(&local);
    node0.hold(Answers::SharedReads);
    let mut ui = open("shared-setup-hangs", local, &[("node0", Some(&node0))]);
    open_experimental(&mut ui);
    wait_for_status(&mut ui, "Synced: workstation, node0");
    ui.click("sync-settings-restore");
    wait_for_notice(&mut ui, "node0 can't be read now. Try again later.");
    shots(&mut ui, "restore");

    ui.click("experimental-sync");
    ui.settle();
    ui.click("confirm-ok");
    wait_for_status(&mut ui, "node0: Reading…");
    shots(&mut ui, "stopped");
    assert!(node0.shares_settings() && !ui.fake().shares_settings());
    ui.fake().pass_settings_to(&node0);
    assert!(!node0.shares_settings());
    node0.release(Answers::SharedReads);
    ui.wait_until("no machine syncing", |window, _, _| {
        !is_visible(window, "sync-settings-status")
    });
}

/// A machine that waited for approval and was stopped by another app while
/// it was away waits for nothing any more.
#[test]
fn a_machine_stopped_in_its_sleep_waits_for_nothing() {
    let (local, node0, lab) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    for fake in [&local, &node0, &lab] {
        fake.edit_agent_setting(PERMISSION_MODE, mode("plan"));
    }
    local.link_with(&lab);
    local.link_with(&node0);
    node0.link_with(&lab);
    futures::executor::block_on(sync_both(&local, &lab));
    node0.edit_agent_setting(PERMISSION_MODE, mode("bypass"));
    futures::executor::block_on(sync_both(&local, &node0));
    local.pass_settings_to(&lab);
    let waits = "Approval required on lab-gpu: Permission mode";
    let others = [("node0", Some(&node0)), ("lab-gpu", Some(&lab))];
    let mut ui = open("shared-setup-waits", local, &others);
    open_experimental(&mut ui);
    ui.wait_until("lab-gpu waiting", |window, _, _| {
        labels(window).iter().any(|label| label == waits)
    });
    lab.stop();
    ui.wait_until("lab-gpu stopped", |_, cx, app| {
        app.machine_status(&MachineId::remote("lab-gpu"), cx) == Some(MachineStatus::Stopped)
    });

    futures::executor::block_on(async {
        let (daemons, read) = read_both(&lab, &node0).await;
        let (first, mut stop) = read.stops(&[]).swap_remove(0);
        // It alone, not those it has heard of.
        stop.stop_others.clear();
        let stopped = daemons[&first].stop_sharing(&stop).await;
        stopped.expect("lab-gpu stops");
    });
    lab.pass_settings_to(ui.fake());
    ui.wait_until("the two syncing without lab-gpu", |window, _, _| {
        label_of(window, "sync-settings-status").as_deref() == Some("Synced: workstation, node0")
    });
    ui.act(|window, _| assert!(!labels(window).iter().any(|label| label == waits)));
}

/// A machine whose settings can't be read says so and can't be ticked,
/// rather than counting as one with no settings.
#[test]
fn a_machine_with_an_unreadable_file_is_not_compared() {
    let (local, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    node0.set_file_trouble(Some(FileTrouble::Broken));
    let mut ui = open("shared-setup-broken", local, &[("node0", Some(&node0))]);
    open_experimental(&mut ui);
    ui.click("experimental-sync");
    ui.click("sync-settings-open");
    ui.wait_until("node0's trouble", |window, _, _| {
        label_of(window, "sync-machine-node0").as_deref()
            == Some("node0, check config.toml before sharing settings")
    });
    ui.act(|window, _| {
        assert_eq!(tick(window, "sync-machine-node0"), (Some(false), false));
        assert!(!is_usable(window, "sync-settings-sync"));
    });
    shots(&mut ui, "page");
}

/// Alone, there is nothing to compare, and the page leads to adding a
/// machine.
#[test]
fn one_machine_alone_is_told_to_add_another() {
    let local = machine(SharedSettings::Served);
    let mut ui = open("shared-setup-alone", local, &[]);
    open_experimental(&mut ui);
    ui.click("experimental-sync");
    ui.settle();
    shots(&mut ui, "page");
    ui.act(|window, _| assert!(!is_visible(window, "sync-settings-open")));
    ui.click("sync-settings-add-machine");
    ui.wait_until("the form to add a machine", |window, _, _| {
        is_visible(window, "add-machine")
    });
}
