//! Settings → Skills: the skills a machine's sessions find
//! (`fake_daemon/skills.rs`), and what the page changes of the user's own.

use rho_ui_core::{
    fake_daemon::{SkillMethods, SkillPlace},
    SkillFolder,
};

use super::configured::{retype, reveal, scroll_page, wait_gone, End};
use super::narrow_window::is_in_settings;
use super::prompts::{editable, narrow, open_file, save_fails};
use super::*;

const SKILL: &str = "skill-file";
const TEXT: &str = "skill-file-text";
const AGENTS: SkillFolder = SkillFolder::Agents;

/// Opens Settings → Skills, against `script`, with project /w/a to pick.
pub(super) fn open_skills(name: &'static str, script: Script) -> Harness {
    let daemon = FakeDaemon::start(script);
    let projects = Projects::of(["/w/a"]);
    let mut ui = Harness::open(name, daemon.target(), Some(daemon), projects);
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.smooth_scroll = SmoothScroll::Off;
        settings.apply(cx);
    });
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Skills");
    ui
}

/// The `SKILL.md` of the user's shared skill `name`.
pub(super) fn skill_md(ui: &Harness, name: &str) -> Option<String> {
    let bytes = ui.fake().skill_files(AGENTS, name)?.remove("SKILL.md")?;
    Some(String::from_utf8(bytes).expect("UTF-8"))
}

/// Waits for a dialog's `said` to start as `start`.
fn says(ui: &mut Harness, said: &'static str, start: &'static str) {
    ui.wait_until(start, |window, _, _| {
        label_of(window, said).is_some_and(|it| it.starts_with(start))
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
}

/// Clicks Delete… in the menu of the row `ids`, and waits for the question.
fn ask_to_delete(ui: &mut Harness, menu: &'static str) {
    reveal(ui, menu);
    ui.click(menu);
    click_menu_item(ui, "Delete…");
    ui.wait_until("the question", |window, _, _| {
        is_visible(window, "confirm-ok")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
}

/// Waits for the notice `title` of a delete that failed, saves it as `step`,
/// and closes it, since it lies over the rows until then.
fn told(ui: &mut Harness, title: &str, step: &str) {
    ui.wait_until(title, |window, _, _| {
        labels(window).iter().any(|label| label == title)
    });
    ui.settle();
    ui.shot(step);
    ui.act(gpui_kit::component::WindowExt::clear_notifications);
    ui.settle();
}

/// Each skill says whether a session in the project uses it, and only the
/// user's own can be changed: the rest, and one that is a link, are viewed.
#[test]
fn skills_say_which_a_session_uses() {
    let mut ui = open_skills("skills", Script::default());
    ui.wait_until("the skills", |window, _, _| is_visible(window, "skill-add"));
    ui.click("configured-project");
    ui.act(|window, cx| window.input("/w/a", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    let deploy = "skill/project//w/a/.agents/skills/deploy/open";
    // The page draws only the rows near those in sight.
    reveal(&mut ui, "skill/agents/team-style/open");
    ui.wait_until("the project's skill", |window, _, _| {
        window.try_find(deploy).is_some()
    });
    for (ids, edited, deleted, status) in [
        ("skill/rho/release-notes", true, true, None),
        ("skill/agents/pdf-tools", true, true, None),
        ("skill/agents/release-notes", true, true, Some("Overridden")),
        ("skill/agents/team-style", false, true, None),
        (
            "skill/project//w/a/.agents/skills/deploy",
            false,
            false,
            None,
        ),
        (
            "skill/plugin/User/rho-pstack/architect/architect",
            false,
            false,
            None,
        ),
        ("skill/built-in/rho-config", false, false, None),
        ("skill/agents/My Skill", false, true, Some("Skipped")),
        ("skill/agents/draft-email", true, true, Some("Skipped")),
    ] {
        let part = |part: &str| SharedString::from(format!("{ids}/{part}"));
        reveal(&mut ui, &part("open"));
        ui.act(|window, _| {
            let opens = label_of(window, part("open")).expect("a labelled button");
            let marked = label_of(window, part("status"));
            assert_eq!(
                (
                    opens.starts_with("Edit…"),
                    window.try_find(part("menu")).is_some(),
                    marked.as_deref().and_then(|it| it.rsplit(": ").next()),
                ),
                (edited, deleted, status),
                "{ids}"
            );
        });
    }
    scroll_page(&mut ui, End::Top);
    shots(&mut ui, "page");
    reveal(&mut ui, "skill/agents/unfinished/open");
    ui.shot("page-end");
    scale_window(&mut ui, 100, (1200., 1700.));
    shots(&mut ui, "whole");
    scale_window(&mut ui, 100, (360., 740.));
    shots(&mut ui, "phone");
    for id in ["skill-add", "skill/agents/release-notes/menu", deploy] {
        reveal(&mut ui, id);
        ui.act(|window, _| assert!(is_in_settings(window, id), "{id} leaves the dialog"));
    }
    ui.shot("phone-end");
    scale_window(&mut ui, 100, (1200., 800.));
}

/// A skill's other files open read-only, over its own dialog, or say why
/// they can't be shown; so does a skill with no `SKILL.md`.
#[test]
fn a_skills_other_files_are_only_read() {
    let mut ui = open_skills("skills-files", Script::default());
    open_file(&mut ui, "skill/agents/pdf-tools/open", SKILL);
    shots(&mut ui, "edit");
    narrow(&mut ui, "edit-phone", SKILL, &["cancel", "save"]);
    ui.click("skill-other/scripts/split.py");
    ui.wait_until("the file", |window, _, _| {
        is_visible(window, "skill-other-text") && window.try_find("skill-other-said").is_none()
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
    ui.shot("other");
    ui.act(|window, _| assert!(window.try_find("skill-other-save").is_none()));
    ui.act(|window, cx| window.press("escape", cx));
    wait_gone(&mut ui, "skill-other");

    ui.click("skill-other/assets/icon.bin");
    says(&mut ui, "skill-other-said", "Not read: It isn't text.");
    ui.shot("binary");
    ui.act(|window, cx| window.press("escape", cx));
    wait_gone(&mut ui, "skill-other");
    ui.click("skill-file-cancel");
    wait_gone(&mut ui, SKILL);

    reveal(&mut ui, "skill/agents/unfinished/open");
    ui.click("skill/agents/unfinished/open");
    says(&mut ui, "skill-file-said", "Not read: ");
    ui.shot("no-text");
    ui.act(|window, _| assert!(window.try_find("skill-file-save").is_none()));
}

/// A skill is deleted only as the user was told it is: a file added after
/// they were asked keeps it all, and asking again counts that file too. One
/// a link leads into goes after the link, which goes alone.
#[test]
fn a_skill_is_deleted_only_as_it_was_shown() {
    const MENU: &str = "skill/agents/pdf-tools/menu";
    let mut ui = open_skills("skills-delete", Script::default());
    // Added since the page read it: the question counts it.
    ui.fake()
        .edit_skill_file(AGENTS, "pdf-tools", "more.md", Some(b"More."));
    ask_to_delete(&mut ui, MENU);
    shots(&mut ui, "folder");
    assert!(skill_md(&ui, "pdf-tools").is_some(), "asks first");
    ui.fake()
        .edit_skill_file(AGENTS, "pdf-tools", "mine.md", Some(b"Mine."));
    ui.click("confirm-ok");
    told(&mut ui, "Couldn't delete pdf-tools", "refused");
    let files = ui.fake().skill_files(AGENTS, "pdf-tools").expect("kept");
    assert_eq!(files.len(), 6, "every file is kept");

    // A link into it may be the one in use, so rho wants that deleted first.
    ui.fake().link_skill(SkillFolder::Rho, AGENTS, "pdf-tools");
    ask_to_delete(&mut ui, MENU);
    ui.click("confirm-ok");
    told(&mut ui, "Couldn't delete pdf-tools", "linked-into");
    assert!(ui.fake().skill_files(AGENTS, "pdf-tools").is_some());
    ask_to_delete(&mut ui, "skill/rho/pdf-tools/menu");
    ui.click("confirm-ok");
    ui.wait_until("the link's row gone", |window, _, _| {
        window.try_find("skill/rho/pdf-tools/details").is_none()
    });
    assert!(ui.fake().skill_files(AGENTS, "pdf-tools").is_some());
    ask_to_delete(&mut ui, MENU);
    ui.click("confirm-ok");
    ui.wait_until("its row gone", |window, _, _| {
        window.try_find("skill/agents/pdf-tools/details").is_none()
    });
    assert!(ui.fake().skill_files(AGENTS, "pdf-tools").is_none());

    ask_to_delete(&mut ui, "skill/agents/team-style/menu");
    shots(&mut ui, "link");
    ui.click("confirm-ok");
    ui.wait_until("its row gone", |window, _, _| {
        window.try_find("skill/agents/team-style/details").is_none()
    });
    assert!(ui.fake().skill_files(AGENTS, "team-style").is_none());

    // Deleted in part, it has no row left to say so in.
    ui.fake().stop_next_skill_delete_halfway();
    ask_to_delete(&mut ui, "skill/agents/release-notes/menu");
    ui.click("confirm-ok");
    told(&mut ui, "Couldn't delete release-notes", "halfway");
}

/// The question claims no more than the machine says of the folder: a link to
/// a folder is told from a real one whose `SKILL.md` is a link, which Rho
/// refuses to delete where it can't list it whole, and so isn't asked about.
#[test]
fn a_skills_delete_says_only_what_is_known_of_its_folder() {
    const MENU: &str = "skill/agents/pdf-tools/menu";
    let asked = |ui: &mut Harness| {
        let labels = ui
            .cx
            .update_window(ui.window, |_, window, _| labels(window).join("\n"))
            .expect("window is open");
        ["only the link", "can't tell", "deletes the folder"]
            .into_iter()
            .find(|part| labels.contains(part))
            .unwrap_or_else(|| panic!("no question in {labels}"))
    };
    let mut ui = open_skills("skills-delete-known", Script::default());
    ask_to_delete(&mut ui, "skill/agents/team-style/menu");
    assert_eq!(asked(&mut ui), "only the link");
    ui.click("confirm-cancel");
    ui.settle();

    // Its target is named as a folder might be.
    let target = PathBuf::from("/home/me/dotfiles/pdf-tools");
    let unlistable = [None, Some(target.clone())].map(SkillPlace::Unlistable);
    for (step, place) in ["unlistable", "unlistable-linked"]
        .into_iter()
        .zip(unlistable)
    {
        ui.fake().place_skill(AGENTS, "pdf-tools", place);
        reveal(&mut ui, MENU);
        ui.click(MENU);
        click_menu_item(&mut ui, "Delete…");
        told(&mut ui, "Couldn't delete pdf-tools", step);
        ui.act(|window, _| assert!(!is_visible(window, "confirm-ok"), "isn't asked"));
    }

    let broken = SkillPlace::BrokenLink(target);
    ui.fake().place_skill(AGENTS, "pdf-tools", broken);
    ask_to_delete(&mut ui, MENU);
    shots(&mut ui, "unknown");
    assert_eq!(asked(&mut ui), "can't tell");
    ui.click("confirm-cancel");
    ui.settle();
    assert!(ui.fake().skill_files(AGENTS, "pdf-tools").is_some());
}

/// A delete whose answer is lost, as Rho restarts, may have landed, as this
/// one did, so its notice claims neither; the list says once it's back.
#[test]
fn a_delete_cut_off_claims_nothing() {
    let mut ui = open_skills("skills-cut-off", Script::default());
    ask_to_delete(&mut ui, "skill/agents/pdf-tools/menu");
    ui.fake().hold(Answers::SkillDeletes);
    ui.click("confirm-ok");
    ui.wait_for_daemon("the delete asked", |fake| {
        fake.waiting(Answers::SkillDeletes) == 1
    });
    let hellos = ui.fake().hellos();
    ui.fake().restart();
    let title = "Rho didn't say whether it deleted pdf-tools";
    told(&mut ui, title, "said");
    ui.wait_for_daemon("the app back", |fake| fake.hellos() > hellos);
    connected(&mut ui, &MachineId::local());
    ui.wait_until("the list without it", |window, _, _| {
        is_visible(window, "skill-add")
            && window.try_find("skill/agents/pdf-tools/details").is_none()
    });
}

/// A skill changed under its dialog keeps both texts until the user picks;
/// one deleted meanwhile is saved as a new one, with what they typed.
#[test]
fn a_skill_changed_under_its_dialog_keeps_what_was_typed() {
    const OPEN: &str = "skill/agents/pdf-tools/open";
    let text = |body: &str| format!("---\nname: pdf-tools\ndescription: Mine.\n---\n\n{body}\n");
    let mut ui = open_skills("skills-conflict", Script::default());
    open_file(&mut ui, OPEN, SKILL);
    // Refused by rho, which gives its reason.
    retype(&mut ui, TEXT, "No frontmatter.");
    save_fails(&mut ui, SKILL);
    ui.shot("refused");
    retype(&mut ui, TEXT, &text("mine"));
    let theirs = text("theirs");
    ui.fake()
        .edit_skill_file(AGENTS, "pdf-tools", "SKILL.md", Some(theirs.as_bytes()));
    save_fails(&mut ui, SKILL);
    shots(&mut ui, "changed");
    assert_eq!(skill_md(&ui, "pdf-tools"), Some(theirs));
    ui.click("skill-file-overwrite");
    wait_gone(&mut ui, SKILL);
    assert_eq!(skill_md(&ui, "pdf-tools"), Some(text("mine")));

    open_file(&mut ui, OPEN, SKILL);
    retype(&mut ui, TEXT, &text("mine still"));
    ui.fake().remove_skill(AGENTS, "pdf-tools");
    save_fails(&mut ui, SKILL);
    ui.shot("gone");
    ui.click("skill-file-overwrite");
    wait_gone(&mut ui, SKILL);
    assert_eq!(skill_md(&ui, "pdf-tools"), Some(text("mine still")));
}

/// A new skill needs a name no other has, starts from text rho takes, and
/// goes where its text says, so a name taken meanwhile costs no typing.
#[test]
fn a_skill_is_added_under_a_free_name() {
    let mut ui = open_skills("skills-add", Script::default());
    ui.wait_until("the skills", |window, _, _| is_visible(window, "skill-add"));
    ui.click("skill-add");
    ui.wait_until("the name", |window, _, _| is_visible(window, "skill-name"));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
    ui.shot("name");
    for name in ["", "Two Words", "a--b", "release-notes", "rho-config"] {
        retype(&mut ui, "skill-name", name);
        ui.act(|window, cx| window.press("enter", cx));
        // Past the frame in which Kit would close the dialog on Enter.
        ui.settle();
        ui.act(|window, _| assert!(is_visible(window, "skill-name-line"), "{name:?}"));
    }
    shots(&mut ui, "name-taken");
    retype(&mut ui, "skill-name", "changelog");
    ui.act(|window, cx| window.press("enter", cx));
    editable(&mut ui, SKILL);
    shots(&mut ui, "text");
    let text = |name: &str| format!("---\nname: {name}\ndescription: Mine.\n---\n\nWrite it.\n");
    // Rho would take it, and no session would load it.
    retype(&mut ui, TEXT, &text("rho-config"));
    save_fails(&mut ui, SKILL);
    // As when another skill took the name since.
    retype(&mut ui, TEXT, &text("pdf-tools"));
    save_fails(&mut ui, SKILL);
    ui.shot("taken");
    retype(&mut ui, TEXT, &text("news"));
    ui.click("skill-file-save");
    wait_gone(&mut ui, SKILL);
    assert_eq!(skill_md(&ui, "news"), Some(text("news")));
    assert_eq!(skill_md(&ui, "changelog"), None);
    ui.wait_until("its row", |window, _, _| {
        window.try_find("skill/agents/news/open").is_some()
    });
}

/// A rho from before the page's methods says so in one quiet line.
#[test]
fn an_older_rho_is_too_old_for_skills() {
    let script = Script {
        skills: SkillMethods::Missing,
        ..Script::default()
    };
    let mut ui = open_skills("skills-old", script);
    ui.wait_until("the too-old line", |window, _, _| {
        is_visible(window, "configured-too-old")
    });
    ui.shot("rho");
}

/// Searching Settings for what the page shows lists it.
#[test]
fn a_search_finds_the_skills_page() {
    let mut ui = open_skills("skills-search", Script::default());
    ui.wait_until("the page", |window, _, _| is_visible(window, "skill-add"));
    for words in ["skill", "SKILL.md", "agents"] {
        ui.act(|window, cx| window.press("secondary-f", cx));
        ui.act(|window, cx| window.press(key("ctrl-a", "cmd-a"), cx));
        ui.act(|window, cx| window.input(words, cx));
        ui.settle();
        // Panics when the page isn't listed.
        open_settings_page(&mut ui, "Skills");
    }
}
