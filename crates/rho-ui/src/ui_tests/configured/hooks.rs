//! Settings → MCP & hooks, its hooks: adding one to a project's file,
//! editing, turning off and removing one of the user's, and fixing a user
//! file that doesn't load as text. The fake daemon seeds the user's file
//! with `notify`, and a project's with `fmt` (`fake_daemon/hooks_files.rs`).

use super::*;

/// A hook added to an untrusted project's file names its program by path,
/// as rho asks of a project's; the dialog says so while it doesn't, and
/// warns that the project's hooks don't run yet, as rho says though the
/// project has no file yet. It saves to the project's
/// file, named after its program, and its row shows it untrusted.
#[test]
fn a_hook_is_added_to_the_projects_file() {
    let mut ui = open_with_s1("configured-hooks-add", Script::default());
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
    click_label(&mut ui, "The project's, /w/a/.rho/hooks.toml");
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

/// A hook's Edit… saves what changed in place; its switch turns it off in
/// its file, and Remove… takes it out only once the user confirms.
#[test]
fn a_hook_row_edits_turns_off_and_removes_its_hook() {
    let mut ui = open_with_s1("configured-hooks-change", Script::default());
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

/// A hook of an untrusted project lists as untrusted, on or off: its
/// switch says what its file sets, so it turns back on after being turned
/// off.
#[test]
fn a_hook_of_an_untrusted_project_turns_off_and_back_on() {
    let mut ui = open_with_s1("configured-hooks-trust", Script::default());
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

/// A user file that doesn't load stops every hook; Edit file… shows it as
/// text, says why rho refuses it as it is, and saves it once it's fixed.
#[test]
fn an_invalid_user_file_is_fixed_as_text() {
    let mut ui = open_with_s1("configured-hooks-file", Script::default());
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

/// A user's hooks file with a hook that runs on no event.
const BROKEN: &str =
    "version = 1\n\n[[hook]]\nid = \"notify\"\ncommand = [\"notify-send\"]\ntimeout = \"5s\"\n";

/// [`BROKEN`], fixed.
const FIXED: &str = "version = 1\n\n[[hook]]\nid = \"notify\"\non = \"run_completed\"\n\
                     command = [\"notify-send\"]\ntimeout = \"5s\"\n";
