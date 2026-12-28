//! Settings → Prompts' per-model prompts
//! (`fake_daemon/global_files/models.rs`): which sessions a broken file
//! stops, and what their dialog keeps when a save fails. What every file's
//! dialog does is [`super::prompts`]'.

use rho_ui_core::fake_daemon::{GlobalFiles, OtherWriter};

use super::configured::{retype, reveal, wait_gone};
use super::prompts::{editable, narrow, open_file, open_prompts, save_fails};
use super::*;

const PROMPT: &str = "model-prompt-file";
const OPENAI: &str = "openai_gpt-5.6-sol.md";
const OPENAI_EDIT: &str = "model-prompt/openai_gpt-5.6-sol.md/open";

/// `text` as the file of `provider`'s `model`.
pub(super) fn file(provider: &str, model: &str, mode: &str, text: &str) -> String {
    format!("---\nprovider: {provider}\nmodel: {model}\nmode: {mode}\n---\n{text}")
}

/// Picks the first model the dialog finds for `query`.
pub(super) fn pick_model(ui: &mut Harness, query: &str) {
    ui.click("model-prompt-model");
    ui.act(|window, cx| window.input(query, cx));
    ui.settle();
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
}

fn save(ui: &mut Harness) {
    ui.click("model-prompt-file-save");
    wait_gone(ui, PROMPT);
}

/// Clicks Save, which leaves the dialog open with `lines` saying what is
/// missing.
fn save_lacks(ui: &mut Harness, lines: &[&'static str]) {
    ui.click("model-prompt-file-save");
    ui.settle();
    ui.act(|window, _| {
        for line in ["model", "mode", "text"] {
            let id = format!("model-prompt-{line}-line");
            assert_eq!(is_visible(window, id), lines.contains(&line), "{line}");
        }
    });
}

/// A prompt is added for a listed model or a typed one, never for one that
/// has a prompt, and one refused since another Rho took its model stays in
/// the dialog.
#[test]
fn a_model_prompt_is_added_for_a_model_without_one() {
    let mut ui = open_prompts("model-prompts-add", Script::default());
    open_file(&mut ui, "model-prompt-add", PROMPT);
    save_lacks(&mut ui, &["model", "text"]);
    shots(&mut ui, "lacking");
    narrow(&mut ui, "phone", PROMPT, &["cancel", "save"]);
    pick_model(&mut ui, "large");
    ui.click("model-prompt-replace");
    retype(&mut ui, "model-prompt-file-text", "Be brief.");
    save(&mut ui);
    assert_eq!(
        ui.fake().model_prompt_file("fake_large.md"),
        Some(file("fake", "large", "replace", "Be brief."))
    );

    ui.wait_until("its row", |window, _, _| {
        window
            .try_find("model-prompt/fake_large.md/details")
            .is_some()
    });
    open_file(&mut ui, "model-prompt-add", PROMPT);
    ui.click("model-prompt-model");
    ui.wait_until("the models", |window, _, _| {
        is_visible(window, "model-prompt-choice/fake/small")
    });
    // Past the menu's entrance.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
    ui.shot("models");
    ui.act(|window, _| {
        assert!(window.try_find("model-prompt-choice/fake/large").is_none());
    });
    ui.act(|window, cx| window.input("openrouter/meta/llama-4", cx));
    ui.settle();
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    retype(&mut ui, "model-prompt-file-text", "Be kind.");
    let theirs = file("openrouter", "meta/llama-4", "append", "Theirs.");
    ui.fake()
        .edit_model_prompt_file("theirs.md", Some(theirs.as_bytes()));
    save_fails(&mut ui, PROMPT);
    ui.shot("refused");
    pick_model(&mut ui, "small");
    save(&mut ui);
    assert_eq!(
        ui.fake().model_prompt_file("fake_small.md"),
        Some(file("fake", "small", "append", "Be kind."))
    );
    assert_eq!(ui.fake().model_prompt_file("theirs.md"), Some(theirs));
}

/// A broken file is repaired in place: one that names no model once it has
/// one, one whose mode Rho doesn't know once it has one of Rho's, and one
/// for a model that another file is for once it has another.
#[test]
fn a_broken_model_prompt_is_repaired() {
    let mut ui = open_prompts("model-prompts-repair", Script::default());
    open_file(&mut ui, "model-prompt/old.md/open", PROMPT);
    save_lacks(&mut ui, &["model", "mode"]);
    shots(&mut ui, "no-model");
    pick_model(&mut ui, "large");
    ui.click("model-prompt-append");
    save(&mut ui);
    assert_eq!(
        ui.fake().model_prompt_file("old.md"),
        Some(file("fake", "large", "append", "Prefer small diffs.\n"))
    );

    open_file(&mut ui, "model-prompt/google_gemini-3-pro.md/open", PROMPT);
    save_lacks(&mut ui, &["mode"]);
    ui.click("model-prompt-append");
    save(&mut ui);
    assert_eq!(
        ui.fake().model_prompt_file("google_gemini-3-pro.md"),
        Some(file("google", "gemini-3-pro", "append", "Be brief.\n"))
    );

    let twin = file("openai", "gpt-5.6-sol", "append", "Twin.");
    ui.fake()
        .edit_model_prompt_file("twin.md", Some(twin.as_bytes()));
    ui.click("configured-refresh");
    ui.wait_until("both files broken", |window, _, _| {
        ["twin.md", OPENAI].iter().all(|file| {
            window
                .try_find(format!("model-prompt/{file}/status"))
                .is_some()
        })
    });
    open_file(&mut ui, "model-prompt/twin.md/open", PROMPT);
    ui.shot("twin");
    save_fails(&mut ui, PROMPT);
    pick_model(&mut ui, "small");
    save(&mut ui);
    assert_eq!(
        ui.fake().model_prompt_file("twin.md"),
        Some(file("fake", "small", "append", "Twin."))
    );
    ui.wait_until("no broken file", |window, _, _| {
        ["old.md", "google_gemini-3-pro.md", "twin.md", OPENAI]
            .iter()
            .all(|file| {
                let there = |part: &str| {
                    window
                        .try_find(format!("model-prompt/{file}/{part}"))
                        .is_some()
                };
                there("details") && !there("status")
            })
    });
}

/// A repair that changes only what the dialog doesn't show, as a field Rho
/// doesn't know, isn't taken for saved while the file stays as it was, nor is
/// a new prompt that says what such a file does. The
/// survivor of two files for one model is saved though the page still lists
/// both.
#[test]
fn a_repair_is_saved_only_once_the_file_is_written() {
    let mut ui = open_prompts("model-prompts-unseen", Script::default());
    let broken = file("openai", "gpt-5.6-sol", "append\ntone: dry", "Be brief.");
    let edit = |ui: &Harness, name: &str, text: Option<&str>| {
        ui.fake()
            .edit_model_prompt_file(name, text.map(str::as_bytes));
    };
    edit(&ui, OPENAI, Some(&broken));
    ui.click("configured-refresh");
    ui.wait_until("it broken", |window, _, _| {
        window
            .try_find("model-prompt/openai_gpt-5.6-sol.md/status")
            .is_some()
    });
    open_file(&mut ui, "model-prompt-add", PROMPT);
    pick_model(&mut ui, "openai/gpt-5.6-sol");
    retype(&mut ui, "model-prompt-file-text", "Be brief.");
    save_fails(&mut ui, PROMPT);
    ui.click("model-prompt-file-cancel");
    wait_gone(&mut ui, PROMPT);

    open_file(&mut ui, OPENAI_EDIT, PROMPT);
    ui.fake().set_other_writer(OtherWriter::Editing);
    save_fails(&mut ui, PROMPT);
    ui.act(|window, _| {
        let overwrite = window.try_find("model-prompt-file-overwrite");
        assert!(overwrite.is_none(), "nothing changed");
    });
    assert_eq!(ui.fake().model_prompt_file(OPENAI), Some(broken));
    ui.fake().set_other_writer(OtherWriter::None);
    save(&mut ui);
    let repaired = file("openai", "gpt-5.6-sol", "append", "Be brief.");
    assert_eq!(ui.fake().model_prompt_file(OPENAI), Some(repaired.clone()));

    edit(&ui, "twin.md", Some(&repaired));
    ui.click("configured-refresh");
    ui.wait_until("both broken", |window, _, _| {
        window.try_find("model-prompt/twin.md/status").is_some()
    });
    reveal(&mut ui, OPENAI_EDIT);
    edit(&ui, "twin.md", None);
    open_file(&mut ui, OPENAI_EDIT, PROMPT);
    retype(&mut ui, "model-prompt-file-text", "Alone.");
    save(&mut ui);
    let alone = file("openai", "gpt-5.6-sol", "append", "Alone.");
    assert_eq!(ui.fake().model_prompt_file(OPENAI), Some(alone));
}

/// A file whose mode alone changed under its dialog is a changed file: its
/// new version brings the mode with the text, and nothing is written over it
/// unasked. A save that landed before is saved, and a file deleted meanwhile
/// is written anew.
#[test]
fn a_model_prompt_changed_under_its_dialog_is_loaded_or_overwritten() {
    let mut ui = open_prompts("model-prompts-conflict", Script::default());
    let change = |ui: &Harness, mode: &str, text: &str| {
        let theirs = file("openai", "gpt-5.6-sol", mode, text);
        ui.fake()
            .edit_model_prompt_file(OPENAI, Some(theirs.as_bytes()));
        theirs
    };
    let now = |ui: &Harness| ui.fake().model_prompt_file(OPENAI);
    let opened = "Keep explanations concise.\nSay what changed and why.\n";

    open_file(&mut ui, OPENAI_EDIT, PROMPT);
    shots(&mut ui, "edit");
    retype(&mut ui, "model-prompt-file-text", "mine");
    let theirs = change(&ui, "replace", opened);
    save_fails(&mut ui, PROMPT);
    shots(&mut ui, "changed");
    let ways = ["load", "overwrite", "cancel", "save"];
    narrow(&mut ui, "changed-phone", PROMPT, &ways);
    assert_eq!(now(&ui).as_ref(), Some(&theirs));
    ui.click("model-prompt-file-load");
    ui.click("confirm-ok");
    ui.wait_until("the new version", |window, _, _| {
        window.try_find("model-prompt-file-said").is_none()
    });
    editable(&mut ui, PROMPT);
    ui.act(|window, _| {
        let replaces = window.find("model-prompt-replace").checked();
        assert_eq!(replaces, Some(true), "the file's mode");
    });
    ui.click("model-prompt-append");
    change(&ui, "replace", "theirs");
    save_fails(&mut ui, PROMPT);
    // The mode is all the user changed, and loading would lose it.
    ui.click("model-prompt-file-load");
    ui.click("confirm-cancel");
    ui.settle();
    ui.click("model-prompt-file-overwrite");
    wait_gone(&mut ui, PROMPT);
    let mine = file("openai", "gpt-5.6-sol", "append", opened);
    assert_eq!(now(&ui), Some(mine));

    open_file(&mut ui, OPENAI_EDIT, PROMPT);
    retype(&mut ui, "model-prompt-file-text", "landed");
    change(&ui, "append", "landed");
    save(&mut ui);

    open_file(&mut ui, OPENAI_EDIT, PROMPT);
    retype(&mut ui, "model-prompt-file-text", "mine still");
    ui.fake().edit_model_prompt_file(OPENAI, None);
    save_fails(&mut ui, PROMPT);
    ui.click("model-prompt-file-overwrite");
    wait_gone(&mut ui, PROMPT);
    let mine = file("openai", "gpt-5.6-sol", "append", "mine still");
    assert_eq!(now(&ui), Some(mine));
}

/// A broken file that names a model says its sessions can't start, one that
/// names none doesn't, and either is deleted once confirmed. A narrow window
/// wraps that line rather than cut off what it says of the sessions.
#[test]
fn a_broken_model_prompt_says_whose_sessions_it_stops() {
    let mut ui = open_prompts("model-prompts", Script::default());
    reveal(&mut ui, "model-prompt/openai_gpt-5.6-sol.md/menu");
    shots(&mut ui, "page");
    ui.act(|window, _| {
        let effect = |file: &str| {
            let id = format!("model-prompt/{file}/details-shown-1");
            window.try_find(id)?.label().map(str::to_owned)
        };
        let named = effect("google_gemini-3-pro.md").expect("what it stops");
        assert!(named.contains("google/gemini-3-pro"), "{named}");
        let nameless = effect("old.md").expect("what it stops");
        assert!(!nameless.contains("essions"), "{nameless}");
        assert_eq!(effect(OPENAI), None);
    });
    scale_window(&mut ui, 100, (360., 740.));
    reveal(&mut ui, "model-prompt/google_gemini-3-pro.md/menu");
    shots(&mut ui, "phone");
    let long = file(
        "openrouter",
        "nousresearch/hermes-4-405b-instruct-extended-thinking",
        "prepend",
        "Be brief.",
    );
    ui.fake()
        .edit_model_prompt_file("long.md", Some(long.as_bytes()));
    ui.click("configured-refresh");
    ui.wait_until("the long name's row", |window, _, _| {
        window.try_find("model-prompt/long.md/details").is_some()
    });
    reveal(&mut ui, "model-prompt/long.md/menu");
    shots(&mut ui, "phone-long");
    ui.act(|window, _| {
        let height = |file: &str| {
            let id = format!("model-prompt/{file}/details-shown-1");
            window.find(id).bounds().size.height
        };
        let (one_line, effect) = (height("old.md"), height("long.md"));
        assert!(effect > one_line, "wraps: {effect} beside {one_line}");
    });
    scale_window(&mut ui, 100, (1200., 800.));
    reveal(&mut ui, "model-prompt/google_gemini-3-pro.md/menu");
    ui.click("model-prompt/google_gemini-3-pro.md/menu");
    click_menu_item(&mut ui, "Delete…");
    shot_dialog(&mut ui, "Delete", "delete");
    let there = |ui: &Harness| ui.fake().model_prompt_file("google_gemini-3-pro.md");
    assert!(there(&ui).is_some(), "asks first");
    ui.fake().set_other_writer(OtherWriter::Editing);
    ui.click("confirm-ok");
    let shown = |window: &Window, ix: usize| {
        let id = format!("model-prompt/google_gemini-3-pro.md/details-shown-{ix}");
        let line = window.try_find(id)?;
        line.label().map(str::to_owned)
    };
    ui.wait_until("the refusal", |window, _, _| {
        shown(window, 0).is_some_and(|line| line.starts_with("Not deleted"))
    });
    ui.act(|window, _| {
        let effect = shown(window, 1).expect("what it stops");
        assert!(effect.starts_with("Sessions on"), "{effect}");
    });
    ui.fake().set_other_writer(OtherWriter::None);
    reveal(&mut ui, "model-prompt/google_gemini-3-pro.md/menu");
    ui.click("model-prompt/google_gemini-3-pro.md/menu");
    click_menu_item(&mut ui, "Delete…");
    ui.click("confirm-ok");
    ui.wait_until("its row gone", |window, _, _| {
        window
            .try_find("model-prompt/google_gemini-3-pro.md/details")
            .is_none()
    });
    assert_eq!(there(&ui), None);
}

/// A Rho with prompt templates from before per-model prompts keeps the
/// page's other cards, and says it is too old for this one.
#[test]
fn an_older_rho_is_too_old_for_model_prompts_alone() {
    let script = Script {
        global_files: GlobalFiles::WithoutModels,
        ..Script::default()
    };
    let mut ui = open_prompts("model-prompts-old", script);
    reveal(&mut ui, "configured-too-old");
    ui.shot("rho");
    ui.act(|window, _| {
        assert!(window.try_find("model-prompt-add").is_none());
    });
    // Each panics when the page lacks it.
    for id in ["instructions/open", "prompt-add"] {
        reveal(&mut ui, id);
    }
}
