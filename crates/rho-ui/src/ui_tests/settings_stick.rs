//! Settings that don't save say so, and Settings keeps one machine.

use rho_ui_core::{fake_daemon::Answers, HookTrust, Prompt};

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
        Settings::take_over(elsewhere.to_owned(), cx);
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
}

/// How a session started now trusts its project's hooks.
fn trust_of_a_new_session(ui: &mut Harness) -> Option<HookTrust> {
    ui.open_draft();
    ui.send("hello");
    ui.wait_for_session("the session started", |session| {
        session.state() == &RunState::NeedsAction
    });
    let session = active_key(ui);
    ui.fake().session_hook_trust(session.id.as_str())
}

/// Trust in projects' hooks taken back in one app stays so with another
/// open, which still had it: for the sessions that one opens next, and in
/// the file when it saves something else. There it can be given again.
#[test]
fn trust_taken_back_in_one_app_stays_so_in_another() {
    const TRUSTING: &str = "ui_scale = 100\nlocal.trust_project_hooks = true\n\
                            machine.box.ssh = box\nmachine.box.trust_project_hooks = true\n";
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("settings");
    std::fs::write(&path, TRUSTING).expect("a settings file");
    let mut one = open_on_file("trust-taken-back-one", &path);
    let mut other = open_on_file("trust-taken-back-other", &path);
    assert_eq!(trust_of_a_new_session(&mut other), Some(HookTrust::Trusted));
    let choose = |ui: &mut Harness, trust| {
        ui.cx.update(|cx| {
            crate::settings::update(cx, |settings| {
                for machine in [MachineId::local(), MachineId::remote("box")] {
                    settings.set_hook_trust(&machine, trust);
                }
            });
        });
        ui.settle();
    };
    choose(&mut one, HookTrust::Untrusted);
    for ui in [&mut one, &mut other] {
        assert_eq!(trust_of_a_new_session(ui), Some(HookTrust::Untrusted));
    }
    rescale(&mut other, 125);
    let trusts = || {
        let file = Settings::load_from(path.clone());
        [MachineId::local(), MachineId::remote("box")].map(|machine| file.hook_trust(&machine))
    };
    assert_eq!(trusts(), [HookTrust::Untrusted; 2], "not saved back");
    for ui in [&mut one, &mut other] {
        assert_eq!(trust_of_a_new_session(ui), Some(HookTrust::Untrusted));
    }

    // From memory that still has it, too.
    choose(&mut one, HookTrust::Trusted);
    std::fs::write(&path, "ui_scale = 100\nmachine.box.ssh = box\n").expect("taken back");
    choose(&mut one, HookTrust::Trusted);
    assert_eq!(trusts(), [HookTrust::Trusted; 2], "given again");
    assert_eq!(trust_of_a_new_session(&mut one), Some(HookTrust::Trusted));
    std::fs::remove_file(&path).expect("the settings file");
    std::fs::create_dir(&path).expect("a file that can't be read");
    assert_eq!(trust_of_a_new_session(&mut one), Some(HookTrust::Untrusted));
}

/// A message sent after the trust in projects' hooks changed goes to a new
/// session, unless the daemon refuses that one the mode the draft showed:
/// it stays in the composer.
#[test]
fn a_message_never_runs_in_a_mode_its_draft_did_not_show() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut ui = open_on_file("trust-other-mode", &dir.path().join("settings"));
    ui.open_draft();
    let before = draft_session(&mut ui).expect("the draft's session");
    let other = SettingValue::Text("supervised".to_owned());
    ui.fake()
        .edit_agent_setting("behavior.permission_mode", other);
    ui.fake().refuse_mode(rho_ui_core::PermissionMode::Auto);
    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| {
            settings.set_hook_trust(&MachineId::local(), HookTrust::Trusted);
        });
    });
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

/// Trust in projects' hooks turned off while the settings file can't be
/// read is off at once, and in the file with the next change that saves.
#[test]
fn trust_turned_off_while_the_file_cannot_be_read_is_saved_later() {
    let trusting = "ui_scale = 100\nlocal.trust_project_hooks = true\n";
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("settings");
    std::fs::write(&path, trusting).expect("a settings file");
    let mut ui = open_on_file("trust-off-unreadable", &path);
    std::fs::write(&path, b"\xff").expect("a file that can't be read");
    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| {
            settings.set_hook_trust(&MachineId::local(), HookTrust::Untrusted);
        });
    });
    ui.settle();
    std::fs::write(&path, trusting).expect("readable again");
    assert_eq!(trust_of_a_new_session(&mut ui), Some(HookTrust::Untrusted));
    rescale(&mut ui, 125);
    let saved = std::fs::read_to_string(&path).expect("the settings file");
    assert!(saved.starts_with("ui_scale = 125\n"), "{saved}");
    assert!(!saved.contains("trust_project_hooks"), "{saved}");
}

/// Trust in projects' hooks that couldn't be saved is none, for a session
/// opened then as after the next change that saves.
#[test]
fn trust_that_did_not_save_is_none() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("settings");
    std::fs::write(&path, "ui_scale = 100\n").expect("a settings file");
    let mut ui = open_on_file("trust-unsaved", &path);
    let blocked = path.with_extension("tmp");
    std::fs::create_dir(&blocked).expect("a folder in the way");
    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| {
            settings.set_hook_trust(&MachineId::local(), HookTrust::Trusted);
        });
    });
    ui.settle();
    assert_eq!(trust_of_a_new_session(&mut ui), Some(HookTrust::Untrusted));
    std::fs::remove_dir(&blocked).expect("nothing in the way");
    rescale(&mut ui, 125);
    assert_eq!(trust_of_a_new_session(&mut ui), Some(HookTrust::Untrusted));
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
        "Rho",
        "Providers",
        "Source control",
        "Worktrees",
        "MCP & hooks",
        "Plugins",
        "Prompts",
        "Agents",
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

    open_settings_page(&mut ui, "Worktrees");
    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, "local");
    shown(&mut ui, "local");

    open_settings_page(&mut ui, "Rho");
    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, "workstation");
    open_settings_page(&mut ui, "Providers");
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
    open_settings_page(ui, "Rho");
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("shell", cx));
}

/// Closes Settings with one Escape.
fn close_settings(ui: &mut Harness) {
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
