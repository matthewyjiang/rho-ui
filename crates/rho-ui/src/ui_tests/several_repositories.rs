//! Changes in a session whose folder is in no repository and holds several
//! (`right_panel/diff.rs`).

use std::path::{Path, PathBuf};

use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{point, px, InputEvent as _, MouseButton, ScrollDelta, ScrollEvent};
use rho_ui_core::{
    fake_daemon::{FakeDaemon, Script},
    platform,
};

use super::{
    changed_files::settle, click_menu_item, is_visible, keep, Harness, LaunchDir, Machines,
};
use crate::local::test::git;

/// Lines of `src/main.rs` in repository `name`, long enough to scroll.
fn source(name: &str) -> String {
    (1..=120)
        .map(|n| format!("fn {name}_{n}() {{}}\n"))
        .collect::<Vec<_>>()
        .concat()
}

/// `folder/name`, a repository with a clean `src/main.rs`.
fn repository(folder: &Path, name: &str) -> PathBuf {
    let repo = folder.join(name);
    std::fs::create_dir_all(repo.join("src")).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("src/main.rs"), "fn main() {}\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "x"]);
    repo
}

/// A session in `folder`, with Changes open.
fn open(name: &'static str, folder: &Path) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        name,
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(folder.to_owned())),
            ..Machines::default()
        },
    );
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the session", |_| true);
    ui.toggle_panel_key();
    ui.click("open-surface-diff");
    ui
}

fn shows(ui: &mut Harness, what: &str, want: &[&str]) {
    ui.wait_until(what, |_, cx, app| {
        app.diff_paths(cx).is_some_and(|paths| paths == want)
    });
    ui.settle();
}

/// What Changes draws at its top, and the files and headings folded.
fn place(ui: &mut Harness) -> (Option<String>, Vec<String>) {
    let app = ui.app.clone();
    let place = ui.cx.update(|cx| app.read(cx).diff_place(cx));
    place.expect("Changes is open")
}

/// Clicks the chevron of the header `id`.
fn fold(ui: &mut Harness, id: &'static str) {
    let header = ui.bounds_of(id);
    ui.act(|window, cx| {
        let folds = window.find_all("collapse-file");
        let folds = folds.iter().map(|fold| fold.bounds().center());
        let fold = folds.min_by_key(|at| (at.y - header.center().y).abs());
        let panel = window.find("right-panel").bounds().origin;
        window.click_at("right-panel", fold.unwrap() - panel, cx);
    });
    ui.settle();
}

fn wheel(ui: &mut Harness, down: f32) {
    let position = ui.bounds_of("right-panel").center();
    ui.act(|window, cx| {
        window.pointer_move(position, None, cx);
        let turn = ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-down))),
            ..ScrollEvent::default()
        };
        window.dispatch_event(turn.to_platform_input(), cx);
    });
    ui.settle();
}

/// Same-named files of two repositories stay apart: each folds by itself,
/// has its own path to copy, and keeps its reader's place as the other
/// grows. A repository without changes isn't listed. Folding one puts its
/// files away, and opening it brings them back as they were.
#[test]
fn same_named_files_of_two_repositories_stay_apart() {
    let dir = tempfile::tempdir().unwrap();
    let folder = platform::canonicalize(dir.path()).unwrap();
    let app = repository(&folder, "app");
    repository(&folder, "clean");
    let tools = repository(&folder, "libs/tools");
    std::fs::write(app.join("src/main.rs"), source("app")).unwrap();
    std::fs::write(tools.join("src/main.rs"), source("tools")).unwrap();
    let mut ui = open("several-repositories", &folder);
    let both = ["app//src/main.rs", "libs/tools//src/main.rs"];
    shows(&mut ui, "both files", &both);

    fold(&mut ui, "diff-file-app//src/main.rs");
    assert_eq!(place(&mut ui).1, ["app//src/main.rs"]);
    let at = ui.bounds_of("diff-file-libs/tools//src/main.rs").center();
    ui.act(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Right, cx);
        window.pointer_up(at, MouseButton::Right, cx);
    });
    click_menu_item(&mut ui, "Copy path");
    let copied = ui.cx.update(|cx| cx.read_from_clipboard());
    let path = tools.join("src/main.rs").display().to_string();
    assert_eq!(
        copied.and_then(|item| item.text()),
        Some(path.replace('\\', "/"))
    );

    fold(&mut ui, "diff-group-app");
    ui.act(|window, _| {
        assert!(!is_visible(window, "diff-file-app//src/main.rs"));
        assert!(is_visible(window, "diff-file-libs/tools//src/main.rs"));
        assert!(!is_visible(window, "diff-pinned-group"));
    });
    fold(&mut ui, "diff-group-app");
    assert_eq!(place(&mut ui).1, ["app//src/main.rs"]);

    // The list goes to a file of a folded repository, which opens both.
    fold(&mut ui, "diff-group-app");
    wheel(&mut ui, 900.);
    ui.click("changed-file-app//src/main.rs");
    settle(&mut ui);
    let opened = (Some("app//src/main.rs".to_owned()), Vec::new());
    assert_eq!(place(&mut ui), opened);
    fold(&mut ui, "diff-file-app//src/main.rs");

    // Deep in the second, whose heading is out of view: its pinned header
    // says whose it is.
    wheel(&mut ui, 900.);
    let (line, folds) = place(&mut ui);
    let line = line.expect("scrolled");
    assert!(line.starts_with("fn tools_"), "in the second: {line}");
    ui.act(|window, _| {
        assert!(is_visible(window, "diff-pinned-group"));
        assert!(!is_visible(window, "diff-group-libs/tools"));
    });
    std::fs::write(app.join("src/new.rs"), source("new")).unwrap();
    ui.send("background");
    let more = [
        "app//src/main.rs",
        "app//src/new.rs",
        "libs/tools//src/main.rs",
    ];
    shows(&mut ui, "the file the turn added", &more);
    assert_eq!(place(&mut ui), (Some(line), folds));
}

/// A repository git can't read says why under its heading, over the changes
/// it last had, as does one git won't open, while the others show theirs.
/// With none that can be read, the read failed. Past 8 MiB the diff stops, in
/// the repository it is reached in, after the whole files that fit.
#[test]
fn a_repository_that_cant_be_read_leaves_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let folder = platform::canonicalize(dir.path()).unwrap();
    let repos = ["app", "site", "tools"].map(|name| repository(&folder, name));
    for repo in &repos {
        std::fs::write(repo.join("src/main.rs"), "fn changed() {}\n").unwrap();
    }
    let index = repos[1].join(".git/index");
    let good = std::fs::read(&index).unwrap();
    std::fs::write(&index, "garbage").unwrap();
    std::fs::create_dir_all(folder.join("broken/.git")).unwrap();
    let mut ui = open("several-repositories-failed", &folder);
    let others = ["app//src/main.rs", "tools//src/main.rs"];
    shows(&mut ui, "the others", &others);
    ui.act(|window, _| {
        assert!(is_visible(window, "diff-note-site"));
        assert!(is_visible(window, "diff-note-broken"));
    });

    std::fs::write(&index, good).unwrap();
    std::fs::write(repos[1].join("a.txt"), "a line of text\n".repeat(300_000)).unwrap();
    std::fs::write(repos[1].join("b.txt"), "a line of text\n".repeat(300_000)).unwrap();
    ui.click("diff-refresh");
    let first = ["app//src/main.rs", "site//a.txt", "site//src/main.rs"];
    shows(&mut ui, "the files that fit", &first);
    ui.act(|window, _| assert!(!is_visible(window, "diff-note-site")));

    std::fs::write(&index, "garbage").unwrap();
    ui.click("diff-refresh");
    ui.wait_until("why it can't be read", |window, _, _| {
        is_visible(window, "diff-note-site")
    });
    shows(
        &mut ui,
        "its last changes, and the one after",
        &[
            "app//src/main.rs",
            "site//a.txt",
            "site//src/main.rs",
            "tools//src/main.rs",
        ],
    );

    // A tab opened anew has nothing to keep.
    for repo in &repos {
        std::fs::remove_dir_all(repo.join(".git/objects")).unwrap();
    }
    ui.act(|window, cx| window.hover("panel-tab-diff", cx));
    ui.click("close-panel-tab-diff");
    ui.click("open-surface-diff");
    ui.wait_until("that none can be read", |window, cx, app| {
        app.diff_paths(cx).is_some_and(|paths| paths.is_empty())
            && is_visible(window, "diff-refresh")
            && !is_visible(window, "diff-summary")
    });
}
