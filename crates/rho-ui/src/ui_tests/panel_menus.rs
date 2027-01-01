//! The menus of the files in the right panel: a row of the tree in Files,
//! and a file's header in Changes.

use std::path::{Path, PathBuf};

use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{px, MouseButton};
use rho_ui_core::{
    fake_daemon::{FakeDaemon, Script},
    platform,
};

use super::{
    agents_tab::tab_to, click_menu_item, is_visible, keep, shots, Harness, LaunchDir, Machines,
};
use crate::local::test::git;

/// A session in `app`, a folder of a repository with changes in it and
/// beside it.
fn open(name: &'static str) -> (tempfile::TempDir, PathBuf, Harness) {
    let dir = tempfile::tempdir().unwrap();
    let repo = platform::canonicalize(dir.path()).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(repo.join("app/src")).unwrap();
    for file in ["app/src/main.rs", "app/notes.txt", "guide.md"] {
        std::fs::write(repo.join(file), "before\n").unwrap();
    }
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "x"]);
    for file in ["app/notes.txt", "guide.md"] {
        std::fs::write(repo.join(file), "after\n").unwrap();
    }
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        name,
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(repo.join("app"))),
            ..Machines::default()
        },
    );
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the session", |_| true);
    ui.toggle_panel_key();
    (dir, repo, ui)
}

fn right_click(ui: &mut Harness, id: &'static str) {
    let at = ui.bounds_of(id).center();
    ui.act(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Right, cx);
        window.pointer_up(at, MouseButton::Right, cx);
    });
}

fn copied(ui: &mut Harness) -> Option<String> {
    ui.cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn slashed(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

/// A file in the tree skips opening in Files, by a right click or
/// Shift+F10; a folder offers nothing. Shift+F10 brings back a
/// highlighted file scrolled out of view, and opens its menu there.
#[test]
fn a_file_in_the_tree_has_its_links_menu() {
    let (_dir, repo, mut ui) = open("files-menu");
    ui.click("open-surface-files");
    ui.wait_until("the files", |window, _, _| {
        is_visible(window, "files-entry-notes.txt")
    });
    right_click(&mut ui, "files-entry-src");
    ui.frame();
    ui.act(|window, _| {
        let items = window.find_all_by_role(gpui_kit::Role::MenuItem);
        assert!(items.is_empty(), "a folder has no menu");
    });
    right_click(&mut ui, "files-entry-notes.txt");
    ui.wait_until("the menu", |window, _, _| {
        !window.find_all_by_role(gpui_kit::Role::MenuItem).is_empty()
    });
    shots(&mut ui, "menu");
    ui.act(|window, _| {
        let items = window.find_all_by_role(gpui_kit::Role::MenuItem);
        assert!(!items
            .iter()
            .any(|item| item.label() == Some("Open in Files panel")));
    });
    click_menu_item(&mut ui, "Copy path");
    assert_eq!(copied(&mut ui), Some(slashed(&repo.join("app/notes.txt"))));

    // The tree's highlight starts at its first row, the folder.
    tab_to(&mut ui, "files-tree");
    ui.act(|window, cx| window.press("shift-f10", cx));
    ui.frame();
    ui.act(|window, cx| {
        let items = window.find_all_by_role(gpui_kit::Role::MenuItem);
        assert!(items.is_empty(), "a folder has no menu");
        window.press("down", cx);
    });
    ui.act(|window, cx| window.press("shift-f10", cx));
    click_menu_item(&mut ui, "Copy relative path");
    assert_eq!(copied(&mut ui).as_deref(), Some("notes.txt"));

    for ix in 0..60 {
        std::fs::write(repo.join(format!("app/z{ix}.txt")), "").unwrap();
    }
    ui.click("files-refresh");
    ui.wait_until("the new files", |window, _, _| {
        is_visible(window, "files-entry-z0.txt")
    });
    let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-900.)));
    ui.act(|window, cx| window.scroll("files-tree", down, cx));
    ui.wait_until("notes.txt scrolled away", |window, _, _| {
        !is_visible(window, "files-entry-notes.txt")
    });
    ui.act(|window, cx| window.press("shift-f10", cx));
    // The frame that draws the row, and the one after.
    for _ in 0..2 {
        ui.act(|window, cx| {
            window.simulate_next_frame(cx);
        });
    }
    ui.wait_until("its menu, at its row", |window, _, _| {
        is_visible(window, "files-entry-notes.txt")
            && !window.find_all_by_role(gpui_kit::Role::MenuItem).is_empty()
    });
    ui.act(|window, _| {
        let row = window.find("files-entry-notes.txt").bounds();
        let item = window.find_all_by_role(gpui_kit::Role::MenuItem)[0].bounds();
        assert!(item.top() >= row.top() && item.top() < row.bottom() + px(24.));
    });
    click_menu_item(&mut ui, "Copy relative path");
    assert_eq!(copied(&mut ui).as_deref(), Some("notes.txt"));
}

/// A changed file's header offers the same. Git names the file from the
/// repository's top, which the session's folder is under: the menu's
/// paths are still the file's, in the folder and beside it.
#[test]
fn a_changed_files_header_has_its_links_menu() {
    let (_dir, repo, mut ui) = open("changes-menu");
    ui.click("open-surface-diff");
    ui.wait_until("the changes", |window, _, _| {
        is_visible(window, "diff-file-guide.md")
    });
    right_click(&mut ui, "diff-file-guide.md");
    click_menu_item(&mut ui, "Copy path");
    assert_eq!(copied(&mut ui), Some(slashed(&repo.join("guide.md"))));

    tab_to(&mut ui, "diff-file-app/notes.txt");
    shots(&mut ui, "focused");
    ui.act(|window, cx| window.press("shift-f10", cx));
    ui.wait_until("the menu", |window, _, _| {
        !window.find_all_by_role(gpui_kit::Role::MenuItem).is_empty()
    });
    shots(&mut ui, "menu");
    click_menu_item(&mut ui, "Open in Files panel");
    ui.wait_until("the file in Files", |_, cx, app| {
        app.open_file(cx) == Some(("notes.txt".to_owned(), "after\n".to_owned()))
    });
}
