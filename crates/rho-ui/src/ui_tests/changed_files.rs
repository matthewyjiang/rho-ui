//! The list of the files changed (`right_panel/changed_files.rs`), in a
//! session's Changes. `pr_changes.rs` has a pull request's.

use gpui_kit::{point, InputEvent as _, ScrollDelta, ScrollEvent};

use super::*;
use crate::local::test::git;

/// Draws what the tab does over its next frames, as going to a file.
pub(super) fn settle(ui: &mut Harness) {
    for _ in 0..4 {
        ui.act(|window, cx| {
            window.simulate_next_frame(cx);
        });
        ui.settle();
    }
}

fn name(n: usize) -> String {
    format!("src/f{n:02}.rs")
}

fn write(repo: &Path, path: &str) {
    let lines: Vec<String> = (1..=40).map(|n| format!("// {path} {n}\n")).collect();
    std::fs::write(repo.join(path), lines.concat()).unwrap();
}

/// Changes, of a session whose repository has 30 new files.
fn open(name_: &'static str) -> (tempfile::TempDir, PathBuf, Harness) {
    let dir = tempfile::tempdir().unwrap();
    let repo = platform::canonicalize(dir.path()).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::create_dir(repo.join("src")).unwrap();
    for n in 1..=30 {
        write(&repo, &name(n));
    }
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        name_,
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
    ui.wait_for_session("the session", |session| session.state() == &RunState::Idle);
    ui.toggle_panel_key();
    ui.click("open-surface-diff");
    ui.wait_until("the files", |window, cx, app| {
        app.diff_paths(cx).is_some_and(|paths| paths.len() == 30)
            && is_visible(window, "changed-files")
    });
    settle(&mut ui);
    (dir, repo, ui)
}

fn marked(ui: &mut Harness) -> Option<String> {
    let app = ui.app.clone();
    ui.cx.update(|cx| app.read(cx).diff_marked(cx))
}

/// The path of the file the diff starts in.
fn diff_at(ui: &mut Harness) -> String {
    let app = ui.app.clone();
    let place = ui.cx.update(|cx| app.read(cx).diff_place(cx));
    let top = place.and_then(|(top, _)| top).expect("scrolled");
    let path = top.trim_start_matches("// ").split(' ').next();
    path.expect("a path").to_owned()
}

fn row(path: &str) -> SharedString {
    format!("changed-file-{path}").into()
}

/// Where the row of `path` is, if it is in sight whole.
fn row_at(ui: &mut Harness, path: &str) -> Option<Bounds<Pixels>> {
    let list = ui.bounds_of("changed-files");
    let mut at = None;
    ui.act(|window, _| {
        at = window
            .try_find(row(path))
            .map(|row| row.bounds())
            .filter(|row| row.top() >= list.top() && row.bottom() <= list.bottom());
    });
    at
}

fn wheel(ui: &mut Harness, over: &'static str, down: f32) {
    let area = ui.bounds_of(over);
    // The lower part of the panel is the diff.
    let position = point(area.center().x, area.bottom() - area.size.height / 4.);
    ui.act(|window, cx| {
        window.pointer_move(position, None, cx);
        let turn = ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-down))),
            ..ScrollEvent::default()
        };
        window.dispatch_event(turn.to_platform_input(), cx);
    });
    settle(ui);
}

/// A click goes to the file and leaves the rows where they are, even one cut
/// off at the edge. Reading on moves the mark, which stays in sight. New
/// changes leave the marked row where it was, as files come over it.
#[test]
fn the_list_moves_only_to_keep_the_diffs_file_in_sight() {
    let (_dir, repo, mut ui) = open("changed-files");
    ui.shot("top");
    wheel(&mut ui, "changed-files", 100.);
    let list = ui.bounds_of("changed-files");
    let mut cut = None;
    ui.act(|window, cx| {
        let row = (1..=30)
            .filter_map(|n| Some((name(n), window.try_find(row(&name(n)))?.bounds())))
            .find(|(_, row)| row.top() < list.bottom() && row.bottom() > list.bottom());
        let (path, bounds) = row.expect("a row is cut off");
        let at = point(bounds.center().x, (bounds.top() + list.bottom()) / 2.);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
        cut = Some((path, bounds));
    });
    settle(&mut ui);
    let (path, was) = cut.expect("found");
    assert_eq!(diff_at(&mut ui), path);
    assert_eq!(marked(&mut ui).as_ref(), Some(&path));
    ui.act(|window, _| assert_eq!(window.find(row(&path)).bounds(), was));

    wheel(&mut ui, "right-panel", 4000.);
    let at = diff_at(&mut ui);
    assert!(at > path, "read on from {path} to {at}");
    assert_eq!(marked(&mut ui).as_ref(), Some(&at));
    let before = row_at(&mut ui, &at).expect("its row is in sight");
    ui.shot("read-on");

    for path in ["a.rs", "src/f00.rs"] {
        write(&repo, path);
    }
    std::fs::write(repo.join("src/z.rs"), "// Short.\n").unwrap();
    ui.send("background");
    ui.wait_until("the files the turn added", |_, cx, app| {
        app.diff_paths(cx).is_some_and(|paths| paths.len() == 33)
    });
    settle(&mut ui);
    assert_eq!(diff_at(&mut ui), at);
    assert_eq!(marked(&mut ui).as_ref(), Some(&at));
    assert_eq!(row_at(&mut ui, &at), Some(before));
    assert_eq!(ui.bounds_of("changed-files"), list);

    // The last file, too short to be the one the diff starts in.
    wheel(&mut ui, "changed-files", 4000.);
    ui.click("changed-file-src/z.rs");
    settle(&mut ui);
    assert_ne!(diff_at(&mut ui), "src/z.rs");
    assert_eq!(marked(&mut ui).as_deref(), Some("src/z.rs"));
    write(&repo, "b.rs");
    ui.send("background");
    ui.wait_until("the file the next turn added", |_, cx, app| {
        app.diff_paths(cx).is_some_and(|paths| paths.len() == 34)
    });
    settle(&mut ui);
    assert_eq!(marked(&mut ui).as_deref(), Some("src/z.rs"));
}

/// Tab reaches the list once, at the diff's file. The arrows choose another,
/// Enter goes to it and Escape back to the diff, which it leaves alone.
#[test]
fn the_list_works_from_the_keyboard() {
    let (_dir, _repo, mut ui) = open("changed-files-keys");
    // Only an active window tells of the keyboard leaving.
    ui.act(|window, _| window.activate_window());
    let tab_to_list = |ui: &mut Harness| {
        ui.act(|window, cx| {
            for _ in 0..200 {
                window.press("tab", cx);
                if window.find("changed-files").focused() == Some(true) {
                    window.press("tab", cx);
                    assert_ne!(window.find("changed-files").focused(), Some(true));
                    window.press("shift-tab", cx);
                    return;
                }
            }
            panic!("Tab never reaches the list");
        });
    };
    let press = |ui: &mut Harness, key: &str| {
        ui.act(|window, cx| window.press(key, cx));
        settle(ui);
    };
    let has_keyboard = |ui: &mut Harness| {
        let mut has = false;
        ui.act(|window, _| has = window.find("changed-files").focused() == Some(true));
        has
    };
    tab_to_list(&mut ui);
    for _ in 0..12 {
        press(&mut ui, "down");
    }
    ui.shot("chosen");
    assert_eq!(marked(&mut ui), Some(name(13)));
    assert!(row_at(&mut ui, &name(13)).is_some());
    press(&mut ui, "enter");
    assert_eq!(diff_at(&mut ui), name(13));
    assert!(!has_keyboard(&mut ui));

    tab_to_list(&mut ui);
    press(&mut ui, "up");
    assert_eq!(marked(&mut ui), Some(name(12)));
    press(&mut ui, "tab");
    assert_eq!(marked(&mut ui), Some(name(13)));

    tab_to_list(&mut ui);
    press(&mut ui, "up");
    press(&mut ui, "escape");
    assert_eq!(marked(&mut ui), Some(name(13)));
    assert_eq!(diff_at(&mut ui), name(13));
    assert!(!has_keyboard(&mut ui));
}

/// The filter leaves the files it finds, with the first ready for Enter.
/// Escape brings them all back, at the diff's file, and then goes to the
/// diff. The line over the list folds it, and the filter's key opens it.
#[test]
fn the_list_is_filtered_and_folded() {
    let (_dir, _repo, mut ui) = open("changed-files-filter");
    let press = |ui: &mut Harness, key: &str| {
        ui.act(|window, cx| window.press(key, cx));
        settle(ui);
    };
    let is_listed = |ui: &mut Harness, n: usize| {
        let mut listed = false;
        ui.act(|window, _| listed = window.try_find(row(&name(n))).is_some());
        listed
    };
    ui.act(|window, cx| {
        let first = window.find(row(&name(1))).bounds().center();
        window.pointer_down(first, MouseButton::Left, cx);
        window.pointer_up(first, MouseButton::Left, cx);
    });
    settle(&mut ui);
    let list = ui.bounds_of("changed-files");
    press(&mut ui, "secondary-f");
    ui.act(|window, cx| window.input("F2", cx));
    settle(&mut ui);
    assert!(!is_listed(&mut ui, 1));
    assert_eq!(marked(&mut ui), Some(name(20)));
    assert_eq!(ui.bounds_of("changed-files"), list, "the diff stays put");
    ui.shot("filtered");
    press(&mut ui, "down");
    press(&mut ui, "enter");
    assert_eq!(diff_at(&mut ui), name(21));

    press(&mut ui, "secondary-f");
    press(&mut ui, "escape");
    assert_eq!(marked(&mut ui), Some(name(21)));
    press(&mut ui, "up");
    assert_eq!(marked(&mut ui), Some(name(20)), "of all of them");
    press(&mut ui, "escape");
    assert_eq!(marked(&mut ui), Some(name(21)), "back in the diff");

    ui.click("diff-summary");
    settle(&mut ui);
    ui.settle();
    ui.act(|window, _| assert!(window.try_find("changed-files").is_none()));
    assert_eq!(diff_at(&mut ui), name(21));
    ui.shot("folded");
    press(&mut ui, "secondary-f");
    ui.settle();
    assert_eq!(ui.bounds_of("changed-files"), list);
    ui.act(|window, cx| window.input("f03", cx));
    settle(&mut ui);
    assert_eq!(marked(&mut ui), Some(name(3)));
}
