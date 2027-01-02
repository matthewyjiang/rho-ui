//! Settings that don't save say so, nothing half typed is saved as the window
//! changes, and Settings keeps one machine.

use rho_ui_core::{
    fake_daemon::{Answers, Compaction, COMPACT_TARGET, COMPACT_THRESHOLD},
    HookTrust, Prompt,
};

use super::*;

fn notices(ui: &mut Harness) -> usize {
    ui.frame();
    ui.cx
        .update_window(ui.window, |_, window, cx| window.notifications(cx).len())
        .expect("window is open")
}

/// Changes rho-ui's scale, as Settings does.
fn rescale(ui: &mut Harness, percent: u16) {
    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| {
            settings.ui_scale = UiScale::from_percent(percent).expect("a scale on offer");
        });
        assert_eq!(cx.global::<Settings>().ui_scale.percent(), percent);
    });
    ui.settle();
}

/// The app with its settings kept in the file at `path`.
fn open_on_file(name: &'static str, path: &Path) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        settings: Settings::load_from(path.to_path_buf()),
        ..Machines::default()
    };
    Harness::open_with(name, daemon.target(), Some(daemon), machines)
}

/// Settings that can't be written apply all the same, and one notice says
/// so however many change; it goes once a write lands, and a later failure
/// says so again.
#[test]
fn settings_that_cannot_be_written_say_so_once() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("settings");
    let mut ui = open_on_file("settings-unsaved", &path);
    assert_eq!(notices(&mut ui), 0);
    // Where a write puts its text before it renames it into place.
    let blocked = path.with_extension("tmp");
    std::fs::create_dir(&blocked).expect("a folder in the way");
    rescale(&mut ui, 110);
    assert_eq!(notices(&mut ui), 1);
    ui.shot("notice");
    ui.act(gpui_kit::component::WindowExt::clear_notifications);
    ui.settle();
    rescale(&mut ui, 125);
    assert_eq!(notices(&mut ui), 0, "the same failure again");

    std::fs::remove_dir(&blocked).expect("nothing in the way");
    rescale(&mut ui, 110);
    let saved = std::fs::read_to_string(&path).expect("the settings file");
    assert!(saved.contains("ui_scale = 110"), "{saved}");
    std::fs::create_dir(&blocked).expect("a folder in the way");
    rescale(&mut ui, 100);
    assert_eq!(notices(&mut ui), 1, "a new failure");
    std::fs::remove_dir(&blocked).expect("nothing in the way");
    rescale(&mut ui, 110);
    assert_eq!(notices(&mut ui), 0, "saved after all");
}

/// What another app wrote to the settings file since this one read it
/// stays, a setting this version doesn't know too. A change that didn't
/// save goes along with the next that does.
#[test]
fn a_change_undoes_nothing_another_app_saved() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("settings");
    std::fs::write(&path, "ui_scale = 100\nappearance = dark\n").expect("a settings file");
    let mut ui = open_on_file("settings-shared", &path);
    let elsewhere = "ui_scale = 100\nappearance = light\nsend_key = mod_enter\nfrom_later = yes\nmachine.box.ssh = box\n";
    std::fs::write(&path, elsewhere).expect("another app's change");
    let blocked = path.with_extension("tmp");
    std::fs::create_dir(&blocked).expect("a folder in the way");
    rescale(&mut ui, 125);
    std::fs::remove_dir(&blocked).expect("nothing in the way");
    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| settings.warn_other_builds = false);
    });
    // What the harness itself set after the start follows.
    let saved = std::fs::read_to_string(&path).expect("the settings file");
    let kept = elsewhere.replace("100", "125");
    let expected = format!("{kept}warn_other_builds = false\n");
    assert!(saved.starts_with(&expected), "{saved}");
}

/// What another app changed in the settings shows, but the streaming this
/// one switched to for now stays, and the next change here starts from it.
#[test]
fn settings_changed_by_another_app_show() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("settings");
    std::fs::write(&path, "ui_scale = 100\n").expect("a settings file");
    let mut ui = open_on_file("settings-taken-over", &path);
    let elsewhere =
        "ui_scale = 110\nsend_key = mod_enter\nmachine.box.label = Box\nmachine.box.ssh = box\n";
    let streaming = ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        let streaming = settings.cycle_streaming();
        cx.set_global(settings);
        std::fs::write(&path, elsewhere).expect("another app's change");
        Settings::take_over(elsewhere, cx);
        let settings = cx.global::<Settings>();
        assert_eq!(settings.ui_scale.percent(), 110);
        assert_eq!(settings.send_key, SendKey::ModEnter);
        assert_eq!(settings.machines.len(), 1);
        streaming
    });
    rescale(&mut ui, 100);
    ui.cx.update(|cx| {
        assert_eq!(cx.global::<Settings>().streaming(), streaming);
    });
    assert_eq!(
        std::fs::read_to_string(&path).expect("the settings file"),
        elsewhere.replace("110", "100")
    );
    ui.cx
        .update(|cx| Settings::take_over("ui_scale = 100\n", cx));
    let title = "Box was removed elsewhere";
    ui.wait_until(title, |window, _, _| {
        window.try_find_by_label(title).is_some()
    });
}

/// An editor may empty the settings file just before it writes it, and who
/// edits it may slip: neither removes a linked machine, nor does the app
/// write over the slip. Nor does a file left blank, but one that rho-ui
/// emptied does.
#[test]
fn an_edit_by_hand_removes_no_machine_by_accident() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("settings");
    let listed = "machine.box.bridge = ws://127.0.0.1:1/ws\n";
    std::fs::write(&path, listed).expect("a settings file");
    let mut ui = open_on_file("settings-blank", &path);
    let (sender, mut changes) = futures::channel::mpsc::unbounded();
    let file = path.clone();
    ui.cx.update(|cx| {
        cx.spawn(async move |cx| crate::settings::follow::take(&file, &mut changes, cx).await)
            .detach();
    });
    let after_blank = |ui: &mut Harness, then: &str| {
        std::fs::write(&path, "").expect("the settings file");
        sender.unbounded_send(()).expect("the app follows it");
        ui.cx.run_until_parked();
        ui.cx.advance_clock(Duration::from_millis(500));
        std::fs::write(&path, then).expect("the settings file");
        sender.unbounded_send(()).expect("the app follows it");
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.cx.update(|cx| cx.global::<Settings>().machines.len())
    };
    assert_eq!(after_blank(&mut ui, listed), 1);
    let misnamed = "machine.box.brige = ws://127.0.0.1:1/ws\n";
    let slip = "machine.box.bridge = http://127.0.0.1:1/ws\n";
    for slip in [misnamed, slip] {
        assert_eq!(after_blank(&mut ui, slip), 1, "{slip}");
    }
    rescale(&mut ui, 110);
    let saved = std::fs::read_to_string(&path).expect("the settings file");
    assert!(saved.starts_with(slip) && saved.contains("110"), "{saved}");
    ui.cx.update(|cx| {
        for slip in [misnamed, slip] {
            Settings::take_over(slip, cx);
            let machines = &cx.global::<Settings>().machines;
            assert!(machines[0].bridge_address().is_some(), "a page: {slip}");
        }
    });
    assert_eq!(after_blank(&mut ui, ""), 1);
    assert_eq!(after_blank(&mut ui, crate::settings::EMPTY), 0);
}

/// Another app removes a linked machine and adds it again over ssh, which
/// takes the same ID: the linked one goes, as its key may have ended, and the
/// next save leaves the other in the file.
#[test]
fn a_linked_machine_added_again_over_ssh_is_no_longer_linked() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("settings");
    std::fs::write(&path, "machine.box.bridge = ws://127.0.0.1:1/ws\n").expect("a settings file");
    let mut ui = open_on_file("settings-over-ssh", &path);
    let elsewhere = "machine.box.ssh = box\n";
    std::fs::write(&path, elsewhere).expect("another app's change");
    ui.cx.update(|cx| {
        Settings::take_linked(elsewhere, cx);
        assert_eq!(cx.global::<Settings>().machines, []);
    });
    let title = "127.0.0.1 was removed elsewhere";
    ui.wait_until(title, |window, _, _| {
        window.try_find_by_label(title).is_some()
    });
    rescale(&mut ui, 110);
    let saved = std::fs::read_to_string(&path).expect("the settings file");
    assert!(
        saved.starts_with(elsewhere) && saved.contains("110"),
        "{saved}"
    );
}

/// Another client stops trusting projects' hooks while the app reads the
/// machine's settings for the first time: a draft opened meanwhile sends its
/// message in a session that doesn't trust them.
#[test]
fn a_draft_opened_before_the_settings_are_read_trusts_as_they_say() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.trust_hooks(HookTrust::Trusted);
    daemon.hold(Answers::ConfigReads);
    let mut ui = Harness::open(
        "trust-first-read",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.choose_new("Session");
    ui.wait_for_daemon("the first read", |fake| {
        fake.waiting(Answers::ConfigReads) == 1
    });
    ui.settle();
    ui.fake().trust_hooks(HookTrust::Untrusted);
    ui.fake().release(Answers::ConfigReads);
    ui.wait_until("the draft's session", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).session_key().is_some())
    });
    close_project_window(&mut ui);
    ui.send("list files");
    ui.wait_for_session("the message sent", |session| {
        session.state() == &RunState::NeedsAction
    });
    let sent = active_key(&mut ui);
    assert_eq!(
        ui.fake().session_hook_trust(sent.id.as_str()),
        Some(HookTrust::Untrusted)
    );
}

/// A message sent after the trust in projects' hooks changed goes to a new
/// session, unless the daemon refuses that one the mode the draft showed:
/// it stays in the composer.
#[test]
fn a_message_never_runs_in_a_mode_its_draft_did_not_show() {
    let mut ui = Harness::start("trust-other-mode", Script::default());
    ui.open_draft();
    let before = draft_session(&mut ui).expect("the draft's session");
    let other = SettingValue::Text("supervised".to_owned());
    ui.fake()
        .edit_agent_setting("behavior.permission_mode", other);
    ui.fake().refuse_mode(rho_ui_core::PermissionMode::Auto);
    ui.fake().trust_hooks(HookTrust::Trusted);
    ui.settle();
    ui.send("hello");
    ui.poll(
        WAIT,
        "the draft on another session",
        |ui| {
            ui.frame();
            draft_session(ui).is_some_and(|now| now.id != before.id)
        },
        Harness::labels_seen,
    );
    ui.settle();
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let draft = app.read(cx).draft().expect("the draft is on screen");
        assert!(!draft.read(cx).waits_to_send());
        assert_eq!(draft.read(cx).composer_prompt(cx), Prompt::from("hello"));
    });
}

/// A settings file that can't be read is said at start, and no change
/// writes over it.
#[test]
fn a_settings_file_that_cannot_be_read_is_kept() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("settings");
    let unreadable = b"ui_scale = 125\nui_font = \xff\n";
    std::fs::write(&path, unreadable).expect("a settings file");
    let mut ui = open_on_file("settings-unreadable", &path);
    assert_eq!(notices(&mut ui), 1);
    ui.shot("notice");
    rescale(&mut ui, 110);
    assert_eq!(std::fs::read(&path).expect("the file"), unreadable);
}

/// Settings opens on the machine of the session on screen, and a machine
/// picked on one page is the one every page shows and acts on.
#[test]
fn every_settings_page_shows_the_machine_picked() {
    let remote = FakeDaemon::start(Script::default());
    remote.save_session("s9", Path::new("/w/a"), "On the workstation");
    keep(&remote, &["s9"]);
    let DaemonTarget::Socket(socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let local = FakeDaemon::start(Script::default());
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    let machines = Machines {
        settings,
        remote_sockets: vec![("workstation".to_owned(), socket)],
        ..Machines::default()
    };
    let mut ui = Harness::open_with("settings-machine", local.target(), Some(local), machines);
    ui.click("session-workstation-s9");
    ui.wait_for_session("the session on workstation", |session| {
        !session.is_replaying()
    });
    open_settings(&mut ui);
    let pages = [
        "Models", "Agents", "Tools", "Triggers", "Git", "Bots", "Advanced",
    ];
    let shown = |ui: &mut Harness, machine: &str| {
        for page in pages {
            open_settings_page(ui, page);
            assert_eq!(
                ui.label("settings-scope").as_deref(),
                Some(machine),
                "{page}"
            );
        }
    };
    shown(&mut ui, "workstation");

    open_settings_page(&mut ui, "Git");
    click_label(&mut ui, "Worktrees");
    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, "local");
    shown(&mut ui, "local");

    open_settings_page(&mut ui, "Advanced");
    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, "workstation");
    open_settings_page(&mut ui, "Models");
    ui.settle();
    ui.shot("providers");
    ui.click("providers-fake-api-key-logout");
    ui.click("confirm-ok");
    ui.poll(
        WAIT,
        "workstation signed out",
        |ui| {
            ui.frame();
            !remote.signed_in(KEY_AUTH)
        },
        Harness::labels_seen,
    );
    assert!(ui.fake().signed_in(KEY_AUTH), "this machine stays");
}

/// Settings → Rho on a fake daemon, narrowed to the shell settings.
fn open_shell_settings(name: &'static str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    // GPUI tells a field it lost the keyboard only in an active window.
    ui.act(|window, _| window.activate_window());
    open_settings(&mut ui);
    find_shell_settings(&mut ui);
    ui
}

/// Shows Settings → Rho, narrowed to the shell settings.
fn find_shell_settings(ui: &mut Harness) {
    search_rho_settings(ui, "shell");
}

/// Closes Settings with one Escape.
pub(super) fn close_settings(ui: &mut Harness) {
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    ui.wait_until("Settings closed", |window, _, _| {
        !is_visible(window, "settings-view")
    });
}

/// Types `text` over what the box with the keyboard holds.
fn retype(ui: &mut Harness, text: &str) {
    ui.act(|window, cx| window.press(key("ctrl-a", "cmd-a"), cx));
    ui.act(|window, cx| window.input(text, cx));
}

/// What the box called `label` holds.
fn boxed(ui: &mut Harness, label: &str) -> Option<String> {
    ui.cx
        .update_window(ui.window, |_, window, _| {
            // A number's box has its stepper's label, not its own.
            let at = window.find_by_label(label).bounds();
            window
                .find_all_by_role(gpui_kit::Role::TextInput)
                .into_iter()
                .find(|input| at.contains(&input.bounds().center()))
                .and_then(|input| input.value().map(str::to_owned))
        })
        .expect("window is open")
}

/// Presses step button `button` of the number box called `label`.
fn press_step(ui: &mut Harness, label: &str, button: &'static str) {
    ui.act(|window, cx| {
        let at = window.find_by_label(label).bounds();
        let center = window
            .find_all(button)
            .into_iter()
            .map(|button| button.bounds().center())
            .find(|center| at.contains(center))
            .expect("the box has step buttons");
        window.pointer_down(center, MouseButton::Left, cx);
        window.pointer_up(center, MouseButton::Left, cx);
    });
}

/// An empty number box, never set or emptied by hand, doesn't step: Kit
/// would count it up from 1, which saves as the box loses the keyboard. One
/// that holds a number does.
#[test]
fn an_empty_number_box_does_not_step() {
    const KEY: &str = COMPACT_THRESHOLD;
    const LABEL: &str = "Compact threshold";
    const OTHER: &str = "Concurrent agents";
    let mut ui = open_agent_numbers("settings-empty-number");

    // The other number saves after whatever leaving the empty box saves.
    let step_empty = |ui: &mut Harness, other: u64| {
        for _ in 0..2 {
            press_step(ui, LABEL, "increment");
            press_step(ui, LABEL, "decrement");
            ui.act(|window, cx| window.press("up", cx));
            ui.act(|window, cx| window.press("down", cx));
        }
        press_step(ui, LABEL, "increment");
        assert_eq!(boxed(ui, LABEL).as_deref().unwrap_or_default(), "");
        search_settings(ui, "Concurrent agents");
        click_label(ui, OTHER);
        retype(ui, &other.to_string());
        ui.act(|window, cx| window.press("enter", cx));
        ui.wait_for_daemon("the other number saved", |fake| {
            fake.agent_setting("behavior.agent_concurrency") == Some(SettingValue::Integer(other))
        });
        assert_eq!(ui.fake().agent_setting(KEY), None);
        search_settings(ui, LABEL);
    };
    step_empty(&mut ui, 20);
    shots(&mut ui, "unset");

    click_label(&mut ui, LABEL);
    retype(&mut ui, "40");
    press_step(&mut ui, LABEL, "increment");
    ui.act(|window, cx| window.press("up", cx));
    press_step(&mut ui, LABEL, "decrement");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("the stepped number saved", |fake| {
        fake.agent_setting(KEY) == Some(SettingValue::Integer(41))
    });

    ui.act(|window, cx| window.press(key("ctrl-a", "cmd-a"), cx));
    ui.act(|window, cx| window.press("backspace", cx));
    step_empty(&mut ui, 30);
}

/// The agent's number boxes, of a Rho that chooses the two compaction
/// percentages.
fn open_agent_numbers(name: &'static str) -> Harness {
    let script = Script {
        compaction: Compaction::Automatic,
        ..Script::default()
    };
    let mut ui = Harness::start(name, script);
    // GPUI tells a field it lost the keyboard only in an active window.
    ui.act(|window, _| window.activate_window());
    open_settings(&mut ui);
    search_rho_settings(&mut ui, "compact");
    ui.wait_until("the number boxes", |window, _, _| {
        let boxes = ["Compact threshold", "Compact target"];
        boxes.map(|label| window.try_find_by_label(label).is_some()) == [true; 2]
    });
    ui
}

/// A search typed before a slow machine's settings are read stays on the
/// Rho page, which then shows its matches, though a later page has some at
/// once.
#[test]
fn a_search_typed_before_the_settings_are_read_keeps_its_page() {
    let fake = FakeDaemon::start(Script::default());
    keep(&fake, &["s1", "old"]);
    fake.hold(Answers::ConfigReads);
    let target = fake.target();
    let mut ui = Harness::open("settings-early", target, Some(fake), Projects::default());
    open_settings(&mut ui);
    // Plugins, whose paths hold "agents", is read already.
    open_settings_page(&mut ui, "Tools");
    click_label(&mut ui, "Plugins");
    ui.wait_until("the plugins", |window, _, _| {
        is_visible(window, "plugin-user-fmt")
    });
    open_settings_page(&mut ui, "Agents");
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("agent", cx));
    ui.settle();
    ui.shot("reading");

    ui.fake().release(Answers::ConfigReads);
    ui.wait_until("the page's own match", |window, _, _| {
        is_visible(window, "setting-behavior.agent_concurrency-no-cap")
    });
    shots(&mut ui, "read");
}

/// A number of one's own goes back to automatic from beside its box. Each
/// box follows what the other's change has Rho make of it, with the page
/// open, and only a number the file sets has something to reset.
#[test]
fn own_compaction_numbers_reset_beside_their_boxes() {
    const BOXES: [&str; 2] = ["Compact threshold", "Compact target"];
    const RESETS: [&str; 2] = [
        "setting-compaction.compact_threshold_percent-reset",
        "setting-compaction.compact_target_percent-reset",
    ];
    let mut ui = open_agent_numbers("settings-automatic");
    let shows = |ui: &mut Harness, numbers: [&str; 2], resets: [bool; 2]| {
        ui.poll(
            WAIT,
            "both boxes as Rho has them",
            |ui| {
                ui.frame();
                let boxes = BOXES.map(|label| boxed(ui, label).unwrap_or_default());
                let mut shown = [false; 2];
                ui.act(|window, _| shown = RESETS.map(|id| is_visible(window, id)));
                boxes == numbers && shown == resets
            },
            Harness::labels_seen,
        );
    };
    shows(&mut ui, ["", ""], [false, false]);
    shots(&mut ui, "both-automatic");

    for (label, number) in BOXES.into_iter().zip(["40", "6"]) {
        click_label(&mut ui, label);
        retype(&mut ui, number);
        ui.act(|window, cx| window.press("enter", cx));
        if number == "40" {
            shows(&mut ui, ["40", "20"], [true, false]);
            shots(&mut ui, "one-alone");
        }
    }
    shows(&mut ui, ["40", "6"], [true, true]);
    shots(&mut ui, "own-numbers");

    ui.act(|window, cx| window.click(RESETS[0], cx));
    ui.click("confirm-ok");
    shows(&mut ui, ["85", "6"], [false, true]);
    ui.act(|window, cx| window.click(RESETS[1], cx));
    ui.click("confirm-ok");
    shows(&mut ui, ["", ""], [false, false]);
    // The page shows a reset before the daemon has it.
    ui.wait_for_daemon("both reset", |fake| {
        [COMPACT_THRESHOLD, COMPACT_TARGET].map(|key| fake.agent_setting(key)) == [None, None]
    });
}

/// Settings → Rho in a phone's window.
fn open_rho_on_a_phone(name: &'static str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    // GPUI tells a field it lost the keyboard only in an active window.
    ui.act(|window, _| window.activate_window());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Advanced");
    ui.wait_until("Rho's settings", |window, _, _| {
        window.try_find_by_label("Shell").is_some()
    });
    scale_window(&mut ui, 100, narrow_window::PHONE);
    ui
}

/// A phone's keyboard comes up over a setting low on its page, at once before
/// anything is typed or by steps after: nothing half typed is saved, and the
/// box stays to be typed in.
#[test]
fn a_keyboard_coming_up_saves_nothing_half_typed() {
    let (width, height) = narrow_window::PHONE;
    let covered = height - 336.;
    let text = |text: &str| SettingValue::Text(text.to_owned());
    for (name, label, key, [start, rest], steps, whole) in [
        (
            "settings-keyboard-at-once",
            "Shell",
            "tools.shell",
            ["", "zsh"],
            &[covered][..],
            text("zsh"),
        ),
        (
            "settings-keyboard-by-steps",
            "Shell timeout",
            "tools.shell_timeout",
            ["9", "0"],
            &[height - 100., height - 220., covered],
            SettingValue::Integer(90),
        ),
    ] {
        let mut ui = open_rho_on_a_phone(name);
        click_label(&mut ui, label);
        ui.act(|window, cx| window.press(self::key("ctrl-a", "cmd-a"), cx));
        ui.act(|window, cx| window.input(start, cx));
        for &height in steps {
            scale_window(&mut ui, 100, (width, height));
            let mut inside = false;
            ui.act(|window, _| {
                let page = window.find("settings-view").bounds();
                inside = window
                    .try_find_by_label(label)
                    .is_some_and(|field| field.bounds().bottom() <= page.bottom());
            });
            assert!(inside, "{label} in a window {height} high");
        }
        ui.act(|window, cx| {
            window.input(rest, cx);
            window.press("enter", cx);
        });
        ui.wait_for_daemon("the whole text saved", |fake| {
            fake.agent_setting(key) == Some(whole.clone())
        });
        assert_eq!(ui.fake().agent_settings_writes(), 1, "{label}, only whole");
    }
}

/// A window whose height changes leaves the page where it is while the box
/// in use stays in view, or while none is in use.
#[test]
fn a_page_of_settings_stays_put_as_the_window_changes() {
    let (width, height) = narrow_window::PHONE;
    let mut ui = open_rho_on_a_phone("settings-stay-put");
    // From the page's top, as the dialog itself moves with the window.
    let place = |ui: &mut Harness| {
        let mut at = None;
        ui.act(|window, _| {
            let page = window.find("settings-view").bounds();
            at = window
                .try_find_by_label("Compact threshold")
                .map(|element| element.bounds())
                .map(|row| row.origin.y - page.origin.y);
        });
        at.expect("the page's first setting is in view")
    };
    let before = place(&mut ui);
    let all_out = [height - 336., height];
    let still_in = [height - 60., height - 30., height];
    for (used, heights) in [(None, &all_out[..]), (Some("Compact threshold"), &still_in)] {
        if let Some(label) = used {
            click_label(&mut ui, label);
        }
        for &height in heights {
            scale_window(&mut ui, 100, (width, height));
            assert_eq!(place(&mut ui), before, "{used:?} in use, {height} high");
        }
    }
}

const SHELL_PROBLEM: &str = "setting-tools.shell-problem";
const TIMEOUT_PROBLEM: &str = "setting-tools.shell_timeout-problem";

/// A write the daemon refuses, and text a setting doesn't take, say so at
/// their setting and stay in the box, until Enter saves it or Escape drops
/// it; the next Escape closes Settings.
#[test]
fn a_refused_setting_keeps_what_was_typed() {
    let mut ui = open_shell_settings("settings-refused");
    let shell = |ui: &Harness| ui.fake().agent_setting("tools.shell");
    let text = |text: &str| Some(SettingValue::Text(text.to_owned()));
    click_label(&mut ui, "Shell");
    retype(&mut ui, "zsh");
    // Changed by hand, which this app has yet to hear.
    ui.fake().move_agent_settings_revision();
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("why, at the setting", |window, _, _| {
        is_visible(window, SHELL_PROBLEM)
    });
    click_label(&mut ui, "Shell timeout");
    retype(&mut ui, "1.5");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("why, at the other", |window, _, _| {
        is_visible(window, TIMEOUT_PROBLEM)
    });
    ui.settle();
    assert_eq!(boxed(&mut ui, "Shell").as_deref(), Some("zsh"));
    assert_eq!(boxed(&mut ui, "Shell timeout").as_deref(), Some("1.5"));
    assert_eq!(shell(&ui), text("bash"), "leaving the box tries nothing");
    ui.shot("both");
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.appearance = Appearance::Light;
        settings.apply(cx);
    });
    ui.settle();
    ui.shot("both-light");

    ui.act(|window, cx| window.press("escape", cx));
    assert_eq!(boxed(&mut ui, "Shell timeout").as_deref(), Some("120"));
    ui.act(|window, _| assert!(!is_visible(window, TIMEOUT_PROBLEM)));
    // Nothing is typed in it any more, so it follows a change made elsewhere.
    ui.fake()
        .edit_agent_setting("tools.shell_timeout", SettingValue::Integer(90));
    ui.poll(
        WAIT,
        "the timeout set elsewhere",
        |ui| {
            ui.frame();
            boxed(ui, "Shell timeout").as_deref() == Some("90")
        },
        Harness::labels_seen,
    );
    // Past its bounds, saved as the most it takes as the keyboard leaves.
    retype(&mut ui, "99999");
    click_label(&mut ui, "Shell");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("the shell saved", |fake| {
        fake.agent_setting("tools.shell") == Some(SettingValue::Text("zsh".to_owned()))
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, SHELL_PROBLEM));
        assert!(is_visible(window, TIMEOUT_PROBLEM), "why it became another");
    });
    let timeout = ui.fake().agent_setting("tools.shell_timeout");
    assert_eq!(timeout, Some(SettingValue::Integer(3600)));
    assert_eq!(boxed(&mut ui, "Shell timeout").as_deref(), Some("3600"));
    ui.fake()
        .edit_agent_setting("tools.shell_timeout", SettingValue::Integer(5));
    ui.wait_until("the note gone with its number", |window, _, _| {
        !is_visible(window, TIMEOUT_PROBLEM)
    });

    retype(&mut ui, "fis");
    ui.act(|window, cx| window.press("escape", cx));
    assert_eq!(boxed(&mut ui, "Shell").as_deref(), Some("zsh"));
    close_settings(&mut ui);
    assert_eq!(shell(&ui), text("zsh"), "what Escape dropped isn't saved");
}

/// The app with `zsh` typed for the shell and refused, and the settings
/// being read again until a release of [`Answers::ConfigReads`].
fn refuse_shell(name: &'static str) -> Harness {
    let mut ui = open_shell_settings(name);
    ui.fake().hold(Answers::ConfigReads);
    click_label(&mut ui, "Shell");
    retype(&mut ui, "zsh");
    // Changed by hand, which this app has yet to hear.
    ui.fake().move_agent_settings_revision();
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("the settings read again", |fake| {
        fake.waiting(Answers::ConfigReads) == 1
    });
    ui
}

/// Escape before a refused setting is read again drops what was refused
/// too: the box follows the read, and leaving it saves nothing.
#[test]
fn escape_after_a_refusal_drops_what_was_refused() {
    let mut ui = refuse_shell("settings-refused-escape");
    retype(&mut ui, "fish");
    ui.act(|window, cx| window.press("escape", cx));
    ui.fake().release(Answers::ConfigReads);
    ui.poll(
        WAIT,
        "the shell as it is",
        |ui| {
            ui.frame();
            boxed(ui, "Shell").as_deref() == Some("bash")
        },
        Harness::labels_seen,
    );
    click_label(&mut ui, "Shell timeout");
    ui.settle();
    let saved = ui.fake().agent_setting("tools.shell");
    assert_eq!(saved, Some(SettingValue::Text("bash".to_owned())));
    assert_eq!(boxed(&mut ui, "Shell").as_deref(), Some("bash"));
}

/// A refusal still says why when a change made elsewhere arrives before the
/// settings are read again, which until then show what was refused; Enter
/// then waits for them and tries again.
#[test]
fn a_refusal_outlasts_a_change_made_elsewhere() {
    let mut ui = refuse_shell("settings-refused-race");
    ui.fake()
        .edit_agent_setting("tools.shell_timeout", SettingValue::Integer(5));
    ui.poll(
        WAIT,
        "the other change",
        |ui| {
            ui.frame();
            boxed(ui, "Shell timeout").as_deref() == Some("5")
        },
        Harness::labels_seen,
    );
    ui.act(|window, _| assert!(is_visible(window, SHELL_PROBLEM)));
    ui.act(|window, cx| window.press("enter", cx));
    ui.fake().release(Answers::ConfigReads);
    ui.wait_for_daemon("the shell saved", |fake| {
        fake.agent_setting("tools.shell") == Some(SettingValue::Text("zsh".to_owned()))
    });
}

/// A setting changed as the connection drops is said to be unsaved, over
/// whatever is on screen and, once connected again, at the setting, whose
/// box has what was typed.
#[test]
fn a_setting_changed_as_the_link_drops_is_not_lost_silently() {
    let mut ui = open_shell_settings("settings-dropped");
    let hellos = ui.fake().hellos();
    click_label(&mut ui, "Shell");
    retype(&mut ui, "zsh");
    let before = notices(&mut ui);
    // Gone, which this app has yet to hear.
    ui.fake().crash();
    ui.act(|window, cx| window.press("enter", cx));
    ui.poll(
        WAIT,
        "the notice",
        |ui| notices(ui) > before,
        Harness::labels_seen,
    );
    ui.settle();
    ui.shot("notice");
    close_settings(&mut ui);
    click_label(&mut ui, "Reconnect");
    ui.wait_for_daemon("the app back", |fake| fake.hellos() > hellos);
    open_settings(&mut ui);
    find_shell_settings(&mut ui);
    ui.wait_until("why, at the setting", |window, _, _| {
        is_visible(window, SHELL_PROBLEM)
    });
    assert_eq!(boxed(&mut ui, "Shell").as_deref(), Some("zsh"));
    let saved = ui.fake().agent_setting("tools.shell");
    assert_eq!(saved, Some(SettingValue::Text("bash".to_owned())));
    scale_window(&mut ui, 125, (760., 560.));
    ui.shot("back-narrow");
}
