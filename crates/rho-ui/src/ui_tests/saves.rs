//! A dialog's save whose answer is late or lost: every way out stays open
//! while it is on its way, and once the machine is back the dialog finds out
//! what became of it. What a save that is answered does is in the tests of
//! each page.

use super::ask_first::{asking, click_close, click_outside, question, Close};
use super::configured::{open_with_s1, retype, reveal, wait_gone};
use super::model_prompts::{file, pick_model};
use super::prompts::{editable, instructions, open_file, open_prompts, prompt_file, save_fails};
use super::skills::{open_skills, skill_md};
use super::*;
use crate::machines::DaemonAction;
use rho_ui_core::{ConfigTable, SkillFolder};

mod forms;

const INSTRUCTIONS: &str = "instructions-file";
const TEMPLATE: &str = "prompt-file";
const PROMPT: &str = "model-prompt-file";
const SKILL: &str = "skill-file";

/// Clicks `save`, and waits until the daemon holds the write of `answers`.
fn send(ui: &mut Harness, save: &'static str, answers: Answers) {
    ui.fake().hold(answers);
    ui.click(save);
    ui.wait_for_daemon("the write asked", |fake| fake.waiting(answers) == 1);
    ui.settle();
}

/// Clicks `save`, whose answer is lost as the daemon crashes. `became` is
/// what the write came to on its disk.
fn lose(
    ui: &mut Harness,
    ids: &'static str,
    save: &'static str,
    answers: Answers,
    became: impl Fn(&FakeDaemon),
) {
    send(ui, save, answers);
    ui.fake().crash();
    said(ui, ids, "This may not have saved");
    ui.wait_until("the crash", |_, cx, app| {
        matches!(
            app.machine_status(&MachineId::local(), cx),
            Some(MachineStatus::Failed(_))
        )
    });
    became(ui.fake());
    ui.fake().release(answers);
}

/// Connects to the daemon again.
fn back(ui: &mut Harness) {
    let hellos = ui.fake().hellos();
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let machines = app.read(cx).machine_list().clone();
        crate::machines::ask(&machines, DaemonAction::Connect(MachineId::local()), cx);
    });
    ui.wait_for_daemon("the app back", |fake| fake.hellos() > hellos);
    connected(ui, &MachineId::local());
}

/// Waits for dialog `ids` to say what starts as `start`.
fn said(ui: &mut Harness, ids: &'static str, start: &'static str) {
    let said = format!("{ids}-said");
    ui.wait_until(start, |window, _, _| {
        label_of(window, said.clone()).is_some_and(|it| it.starts_with(start))
    });
}

/// Waits for dialog `ids` to say nothing, still open.
fn says_nothing(ui: &mut Harness, ids: &'static str) {
    let said = format!("{ids}-said");
    ui.wait_until("nothing said", |window, _, _| {
        window.try_find(ids).is_some() && window.try_find(said.clone()).is_none()
    });
    editable(ui, ids);
}

/// Every way out of a dialog that saves asks first, saying that the save was
/// sent, and going back shows the text as it was. An answer that comes then
/// takes the question with the dialog, and one after the dialog closed
/// leaves the next one open, and says what was refused.
#[test]
fn a_save_on_its_way_can_be_left() {
    let mut ui = open_prompts("saves-leave", Script::default());
    open_file(&mut ui, "instructions/open", INSTRUCTIONS);
    retype(&mut ui, "instructions-file-text", "mine");
    send(&mut ui, "instructions-file-save", Answers::GlobalFileWrites);
    let ways: [(&str, Close); 4] = [
        ("Cancel", |ui| ui.click("instructions-file-cancel")),
        ("escape", |ui| {
            ui.act(|window, cx| window.press("escape", cx));
        }),
        ("a click outside", click_outside),
        ("the close button", click_close),
    ];
    for (way, close) in ways {
        close(&mut ui);
        assert!(asking(&mut ui), "{way} asks");
        ui.cx.advance_clock(Duration::from_secs(1));
        let said = question(&mut ui);
        assert!(said.contains("already sent"), "{way} says {said:?}");
        shots(&mut ui, "asks");
        ui.click("confirm-cancel");
        assert!(!asking(&mut ui), "{way}, taken back");
        ui.act(|window, _| assert!(is_visible(window, "instructions-file-text"), "{way}"));
    }
    ui.click("instructions-file-cancel");
    assert!(asking(&mut ui));
    ui.fake().release(Answers::GlobalFileWrites);
    wait_gone(&mut ui, INSTRUCTIONS);
    assert!(!asking(&mut ui), "the question went with it");
    assert_eq!(instructions(&ui).as_deref(), Some("mine"));

    open_file(&mut ui, "instructions/open", INSTRUCTIONS);
    retype(&mut ui, "instructions-file-text", "late");
    send(&mut ui, "instructions-file-save", Answers::GlobalFileWrites);
    ui.click("instructions-file-cancel");
    assert!(asking(&mut ui));
    ui.click("confirm-ok");
    wait_gone(&mut ui, INSTRUCTIONS);
    open_file(&mut ui, "prompt/compare.md/open", TEMPLATE);
    ui.fake().release(Answers::GlobalFileWrites);
    ui.wait_for_daemon("the late save", |fake| {
        fake.instructions_file().as_deref() == Some(b"late")
    });
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, TEMPLATE), "the next dialog stays"));

    // One that is refused then says so.
    ui.click("prompt-file-cancel");
    wait_gone(&mut ui, TEMPLATE);
    open_file(&mut ui, "instructions/open", INSTRUCTIONS);
    retype(&mut ui, "instructions-file-text", "refused");
    send(&mut ui, "instructions-file-save", Answers::GlobalFileWrites);
    ui.click("instructions-file-cancel");
    ui.click("confirm-ok");
    wait_gone(&mut ui, INSTRUCTIONS);
    ui.fake().edit_instructions_file(Some(b"theirs"));
    ui.fake().release(Answers::GlobalFileWrites);
    ui.wait_until("the notice", |window, _, _| {
        labels(window)
            .iter()
            .any(|label| label == "Couldn't save the file")
    });
    assert_eq!(instructions(&ui).as_deref(), Some("theirs"));
}

/// The dialogs of a hook, an MCP server and a forge can be left the same way
/// while they save.
#[test]
fn a_form_being_saved_can_be_left() {
    let mut ui = open_with_s1("saves-forms", Script::default());
    let leave = |ui: &mut Harness, form: &'static str, save: &'static str, cancel: &'static str| {
        send(ui, save, Answers::EntryWrites);
        ui.act(|window, cx| window.press("escape", cx));
        assert!(asking(ui), "{form} asks");
        ui.click("confirm-cancel");
        assert!(!asking(ui));
        ui.act(|window, _| assert!(is_visible(window, form)));
        ui.click(cancel);
        assert!(asking(ui), "{form}'s Cancel asks");
        ui.click("confirm-ok");
        wait_gone(ui, form);
        ui.fake().release(Answers::EntryWrites);
    };
    ui.wait_for_label("mcp-config-docs", "docs: Connected · 2 tools");
    reveal(&mut ui, "mcp-menu-docs");
    ui.click("mcp-menu-docs");
    click_menu_item(&mut ui, "Edit…");
    ui.wait_until("the server", |window, _, _| {
        is_visible(window, "mcp-command")
    });
    retype(&mut ui, "mcp-command", "npx mine");
    leave(&mut ui, "mcp-form", "mcp-save", "mcp-cancel");
    ui.wait_for_daemon("the server saved", |fake| {
        let server = fake.mcp_server("docs").expect("docs stays").0;
        server.to_string().contains("npx") && server.to_string().contains("mine")
    });

    click_label(&mut ui, "Hooks");
    ui.wait_until("the hooks", |window, _, _| {
        window
            .try_find("hooks-add")
            .is_some_and(|add| add.disabled() != Some(true))
    });
    reveal(&mut ui, "hooks-add");
    ui.click("hooks-add");
    ui.wait_until("the Add hook dialog", |window, _, _| {
        is_visible(window, "hooks-command")
    });
    retype(&mut ui, "hooks-command", "lint --changed");
    leave(&mut ui, "hooks-form", "hooks-save", "hooks-cancel");
    ui.wait_for_daemon("the hook saved", |fake| {
        fake.hooks_file().is_some_and(|file| file.contains("lint"))
    });

    open_settings_page(&mut ui, "Git");
    ui.wait_until("Add forge…", |window, _, _| {
        is_usable(window, "source-control-add")
    });
    ui.click("source-control-add");
    ui.wait_until("the Add forge dialog", |window, _, _| {
        is_visible(window, "forge-host")
    });
    retype(&mut ui, "forge-host", "git.example.com");
    leave(&mut ui, "forge-form", "forge-save", "forge-cancel");
    ui.wait_for_daemon("the forge saved", |fake| {
        fake.config_table_entry(ConfigTable::Forges, "git.example.com")
            .is_some()
    });
}

/// Once the machine is back, an existing file says what became of a save
/// whose answer was lost, and what the user typed since is saved over that.
#[test]
fn a_lost_save_of_a_file_is_settled_once_the_machine_is_back() {
    const SAVE: &str = "instructions-file-save";
    const TEXT: &str = "instructions-file-text";
    const WRITES: Answers = Answers::GlobalFileWrites;
    let mut ui = open_prompts("saves-lost", Script::default());
    let sent = |ui: &mut Harness, became: Option<&'static [u8]>| {
        open_file(ui, "instructions/open", INSTRUCTIONS);
        retype(ui, TEXT, "sent");
        lose(ui, INSTRUCTIONS, SAVE, WRITES, |fake| {
            if became.is_some() {
                fake.edit_instructions_file(became);
            }
        });
    };

    // It landed, and nothing was typed since: a question then goes too.
    sent(&mut ui, Some(b"sent"));
    shots(&mut ui, "unsure");
    ui.act(|window, cx| window.press("escape", cx));
    assert!(asking(&mut ui));
    back(&mut ui);
    wait_gone(&mut ui, INSTRUCTIONS);
    assert!(!asking(&mut ui), "the question went with it");

    // It landed, and more was typed.
    ui.fake().edit_instructions_file(Some(b"before"));
    sent(&mut ui, Some(b"sent"));
    retype(&mut ui, TEXT, "sent, and more");
    back(&mut ui);
    says_nothing(&mut ui, INSTRUCTIONS);
    ui.click(SAVE);
    wait_gone(&mut ui, INSTRUCTIONS);
    assert_eq!(instructions(&ui).as_deref(), Some("sent, and more"));

    // It didn't land, or not yet: then the next save goes over it.
    sent(&mut ui, None);
    back(&mut ui);
    said(&mut ui, INSTRUCTIONS, "Not saved");
    shots(&mut ui, "untouched");
    assert_eq!(instructions(&ui).as_deref(), Some("sent, and more"));
    retype(&mut ui, TEXT, "again");
    ui.fake().edit_instructions_file(Some(b"sent"));
    ui.click(SAVE);
    wait_gone(&mut ui, INSTRUCTIONS);
    assert_eq!(instructions(&ui).as_deref(), Some("again"));

    // Someone else changed it.
    sent(&mut ui, Some(b"theirs"));
    back(&mut ui);
    ui.wait_until("the conflict", |window, _, _| {
        is_visible(window, "instructions-file-load")
    });
    // Overwriting it is lost too, and the next save still does what the user
    // agreed to.
    let overwrite = "instructions-file-overwrite";
    lose(&mut ui, INSTRUCTIONS, overwrite, WRITES, |_| {});
    back(&mut ui);
    said(&mut ui, INSTRUCTIONS, "Not saved");
    assert_eq!(instructions(&ui).as_deref(), Some("theirs"));
    ui.click(SAVE);
    wait_gone(&mut ui, INSTRUCTIONS);
    assert_eq!(instructions(&ui).as_deref(), Some("sent"));
}

/// A new template that landed is renamed with what was typed since. While it
/// can't be read, the dialog still doesn't claim to know.
#[test]
fn a_lost_save_of_a_new_template_is_settled() {
    const WRITES: Answers = Answers::GlobalFileWrites;
    let mut ui = open_prompts("saves-lost-template", Script::default());
    ui.wait_until("the page", |window, _, _| is_visible(window, "prompt-add"));
    let sent = |ui: &mut Harness, name: &str, became: Option<&'static [u8]>| {
        ui.click("prompt-add");
        editable(ui, TEMPLATE);
        retype(ui, "prompt-name", name);
        retype(ui, "prompt-file-text", "Explain.");
        let file = format!("{name}.md");
        lose(ui, TEMPLATE, "prompt-file-save", WRITES, |fake| {
            fake.edit_prompt_file(&file, became);
        });
    };
    sent(&mut ui, "explain", Some(b"Explain."));
    retype(&mut ui, "prompt-name", "teach");
    back(&mut ui);
    says_nothing(&mut ui, TEMPLATE);
    ui.click("prompt-file-save");
    wait_gone(&mut ui, TEMPLATE);
    assert_eq!(prompt_file(&ui, "teach.md").as_deref(), Some("Explain."));
    assert_eq!(prompt_file(&ui, "explain.md"), None, "renamed, not added");

    sent(&mut ui, "unread", Some(b"\xff"));
    back(&mut ui);
    save_fails(&mut ui, TEMPLATE);
    said(&mut ui, TEMPLATE, "This may not have saved");
    // Another's file of that name is there: neither text is lost.
    ui.fake().edit_prompt_file("unread.md", Some(b"Theirs."));
    ui.click("prompt-file-save");
    ui.wait_until("the conflict", |window, _, _| {
        is_visible(window, "prompt-file-overwrite")
    });
    shots(&mut ui, "taken");
    ui.click("prompt-file-overwrite");
    wait_gone(&mut ui, TEMPLATE);
    assert_eq!(prompt_file(&ui, "unread.md").as_deref(), Some("Explain."));
}

/// A skill, and a per-model prompt, that landed under a name or for a model
/// the user changed since can't be renamed: the dialog says what was saved
/// before a save adds the other.
#[test]
fn a_lost_save_that_landed_is_named_before_another_is_added() {
    const TEXT: &str = "skill-file-text";
    const AGENTS: SkillFolder = SkillFolder::Agents;
    let text =
        |name: &str, body: &str| format!("---\nname: {name}\ndescription: Mine.\n---\n\n{body}\n");
    let mut ui = open_skills("saves-lost-skill", Script::default());
    ui.wait_until("the skills", |window, _, _| is_visible(window, "skill-add"));
    ui.click("skill-add");
    ui.wait_until("the name", |window, _, _| is_visible(window, "skill-name"));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
    retype(&mut ui, "skill-name", "changelog");
    ui.act(|window, cx| window.press("enter", cx));
    editable(&mut ui, SKILL);
    let first = text("changelog", "first");
    retype(&mut ui, TEXT, &first);
    lose(
        &mut ui,
        SKILL,
        "skill-file-save",
        Answers::SkillWrites,
        |fake| {
            fake.add_skill(AGENTS, "changelog", &first);
        },
    );
    retype(&mut ui, TEXT, &text("news", "second"));
    back(&mut ui);
    said(&mut ui, SKILL, "Already saved as changelog");
    shots(&mut ui, "another");
    // Under the first name again, it is the same skill.
    retype(&mut ui, TEXT, &text("changelog", "second"));
    says_nothing(&mut ui, SKILL);
    retype(&mut ui, TEXT, &text("news", "second"));
    ui.click("skill-file-save");
    wait_gone(&mut ui, SKILL);
    assert_eq!(skill_md(&ui, "changelog"), Some(first));
    assert_eq!(skill_md(&ui, "news"), Some(text("news", "second")));

    open_settings_page(&mut ui, "Agents");
    click_label(&mut ui, "Prompts");
    ui.wait_until("the prompts", |window, _, _| {
        window.try_find("model-prompt-add").is_some()
    });
    open_file(&mut ui, "model-prompt-add", PROMPT);
    pick_model(&mut ui, "large");
    retype(&mut ui, "model-prompt-file-text", "Be brief.");
    let large = file("fake", "large", "append", "Be brief.");
    let save = "model-prompt-file-save";
    lose(&mut ui, PROMPT, save, Answers::GlobalFileWrites, |fake| {
        fake.edit_model_prompt_file("fake_large.md", Some(large.as_bytes()));
    });
    // Typed whole, as the machine that lists the models is away.
    pick_model(&mut ui, "fake/small");
    back(&mut ui);
    said(
        &mut ui,
        PROMPT,
        "Already saved as the prompt for fake/large",
    );
    ui.click(save);
    wait_gone(&mut ui, PROMPT);
    assert_eq!(ui.fake().model_prompt_file("fake_large.md"), Some(large));
    assert_eq!(
        ui.fake().model_prompt_file("fake_small.md"),
        Some(file("fake", "small", "append", "Be brief."))
    );
}
