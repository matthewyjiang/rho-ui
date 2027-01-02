//! Settings → MCP & hooks, its hooks: adding one to a project's file,
//! editing, turning off and removing one of the user's, and fixing a user
//! file that doesn't load as text. The fake daemon seeds the user's file
//! with `notify`, and a project's with `fmt` (`fake_daemon/hooks_files.rs`).

use rho_ui_core::fake_daemon::TakesHooks;

use super::*;

/// A hook added to an untrusted project's file names its program by path,
/// as rho asks of a project's; the dialog says so while it doesn't, and
/// warns that the project's hooks don't run yet, as rho says though the
/// project has no file yet. It saves to the project's
/// file, named after its program, and its row shows it untrusted.
#[test]
fn a_hook_is_added_to_the_projects_file() {
    let mut ui = open_with_s1("configured-hooks-add", Script::default());
    click_label(&mut ui, "Hooks");
    ui.fake().edit_project_hooks_file(Path::new("/w/a"), None);
    ui.click("configured-refresh");
    reveal(&mut ui, "hooks-file-project");
    ui.wait_for_label("hooks-file-project", "/w/a/.rho/hooks.toml: No file");
    reveal(&mut ui, "hooks-add");
    ui.click("hooks-add");
    ui.wait_until("the Add hook dialog", |window, _, _| {
        is_visible(window, "hooks-command")
    });
    // The command is focused, and names the hook.
    ui.act(|window, cx| window.input("lint.sh --changed", cx));
    // Kit numbers a radio group's radios, so they go by their labels.
    click_label(&mut ui, "This project, /w/a/.rho/hooks.toml");
    ui.wait_until("the project's warnings", |window, _, _| {
        is_visible(window, "hooks-form-untrusted")
    });
    assert!(
        ui.label("hooks-form-untrusted")
            .is_some_and(|it| it.starts_with("Not trusted yet: ")),
        "{:?}",
        ui.label("hooks-form-untrusted")
    );
    assert!(
        ui.label("hooks-command-line")
            .is_some_and(|line| line.contains("by path")),
        "the program isn't named by path: {:?}",
        ui.label("hooks-command-line")
    );
    shot_dialog(&mut ui, "Add hook", "hooks-add-project");

    retype(&mut ui, "hooks-command", "./lint.sh --changed");
    ui.act(|window, cx| window.press("enter", cx));
    wait_gone(&mut ui, "hooks-form");
    ui.wait_until("the read after the save", |window, _, _| {
        window.find("hooks-add").disabled() != Some(true)
    });
    // Where the new row lies depends on how the machine's fonts wrap the
    // text above it: on Windows, below the page's fold.
    reveal(&mut ui, "hook-project:lint");
    ui.wait_for_label("hook-project:lint", "project:lint: Untrusted");
    let file = ui
        .fake()
        .project_hooks_file(Path::new("/w/a"))
        .expect("the project's file");
    assert!(
        file.contains("id = \"lint\"") && file.contains("command = [\"./lint.sh\", \"--changed\"]"),
        "lint in the project's file:\n{file}"
    );
    assert!(
        !ui.fake().hooks_file().unwrap_or_default().contains("lint"),
        "not in the user's"
    );
    ui.shot("hooks-added");
}

/// The dialog keeps to a phone's width: the timeout has its whole box, and a
/// file's path goes on on a second line.
#[test]
fn a_hooks_dialog_fits_a_phones_width() {
    const PARTS: [&str; 3] = ["hooks-saves-user", "hooks-saves-project", "hooks-timeout"];
    let mut ui = open_with_s1("configured-hooks-phone", Script::default());
    click_label(&mut ui, "Hooks");
    reveal(&mut ui, "hooks-add");
    ui.click("hooks-add");
    ui.wait_until("the Add hook dialog", |window, _, _| {
        is_visible(window, "hooks-timeout")
    });
    let wide = PARTS.map(|id| ui.bounds_of(id).size);
    for width in [402., 390.] {
        scale_window(&mut ui, 100, (width, 731.));
        shot_dialog(&mut ui, "Add hook", &format!("hooks-add-{width}"));
        let form = ui.bounds_of("hooks-form");
        let parts = PARTS.map(|id| (id, ui.bounds_of(id)));
        let outside: Vec<_> = parts
            .iter()
            .filter(|(_, part)| part.left() < form.left() || part.right() > form.right())
            .collect();
        let timeout = parts[2].1.size;
        assert!(
            outside.is_empty() && timeout == wide[2],
            "at {width}: {outside:?} leave {form:?}, the timeout's box is {timeout:?}"
        );
    }
    // Whether it needs the second line on a wider phone is up to the
    // machine's font.
    scale_window(&mut ui, 100, (320., 731.));
    let project = ui.bounds_of("hooks-saves-project");
    assert!(project.size.height > wide[1].height, "{project:?}");
    assert!(project.right() <= ui.bounds_of("hooks-form").right());
}

/// A hook's Edit… saves what changed in place; its switch turns it off in
/// its file, and Remove… takes it out only once the user confirms.
#[test]
fn a_hook_row_edits_turns_off_and_removes_its_hook() {
    let mut ui = open_with_s1("configured-hooks-change", Script::default());
    click_label(&mut ui, "Hooks");
    reveal(&mut ui, "hook-edit-user:notify");
    ui.click("hook-edit-user:notify");
    ui.wait_until("the Edit dialog", |window, _, _| {
        is_visible(window, "hooks-timeout")
    });
    ui.click("hooks-event");
    ui.act(|window, cx| window.input("After a tool", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("a tool event", |window, _, _| {
        is_visible(window, "hooks-tools")
    });
    click_label(&mut ui, "minutes");
    retype(&mut ui, "hooks-timeout", "2");
    shot_dialog(&mut ui, "Save", "hooks-edit");
    ui.click("hooks-save");
    wait_gone(&mut ui, "hooks-form");
    ui.wait_for_daemon("the edit saved", |fake| {
        fake.hooks_file().is_some_and(|file| {
            file.contains("timeout = \"2m\"") && file.contains("after_tool_use")
        })
    });

    reveal(&mut ui, "hook-enabled-user:notify");
    ui.click("hook-enabled-user:notify");
    ui.wait_for_label("hook-user:notify", "user:notify: Off");
    assert!(
        ui.fake()
            .hooks_file()
            .is_some_and(|file| file.contains("enabled = false")),
        "the daemon saved it off"
    );
    ui.shot("hooks-off");

    ui.click("hook-menu-user:notify");
    click_menu_item(&mut ui, "Remove…");
    shot_dialog(&mut ui, "Remove", "hooks-remove");
    assert!(
        ui.fake()
            .hooks_file()
            .is_some_and(|file| file.contains("notify")),
        "nothing is removed before the user confirms"
    );
    click_label(&mut ui, "Remove");
    ui.wait_until("the row gone", |window, _, _| {
        window.try_find("hook-user:notify").is_none()
    });
    assert!(
        !ui.fake()
            .hooks_file()
            .unwrap_or_default()
            .contains("notify"),
        "the daemon removed it"
    );
}

/// A change open sessions don't take says so where it was saved: at the
/// hook, or at its file once the hook is gone or the file was saved whole.
/// The next change to that file they take says nothing, and one to another
/// file leaves it be.
#[test]
fn a_change_open_sessions_do_not_take_says_so() {
    const KEPT: &str = "Open sessions won't pick up this change until Rho restarts.";
    let mut ui = open_with_s1("configured-hooks-kept", Script::default());
    let says = |ui: &mut Harness, row: &str| {
        let row = SharedString::from(row.to_owned());
        ui.cx
            .update_window(ui.window, |_, window, _| {
                label_of(window, row).is_some_and(|it| it.contains(KEPT))
            })
            .expect("window is open")
    };
    click_label(&mut ui, "Hooks");
    let (hook, file) = (
        "hook-details-user:notify-shown-0",
        "hooks-file-user-details-shown-0",
    );
    for (takes, status, kept) in [
        (TakesHooks::NotS1, "Off", true),
        (TakesHooks::All, "Active", false),
    ] {
        ui.fake().open_sessions_take_hooks(takes);
        reveal(&mut ui, "hook-enabled-user:notify");
        ui.click("hook-enabled-user:notify");
        ui.wait_for_label("hook-user:notify", &format!("user:notify: {status}"));
        assert_eq!(says(&mut ui, hook), kept, "{takes:?}");
        shots(&mut ui, &format!("{takes:?}"));
    }
    assert!(!says(&mut ui, file));

    ui.fake().open_sessions_take_hooks(TakesHooks::Unserved);
    ui.click("hook-menu-user:notify");
    click_menu_item(&mut ui, "Remove…");
    click_label(&mut ui, "Remove");
    ui.wait_until("the row gone", |window, _, _| {
        window.try_find("hook-user:notify").is_none()
    });
    assert!(says(&mut ui, file), "its file's row says it");
    ui.shot("removed");

    // Turns the project's hook off, then on.
    for (takes, on) in [(TakesHooks::All, false), (TakesHooks::NotS1, true)] {
        ui.fake().open_sessions_take_hooks(takes);
        reveal(&mut ui, "hook-enabled-project:fmt");
        ui.click("hook-enabled-project:fmt");
        ui.wait_until("the switch", |window, _, _| {
            let switch = window.find("hook-enabled-project:fmt");
            switch.checked() == Some(on) && switch.disabled() != Some(true)
        });
        assert!(says(&mut ui, file), "{takes:?}: the other file's change");
    }
    let says_at_project = |ui: &mut Harness| {
        // Under what it warns of anyway, if it does.
        ["0", "1"].map(|line| says(ui, &format!("hook-details-project:fmt-shown-{line}")))
    };
    assert!(says_at_project(&mut ui).contains(&true));

    ui.fake().open_sessions_take_hooks(TakesHooks::All);
    reveal(&mut ui, "hooks-file-edit");
    ui.click("hooks-file-edit");
    ui.wait_until("the file's text", |window, _, _| {
        window.find("hooks-file-save").disabled() != Some(true)
    });
    retype(&mut ui, "hooks-file-text", FIXED);
    ui.click("hooks-file-save");
    wait_gone(&mut ui, "hooks-file");
    assert!(!says(&mut ui, file), "they took the file's latest change");
    assert!(
        says_at_project(&mut ui).contains(&true),
        "the project's file didn't change"
    );
}

/// A hook of an untrusted project lists as untrusted, on or off: its
/// switch says what its file sets, so it turns back on after being turned
/// off.
#[test]
fn a_hook_of_an_untrusted_project_turns_off_and_back_on() {
    let mut ui = open_with_s1("configured-hooks-trust", Script::default());
    click_label(&mut ui, "Hooks");
    let switch = "hook-enabled-project:fmt";
    let fmt_file = |ui: &mut Harness| {
        ui.fake()
            .project_hooks_file(Path::new("/w/a"))
            .unwrap_or_default()
    };
    let checked = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, _| window.find(switch).checked())
            .expect("window is open")
    };
    reveal(&mut ui, switch);
    ui.click(switch);
    // Untrusted again once the read after it is in: its file's standing.
    ui.wait_for_label("hook-project:fmt", "project:fmt: Untrusted");
    assert!(fmt_file(&mut ui).contains("enabled = false"), "saved off");
    assert_eq!(checked(&mut ui), Some(false), "the switch says off");
    ui.click(switch);
    ui.wait_for_daemon("saved on", |fake| {
        !fake
            .project_hooks_file(Path::new("/w/a"))
            .unwrap_or_default()
            .contains("enabled")
    });
    ui.wait_for_label("hook-project:fmt", "project:fmt: Untrusted");
    assert_eq!(checked(&mut ui), Some(true), "the switch says on");
}

/// A user file that doesn't load says so; Edit file… shows it as
/// text, says why rho refuses it as it is, and saves it once it's fixed.
#[test]
fn an_invalid_user_file_is_fixed_as_text() {
    let mut ui = open_with_s1("configured-hooks-file", Script::default());
    click_label(&mut ui, "Hooks");
    ui.fake().edit_hooks_file(Some(BROKEN));
    ui.click("configured-refresh");
    reveal(&mut ui, "hooks-file-user");
    ui.wait_until("the broken file", |window, _, _| {
        is_visible(window, "hooks-broken")
    });
    assert!(
        ui.label("hooks-file-user")
            .is_some_and(|label| label.ends_with(": Invalid")),
        "{:?}",
        ui.label("hooks-file-user")
    );
    ui.shot("hooks-invalid");

    ui.click("hooks-file-edit");
    ui.wait_until("the file's text", |window, _, _| {
        window.find("hooks-file-save").disabled() != Some(true)
    });
    ui.click("hooks-file-save");
    ui.wait_until("why rho refused it", |window, _, _| {
        is_visible(window, "hooks-file-said")
    });
    shot_dialog(&mut ui, "Save", "hooks-file-refused");
    assert_eq!(
        ui.fake().hooks_file().as_deref(),
        Some(BROKEN),
        "not written"
    );

    retype(&mut ui, "hooks-file-text", FIXED);
    ui.click("hooks-file-save");
    wait_gone(&mut ui, "hooks-file");
    assert_eq!(ui.fake().hooks_file().as_deref(), Some(FIXED));
    ui.wait_until("the warning gone", |window, _, _| {
        window.try_find("hooks-broken").is_none()
    });
    reveal(&mut ui, "hook-user:notify");
    ui.wait_for_label("hook-user:notify", "user:notify: Active");
}

/// A user's hooks file that isn't TOML.
const BROKEN: &str = "version = 1\n\n[[hook]]\nid\n";

/// [`BROKEN`], fixed.
const FIXED: &str = "version = 1\n\n[[hook]]\nid = \"notify\"\non = \"run_completed\"\n\
                     command = [\"notify-send\"]\ntimeout = \"5s\"\n";

/// Saves the window at the width of half a laptop's screen, then widens it.
fn shot_narrow(ui: &mut Harness, step: &str) {
    scale_window(ui, 100, (720., 640.));
    ui.shot(step);
    scale_window(ui, 100, (1200., 800.));
}

/// Picks the model Large in the draft on screen, and closes the picker.
fn pick_large(ui: &mut Harness) {
    ui.click("config-panel");
    ui.click("model-fake/large");
    ui.wait_until("the model picked", |window, _, _| {
        window
            .try_find("config-panel")
            .and_then(|button| button.label().map(str::to_owned))
            .is_some_and(|label| label.starts_with("Large"))
    });
    ui.act(|window, cx| window.press("escape", cx));
}

/// The switch that trusts projects' hooks asks first when turned on, and
/// Cancel leaves it off; on, the project's file loads, and still does once
/// the daemon restarts, when the session opens with it too. Turning it off
/// doesn't ask, and reaches a draft, whose session is open before its first
/// message: that runs in one that skips them, on the model picked.
#[test]
fn the_switch_trusts_projects_hooks_once_asked() {
    use rho_ui_core::HookTrust;
    const SWITCH: &str = "hook-trust-switch";
    let daemon = FakeDaemon::start(Script {
        mcp_config: McpConfigSeed::Listed,
        ..Script::default()
    });
    keep(&daemon, &["s1"]);
    let target = daemon.target();
    let projects = Projects::of(["/w/a"]);
    let machines = Machines {
        projects,
        ..Machines::default()
    };
    let mut ui = Harness::open_with("hook-trust", target, Some(daemon), machines);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("s1 open", |session| session.id().as_str() == "s1");
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Tools");
    click_label(&mut ui, "Hooks");
    ui.wait_until("the page read, and the switch on screen", |window, _, _| {
        window.try_find("hooks-file-user").is_some() && is_visible(window, SWITCH)
    });
    // Past the dialog's entrance.
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "off");
    scale_window(&mut ui, 100, (390., 844.));
    ui.shot("phone");
    scale_window(&mut ui, 100, (1200., 800.));
    let checked = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, _| window.find(SWITCH).checked())
            .expect("window is open")
    };
    ui.click(SWITCH);
    shot_dialog(&mut ui, "Trust hooks", "asks");
    ui.click("confirm-cancel");
    wait_gone(&mut ui, "confirm-ok");
    assert_eq!(checked(&mut ui), Some(false), "Cancel leaves it off");

    ui.click(SWITCH);
    ui.wait_until("the question", |window, _, _| {
        is_visible(window, "confirm-ok")
    });
    ui.click("confirm-ok");
    ui.wait_for_label("hooks-file-project", "/w/a/.rho/hooks.toml: Loaded");
    assert_eq!(checked(&mut ui), Some(true));
    shot_narrow(&mut ui, "on-narrow");
    assert_eq!(
        ui.fake().session_hook_trust("s1"),
        Some(HookTrust::Untrusted),
        "the open session keeps the trust it opened with"
    );

    ui.act(|window, cx| window.press("escape", cx));
    wait_gone(&mut ui, "settings-view");
    ui.fake().restart();
    ui.wait_for_daemon("s1 opened again, trusting", |fake| {
        fake.session_hook_trust("s1") == Some(HookTrust::Trusted)
    });

    ui.open_draft();
    let before = draft_session(&mut ui).expect("the draft's session");
    assert_eq!(
        ui.fake().session_hook_trust(before.id.as_str()),
        Some(HookTrust::Trusted)
    );
    pick_large(&mut ui);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Tools");
    click_label(&mut ui, "Hooks");
    reveal(&mut ui, SWITCH);
    ui.click(SWITCH);
    reveal(&mut ui, "hooks-file-project");
    ui.wait_for_label("hooks-file-project", "/w/a/.rho/hooks.toml: Untrusted");
    assert_eq!(checked(&mut ui), Some(false), "off without a question");
    ui.act(|window, cx| window.press("escape", cx));
    wait_gone(&mut ui, "settings-view");
    ui.send("list files");
    let large = ModelRef::new("fake", "large");
    ui.wait_for_session("the message sent on the model picked", |session| {
        *session.id() != before.id
            && session.state() == &RunState::NeedsAction
            && session
                .options()
                .is_some_and(|options| options.model().current() == &large)
    });
    let sent = active_key(&mut ui);
    assert_eq!(
        ui.fake().session_hook_trust(sent.id.as_str()),
        Some(HookTrust::Untrusted)
    );
}
