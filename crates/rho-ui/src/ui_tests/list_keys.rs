//! The right panel's lists from the keyboard: each is one Tab stop, and the
//! arrows move a highlight through its rows.

use super::agents_tab::tab_to;
use super::sidebar_keys::{highlighted, press};
use super::*;
use crate::local::test::git;

/// A lead's agents, more than fit: the arrows scroll to each, Space opens
/// the finished ones under their header and Enter an agent. One Tab leaves
/// the list, and Escape goes to the prompt.
#[test]
fn a_leads_agents_open_from_the_keyboard() {
    let (mut ui, _home) = start_lead("agents-keys");
    let fake = ui.fake();
    for ix in 0..30 {
        let title = format!("Port module {ix}");
        fake.start_session("new-2", &format!("w{ix}"), &title, Started::Working);
    }
    fake.start_session("new-2", "docs", "Publish docs", Started::Idle);
    fake.set_mark("docs", &NewSessionMark::Done);
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the lead's turn", |session| {
        session.state() == &RunState::Idle
    });
    ui.toggle_panel_key();
    ui.wait_until("the finished part, under what fits", |window, _, _| {
        window.try_find("agents-finished").is_some()
    });

    tab_to(&mut ui, "agents");
    let first = highlighted(&mut ui).expect("the first row");
    press(&mut ui, "down");
    assert_ne!(highlighted(&mut ui).as_ref(), Some(&first));
    press(&mut ui, "up");
    assert_eq!(highlighted(&mut ui).as_ref(), Some(&first));
    shots(&mut ui, "first");
    press(&mut ui, "tab");
    assert_eq!(highlighted(&mut ui), None, "one Tab leaves the list");
    press(&mut ui, "shift-tab");
    for _ in 0..30 {
        press(&mut ui, "down");
    }
    assert_eq!(
        highlighted(&mut ui).as_deref(),
        Some("agents-row-finished"),
        "the last row"
    );
    ui.act(|window, _| {
        let row = window.find("agents-finished").bounds();
        let panel = window.find("right-panel").bounds();
        assert!(row.bottom() <= panel.bottom(), "scrolled to: {row:?}");
    });
    press(&mut ui, "space");
    press(&mut ui, "down");
    ui.frame();
    let docs = "agents-row-local-docs";
    assert_eq!(highlighted(&mut ui).as_deref(), Some(docs));
    ui.act(|window, _| assert!(is_visible(window, "agents-item-local-docs")));
    ui.shot("finished");

    press(&mut ui, "escape");
    assert_eq!(highlighted(&mut ui), None, "Escape leaves the list");
    ui.act(|window, cx| window.input("hello", cx));
    assert_eq!(ui.composer_text(), "hello");
    tab_to(&mut ui, "agents");
    assert_eq!(highlighted(&mut ui).as_deref(), Some(docs));
    press(&mut ui, "enter");
    ui.wait_for_session("the agent", |session| session.id().as_str() == "docs");
}

/// Files, of a session in a repository that has `files`.
fn open_files(name: &'static str, files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf, Harness) {
    let dir = tempfile::tempdir().unwrap();
    let repo = rho_ui_core::platform::canonicalize(dir.path()).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    for (file, text) in files {
        let file = repo.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        name,
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(repo.clone())),
            ..Machines::default()
        },
    );
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the session", |_| true);
    ui.toggle_panel_key();
    ui.click("open-surface-files");
    ui.wait_until("the folder's files", |window, _, _| {
        is_visible(window, "files-entry-src")
    });
    (dir, repo, ui)
}

/// What is typed in Files finds files by name, but for those git ignores,
/// while the arrows, Enter and the menu key work from the field. Escape
/// brings the tree back, at the file opened, and then leaves.
#[test]
fn a_file_is_found_by_its_name() {
    let (_dir, _repo, mut ui) = open_files(
        "files-find",
        &[
            (".gitignore", "target/\n"),
            ("src/card/control.rs", "fn control() {}\n"),
            ("src/lead_card.rs", "fn lead() {}\n"),
            ("src/main.rs", "fn main() {}\n"),
            ("target/card.rs", "fn built() {}\n"),
        ],
    );
    tab_to(&mut ui, "files-tree");
    press(&mut ui, "secondary-f");
    // From the field too, where the shortcut is Kit's own action.
    press(&mut ui, "secondary-f");
    ui.act(|window, cx| window.input("card", cx));
    ui.frame();
    ui.act(|window, _| {
        assert!(!is_visible(window, "files-tree"));
        assert!(window.try_find("files-found-src/main.rs").is_none());
        assert!(window.try_find("files-found-target/card.rs").is_none());
    });
    let (lead, control) = ("src/lead_card.rs", "src/card/control.rs");
    let row = |path: &str| Some(format!("files-found-{path}"));
    assert_eq!(highlighted(&mut ui), row(lead));
    shots(&mut ui, "found");
    press(&mut ui, "down");
    assert_eq!(highlighted(&mut ui), row(control));
    press(&mut ui, "shift-f10");
    ui.wait_until("the row's menu", |window, _, _| {
        !window.find_all_by_role(gpui_kit::Role::MenuItem).is_empty()
    });
    press(&mut ui, "escape");
    press(&mut ui, "enter");
    ui.wait_until("the file's text", |_, cx, app| {
        app.open_file(cx).is_some_and(|(path, _)| path == control)
    });

    press(&mut ui, "escape");
    ui.frame();
    ui.act(|window, _| {
        assert!(is_visible(window, "files-entry-src/main.rs"));
    });
    ui.act(|window, cx| window.input("main", cx));
    ui.frame();
    assert_eq!(
        highlighted(&mut ui),
        row("src/main.rs"),
        "still in the field"
    );
    press(&mut ui, "escape");
    press(&mut ui, "escape");
    ui.act(|window, cx| window.input("hello", cx));
    assert_eq!(ui.composer_text(), "hello");
    tab_to(&mut ui, "files-tree");
    assert_eq!(
        highlighted(&mut ui),
        Some(format!("files-entry-{control}")),
        "the tree is at the file opened"
    );
}

/// The tree in Files opens folders and files from the keyboard, goes on
/// from a row the user clicked, and keeps its row as a turn adds a file
/// above it, or its place as the file goes. Escape leaves it.
#[test]
fn files_open_from_the_keyboard() {
    let (_dir, repo, mut ui) = open_files(
        "files-keys",
        &[
            ("src/main.rs", "fn main() {}\n"),
            ("notes.txt", "notes\n"),
            ("todo.txt", "todo\n"),
        ],
    );
    let main = "files-entry-src/main.rs";

    tab_to(&mut ui, "files-tree");
    assert_eq!(highlighted(&mut ui).as_deref(), Some("files-entry-src"));
    for (key, open) in [
        ("enter", true),
        ("space", false),
        ("right", true),
        ("left", false),
        ("right", true),
    ] {
        press(&mut ui, key);
        ui.act(|window, _| assert_eq!(is_visible(window, main), open, "{key}"));
    }
    press(&mut ui, "down");
    assert_eq!(highlighted(&mut ui).as_deref(), Some(main));
    press(&mut ui, "enter");
    ui.wait_until("the file's text", |_, cx, app| {
        app.open_file(cx) == Some(("src/main.rs".to_owned(), "fn main() {}\n".to_owned()))
    });
    shots(&mut ui, "opened");

    ui.click("files-entry-notes.txt");
    press(&mut ui, "down");
    press(&mut ui, "enter");
    ui.wait_until("the file after the clicked one", |_, cx, app| {
        app.open_file(cx)
            .is_some_and(|(path, _)| path == "todo.txt")
    });
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    press(&mut ui, "escape");
    ui.send("background");
    ui.wait_until("the new file", |window, _, _| {
        is_visible(window, "files-entry-a.txt")
    });
    tab_to(&mut ui, "files-tree");
    assert_eq!(
        highlighted(&mut ui).as_deref(),
        Some("files-entry-todo.txt")
    );

    std::fs::remove_file(repo.join("todo.txt")).unwrap();
    ui.click("files-refresh");
    ui.wait_until("the file gone", |window, _, _| {
        !is_visible(window, "files-entry-todo.txt")
    });
    ui.frame();
    assert_eq!(
        highlighted(&mut ui).as_deref(),
        Some("files-entry-notes.txt"),
        "the last row, in its place"
    );

    // Over a narrow page, Escape shuts the panel too.
    scale_window(&mut ui, 100, (390., 844.));
    ui.toggle_panel_key();
    tab_to(&mut ui, "files-tree");
    press(&mut ui, "escape");
    ui.settle();
    ui.act(|window, cx| {
        assert!(!is_visible(window, "right-panel"));
        window.input("hello", cx);
    });
    assert_eq!(ui.composer_text(), "hello");
}
