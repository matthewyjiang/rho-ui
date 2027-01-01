//! Settings while machines sync (`settings_view/rho/shared_rows.rs`
//! over `shared_changes.rs`): what a person changes for all machines or for
//! one, and how they settle what differs. The rules behind it are tested in
//! rho-ui-core (`tests/shared_setup.rs`).

use rho_ui_core::{
    agent_settings::{SettingChange, SettingKey, SettingValue},
    fake_daemon::{
        Compaction, FileTrouble, MeshMethods, PermissionClassifier, SharedSettings, COMPACT_TARGET,
        COMPACT_THRESHOLD, PERMISSION_CLASSIFIER,
    },
    shared_setup::{
        sync, use_on, Answer, Comparison, Daemons, Machine, Overview, Reach, Shared, Wanted,
    },
};

use super::ask_first::question;
use super::configured::{scroll_page, End};
use super::shared_setup::{all_read, machine, mode, open, PERMISSION_MODE};
use super::short_dialogs::is_in_dialog;
use super::*;
use crate::{machines::DaemonAction, session_settings::BYPASS_ALLOWS, shared_setup::ANSWER_LIMIT};

const MODE: &str = "setting-behavior.permission_mode";
/// Its menu, which only the page of all machines has.
const MODE_MENU: &str = "setting-behavior.permission_mode-menu";
const BYPASS: &str = "setting-behavior.permission_mode-bypass";
const PLAN: &str = "setting-behavior.permission_mode-plan";
const THRESHOLD_MENU: &str = "setting-compaction.compact_threshold_percent-menu";
const AGENTS: (&str, &str) = ("Agents", MODE_MENU);
const ADVANCED: (&str, &str) = ("Advanced", THRESHOLD_MENU);
const MODE_LINE: &str = "setting-behavior.permission_mode-line-0";
const MODE_PROBLEM: &str = "setting-behavior.permission_mode-problem";
const REVIEW: &str = "review-behavior.permission_mode-node0";
const PHONE: (f32, f32) = (390., 844.);
const DESKTOP: (f32, f32) = (1200., 800.);

/// Syncs `fakes`, who answer each difference with `answer`.
fn sync_all(fakes: &[(&str, &FakeDaemon)], answer: Answer) {
    futures::executor::block_on(async {
        let mut machines = Vec::new();
        let mut daemons = Daemons::new();
        let mut read = Vec::new();
        for (name, fake) in fakes {
            let (daemon, _events) = Daemon::connect(fake.target()).await.expect("it connects");
            let id = MachineId::remote(name);
            read.push(Machine {
                id: id.clone(),
                name: (*name).to_owned(),
                daemon: None,
                reach: Reach::Read(daemon.shared_setup().await.expect("it reads")),
            });
            machines.push((id.clone(), (*name).to_owned()));
            daemons.insert(id, daemon);
        }
        let mut agreed = Comparison::new(&Overview::new(read));
        for difference in &mut agreed.differences {
            difference.answer = answer;
        }
        let synced = sync(&machines, &daemons, &agreed).await;
        assert_eq!(synced, Ok(Vec::new()));
    });
}

/// Two machines in Supervised that sync, with nothing left to settle.
fn two_that_sync() -> (FakeDaemon, FakeDaemon) {
    let (local, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    local.edit_agent_setting(PERMISSION_MODE, mode("supervised"));
    local.link_with(&node0);
    node0.link_with(&local);
    sync_all(
        &[("workstation", &local), ("node0", &node0)],
        Answer::Use(0),
    );
    (local, node0)
}

/// What another app has read of `fake`, as the only machine it knows.
async fn read_elsewhere(fake: &FakeDaemon) -> (Daemon, Overview) {
    let (daemon, _events) = Daemon::connect(fake.target()).await.expect("it connects");
    let seen = Overview::new(vec![Machine {
        id: MachineId::remote("elsewhere"),
        name: "elsewhere".to_owned(),
        daemon: None,
        reach: Reach::Read(daemon.shared_setup().await.expect("it reads")),
    }]);
    (daemon, seen)
}

/// Overrides `key` on `fake` as another app does.
fn override_elsewhere(fake: &FakeDaemon, key: &str, value: SettingValue) {
    futures::executor::block_on(async {
        let (daemon, seen) = read_elsewhere(fake).await;
        let key = SettingKey::new(key);
        let row = seen.row(&key);
        let only_here = row.machines[0].only_here(&SettingChange::Set { key, value });
        let only_here = only_here.expect("it syncs");
        daemon
            .override_setting(&only_here)
            .await
            .expect("it is taken");
    });
}

/// Changes `key` on `fake` as another app does, for all its machines.
fn edit_elsewhere(fake: &FakeDaemon, key: &str, value: SettingValue) {
    futures::executor::block_on(async {
        let (daemon, seen) = read_elsewhere(fake).await;
        let id = MachineId::remote("elsewhere");
        let key = SettingKey::new(key);
        let rows = seen.rows();
        let row = rows.iter().find(|row| row.members.contains(&key));
        let row = row.expect("a setting that syncs");
        let local = row.machines[0].local().expect("it has the setting").clone();
        let mut wanted = local.clone();
        let member = wanted.iter_mut().find(|member| *member.key() == key);
        *member.expect("a member of its group") = SettingChange::Set { key, value };
        let wanted = Wanted {
            item: row.item.clone(),
            value: wanted,
            on: vec![(id.clone(), local)],
        };
        let daemons = Daemons::from([(id, daemon)]);
        let made = use_on(&seen, &daemons, &wanted).await;
        assert_eq!(made[0].left, None);
    });
}

/// Open the shared settings once every machine has answered, before the
/// page locks in its initial scope.
fn open_all(ui: &mut Harness, (page, menu): (&str, &'static str)) {
    open_settings(ui);
    ui.wait_until("all machines", |window, cx, _| {
        label_of(window, "machine-picker-machine").as_deref() == Some("Machine: All machines")
            && all_read(cx)
    });
    open_settings_page(ui, page);
    ui.wait_until("the shared settings", |window, _, _| {
        is_visible(window, menu)
    });
    ui.settle();
}

/// Clicks `id`, which gives a machine Bypass, reads what that allows and
/// agrees.
fn agree_to_bypass(ui: &mut Harness, id: &'static str, step: &str) {
    ui.click(id);
    question(ui);
    assert_eq!(ui.label("confirm-warning").as_deref(), Some(BYPASS_ALLOWS));
    shots(ui, step);
    ui.click("confirm-ok");
    ui.settle();
}

fn show_machine(ui: &mut Harness, choice: &str) {
    ui.click("machine-picker-machine");
    click_menu_item(ui, choice);
    ui.settle();
}

/// Picks Plan where the machines keep their modes separately.
fn pick_plan(ui: &mut Harness) {
    ui.click(MODE);
    ui.settle();
    click_label(ui, "Plan");
    ui.settle();
}

/// Waits until `fake`'s permission mode is `want`.
fn wait_for_mode(ui: &mut Harness, fake: &FakeDaemon, want: &str) {
    ui.poll(
        WAIT,
        &format!("the mode {want}"),
        |ui| {
            ui.frame();
            fake.agent_setting(PERMISSION_MODE) == Some(mode(want))
        },
        Harness::labels_seen,
    );
}

fn wait_for_line(ui: &mut Harness) {
    ui.wait_until("what the setting says", |window, _, _| {
        is_visible(window, MODE_LINE)
    });
    ui.settle();
}

/// Shoots the window in each theme on the desktop, on a phone and at 175%,
/// each scrolled to `end`, and leaves it as it was.
fn shots_everywhere(ui: &mut Harness, step: &str, end: End) {
    for (size, percent, window) in [
        ("-phone", 100, PHONE),
        ("-175", 175, DESKTOP),
        ("", 100, DESKTOP),
    ] {
        scale_window(ui, percent, window);
        scroll_page(ui, end);
        shots(ui, &format!("{step}{size}"));
    }
}

/// Opens the page of `machine` at the permission mode through Add override…
/// in the setting's menu, with the keyboard.
fn add_override(ui: &mut Harness, machine: &str) {
    ui.click(MODE_MENU);
    ui.settle();
    ui.act(|window, cx| window.press("down", cx));
    ui.act(|window, cx| window.press("right", cx));
    ui.settle();
    shots(ui, "menu");
    click_menu_item(ui, machine);
    let shown = format!("Machine: {machine}");
    ui.wait_until("that machine's page", move |window, _, _| {
        label_of(window, "machine-picker-machine").as_deref() == Some(shown.as_str())
    });
    ui.settle();
}

/// A change on the page of all machines reaches those that answer. One on a
/// machine's own page is that machine's override, which the next change for
/// all leaves alone until it is removed.
#[test]
fn a_change_for_all_spares_an_override_until_it_is_removed() {
    let (local, node0) = two_that_sync();
    let mut ui = open("shared-changes", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    shots_everywhere(&mut ui, "all", End::Top);
    ui.click(BYPASS);
    ui.settle();
    ui.click("confirm-cancel");
    ui.settle();
    assert_eq!(
        node0.agent_setting(PERMISSION_MODE),
        Some(mode("supervised"))
    );
    agree_to_bypass(&mut ui, BYPASS, "bypass");
    wait_for_mode(&mut ui, &node0, "bypass");
    ui.wait_for_daemon("workstation in Bypass", |fake| {
        fake.agent_setting(PERMISSION_MODE) == Some(mode("bypass"))
    });

    add_override(&mut ui, "node0");
    ui.click(PLAN);
    wait_for_mode(&mut ui, &node0, "plan");
    wait_for_line(&mut ui);
    shots_everywhere(&mut ui, "one", End::Top);
    assert_eq!(
        ui.fake().agent_setting(PERMISSION_MODE),
        Some(mode("bypass"))
    );

    show_machine(&mut ui, "All machines");
    wait_for_line(&mut ui);
    shots_everywhere(&mut ui, "override", End::Top);
    let remove = "remove-override-behavior.permission_mode-node0";
    let removes = "Remove override…: Permission mode, node0";
    assert_eq!(ui.label(remove).as_deref(), Some(removes));
    ui.click(remove);
    question(&mut ui);
    assert_eq!(ui.label("confirm-warning").as_deref(), Some(BYPASS_ALLOWS));
    shots(&mut ui, "remove-bypass");
    ui.click("confirm-cancel");
    ui.settle();
    assert_eq!(node0.agent_setting(PERMISSION_MODE), Some(mode("plan")));
    ui.click("setting-behavior.permission_mode-supervised");
    ui.wait_for_daemon("the change for all", |fake| {
        fake.agent_setting(PERMISSION_MODE) == Some(mode("supervised"))
    });
    assert_eq!(node0.agent_setting(PERMISSION_MODE), Some(mode("plan")));

    ui.wait_until("the override can be removed", |window, _, _| {
        is_usable(window, remove)
    });
    let removes = "Remove override: Permission mode, node0";
    assert_eq!(ui.label(remove).as_deref(), Some(removes));
    ui.click(remove);
    wait_for_mode(&mut ui, &node0, "supervised");
    ui.wait_until("nothing left to say", |window, _, _| {
        !is_visible(window, MODE_LINE)
    });
}

/// A machine that went away is named above the settings, and a change for
/// all says that it is still to come there.
#[test]
fn a_change_for_all_is_pending_on_a_machine_that_is_away() {
    let (local, node0) = two_that_sync();
    let lab = machine(SharedSettings::Served);
    local.link_with(&lab);
    node0.link_with(&lab);
    let fleet = [("workstation", &local), ("node0", &node0), ("lab", &lab)];
    sync_all(&fleet, Answer::Use(0));
    edit_elsewhere(&local, COMPACT_TARGET, SettingValue::Integer(60));
    local.pass_settings_to(&lab);
    let others = [("node0", Some(&node0)), ("lab", Some(&lab))];
    let mut ui = open("shared-away", local, &others);
    open_all(&mut ui, AGENTS);
    lab.stop();
    ui.wait_until("lab named above", |window, _, _| {
        is_visible(window, "rho-settings-notes")
    });
    ui.click(BYPASS);
    let asked = question(&mut ui);
    let labs = "When lab wakes, it asks for approval.";
    assert!(asked.contains(labs), "{asked}");
    ui.click("confirm-cancel");
    ui.settle();
    agree_to_bypass(&mut ui, BYPASS, "bypass");
    wait_for_mode(&mut ui, &node0, "bypass");
    ui.wait_until("lab pending", |window, _, _| is_visible(window, MODE_LINE));
    shots_everywhere(&mut ui, "pending", End::Top);
    assert_eq!(lab.agent_setting(PERMISSION_MODE), Some(mode("supervised")));

    // The threshold, which leads the target's group, isn't reset.
    open_settings_page(&mut ui, "Advanced");
    ui.click("reset");
    let asked = question(&mut ui);
    let later = asked.lines().find(|line| line.starts_with("When lab"));
    let later = later.expect("it says what lab gets");
    assert!(later.contains("Compact target"), "{asked}");
    assert!(!later.contains("Compact threshold"), "{asked}");
}

/// A machine that hangs keeps nobody from a change for all: the question
/// names it, and it hears of the change from the others. What that allows
/// there waits for a person all the same.
#[test]
fn a_change_for_all_reaches_an_unread_machine_through_the_others() {
    let (local, node0) = two_that_sync();
    node0.pass_settings_to(&local);
    node0.hold(Answers::SharedReads);
    let mut ui = open("shared-hangs", local, &[("node0", Some(&node0))]);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Agents");
    ui.wait_until("the settings of all machines", |window, _, _| {
        is_visible(window, MODE_MENU) && is_visible(window, "rho-settings-notes")
    });
    ui.settle();
    ui.click(BYPASS);
    let asked = question(&mut ui);
    let names = "node0 can't be read now. It may also get this.";
    assert!(asked.contains(names), "{asked}");
    shots(&mut ui, "ask");
    ui.click("confirm-ok");
    ui.wait_for_daemon("workstation in Bypass", |fake| {
        fake.agent_setting(PERMISSION_MODE) == Some(mode("bypass"))
    });
    ui.fake().pass_settings_to(&node0);
    node0.release(Answers::SharedReads);
    ui.wait_until("the change waits", |window, _, _| is_usable(window, REVIEW));
    assert_eq!(
        node0.agent_setting(PERMISSION_MODE),
        Some(mode("supervised"))
    );
}

/// A machine that left a stop unanswered may sync though no other says so. A
/// change there could be an override unawares, so its settings show only once
/// it was read again.
#[test]
fn a_machine_that_left_a_stop_unanswered_takes_no_change_until_read() {
    let node0 = machine(SharedSettings::Served);
    node0.edit_agent_setting(PERMISSION_MODE, mode("supervised"));
    futures::executor::block_on(async {
        let (daemon, _events) = Daemon::connect(node0.target()).await.expect("it connects");
        daemon.start_sharing().await.expect("it starts");
    });
    let local = machine(SharedSettings::Served);
    let mut ui = open("shared-unanswered", local, &[("node0", Some(&node0))]);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Agents");
    show_machine(&mut ui, "node0");
    ui.wait_until("node0's settings", |window, _, _| is_usable(window, PLAN));

    super::shared_setup::show_sync_settings(&mut ui);
    node0.hold(Answers::SharedStops);
    node0.hold(Answers::SharedReads);
    ui.click("experimental-sync");
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_until("node0 asked to stop", |_, _, _| {
        node0.waiting(Answers::SharedStops) == 1
    });
    ui.settle();
    ui.cx.advance_clock(ANSWER_LIMIT);
    // Nothing else says that machines may sync.
    ui.wait_until("the switch off", |window, _, _| {
        is_visible(window, "sync-settings-left-node0")
            && window
                .try_find("experimental-sync")
                .and_then(|switch| switch.checked())
                == Some(false)
    });

    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    open_settings_page(&mut ui, "Agents");
    ui.act(|window, _| {
        let shown = label_of(window, "machine-picker-machine");
        assert_eq!(shown.as_deref(), Some("Machine: node0"));
        assert!(!is_visible(window, PLAN));
    });
    node0.release(Answers::SharedReads);
    ui.wait_until("node0's settings again", |window, _, _| {
        is_usable(window, PLAN)
    });
    ui.click(PLAN);
    wait_for_mode(&mut ui, &node0, "plan");
}

/// Bypass for all says what it allows though the one machine that was read has
/// it already: the one that shares another mode, and is unread, would get it.
#[test]
fn bypass_is_asked_about_while_the_machine_it_changes_is_unread() {
    let (local, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    local.edit_agent_setting(PERMISSION_MODE, mode("bypass"));
    local.link_with(&node0);
    node0.link_with(&local);
    futures::executor::block_on(async {
        for fake in [&local, &node0] {
            let (daemon, _events) = Daemon::connect(fake.target()).await.expect("it connects");
            daemon.start_sharing().await.expect("it starts");
        }
    });
    edit_elsewhere(&node0, PERMISSION_MODE, mode("plan"));
    node0.pass_settings_to(&local);
    node0.hold(Answers::SharedReads);
    let mut ui = open("shared-unread-mode", local, &[("node0", Some(&node0))]);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Agents");
    let uses = [
        "setting-behavior.permission_mode-use-0",
        "setting-behavior.permission_mode-use-1",
    ];
    ui.wait_until("both modes", |window, _, _| {
        uses.iter().all(|id| is_usable(window, *id))
    });
    let mut bypass = None;
    ui.act(|window, _| {
        let want = Some("Use Bypass…, from workstation");
        let mut uses = uses.into_iter();
        bypass = uses.find(|id| label_of(window, *id).as_deref() == want);
    });
    ui.click(bypass.expect("workstation's mode is offered, and asks"));
    ui.settle();
    assert_eq!(ui.label("confirm-warning").as_deref(), Some(BYPASS_ALLOWS));
}

/// A machine that joined with another value is a question, not an override,
/// until a person has it keep that value. Until then no one value is on
/// screen, so an override that goes to a looser one asks first.
#[test]
fn a_machine_that_joined_with_another_value_is_asked_about() {
    let (local, node0) = two_that_sync();
    let lab = machine(SharedSettings::Served);
    lab.edit_agent_setting(PERMISSION_MODE, mode("plan"));
    local.link_with(&lab);
    node0.link_with(&lab);
    futures::executor::block_on(async {
        let (daemon, _events) = Daemon::connect(lab.target()).await.expect("it connects");
        daemon.start_sharing().await.expect("it starts");
    });
    local.pass_settings_to(&lab);
    let others = [("node0", Some(&node0)), ("lab", Some(&lab))];
    let mut ui = open("shared-joined", local, &others);
    open_all(&mut ui, AGENTS);
    let keep = "keep-separate-behavior.permission_mode-lab";
    let remove = "remove-override-behavior.permission_mode-lab";
    ui.wait_until("the question", |window, _, _| is_usable(window, keep));
    ui.act(|window, _| assert!(!is_visible(window, remove)));
    shots_everywhere(&mut ui, "all", End::Top);

    show_machine(&mut ui, "node0");
    ui.click(PLAN);
    wait_for_mode(&mut ui, &node0, "plan");
    show_machine(&mut ui, "All machines");
    let node0s = "remove-override-behavior.permission_mode-node0";
    ui.wait_until("node0's override", |window, _, _| is_usable(window, node0s));
    ui.click(node0s);
    ui.settle();
    shots(&mut ui, "allow");
    ui.click("confirm-cancel");
    ui.settle();
    assert_eq!(node0.agent_setting(PERMISSION_MODE), Some(mode("plan")));

    ui.click(keep);
    ui.wait_until("its override", |window, _, _| is_usable(window, remove));
    assert_eq!(lab.agent_setting(PERMISSION_MODE), Some(mode("plan")));
}

/// A machine whose `config.toml` can't be read still syncs its settings: a
/// change to one isn't written past that, and says why.
#[test]
fn a_machine_that_cannot_say_what_it_has_takes_no_change() {
    let (local, node0) = two_that_sync();
    node0.set_file_trouble(Some(FileTrouble::Broken));
    let mut ui = open("shared-broken", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    shots(&mut ui, "all");
    show_machine(&mut ui, "node0");
    ui.click(BYPASS);
    ui.wait_until("why it wasn't saved", |window, _, _| {
        is_visible(window, MODE_PROBLEM)
    });
    ui.settle();
    shots(&mut ui, "one");
    assert_eq!(
        node0.agent_setting(PERMISSION_MODE),
        Some(mode("supervised"))
    );
}

/// A mode that a newer Rho shares is on screen though this one's settings
/// don't list it: removing an override beside it may count as agreeing to it.
#[test]
fn a_shared_mode_the_settings_do_not_list_is_shown() {
    let (local, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    local.edit_agent_setting(PERMISSION_MODE, mode("unheard"));
    node0.edit_agent_setting(PERMISSION_MODE, mode("unheard"));
    local.link_with(&node0);
    sync_all(
        &[("workstation", &local), ("node0", &node0)],
        Answer::Use(0),
    );
    let mut ui = open("shared-unlisted", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    shots(&mut ui, "all");
    // The machine's fonts decide whether its choices have room side by side.
    let mut is_list = false;
    ui.act(|window, _| is_list = is_usable(window, MODE));
    if is_list {
        ui.click(MODE);
    }
    ui.wait_until("the mode", |window, _, _| {
        window.try_find_by_label("unheard").is_some()
    });
}

/// Searching for a machine-only setting explains where to edit it; the
/// edit then reaches just the selected machine.
#[test]
fn a_machine_keeps_a_setting_of_its_own() {
    const SHELL: &str = "tools.shell";
    let (local, node0) = two_that_sync();
    let mut ui = open("shared-own", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, ADVANCED);
    search_settings(&mut ui, SHELL);
    ui.act(|window, _| {
        let elements = window.elements();
        let notes: Vec<_> = elements
            .iter()
            .filter_map(|element| element.value())
            .filter(|text| text.starts_with("Choose a machine to edit "))
            .collect();
        assert!(
            matches!(&notes[..], [note] if note.contains("Shell")),
            "{notes:?}"
        );
        assert!(!labels(window)
            .iter()
            .any(|label| label == "Shell" || label.starts_with("Shell on ")));
    });
    let before = ui.fake().agent_setting(SHELL);
    show_machine(&mut ui, "node0");
    click_label(&mut ui, "Shell");
    ui.act(|window, cx| window.press(key("ctrl-a", "cmd-a"), cx));
    ui.act(|window, cx| window.input("zsh", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.poll(
        WAIT,
        "node0's shell",
        |ui| {
            ui.frame();
            node0.agent_setting(SHELL) == Some(SettingValue::Text("zsh".into()))
        },
        Harness::labels_seen,
    );
    assert_eq!(ui.fake().agent_setting(SHELL), before);
}

/// The page stays on what it opened on while a person is on it, as a click
/// meant for one machine would otherwise change all, or the reverse. Shown
/// anew, it opens on all machines.
#[test]
fn the_page_does_not_turn_as_machines_come_and_go() {
    let (local, node0, lab) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    node0.link_with(&lab);
    lab.link_with(&node0);
    let others = [("node0", Some(&node0)), ("lab", Some(&lab))];
    let mut ui = open("shared-turn", local, &others);
    let shows = |ui: &mut Harness, label: &'static str| {
        ui.wait_until(label, move |window, _, _| {
            label_of(window, "machine-picker-machine").as_deref() == Some(label)
        });
    };
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Agents");
    ui.wait_until("the mode", |window, _, _| is_visible(window, BYPASS));

    sync_all(&[("node0", &node0), ("lab", &lab)], Answer::Use(0));
    let offers_all = |window: &Window| {
        let items = window.find_all_by_role(gpui_kit::Role::MenuItem);
        items
            .iter()
            .any(|item| item.label() == Some("All machines"))
    };
    ui.poll(
        WAIT,
        "All machines in the picker",
        |ui| {
            ui.click("machine-picker-machine");
            ui.settle();
            let offered = ui
                .cx
                .update_window(ui.window, |_, window, _| offers_all(window))
                .expect("window is open");
            ui.act(|window, cx| window.press("escape", cx));
            ui.settle();
            offered
        },
        Harness::labels_seen,
    );
    shows(&mut ui, "Machine: workstation");

    open_settings_page(&mut ui, "Appearance");
    ui.settle();
    open_settings_page(&mut ui, "Agents");
    shows(&mut ui, "Machine: All machines");
    ui.wait_until("their mode", |window, _, _| is_visible(window, MODE_MENU));

    let app = ui.app.clone();
    let machines = ui.cx.update(|cx| app.read(cx).machine_list().clone());
    for (name, fake) in [("node0", &node0), ("lab", &lab)] {
        fake.crash();
        let there = MachineId::remote(name);
        ui.wait_until("the link gone", |_, cx, app| {
            !matches!(
                app.machine_status(&there, cx),
                Some(MachineStatus::Ready { .. })
            )
        });
        fake.hold(Answers::SharedReads);
        ui.cx.update(|cx| {
            let connect = DaemonAction::Connect(MachineId::remote(name));
            crate::machines::ask(&machines, connect, cx);
        });
    }
    ui.poll(
        WAIT,
        "both back, but not yet read",
        |ui| {
            ui.frame();
            let waiting = |fake: &FakeDaemon| fake.waiting(Answers::SharedReads) > 0;
            waiting(&node0) && waiting(&lab)
        },
        Harness::labels_seen,
    );
    ui.wait_until("no settings", |window, _, _| {
        is_visible(window, "rho-settings-notes")
            && !is_visible(window, MODE_MENU)
            && !is_visible(window, BYPASS)
    });
    shows(&mut ui, "Machine: All machines");

    for fake in [&node0, &lab] {
        fake.release(Answers::SharedReads);
    }
    ui.wait_until("their mode again", |window, _, _| {
        is_visible(window, MODE_MENU)
    });
    shows(&mut ui, "Machine: All machines");
}

/// The search finds a setting that syncs by its name, as it does others.
#[test]
fn the_search_finds_a_setting_that_syncs() {
    let (local, node0) = two_that_sync();
    let mut ui = open("shared-search", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    search_settings(&mut ui, "compact threshold");
    ui.wait_until("the threshold alone", |window, _, _| {
        is_visible(window, THRESHOLD_MENU) && !is_visible(window, MODE_MENU)
    });
}

/// Two values changed apart are both offered and neither is taken until a
/// person picks one, which then holds everywhere.
#[test]
fn a_conflict_is_settled_by_the_value_picked() {
    let (local, node0) = two_that_sync();
    edit_elsewhere(&local, COMPACT_THRESHOLD, SettingValue::Integer(80));
    edit_elsewhere(&node0, COMPACT_THRESHOLD, SettingValue::Integer(70));
    local.pass_settings_to(&node0);
    node0.pass_settings_to(&local);
    let mut ui = open("shared-conflict", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, ADVANCED);
    let second = "setting-compaction.compact_threshold_percent-use-1";
    ui.wait_until("both values", |window, _, _| is_usable(window, second));
    ui.settle();
    shots_everywhere(&mut ui, "conflict", End::Top);
    let threshold = |fake: &FakeDaemon| fake.agent_setting(COMPACT_THRESHOLD);
    let (here, there) = (threshold(ui.fake()), threshold(&node0));
    assert_ne!(here, there);
    ui.click(second);
    ui.wait_until("it settled", |window, _, _| !is_visible(window, second));
    ui.wait_for_daemon("one value on both", |fake| {
        threshold(fake) == threshold(&node0)
    });
    assert!([here, there].contains(&threshold(&node0)));
}

/// A machine that joined with a value of its own while others conflict: its
/// value is offered too, since the one picked replaces it.
#[test]
fn a_conflict_also_offers_what_a_machine_joined_with() {
    let (local, node0) = two_that_sync();
    let lab = machine(SharedSettings::Served);
    lab.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(60));
    local.link_with(&lab);
    node0.link_with(&lab);
    futures::executor::block_on(async {
        let (daemon, _events) = Daemon::connect(lab.target()).await.expect("it connects");
        daemon.start_sharing().await.expect("it starts");
    });
    edit_elsewhere(&local, COMPACT_THRESHOLD, SettingValue::Integer(80));
    edit_elsewhere(&node0, COMPACT_THRESHOLD, SettingValue::Integer(70));
    local.pass_settings_to(&node0);
    node0.pass_settings_to(&local);
    local.pass_settings_to(&lab);
    let others = [("node0", Some(&node0)), ("lab", Some(&lab))];
    let mut ui = open("shared-three", local, &others);
    open_all(&mut ui, ADVANCED);
    let labs = "setting-compaction.compact_threshold_percent-use-2";
    ui.wait_until("lab's value", |window, _, _| {
        label_of(window, labs).as_deref() == Some("Use 60%, from lab")
    });
    ui.settle();
    shots(&mut ui, "all");
    ui.click(labs);
    ui.wait_until("it settled", |window, _, _| !is_visible(window, labs));
    let want = Some(SettingValue::Integer(60));
    ui.wait_for_daemon("lab's value on all three", |fake| {
        [fake, &node0, &lab]
            .iter()
            .all(|fake| fake.agent_setting(COMPACT_THRESHOLD) == want)
    });
}

/// An override is safe from a conflict between others, also if it equals one
/// of their values: Rho doesn't say that it is there, so neither can the page.
#[test]
fn settling_a_conflict_spares_an_override_the_page_cannot_name() {
    let fakes = [(); 3].map(|()| machine(SharedSettings::Served));
    let [local, node0, lab] = &fakes;
    for fake in &fakes {
        fake.edit_agent_setting(PERMISSION_MODE, mode("supervised"));
    }
    for (a, b) in [(local, node0), (local, lab), (node0, lab)] {
        a.link_with(b);
    }
    let fleet = [("workstation", local), ("node0", node0), ("lab", lab)];
    sync_all(&fleet, Answer::Use(0));
    override_elsewhere(node0, PERMISSION_MODE, mode("plan"));
    edit_elsewhere(local, PERMISSION_MODE, mode("plan"));
    edit_elsewhere(lab, PERMISSION_MODE, mode("bypass"));
    for from in &fakes {
        for to in &fakes {
            if !std::ptr::eq(from, to) {
                from.pass_settings_to(to);
            }
        }
    }
    let [local, node0, lab] = fakes;
    let others = [("node0", Some(&node0)), ("lab", Some(&lab))];
    let mut ui = open("shared-spared", local, &others);
    open_all(&mut ui, AGENTS);
    let uses = [
        "setting-behavior.permission_mode-use-0",
        "setting-behavior.permission_mode-use-1",
    ];
    ui.wait_until("both modes", |window, _, _| {
        uses.iter().all(|id| is_usable(window, *id))
    });
    ui.settle();
    shots(&mut ui, "all");
    let mut bypass = None;
    ui.act(|window, _| {
        let want = Some("Use Bypass…, from lab");
        let mut uses = uses.into_iter();
        bypass = uses.find(|id| label_of(window, *id).as_deref() == want);
    });
    agree_to_bypass(&mut ui, bypass.expect("lab's mode is offered"), "bypass");
    let remove = "remove-override-behavior.permission_mode-node0";
    ui.wait_until("node0's override", |window, _, _| is_usable(window, remove));
    ui.settle();
    shots(&mut ui, "settled");
    ui.wait_for_daemon("workstation in Bypass", |fake| {
        fake.agent_setting(PERMISSION_MODE) == Some(mode("bypass"))
    });
    assert_eq!(node0.agent_setting(PERMISSION_MODE), Some(mode("plan")));
}

fn model(model: &str) -> SettingValue {
    SettingValue::Model(ModelSelection::Rho {
        provider: "fake".to_owned(),
        model: model.to_owned(),
    })
}

/// A machine in Supervised whose settings list the permission classifier.
fn classified(classifier: Option<&str>) -> FakeDaemon {
    let fake = FakeDaemon::start(Script {
        mesh: MeshMethods::JoinOnce,
        shared_settings: SharedSettings::Served,
        permission_classifier: PermissionClassifier::Listed,
        ..Script::default()
    });
    fake.edit_agent_setting(PERMISSION_MODE, mode("supervised"));
    if let Some(classifier) = classifier {
        fake.edit_agent_setting(PERMISSION_CLASSIFIER, model(classifier));
    }
    fake
}

/// Auto must not strand a user without the model required to enable it.
#[test]
fn auto_points_to_the_classifier_before_it_can_be_enabled() {
    let mut ui = open("settings-classifier", classified(None), &[]);
    open_settings(&mut ui);
    search_settings(&mut ui, "What agents may do without asking");
    let picker = "setting-internal_agents.permission-classifier";
    ui.wait_until("the classifier before Auto", |window, _, _| {
        is_usable(window, picker)
    });
    ui.click("setting-behavior.permission_mode-auto");
    ui.wait_for_label(
        "setting-internal_agents.permission-classifier-problem",
        "Choose a model here first.",
    );
    assert_eq!(
        ui.fake().agent_setting(PERMISSION_MODE),
        Some(mode("supervised"))
    );
    ui.click(picker);
    ui.click("setting-model-fake/small");
    ui.wait_for_daemon("the classifier saved", |fake| {
        fake.agent_setting(PERMISSION_CLASSIFIER) == Some(model("small"))
    });
    ui.click("setting-behavior.permission_mode-auto");
    ui.wait_for_daemon("Auto enabled", |fake| {
        fake.agent_setting(PERMISSION_MODE) == Some(mode("auto"))
    });
}

/// `fake` starts to sync, and hears from `other` what is shared.
fn joins(fake: &FakeDaemon, other: &FakeDaemon) {
    futures::executor::block_on(async {
        let (daemon, _events) = Daemon::connect(fake.target()).await.expect("it connects");
        daemon.start_sharing().await.expect("it starts");
    });
    other.pass_settings_to(fake);
}

/// Scrolls the page down from its top until control `id` shows.
fn scroll_to(ui: &mut Harness, id: &'static str) {
    scroll_page(ui, End::Top);
    ui.poll(
        WAIT,
        id,
        |ui| {
            let mut shows = false;
            ui.act(|window, _| shows = is_visible(window, id));
            // Once more when it shows, as only its edge may.
            let delta = gpui_kit::point(px(0.), px(-100.));
            let delta = gpui_kit::ScrollDelta::Pixels(delta);
            ui.act(|window, cx| window.scroll("settings-view", delta, cx));
            ui.cx.advance_clock(Duration::from_secs(2));
            ui.frame();
            shows
        },
        Harness::labels_seen,
    );
}

/// Where several machines wait for approval of the shared value, picking it
/// asks for one after the other.
#[test]
fn a_value_that_several_machines_wait_to_allow_is_reviewed_on_each() {
    let local = classified(Some("small"));
    let fakes = [Some("small"), None, None].map(classified);
    let [node0, lab, mac] = &fakes;
    for fake in &fakes {
        local.link_with(fake);
    }
    lab.link_with(mac);
    sync_all(&[("workstation", &local), ("node0", node0)], Answer::Use(0));
    joins(lab, &local);
    joins(mac, &local);
    let others = [
        ("node0", Some(node0)),
        ("lab", Some(lab)),
        ("mac", Some(mac)),
    ];
    let mut ui = open("shared-reviews", local, &others);
    open_all(&mut ui, AGENTS);
    for fake in [lab, mac] {
        let shared = "setting-internal_agents.permission-classifier-use-0";
        scroll_to(&mut ui, shared);
        ui.click(shared);
        question(&mut ui);
        assert_eq!(fake.agent_setting(PERMISSION_CLASSIFIER), None);
        ui.click("confirm-ok");
        ui.poll(
            WAIT,
            "its classifier",
            |ui| {
                ui.frame();
                fake.agent_setting(PERMISSION_CLASSIFIER) == Some(model("small"))
            },
            Harness::labels_seen,
        );
        ui.settle();
    }
}

/// A machine that joined, where the shared value allows more than its text
/// says: picking it says so there, and a person can review and allow it.
#[test]
fn a_value_picked_for_a_joined_machine_says_that_it_needs_approval() {
    let (local, lab) = (classified(Some("small")), classified(None));
    let node0 = classified(Some("small"));
    for (a, b) in [(&local, &node0), (&local, &lab), (&node0, &lab)] {
        a.link_with(b);
    }
    sync_all(
        &[("workstation", &local), ("node0", &node0)],
        Answer::Use(0),
    );
    joins(&lab, &local);
    let others = [("node0", Some(&node0)), ("lab", Some(&lab))];
    let mut ui = open("shared-pick", local, &others);
    open_all(&mut ui, AGENTS);
    scroll_page(&mut ui, End::Bottom);
    let shared = "setting-internal_agents.permission-classifier-use-0";
    let labels = ["Use small…, from workstation", "Unset, from lab"];
    ui.act(|window, _| {
        assert_eq!(label_of(window, shared).as_deref(), Some(labels[0]));
        let labs = "setting-internal_agents.permission-classifier-use-1";
        assert_eq!(label_of(window, labs).as_deref(), Some(labels[1]));
    });
    shots_everywhere(&mut ui, "all", End::Bottom);
    ui.click(shared);
    let asked = question(&mut ui);
    assert!(asked.starts_with("From workstation\n"), "{asked}");
    shots(&mut ui, "review");
    assert_eq!(lab.agent_setting(PERMISSION_CLASSIFIER), None);
    ui.click("confirm-ok");
    ui.poll(
        WAIT,
        "lab's classifier",
        |ui| {
            ui.frame();
            lab.agent_setting(PERMISSION_CLASSIFIER) == Some(model("small"))
        },
        Harness::labels_seen,
    );
}

/// Whether control `id` lies between the sides of the element `within`. A
/// page scrolls down to it, but never across.
fn is_between_sides(ui: &mut Harness, id: &'static str, within: &'static str) -> bool {
    let mut inside = false;
    ui.act(|window, _| {
        let page = window.find(within).bounds();
        let at = window.find(id).bounds();
        inside = page.left() <= at.left() && at.right() <= page.right();
    });
    inside
}

/// However long the values are, each button that answers for one stays in
/// its question or on its page, in a wide window and on a phone, and the
/// question says both values whole.
#[test]
fn buttons_stay_in_sight_beside_long_values() {
    const SHARED: &str = "accounts/example/models/qwen3-coder-480b-a35b-instruct-long-context";
    const OWN: &str = "us.anthropic.claude-sonnet-4-5-20250929-v1:0-extended-thinking-preview";
    const PICKS: [&str; 2] = [
        "setting-internal_agents.permission-classifier-use-0",
        "setting-internal_agents.permission-classifier-use-1",
    ];
    const APPROVE: &str = "review-internal_agents.permission-classifier-node0";
    const USE: &str = "use-shared-internal_agents.permission-classifier-lab";

    // node0 waits for approval, and lab joins with another value.
    let [local, node0, lab] = [(); 3].map(|()| classified(Some(OWN)));
    for (a, b) in [(&local, &node0), (&local, &lab), (&node0, &lab)] {
        a.link_with(b);
    }
    sync_all(
        &[("workstation", &local), ("node0", &node0)],
        Answer::Use(0),
    );
    edit_elsewhere(&local, PERMISSION_CLASSIFIER, model(SHARED));
    local.pass_settings_to(&node0);
    joins(&lab, &local);
    let others = [("node0", Some(&node0)), ("lab", Some(&lab))];
    let mut ui = open("shared-long", local, &others);
    open_all(&mut ui, AGENTS);

    let mut cut_off = Vec::new();
    for (page, opens, on_page, answers) in [
        (
            "All machines",
            APPROVE,
            &[PICKS[0], PICKS[1], APPROVE][..],
            &["confirm-cancel", "confirm-other", "confirm-ok"][..],
        ),
        ("lab", USE, &[USE], &["confirm-cancel", "confirm-ok"]),
    ] {
        show_machine(&mut ui, page);
        for (size, name) in [(DESKTOP, "wide"), (PHONE, "phone")] {
            scale_window(&mut ui, 100, size);
            scroll_page(&mut ui, End::Bottom);
            let step = format!("{page}-{name}").replace(' ', "-");
            shots(&mut ui, &step);
            for &id in on_page {
                if !is_between_sides(&mut ui, id, "settings-view") {
                    cut_off.push(format!("{step}: {id}"));
                }
            }
        }
        scale_window(&mut ui, 100, DESKTOP);
        scroll_to(&mut ui, opens);
        ui.click(opens);
        let asked = question(&mut ui);
        let change = format!("fake/{OWN} → fake/{SHARED}");
        assert!(asked.contains(&change), "{asked}");
        for (size, name) in [(DESKTOP, "wide"), (PHONE, "phone")] {
            scale_window(&mut ui, 100, size);
            let step = format!("{page}-{name}-question").replace(' ', "-");
            shots(&mut ui, &step);
            for &id in answers {
                if !is_in_dialog(&mut ui, id) {
                    cut_off.push(format!("{step}: {id}"));
                }
            }
        }
        scale_window(&mut ui, 100, DESKTOP);
        ui.click("confirm-cancel");
        ui.settle();
        scroll_page(&mut ui, End::Top);
    }
    assert_eq!(cut_off, Vec::<String>::new());
}

/// A looser mode from another machine waits until a person was shown what it
/// allows and agreed. Changing another setting of its group for all doesn't
/// agree for them.
#[test]
fn a_looser_mode_waits_until_a_person_reviews_it() {
    let (local, node0) = (classified(Some("small")), classified(Some("small")));
    local.link_with(&node0);
    node0.link_with(&local);
    let fleet = [("workstation", &local), ("node0", &node0)];
    sync_all(&fleet, Answer::Use(0));
    edit_elsewhere(&local, PERMISSION_MODE, mode("bypass"));
    local.pass_settings_to(&node0);
    let mut ui = open("shared-approval", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    ui.wait_until("the change waits", |window, _, _| is_usable(window, REVIEW));
    ui.settle();
    shots_everywhere(&mut ui, "all", End::Top);

    scroll_page(&mut ui, End::Bottom);
    ui.click("setting-internal_agents.permission-classifier");
    let large = "setting-model-fake/large";
    ui.wait_until("the models", |window, _, _| is_visible(window, large));
    shots(&mut ui, "models");
    ui.act(|window, cx| window.click(large, cx));
    ui.wait_for_daemon("another classifier", move |fake| {
        fake.agent_setting(PERMISSION_CLASSIFIER) == Some(model("large"))
    });
    ui.settle();
    assert_eq!(
        node0.agent_setting(PERMISSION_MODE),
        Some(mode("supervised"))
    );

    show_machine(&mut ui, "node0");
    ui.wait_until("the review", |window, _, _| is_usable(window, REVIEW));
    shots_everywhere(&mut ui, "one", End::Top);
    ui.click(REVIEW);
    ui.settle();
    shots(&mut ui, "review");
    ui.click("confirm-cancel");
    ui.settle();
    assert_eq!(
        node0.agent_setting(PERMISSION_MODE),
        Some(mode("supervised"))
    );
    ui.click(REVIEW);
    ui.settle();
    scale_window(&mut ui, 100, PHONE);
    shots(&mut ui, "review-phone");
    scale_window(&mut ui, 100, DESKTOP);
    ui.click("confirm-ok");
    wait_for_mode(&mut ui, &node0, "bypass");
}

/// A change from another machine can be turned down: the machine then keeps
/// what it has as its override.
#[test]
fn a_change_from_another_machine_can_be_turned_down() {
    let (local, node0) = two_that_sync();
    edit_elsewhere(&local, PERMISSION_MODE, mode("bypass"));
    local.pass_settings_to(&node0);
    let mut ui = open("shared-turned-down", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    ui.wait_until("the change waits", |window, _, _| is_usable(window, REVIEW));
    ui.click(REVIEW);
    let asked = question(&mut ui);
    assert!(asked.starts_with("From workstation\n"), "{asked}");
    assert!(asked.contains("Supervised → Bypass"), "{asked}");
    ui.click("confirm-other");
    ui.wait_until("node0's override", |window, _, _| {
        is_usable(window, "remove-override-behavior.permission_mode-node0")
    });
    assert_eq!(
        node0.agent_setting(PERMISSION_MODE),
        Some(mode("supervised"))
    );
}

/// What a newer Rho allows and this app can't name is never offered for
/// approval, on either page.
#[test]
fn an_effect_the_app_cannot_name_cannot_be_approved() {
    let (local, node0) = two_that_sync();
    node0.name_an_unknown_effect();
    edit_elsewhere(&local, PERMISSION_MODE, mode("plan"));
    local.pass_settings_to(&node0);
    let mut ui = open("shared-unknown", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    wait_for_line(&mut ui);
    ui.act(|window, _| assert!(!is_visible(window, REVIEW)));
    shots(&mut ui, "all");
    show_machine(&mut ui, "node0");
    wait_for_line(&mut ui);
    ui.act(|window, _| assert!(!is_visible(window, REVIEW)));
    shots(&mut ui, "one");
}

/// A setting each machine keeps for itself changes on all of them only once
/// a person saw what changes where.
#[test]
fn a_separate_setting_asks_before_it_is_shared() {
    let (local, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    node0.edit_agent_setting(PERMISSION_MODE, mode("supervised"));
    local.link_with(&node0);
    let fleet = [("workstation", &local), ("node0", &node0)];
    sync_all(&fleet, Answer::KeepSeparate);
    let mut ui = open("shared-separate", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    shots_everywhere(&mut ui, "all", End::Top);
    pick_plan(&mut ui);
    shots(&mut ui, "ask");
    ui.click("confirm-cancel");
    ui.settle();
    assert_eq!(
        node0.agent_setting(PERMISSION_MODE),
        Some(mode("supervised"))
    );
    pick_plan(&mut ui);
    ui.click("confirm-ok");
    wait_for_mode(&mut ui, &node0, "plan");
    ui.wait_for_daemon("workstation in Plan", |fake| {
        fake.agent_setting(PERMISSION_MODE) == Some(mode("plan"))
    });
}

/// Two machines that keep the compaction group separately, as they start
/// compacting at different points.
fn two_that_differ() -> (FakeDaemon, FakeDaemon) {
    let (local, node0) = (
        machine(SharedSettings::Served),
        machine(SharedSettings::Served),
    );
    node0.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(70));
    local.link_with(&node0);
    node0.link_with(&local);
    let fleet = [("workstation", &local), ("node0", &node0)];
    sync_all(&fleet, Answer::KeepSeparate);
    (local, node0)
}

/// Types `target` as the compact target of all machines, and reads what that
/// asks.
fn type_target(ui: &mut Harness, target: &str) -> String {
    type_percent(ui, "Compact target", target)
}

fn type_percent(ui: &mut Harness, setting: &str, target: &str) -> String {
    enter_percent(ui, setting, target);
    question(ui)
}

fn enter_percent(ui: &mut Harness, setting: &str, target: &str) {
    click_label(ui, setting);
    ui.act(|window, cx| window.press(key("ctrl-a", "cmd-a"), cx));
    ui.act(|window, cx| window.input(target, cx));
    ui.act(|window, cx| window.press("enter", cx));
}

/// Two that keep values of their own, and lab, which keeps none and whose
/// daemon is stopped by [`open_without_lab`].
fn two_that_keep_theirs() -> [FakeDaemon; 3] {
    let (local, node0) = two_that_differ();
    let lab = machine(SharedSettings::Served);
    local.link_with(&lab);
    node0.link_with(&lab);
    let fleet = [("workstation", &local), ("node0", &node0), ("lab", &lab)];
    sync_all(&fleet, Answer::KeepSeparate);
    override_elsewhere(&local, COMPACT_THRESHOLD, SettingValue::Integer(60));
    override_elsewhere(&node0, COMPACT_THRESHOLD, SettingValue::Integer(75));
    [local, node0, lab]
}

/// Settings for all machines, once `lab` was read and then went away.
fn open_without_lab(
    name: &'static str,
    local: FakeDaemon,
    [node0, lab]: [&FakeDaemon; 2],
    page: (&str, &'static str),
) -> Harness {
    let others = [("node0", Some(node0)), ("lab", Some(lab))];
    let mut ui = open(name, local, &others);
    open_all(&mut ui, page);
    lab.stop();
    ui.wait_until("lab named above", |window, _, _| {
        is_visible(window, "rho-settings-notes")
    });
    ui
}

/// The compact threshold and target of `fake`.
fn compaction(fake: &FakeDaemon) -> [Option<SettingValue>; 2] {
    [COMPACT_THRESHOLD, COMPACT_TARGET].map(|key| fake.agent_setting(key))
}

fn percents(threshold: u64, target: u64) -> [Option<SettingValue>; 2] {
    [threshold, target].map(|percent| Some(SettingValue::Integer(percent)))
}

/// What `fake` holds as shared of `key`'s group.
fn shared_of(fake: &FakeDaemon, key: &str) -> Shared {
    futures::executor::block_on(async {
        let (_, seen) = read_elsewhere(fake).await;
        seen.row(&SettingKey::new(key)).shared
    })
}

fn is_shared(fake: &FakeDaemon) -> bool {
    matches!(shared_of(fake, COMPACT_THRESHOLD), Shared::Value(_))
}

/// Settings of one group are only shared together. A change of one for all
/// machines takes the others from a machine that nobody had keep its own,
/// not from the one that keeps them, which goes on doing so.
#[test]
fn a_kept_value_does_not_go_out_with_its_group() {
    let (local, node0) = two_that_differ();
    override_elsewhere(&local, COMPACT_THRESHOLD, SettingValue::Integer(60));
    let kept = compaction(&local);
    let mut ui = open("shared-kept", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, ADVANCED);
    shots(&mut ui, "all");
    let asked = type_target(&mut ui, "40");
    shots(&mut ui, "ask");
    ui.click("confirm-ok");
    ui.poll(
        WAIT,
        "node0's target",
        |ui| {
            ui.frame();
            node0.agent_setting(COMPACT_TARGET) == Some(SettingValue::Integer(40))
        },
        Harness::labels_seen,
    );
    ui.settle();
    assert_eq!(compaction(&node0), percents(70, 40), "{asked}");
    assert_eq!(compaction(ui.fake()), kept, "{asked}");
    assert!(asked.contains("workstation keeps 60%"), "{asked}");
}

/// The same for the mode, which is one group with its classifier: Bypass kept
/// on one machine reaches no other with a classifier picked for all.
#[test]
fn a_kept_mode_does_not_go_out_with_the_classifier() {
    let (local, node0) = (classified(Some("large")), classified(Some("small")));
    local.link_with(&node0);
    let fleet = [("workstation", &local), ("node0", &node0)];
    sync_all(&fleet, Answer::KeepSeparate);
    override_elsewhere(&local, PERMISSION_MODE, mode("bypass"));
    let mut ui = open("shared-kept-mode", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    scroll_page(&mut ui, End::Bottom);
    ui.click("setting-internal_agents.permission-classifier");
    let large = "setting-model-fake/large";
    ui.wait_until("the models", |window, _, _| is_visible(window, large));
    ui.act(|window, cx| window.click(large, cx));
    let asked = question(&mut ui);
    assert_eq!(ui.label("confirm-warning"), None, "{asked}");
    ui.click("confirm-ok");
    ui.poll(
        WAIT,
        "node0's classifier",
        |ui| {
            ui.frame();
            node0.agent_setting(PERMISSION_CLASSIFIER) == Some(model("large"))
        },
        Harness::labels_seen,
    );
    ui.settle();
    assert_eq!(
        node0.agent_setting(PERMISSION_MODE),
        Some(mode("supervised"))
    );
    assert_eq!(
        ui.fake().agent_setting(PERMISSION_MODE),
        Some(mode("bypass"))
    );
    assert_eq!(
        ui.fake().agent_setting(PERMISSION_CLASSIFIER),
        Some(model("large"))
    );
}

/// A machine whose network went is dialed again for as long as that lasts.
/// Meanwhile it is away, and still read as it was, not being read for good.
#[cfg(unix)]
#[test]
fn a_machine_whose_network_went_is_away() {
    let (local, there) = two_that_differ();
    override_elsewhere(&local, COMPACT_THRESHOLD, SettingValue::Integer(60));
    let (_dir, there, sshd, mut ui) =
        super::reconnect::open_box_beside("shared-network", local, there);
    open_all(&mut ui, ADVANCED);
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("box named above", |window, _, _| {
        is_visible(window, "rho-settings-notes")
    });
    ui.cx.advance_clock(super::reconnect::PAST_A_MOMENT);
    ui.settle();
    let asked = type_target(&mut ui, "40");
    assert!(asked.contains("box may use it when it wakes"), "{asked}");
    ui.click("confirm-cancel");
    ui.settle();
    assert_eq!(compaction(&there), percents(70, 50));
}

/// A machine that is away goes on keeping its values once it hears of what
/// was shared meanwhile.
#[test]
fn a_machine_that_was_away_goes_on_keeping_its_values() {
    let (local, node0) = two_that_differ();
    override_elsewhere(&node0, COMPACT_THRESHOLD, SettingValue::Integer(60));
    let kept = compaction(&node0);
    let mut ui = open("shared-kept-away", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, ADVANCED);
    node0.stop();
    ui.wait_until("node0 named above", |window, _, _| {
        is_visible(window, "rho-settings-notes")
    });
    let asked = type_target(&mut ui, "40");
    assert!(!asked.contains("When node0"), "{asked}");
    ui.click("confirm-ok");
    ui.wait_for_daemon("the target", |fake| {
        fake.agent_setting(COMPACT_TARGET) == Some(SettingValue::Integer(40))
    });
    ui.settle();
    assert_eq!(compaction(ui.fake()), percents(85, 40));
    ui.fake().pass_settings_to(&node0);
    assert_eq!(compaction(&node0), kept);
}

/// Where every machine that answers keeps its own, a change for all is asked
/// about with all it shares, whose values those are and who can use them.
#[test]
fn a_kept_value_is_shared_only_after_a_yes_to_it() {
    let [local, node0, lab] = two_that_keep_theirs();
    let kept = [&local, &node0, &lab].map(compaction);
    let mut ui = open_without_lab("shared-kept-both", local, [&node0, &lab], ADVANCED);
    let asked = type_target(&mut ui, "40");
    let lines = [
        "From workstation: 60%",
        "lab may use it when it wakes",
        "workstation keeps 60%, target 50%",
        "node0 keeps 75%, target 50%",
    ];
    assert!(asked.starts_with(&lines.join("\n")), "{asked}");
    ui.act(|window, _| {
        let title = "Share Compact threshold 60%, target 40% with all machines?";
        assert!(window.try_find_by_label(title).is_some());
    });
    scale_window(&mut ui, 100, PHONE);
    shots(&mut ui, "ask-phone");
    scale_window(&mut ui, 100, DESKTOP);
    shots(&mut ui, "ask");
    ui.click("confirm-cancel");
    ui.settle();
    assert!(!is_shared(ui.fake()));

    type_target(&mut ui, "40");
    ui.click("confirm-ok");
    ui.poll(
        WAIT,
        "the shared value",
        |ui| {
            ui.frame();
            is_shared(ui.fake()) && is_shared(&node0)
        },
        Harness::labels_seen,
    );
    ui.settle();
    ui.fake().pass_settings_to(&lab);
    assert_eq!([ui.fake(), &node0, &lab].map(compaction), kept);
}

/// Where every machine keeps its own, nobody would use a shared value: the
/// setting says so, and nothing is asked or sent.
#[test]
fn a_value_no_machine_would_use_is_not_shared() {
    let (local, node0) = two_that_differ();
    override_elsewhere(&local, COMPACT_THRESHOLD, SettingValue::Integer(60));
    override_elsewhere(&node0, COMPACT_THRESHOLD, SettingValue::Integer(75));
    let lab = machine(SharedSettings::Served);
    local.link_with(&lab);
    node0.link_with(&lab);
    let others = [("node0", Some(&node0)), ("lab", Some(&lab))];
    let mut ui = open("shared-kept-every", local, &others);
    open_all(&mut ui, ADVANCED);
    enter_percent(&mut ui, "Compact target", "40");
    ui.settle();
    let problem = "setting-compaction.compact_target_percent-problem";
    let why = "Not saved: every machine has an override.";
    assert_eq!(ui.label(problem).as_deref(), Some(why));
    ui.act(|window, _| assert!(!is_visible(window, "confirm-ok")));
    scale_window(&mut ui, 100, PHONE);
    shots(&mut ui, "all-phone");
    scale_window(&mut ui, 100, DESKTOP);
    shots(&mut ui, "all");
    assert!(!is_shared(ui.fake()) && !is_shared(&node0));

    // Until a machine syncs that would use it.
    joins(&lab, ui.fake());
    ui.wait_until("nothing said any more", |window, _, _| {
        !is_visible(window, problem)
    });
}

/// A kept Bypass that would go out with the classifier is named, with what
/// it allows.
#[test]
fn a_kept_bypass_is_shared_only_with_its_warning() {
    let [local, node0, lab] = [Some("large"), Some("small"), Some("small")].map(classified);
    for (a, b) in [(&local, &node0), (&local, &lab), (&node0, &lab)] {
        a.link_with(b);
    }
    let fleet = [("workstation", &local), ("node0", &node0), ("lab", &lab)];
    sync_all(&fleet, Answer::KeepSeparate);
    override_elsewhere(&local, PERMISSION_MODE, mode("bypass"));
    override_elsewhere(&node0, PERMISSION_MODE, mode("plan"));
    let mut ui = open_without_lab("shared-kept-bypass", local, [&node0, &lab], AGENTS);
    ui.click("setting-internal_agents.permission-classifier");
    let small = "setting-model-fake/small";
    ui.wait_until("the models", |window, _, _| is_visible(window, small));
    ui.act(|window, cx| window.click(small, cx));
    let asked = question(&mut ui);
    assert!(asked.contains("From workstation: Bypass"), "{asked}");
    assert_eq!(ui.label("confirm-warning").as_deref(), Some(BYPASS_ALLOWS));
    shots(&mut ui, "ask");
}

/// A change that is asked about while another to its group is on its way is
/// made as the question had it, or not at all.
#[test]
fn a_second_change_does_not_share_what_its_question_did_not_say() {
    let [local, node0, lab] = two_that_keep_theirs();
    let mut ui = open_without_lab("shared-kept-twice", local, [&node0, &lab], ADVANCED);
    for fake in [ui.fake(), &node0] {
        fake.hold(Answers::SharedWrites);
    }
    type_target(&mut ui, "40");
    ui.click("confirm-ok");
    ui.settle();
    let asked = type_percent(&mut ui, "Compact threshold", "65");
    assert!(asked.contains("From workstation: target 50%"), "{asked}");
    ui.click("confirm-ok");
    ui.settle();
    for fake in [ui.fake(), &node0] {
        fake.release(Answers::SharedWrites);
    }
    ui.wait_until("why not", |window, _, _| {
        is_visible(
            window,
            "setting-compaction.compact_threshold_percent-problem",
        )
    });
    let shared = shared_of(ui.fake(), COMPACT_THRESHOLD);
    let Shared::Value(side) = shared else {
        panic!("the first change is shared alone: {shared:?}");
    };
    let percents = [COMPACT_TARGET, COMPACT_THRESHOLD].map(SettingKey::new);
    let [target, threshold] = percents;
    let expected = vec![
        SettingChange::Set {
            key: target,
            value: SettingValue::Integer(40),
        },
        SettingChange::Set {
            key: threshold,
            value: SettingValue::Integer(60),
        },
    ];
    assert_eq!(side.value, expected);
}

/// A value that someone keeps while the question is open isn't what the
/// person agreed to share.
#[test]
fn a_value_kept_while_the_question_is_open_is_not_shared() {
    let (local, node0) = two_that_differ();
    let mut ui = open("shared-kept-since", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, ADVANCED);
    type_target(&mut ui, "40");
    override_elsewhere(ui.fake(), COMPACT_THRESHOLD, SettingValue::Integer(60));
    ui.wait_until("the override read", |window, _, _| {
        let line = window.try_find_by_label("Override on workstation: 60%");
        line.is_some()
    });
    ui.settle();
    ui.click("confirm-ok");
    ui.wait_until("why not", |window, _, _| {
        is_visible(window, "setting-compaction.compact_target_percent-problem")
    });
    assert!(!is_shared(ui.fake()));
    assert_eq!(compaction(&node0), percents(70, 50));
}

/// A reset says that the default is Bypass and what that allows, also over a
/// change that no machine has yet.
#[test]
fn a_reset_to_bypass_says_what_it_allows() {
    let machine = || {
        FakeDaemon::start(Script {
            mesh: MeshMethods::JoinOnce,
            shared_settings: SharedSettings::Served,
            default_mode: Some("bypass"),
            ..Script::default()
        })
    };
    let (local, node0) = (machine(), machine());
    node0.edit_agent_setting(PERMISSION_MODE, mode("supervised"));
    local.link_with(&node0);
    let fleet = [("workstation", &local), ("node0", &node0)];
    sync_all(&fleet, Answer::KeepSeparate);
    let mut ui = open("shared-reset", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    for fake in [ui.fake(), &node0] {
        fake.hold(Answers::SharedWrites);
    }
    pick_plan(&mut ui);
    ui.click("confirm-ok");
    ui.poll(
        WAIT,
        "Plan on its way",
        |ui| {
            ui.frame();
            [ui.fake(), &node0]
                .iter()
                .any(|fake| fake.waiting(Answers::SharedWrites) > 0)
        },
        Harness::labels_seen,
    );
    ui.click("reset");
    let asked = question(&mut ui);
    assert!(asked.contains("Permission mode: Plan → Bypass"), "{asked}");
    assert_eq!(ui.label("confirm-warning").as_deref(), Some(BYPASS_ALLOWS));
    shots(&mut ui, "bypass");
    ui.click("confirm-cancel");
    for fake in [ui.fake(), &node0] {
        fake.release(Answers::SharedWrites);
    }
    wait_for_mode(&mut ui, &node0, "plan");
}

/// Machines whose Rho chooses the compaction percentages share that, and one
/// with numbers of its own says what it would go back to: a reset of both at
/// once leaves them automatic, though one alone wouldn't. Its override can be
/// removed beside a number of all, which has a reset of its own.
#[test]
fn numbers_of_one_machine_say_the_others_are_automatic() {
    const LINE: &str = "setting-compaction.compact_threshold_percent-line-0";
    let automatic = || {
        FakeDaemon::start(Script {
            mesh: MeshMethods::JoinOnce,
            shared_settings: SharedSettings::Served,
            compaction: Compaction::Automatic,
            ..Script::default()
        })
    };
    let (local, node0) = (automatic(), automatic());
    local.link_with(&node0);
    node0.link_with(&local);
    let fleet = [("workstation", &local), ("node0", &node0)];
    sync_all(&fleet, Answer::Use(0));
    let mut ui = open("shared-automatic", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, ADVANCED);
    shots(&mut ui, "all");
    let says = |ui: &mut Harness, line: &'static str| {
        ui.wait_until(line, |window, _, _| {
            label_of(window, LINE).as_deref() == Some(line)
        });
        ui.settle();
    };
    override_elsewhere(&node0, COMPACT_THRESHOLD, SettingValue::Integer(40));
    says(&mut ui, "Override on node0: 40%");
    shots_everywhere(&mut ui, "override", End::Top);

    show_machine(&mut ui, "node0");
    says(&mut ui, "All machines: Automatic");
    ui.click("reset");
    let asked = question(&mut ui);
    assert!(asked.contains("threshold: 40% → Automatic"), "{asked}");
    ui.click("confirm-cancel");
    ui.settle();

    enter_percent(&mut ui, "Compact target", "6");
    ui.wait_for_daemon("the target saved", |_| {
        compaction(&node0) == percents(40, 6)
    });
    ui.settle();
    shots_everywhere(&mut ui, "own", End::Top);
    let buttons = |ui: &mut Harness| {
        let mut shown = [false; 2];
        ui.act(|window, _| {
            shown = [
                "remove-override-compaction.compact_target_percent-node0",
                "setting-compaction.compact_target_percent-reset",
            ]
            .map(|id| window.try_find(id).is_some());
        });
        shown
    };
    assert_eq!(buttons(&mut ui), [true, false], "both take back one number");
    ui.click("reset");
    let asked = question(&mut ui);
    for change in ["threshold: 40% → Automatic", "target: 6% → Automatic"] {
        assert!(asked.contains(change), "{asked}");
    }
    shots(&mut ui, "reset");
    ui.click("confirm-ok");
    ui.wait_for_daemon("both automatic", |_| compaction(&node0) == [None, None]);
    ui.settle();

    show_machine(&mut ui, "All machines");
    enter_percent(&mut ui, "Compact target", "30");
    let target = SettingChange::Set {
        key: SettingKey::new(COMPACT_TARGET),
        value: SettingValue::Integer(30),
    };
    // Else it could cross the override.
    ui.wait_for_daemon("node0 told of the target of all", |_| {
        matches!(shared_of(&node0, COMPACT_THRESHOLD),
            Shared::Value(side) if side.value.contains(&target))
    });
    override_elsewhere(&node0, COMPACT_THRESHOLD, SettingValue::Integer(45));
    says(&mut ui, "Override on node0: 45%");
    assert_eq!(buttons(&mut ui), [true, true], "each takes back its own");
}

/// A change no machine took says so at its setting and changes nothing.
#[test]
fn a_change_for_all_that_is_refused_says_so() {
    let (local, node0) = two_that_sync();
    let mut ui = open("shared-refused", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    for fake in [ui.fake(), &node0] {
        fake.set_file_trouble(Some(FileTrouble::BeingSaved));
    }
    ui.click(PLAN);
    ui.wait_until("why it wasn't saved", |window, _, _| {
        is_visible(window, MODE_PROBLEM)
    });
    ui.settle();
    shots(&mut ui, "problem");
    for fake in [ui.fake(), &node0] {
        assert_eq!(
            fake.agent_setting(PERMISSION_MODE),
            Some(mode("supervised"))
        );
    }
}

/// A machine that hangs as it is to publish a change for all ends it: the
/// setting says so, though the others only lack what it was to pass on, and
/// the next change to that setting goes out.
#[test]
fn a_machine_that_hangs_during_a_change_lets_the_next_one_out() {
    let (local, node0) = two_that_sync();
    let mut ui = open("shared-stuck", local, &[("node0", Some(&node0))]);
    open_all(&mut ui, AGENTS);
    ui.fake().hold(Answers::SharedWrites);
    ui.click(PLAN);
    ui.wait_for_daemon("workstation asked", |fake| {
        fake.waiting(Answers::SharedWrites) == 1
    });
    ui.settle();
    ui.cx.advance_clock(ANSWER_LIMIT);
    ui.wait_until("why it wasn't saved", |window, _, _| {
        is_visible(window, MODE_PROBLEM)
    });
    shots(&mut ui, "problem");

    show_machine(&mut ui, "node0");
    ui.click(PLAN);
    wait_for_mode(&mut ui, &node0, "plan");
}
