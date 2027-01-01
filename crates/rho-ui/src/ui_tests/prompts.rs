//! Settings → Prompts: a machine's global instructions and prompt
//! templates (`fake_daemon/global_files.rs`), and what a dialog over one of
//! its files does when the file, or the machine, changes under it.

use std::path::MAIN_SEPARATOR_STR;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::{div, InteractiveElement as _, ParentElement as _};
use rho_ui_core::{
    fake_daemon::{Answers, GlobalFiles, OtherWriter},
    PromptTemplate, PromptTemplateOverride, PromptTemplateSource, PromptTemplateStatus,
};

use super::configured::{retype, reveal, wait_gone};
use super::narrow_window::is_in_settings;
use super::*;
use crate::machines::DaemonAction;

const INSTRUCTIONS: &str = "instructions-file";
const TEMPLATE: &str = "prompt-file";

/// Opens Settings → Prompts for project /w/a, against `script`.
pub(super) fn open_prompts(name: &'static str, script: Script) -> Harness {
    let daemon = FakeDaemon::start(script);
    let projects = Projects::of(["/w/a"]);
    let mut ui = Harness::open(name, daemon.target(), Some(daemon), projects);
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.smooth_scroll = SmoothScroll::Off;
        settings.apply(cx);
    });
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Agents");
    click_label(&mut ui, "Prompts");
    ui
}

/// Opens the dialog `opener` opens, once its file is read.
pub(super) fn open_file(ui: &mut Harness, opener: &'static str, ids: &'static str) {
    reveal(ui, opener);
    ui.click(opener);
    editable(ui, ids);
}

/// Waits for dialog `ids` to take edits.
pub(super) fn editable(ui: &mut Harness, ids: &'static str) {
    let save = format!("{ids}-save");
    ui.wait_until("the dialog takes edits", |window, _, _| {
        is_usable(window, save.clone())
    });
    // Past the dialog's entrance.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
}

/// Shoots dialog `ids` as `step` in a window as narrow as a phone's, where
/// every button named by `parts` is whole.
pub(super) fn narrow(ui: &mut Harness, step: &str, ids: &str, parts: &[&str]) {
    const WIDTH: f32 = 360.;
    scale_window(ui, 100, (WIDTH, 700.));
    ui.shot(step);
    ui.act(|window, _| {
        for part in parts {
            let button = window.find(format!("{ids}-{part}")).bounds();
            assert!(
                button.left() >= px(0.) && button.right() <= px(WIDTH),
                "{part}: {button:?}"
            );
        }
    });
    scale_window(ui, 100, (1200., 800.));
}

/// Clicks Save in dialog `ids`, and waits for it to say why it didn't.
pub(super) fn save_fails(ui: &mut Harness, ids: &'static str) {
    let save = format!("{ids}-save");
    ui.wait_until("Save to take a click", |window, _, _| {
        is_usable(window, save.clone())
    });
    ui.act(|window, cx| window.click(save, cx));
    let said = format!("{ids}-said");
    ui.wait_until("why it wasn't saved", |window, _, _| {
        is_visible(window, said.clone())
    });
    editable(ui, ids);
}

pub(super) fn instructions(ui: &Harness) -> Option<String> {
    let bytes = ui.fake().instructions_file()?;
    Some(String::from_utf8(bytes).expect("UTF-8"))
}

pub(super) fn prompt_file(ui: &Harness, file: &str) -> Option<String> {
    let bytes = ui.fake().prompt_files().remove(file)?;
    Some(String::from_utf8(bytes).expect("UTF-8"))
}

/// A file changed under its dialog keeps both texts: nothing is written, and
/// the user's text stays until they take the new one, which asks first, or
/// write over it. One deleted meanwhile can be saved anew, and one that
/// already holds the text is saved.
#[test]
fn a_file_changed_under_its_dialog_is_loaded_or_overwritten() {
    let mut ui = open_prompts("prompts-conflict", Script::default());
    open_file(&mut ui, "instructions/open", INSTRUCTIONS);
    shots(&mut ui, "edit");
    retype(&mut ui, "instructions-file-text", "mine");
    ui.fake().edit_instructions_file(Some(b"theirs"));
    save_fails(&mut ui, INSTRUCTIONS);
    shots(&mut ui, "conflict");
    let ways = ["load", "overwrite", "cancel", "save"];
    narrow(&mut ui, "conflict-phone", INSTRUCTIONS, &ways);
    assert_eq!(instructions(&ui).as_deref(), Some("theirs"));

    // Cancelled, the text typed stays; confirmed, the file's takes its place.
    ui.click("instructions-file-load");
    ui.click("confirm-cancel");
    ui.settle();
    ui.click("instructions-file-load");
    ui.click("confirm-ok");
    ui.wait_until("the new version", |window, _, _| {
        window.try_find("instructions-file-said").is_none()
    });
    editable(&mut ui, INSTRUCTIONS);
    ui.click("instructions-file-text");
    ui.act(|window, cx| window.press(key("ctrl-end", "cmd-down"), cx));
    ui.act(|window, cx| window.input(" and mine", cx));
    ui.click("instructions-file-save");
    wait_gone(&mut ui, INSTRUCTIONS);
    assert_eq!(instructions(&ui).as_deref(), Some("theirs and mine"));

    open_file(&mut ui, "instructions/open", INSTRUCTIONS);
    retype(&mut ui, "instructions-file-text", "mine");
    ui.fake().edit_instructions_file(Some(b"theirs again"));
    save_fails(&mut ui, INSTRUCTIONS);
    // Changed once more before Overwrite: the version now is replaced.
    ui.fake().edit_instructions_file(Some(b"theirs at last"));
    ui.click("instructions-file-overwrite");
    wait_gone(&mut ui, INSTRUCTIONS);
    assert_eq!(instructions(&ui).as_deref(), Some("mine"));

    open_file(&mut ui, "instructions/open", INSTRUCTIONS);
    retype(&mut ui, "instructions-file-text", "mine still");
    ui.fake().edit_instructions_file(None);
    save_fails(&mut ui, INSTRUCTIONS);
    ui.shot("deleted");
    ui.act(|window, _| {
        assert!(
            window.try_find("instructions-file-load").is_none(),
            "there is no new version to load"
        );
    });
    ui.click("instructions-file-overwrite");
    wait_gone(&mut ui, INSTRUCTIONS);
    assert_eq!(instructions(&ui).as_deref(), Some("mine still"));

    // As when a save landed and its answer was lost.
    open_file(&mut ui, "instructions/open", INSTRUCTIONS);
    retype(&mut ui, "instructions-file-text", "landed");
    ui.fake().edit_instructions_file(Some(b"landed"));
    ui.click("instructions-file-save");
    wait_gone(&mut ui, INSTRUCTIONS);
}

/// Another rho holding the file's lock refuses a save as a changed file
/// does, but nothing changed: there is no version to choose, only to save
/// again.
#[test]
fn a_file_another_rho_is_editing_is_saved_again() {
    let mut ui = open_prompts("prompts-locked", Script::default());
    open_file(&mut ui, "instructions/open", INSTRUCTIONS);
    retype(&mut ui, "instructions-file-text", "mine");
    ui.fake().set_other_writer(OtherWriter::Editing);
    save_fails(&mut ui, INSTRUCTIONS);
    ui.act(|window, _| {
        assert!(window.try_find("instructions-file-overwrite").is_none());
    });
    ui.fake().set_other_writer(OtherWriter::None);
    ui.click("instructions-file-save");
    wait_gone(&mut ui, INSTRUCTIONS);
    assert_eq!(instructions(&ui).as_deref(), Some("mine"));
}

/// A save that lands under another dialog, such as a confirmation that
/// opened meanwhile, closes the file's and leaves that one.
#[test]
fn a_save_closes_only_its_own_dialog() {
    let mut ui = open_prompts("prompts-under", Script::default());
    open_file(&mut ui, "instructions/open", INSTRUCTIONS);
    retype(&mut ui, "instructions-file-text", "mine");
    ui.fake().hold(Answers::GlobalFileWrites);
    ui.click("instructions-file-save");
    ui.wait_for_daemon("the write asked", |fake| {
        fake.waiting(Answers::GlobalFileWrites) == 1
    });
    ui.act(|window, cx| {
        crate::confirm::open_dialog(window, cx, |dialog, _, _| {
            dialog.content(|content, _, _| content.child(div().id("other").test_support()))
        });
    });
    ui.fake().release(Answers::GlobalFileWrites);
    wait_gone(&mut ui, INSTRUCTIONS);
    ui.act(|window, _| {
        assert!(window.try_find("other").is_some(), "the other stays");
        assert!(window.try_find("prompt-add").is_some(), "so does Settings");
    });
}

/// The daemon crashing during a save leaves the name and text typed in the
/// dialog, which doesn't claim to know whether they were saved, nor after
/// another try while the machine is away, and saves them once it is back
/// and shows they weren't.
#[test]
fn a_save_cut_off_keeps_what_was_typed() {
    let mut ui = open_prompts("prompts-cut-off", Script::default());
    open_file(&mut ui, "prompt/compare.md/open", TEMPLATE);
    retype(&mut ui, "prompt-name", "contrast");
    retype(&mut ui, "prompt-file-text", "Contrast $1 with $2.");
    ui.fake().hold(Answers::GlobalFileWrites);
    ui.click("prompt-file-save");
    ui.wait_for_daemon("the write asked", |fake| {
        fake.waiting(Answers::GlobalFileWrites) == 1
    });
    let hellos = ui.fake().hellos();
    ui.fake().crash();
    ui.wait_until("why it wasn't saved", |window, _, _| {
        is_visible(window, "prompt-file-said")
    });
    ui.shot("said");
    let unsure = |window: &Window| {
        let said = window
            .find("prompt-file-said")
            .label()
            .unwrap_or_default()
            .to_owned();
        assert!(said.starts_with("This may not have saved"), "{said}");
    };
    ui.act(|window, _| unsure(window));
    ui.wait_until("the crash", |_, cx, app| {
        matches!(
            app.machine_status(&MachineId::local(), cx),
            Some(MachineStatus::Failed(_))
        )
    });
    ui.click("prompt-file-save");
    ui.act(|window, _| unsure(window));
    let said = ui.label("prompt-file-said").unwrap_or_default();
    assert!(
        said.contains("isn't connected"),
        "the click says why: {said}"
    );
    assert!(prompt_file(&ui, "contrast.md").is_none(), "not written");
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let machines = app.read(cx).machine_list().clone();
        let connect = DaemonAction::Connect(MachineId::local());
        crate::machines::ask(&machines, connect, cx);
    });
    ui.wait_for_daemon("the app back", |fake| fake.hellos() > hellos);
    connected(&mut ui, &MachineId::local());
    ui.fake().release(Answers::GlobalFileWrites);
    ui.click("prompt-file-save");
    wait_gone(&mut ui, TEMPLATE);
    assert_eq!(
        prompt_file(&ui, "contrast.md").as_deref(),
        Some("Contrast $1 with $2.")
    );
    assert!(prompt_file(&ui, "compare.md").is_none(), "renamed");
}

/// A template is added under a name rho takes, renamed with its text, and
/// deleted once confirmed; one deleted under its dialog is added anew.
#[test]
fn a_template_is_added_renamed_and_deleted() {
    let mut ui = open_prompts("prompts-template", Script::default());
    ui.wait_until("the templates", |window, _, _| {
        is_visible(window, "prompt-add")
    });
    open_file(&mut ui, "prompt-add", TEMPLATE);
    // The name has the keyboard; each of these stays in the dialog.
    for name in ["", "two words", "Review"] {
        retype(&mut ui, "prompt-name", name);
        ui.act(|window, cx| window.press("enter", cx));
        // Past the frame in which Kit would close the dialog on Enter.
        ui.settle();
        ui.act(|window, _| {
            assert!(is_visible(window, "prompt-name-line"), "{name:?}");
        });
    }
    shots(&mut ui, "add-refused");
    narrow(&mut ui, "add-phone", TEMPLATE, &["cancel", "save"]);
    retype(&mut ui, "prompt-name", "explain");
    retype(&mut ui, "prompt-file-text", "Explain $ARGUMENTS.\n");
    ui.click("prompt-file-save");
    wait_gone(&mut ui, TEMPLATE);
    assert_eq!(
        prompt_file(&ui, "explain.md").as_deref(),
        Some("Explain $ARGUMENTS.\n")
    );

    open_file(&mut ui, "prompt/explain.md/open", TEMPLATE);
    shots(&mut ui, "edit");
    retype(&mut ui, "prompt-name", "teach");
    ui.act(|window, cx| window.press("enter", cx));
    wait_gone(&mut ui, TEMPLATE);
    assert_eq!(
        prompt_file(&ui, "teach.md").as_deref(),
        Some("Explain $ARGUMENTS.\n")
    );
    assert!(prompt_file(&ui, "explain.md").is_none());

    open_file(&mut ui, "prompt/teach.md/open", TEMPLATE);
    retype(&mut ui, "prompt-file-text", "Teach me.");
    ui.fake().edit_prompt_file("teach.md", None);
    save_fails(&mut ui, TEMPLATE);
    ui.shot("gone");
    ui.click("prompt-file-overwrite");
    wait_gone(&mut ui, TEMPLATE);
    assert_eq!(prompt_file(&ui, "teach.md").as_deref(), Some("Teach me."));

    // As when a rename landed and its answer was lost.
    open_file(&mut ui, "prompt/compare.md/open", TEMPLATE);
    retype(&mut ui, "prompt-name", "contrast");
    ui.fake().edit_prompt_file(
        "contrast.md",
        prompt_file(&ui, "compare.md").as_deref().map(str::as_bytes),
    );
    ui.fake().edit_prompt_file("compare.md", None);
    ui.click("prompt-file-save");
    wait_gone(&mut ui, TEMPLATE);

    // Gone since its row was drawn, there is nothing to edit.
    reveal(&mut ui, "prompt/contrast.md/open");
    ui.fake().edit_prompt_file("contrast.md", None);
    ui.click("prompt/contrast.md/open");
    ui.wait_until("that it is gone", |window, _, _| {
        window
            .try_find("prompt-file-said")
            .and_then(|said| said.label().map(|it| it.starts_with("Not read")))
            == Some(true)
    });
    ui.act(|window, _| {
        assert_eq!(window.find("prompt-file-save").disabled(), Some(true));
    });
    ui.click("prompt-file-cancel");
    wait_gone(&mut ui, TEMPLATE);
    ui.wait_until("its row gone", |window, _, _| {
        window.try_find("prompt/contrast.md/open").is_none()
    });

    reveal(&mut ui, "prompt/teach.md/menu");
    ui.click("prompt/teach.md/menu");
    click_menu_item(&mut ui, "Delete…");
    shot_dialog(&mut ui, "Delete", "delete");
    assert!(prompt_file(&ui, "teach.md").is_some(), "asks first");
    ui.click("confirm-ok");
    ui.wait_until("its row gone", |window, _, _| {
        window.try_find("prompt/teach.md/menu").is_none()
            && window.try_find("prompt/teach.md/status").is_none()
    });
    assert!(prompt_file(&ui, "teach.md").is_none());
}

/// Each template says whether a session in the project uses it, and only
/// files can be changed. What a newer rho lists that this one doesn't know
/// is a row like the rest, that offers no change.
#[test]
fn templates_say_which_a_session_uses() {
    let mut ui = open_prompts("prompts", Script::default());
    ui.wait_until("the templates", |window, _, _| {
        is_visible(window, "prompt-add")
    });
    ui.act(|window, _| {
        assert!(
            window.try_find("prompt/release.md/status").is_none(),
            "no project overrides it"
        );
    });
    ui.click("configured-project");
    ui.act(|window, cx| window.input("/w/a", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the project's override", |window, _, _| {
        window.try_find("prompt/release.md/status").is_some()
    });
    shots(&mut ui, "page");
    scale_window(&mut ui, 125, (760., 640.));
    shots(&mut ui, "narrow");
    scale_window(&mut ui, 100, (360., 740.));
    shots(&mut ui, "phone");
    ui.act(|window, _| {
        for id in ["instructions/open", "instructions/menu", "prompt-add"] {
            assert!(is_in_settings(window, id), "{id} leaves the dialog");
        }
    });
    reveal(&mut ui, "prompt/release.md/menu");
    ui.shot("phone-overridden");
    scale_window(&mut ui, 100, (1200., 1000.));
    ui.fake().list_prompt_template(PromptTemplate::new(
        "later".to_owned(),
        Some("From a newer Rho.".to_owned()),
        PromptTemplateSource::Unknown,
        PromptTemplateStatus::Unknown,
    ));
    ui.fake().list_prompt_template(PromptTemplate::new(
        "beaten".to_owned(),
        None,
        PromptTemplateSource::Unknown,
        PromptTemplateStatus::Overridden {
            by: PromptTemplateOverride::Unknown,
        },
    ));
    ui.click("configured-refresh");
    reveal(&mut ui, "prompt-config/beaten/details");
    ui.shot("unknown");
    ui.act(|window, _| {
        let label = |id: &'static str| {
            window
                .try_find(id)
                .and_then(|it| it.label().map(str::to_owned))
        };
        assert_eq!(
            [
                label("prompt/release.md/status"),
                label("prompt/my notes.md/status"),
                label("prompt/review.md/status"),
                label("prompt-config/later/status"),
            ],
            [
                Some("/prompt:release: Overridden".to_owned()),
                Some(["~", ".rho", "prompts", "my notes.md: Skipped"].join(MAIN_SEPARATOR_STR)),
                None,
                None,
            ]
        );
        let there = |id: &'static str| window.try_find(id).is_some();
        assert!(there("prompt-config/later/open") && !there("prompt-config/beaten/open"));
        for id in ["prompt-config/standup/menu", "prompt-config/later/menu"] {
            assert!(!there(id), "{id}: nothing here changes it");
        }
    });
}

/// Where there are no instructions, there is nothing to save until some are
/// typed. They are deleted once confirmed, unless they changed since the
/// page read them.
#[test]
fn instructions_are_written_and_deleted() {
    let script = Script {
        global_files: GlobalFiles::Empty,
        ..Script::default()
    };
    let mut ui = open_prompts("prompts-first", script);
    ui.wait_until("the page", |window, _, _| is_visible(window, "prompt-add"));
    shots(&mut ui, "use");
    ui.click("instructions/open");
    ui.wait_until("the dialog", |window, _, _| {
        is_visible(window, "instructions-file-text")
            && window.try_find_by_label("Reading…").is_none()
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
    ui.act(|window, _| {
        let save = window.find("instructions-file-save");
        assert_eq!(save.disabled(), Some(true), "nothing to write");
    });
    ui.act(|window, cx| window.input("Be brief.", cx));
    ui.click("instructions-file-save");
    wait_gone(&mut ui, INSTRUCTIONS);
    assert_eq!(instructions(&ui).as_deref(), Some("Be brief."));

    let delete = |ui: &mut Harness| {
        ui.wait_until("the page read again", |window, _, _| {
            is_visible(window, "instructions/menu") && is_usable(window, "configured-refresh")
        });
        ui.click("instructions/menu");
        click_menu_item(ui, "Delete…");
        ui.click("confirm-ok");
    };
    ui.wait_until("the page read again", |window, _, _| {
        is_usable(window, "configured-refresh")
    });
    // Changed since the page read it, it is kept, and its row says why.
    ui.fake().edit_instructions_file(Some(b"Newer."));
    delete(&mut ui);
    ui.wait_until("why it wasn't deleted", |window, _, _| {
        window
            .try_find("instructions/details-shown-0")
            .and_then(|line| line.label().map(|it| it.starts_with("Not deleted")))
            == Some(true)
    });
    assert_eq!(instructions(&ui).as_deref(), Some("Newer."));
    // A save outdates that.
    open_file(&mut ui, "instructions/open", INSTRUCTIONS);
    retype(&mut ui, "instructions-file-text", "Newest.");
    ui.click("instructions-file-save");
    wait_gone(&mut ui, INSTRUCTIONS);
    ui.act(|window, _| {
        let line = window.find("instructions/details-shown-0");
        assert!(!line.label().is_some_and(|it| it.starts_with("Not deleted")));
    });
    delete(&mut ui);
    ui.wait_for_daemon("the file deleted", |fake| {
        fake.instructions_file().is_none()
    });
}

/// A rho from before the page's methods says so in one quiet line.
#[test]
fn an_older_rho_is_too_old_for_prompts() {
    let script = Script {
        global_files: GlobalFiles::Unserved,
        ..Script::default()
    };
    let mut ui = open_prompts("prompts-old", script);
    ui.wait_until("the too-old line", |window, _, _| {
        is_visible(window, "configured-too-old")
    });
    ui.shot("rho");
}

/// Searching Settings for what the page changes lists it.
#[test]
fn a_search_finds_the_prompts_page() {
    let mut ui = open_prompts("prompts-search", Script::default());
    ui.wait_until("the page", |window, _, _| is_visible(window, "prompt-add"));
    for words in [
        "AGENTS.md",
        "instructions",
        "prompt",
        "prompt templates",
        "command",
        "per-model prompts",
    ] {
        ui.act(|window, cx| window.press("secondary-f", cx));
        ui.act(|window, cx| window.press(key("ctrl-a", "cmd-a"), cx));
        ui.act(|window, cx| window.input(words, cx));
        ui.settle();
        // Panics when the page isn't listed.
        open_settings_page(&mut ui, "Agents");
        click_label(&mut ui, "Prompts");
    }
}
