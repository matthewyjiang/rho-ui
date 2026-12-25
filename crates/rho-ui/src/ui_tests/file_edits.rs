//! Editing a file in the Files panel: what is typed is never lost silently,
//! and a save never replaces what someone else wrote unasked.

use gpui_kit::{test::TestInput, ElementInputHandler};
use rho_ui_core::fake_daemon::Answers;

use super::*;
use crate::{keys::AsPage, path_links, typed::restart_loses_text, unsaved_files::FileKey};

const NOTES: &str = "one\ntwo\nthree\n";

/// A folder that holds `src/notes.txt`, of `text`: it, and the file.
fn folder(text: &[u8]) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let folder = platform::canonicalize(dir.path()).unwrap().join("tally");
    std::fs::create_dir_all(folder.join("src")).unwrap();
    let file = folder.join("src/notes.txt");
    std::fs::write(&file, text).unwrap();
    std::fs::write(folder.join("other.txt"), "other\n").unwrap();
    (dir, folder, file)
}

/// The app, whose new sessions start in `folder`.
fn launch(name: &'static str, folder: PathBuf, daemon: FakeDaemon) -> Harness {
    keep(&daemon, &["s1"]);
    Harness::open_with(
        name,
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(folder)),
            ..Machines::default()
        },
    )
}

/// Starts a session.
fn start_session(ui: &mut Harness) {
    ui.click("new-session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the session", |session| session.state() == &RunState::Idle);
}

/// Opens the session's Files, and `src/notes.txt` in it.
fn show_notes(ui: &mut Harness) {
    ui.cx.update(crate::right_panel::PanelLayout::show);
    ui.settle();
    ui.click("open-surface-files");
    ui.wait_until("the tree", |window, _, _| {
        is_visible(window, "files-entry-src")
    });
    ui.click("files-entry-src");
    show(ui, "files-entry-src/notes.txt");
}

/// The app with a session in a folder that holds `src/notes.txt`, of
/// `text`, its Files panel open.
fn open(name: &'static str, text: &[u8], script: Script) -> (tempfile::TempDir, PathBuf, Harness) {
    let (dir, folder, file) = folder(text);
    let mut ui = launch(name, folder, FakeDaemon::start(script));
    start_session(&mut ui);
    show_notes(&mut ui);
    (dir, file, ui)
}

/// Opens the file of the tree's `row`.
fn show(ui: &mut Harness, row: &'static str) {
    let path = row.trim_start_matches("files-entry-");
    ui.wait_until("its row", |window, _, _| is_visible(window, row));
    ui.click(row);
    ui.wait_until("its text", |_, cx, app| {
        app.open_file(cx).is_some_and(|(open, _)| open == path)
    });
    ui.settle();
}

fn press(ui: &mut Harness, key: &str) {
    ui.act(|window, cx| window.press(key, cx));
}

/// Types `text` at the end of the open file's first line.
fn type_in(ui: &mut Harness, text: &str) {
    let area = ui.bounds_of("files-text");
    let at = area.origin + gpui_kit::point(px(150.), px(12.));
    ui.act(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
    press(ui, "end");
    ui.act(|window, cx| window.input(text, cx));
}

/// Has an input method act on the open file's text.
fn input_method(ui: &mut Harness, act: impl FnOnce(&mut TestInput<'_>, &mut App)) {
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let editor = app.read(cx).file_editor(cx).expect("a file's text");
        let handler = ElementInputHandler::new(Bounds::default(), editor);
        act(&mut TestInput::new(handler, window), cx);
    });
}

/// Makes the word being composed `text`: one just begun at the caret, or over
/// the text in `over`.
fn compose(ui: &mut Harness, over: Option<std::ops::Range<usize>>, text: &str) {
    input_method(ui, |input, cx| input.compose_text(over, text, None, cx));
}

/// Ends the word being composed as `text`.
fn commit(ui: &mut Harness, text: &str) {
    input_method(ui, |input, cx| input.commit_text(text, cx));
}

fn save(ui: &mut Harness) {
    let key = ui.cx.update(|cx| {
        if crate::keys::mac_keys(cx) {
            "cmd-s"
        } else {
            "ctrl-s"
        }
    });
    press(ui, key);
}

fn text(ui: &mut Harness) -> String {
    let app = ui.app.clone();
    ui.cx
        .update(|cx| app.read(cx).open_file(cx))
        .map_or_default(|(_, text)| text)
}

fn wait_shown(ui: &mut Harness, id: &'static str) {
    ui.wait_until(id, |window, _, _| is_visible(window, id));
}

fn wait_saved(ui: &mut Harness) {
    ui.wait_until("no unsaved text", |window, _, _| {
        !is_visible(window, "files-unsaved")
    });
}

fn read(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap()
}

/// A save keeps every byte the user didn't touch: a byte order mark, line
/// ends, a missing last newline, and scripts the app's fonts lack.
#[test]
fn a_save_keeps_the_bytes_not_typed() {
    let before = "\u{feff}one\r\n\u{4e2d}\u{6587} \u{639}\u{631}\u{628}\u{64a}\r\n\tlast";
    let (_dir, file, mut ui) = open("edit-bytes", before.as_bytes(), Script::default());
    // Nothing to save, and nothing written.
    type_in(&mut ui, "");
    save(&mut ui);
    ui.settle();
    assert_eq!(read(&file), before);
    type_in(&mut ui, "+");
    wait_shown(&mut ui, "files-unsaved");
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), before.replacen("one", "one+", 1));
    // Undo goes back over the save.
    press(&mut ui, "secondary-z");
    wait_shown(&mut ui, "files-unsaved");
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), before);
    // A browser pastes what it is given, and a save settles that too.
    type_in(&mut ui, "a\r\nb");
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), before.replacen("one", "onea\r\nb", 1));
}

/// A text goes back to the file with the line ends it was opened with, even
/// over another version, and where the text or the version between had others.
#[test]
fn line_ends_go_with_the_text() {
    let before = "one\r\ntwo\r\n";
    let (_dir, file, mut ui) = open("edit-line-ends", before.as_bytes(), Script::default());
    type_in(&mut ui, "+");
    std::fs::write(&file, "one\r\ntwo\r\nagent\n").unwrap();
    save(&mut ui);
    wait_shown(&mut ui, "files-overwrite");
    ui.click("files-overwrite");
    wait_saved(&mut ui);
    assert_eq!(read(&file), "one+\r\ntwo\r\n", "over some of each");

    // A text with no line end says nothing of the one an undo brings back.
    type_in(&mut ui, "");
    press(&mut ui, "secondary-a");
    ui.act(|window, cx| window.input("x", cx));
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), "x");
    press(&mut ui, "secondary-z");
    wait_shown(&mut ui, "files-unsaved");
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), "one+\r\ntwo\r\n", "after an undo");

    // Undo over an agent's two versions, with other line ends each.
    let mixed = "one\r\ntwo\nagent\n";
    let versions = [
        ("agent\n", "files-entry-a.txt"),
        (mixed, "files-entry-b.txt"),
    ];
    for (theirs, row) in versions {
        std::fs::write(&file, theirs).unwrap();
        let listed = file.parent().unwrap().parent().unwrap();
        std::fs::write(listed.join(row.trim_start_matches("files-entry-")), "").unwrap();
        ui.click("files-refresh");
        // Refresh takes no click until the list is read, which the row shows.
        ui.wait_until("the agent's", |window, cx, app| {
            is_visible(window, row) && app.open_file(cx).is_some_and(|(_, text)| text == theirs)
        });
        ui.settle();
    }
    type_in(&mut ui, "");
    let redo = if cfg!(target_os = "macos") {
        "cmd-shift-z"
    } else {
        "ctrl-y"
    };
    for (key, want) in [
        ("secondary-z", "agent\n"),
        ("secondary-z", "one+\r\ntwo\r\n"),
        (redo, "agent\n"),
    ] {
        press(&mut ui, key);
        wait_shown(&mut ui, "files-unsaved");
        save(&mut ui);
        wait_saved(&mut ui);
        assert_eq!(read(&file), want, "after {key}");
    }
}

/// A file with some of each keeps every line's own end, over a save that
/// leaves none and an undo of it.
#[test]
fn mixed_line_ends_outlive_a_save_without_them() {
    let before = "a\r\nb\nc\r\n";
    let (_dir, file, mut ui) = open("edit-mixed-ends", before.as_bytes(), Script::default());
    type_in(&mut ui, "");
    press(&mut ui, "secondary-a");
    ui.act(|window, cx| window.input("x", cx));
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), "x");
    press(&mut ui, "secondary-z");
    wait_shown(&mut ui, "files-unsaved");
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), before);
}

/// A word still being composed, as a phone's keyboard does every word, is the
/// user's from its first letter: a save writes it, and it goes on after the
/// save. A canceled one leaves nothing unsaved.
#[test]
fn a_word_being_composed_is_saved() {
    let (_dir, file, mut ui) = open("edit-composed", NOTES.as_bytes(), Script::default());
    type_in(&mut ui, " X ");
    compose(&mut ui, None, "wor");
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), "one X wor\ntwo\nthree\n");
    compose(&mut ui, None, "word");
    wait_shown(&mut ui, "files-unsaved");
    commit(&mut ui, "word");
    assert_eq!(text(&mut ui), "one X word\ntwo\nthree\n");
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), "one X word\ntwo\nthree\n");
    compose(&mut ui, None, "w");
    wait_shown(&mut ui, "files-unsaved");
    compose(&mut ui, None, "");
    wait_saved(&mut ui);
}

/// What another program writes doesn't take the text from under a word being
/// composed, a new one or one a phone's keyboard took up again: the panel
/// asks, as over any edit.
#[test]
fn a_change_under_a_word_being_composed_asks() {
    let (_dir, file, mut ui) = open("edit-composed-over", NOTES.as_bytes(), Script::default());
    type_in(&mut ui, "");
    compose(&mut ui, None, " wor");
    std::fs::write(&file, "theirs\n").unwrap();
    ui.click("files-refresh");
    wait_shown(&mut ui, "files-load");
    commit(&mut ui, " word");
    assert_eq!(text(&mut ui), "one word\ntwo\nthree\n");
    ui.click("files-load");
    wait_saved(&mut ui);
    assert_eq!(text(&mut ui), "theirs\n");

    type_in(&mut ui, "");
    compose(&mut ui, Some(0..6), "theirs");
    std::fs::write(&file, "newest\n").unwrap();
    ui.click("files-refresh");
    ui.wait_until("the read, which waits for the word", |_, cx, app| {
        app.open_file(cx).is_none()
    });
    commit(&mut ui, "theirs, mine");
    wait_shown(&mut ui, "files-load");
    assert_eq!(text(&mut ui), "theirs, mine\n");
    assert_eq!(read(&file), "newest\n");
}

/// A word canceled after another program changed the file leaves nothing
/// unsaved, so the new version shows. One that ended is text like any other:
/// deleted again, the panel still asks.
#[test]
fn a_canceled_word_makes_way_for_a_change() {
    let (_dir, file, mut ui) = open("edit-canceled", NOTES.as_bytes(), Script::default());
    type_in(&mut ui, "");
    compose(&mut ui, None, "w");
    std::fs::write(&file, "theirs\n").unwrap();
    // Found by the save itself, as nothing read the file since.
    save(&mut ui);
    wait_shown(&mut ui, "files-load");
    compose(&mut ui, None, "");
    wait_saved(&mut ui);
    ui.wait_until("the new version", |_, cx, app| {
        app.open_file(cx)
            .is_some_and(|(_, text)| text == "theirs\n")
    });

    type_in(&mut ui, "");
    compose(&mut ui, None, "w");
    std::fs::write(&file, "newest\n").unwrap();
    ui.click("files-refresh");
    wait_shown(&mut ui, "files-load");
    commit(&mut ui, "w");
    press(&mut ui, "backspace");
    ui.settle();
    assert_eq!(text(&mut ui), "theirs\n");
    wait_shown(&mut ui, "files-load");
}

/// The key that saves is the shown file's wherever the keyboard is, but not in
/// a dialog over it.
#[test]
fn the_key_saves_the_shown_file_from_outside_its_text() {
    let (_dir, file, mut ui) = open("edit-key", NOTES.as_bytes(), Script::default());
    type_in(&mut ui, " mine");
    wait_shown(&mut ui, "files-discard");
    ui.click("files-discard");
    wait_shown(&mut ui, "confirm-cancel");
    save(&mut ui);
    ui.click("confirm-cancel");
    super::configured::wait_gone(&mut ui, "confirm-cancel");
    assert_eq!(read(&file), NOTES);
    ui.click("composer");
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), "one mine\ntwo\nthree\n");
}

/// A save that would make the file too large to open again is refused, and
/// the text can be cut down and saved.
#[test]
fn a_save_keeps_the_file_small_enough_to_open() {
    let line = format!("{}e\n", "-".repeat(30));
    let full = line.repeat(crate::unsaved_files::FILE_LIMIT / line.len());
    let (_dir, file, mut ui) = open("edit-full", full.as_bytes(), Script::default());
    type_in(&mut ui, "+");
    save(&mut ui);
    wait_shown(&mut ui, "files-notice");
    assert!(read(&file) == full, "nothing is written");
    press(&mut ui, "backspace");
    press(&mut ui, "backspace");
    save(&mut ui);
    wait_saved(&mut ui);
    let cut = read(&file) == full.replacen('e', "", 1);
    assert!(cut, "the text cut down is saved");
}

/// A file another program changed under unsaved text asks which to keep,
/// and until then saves nothing; each answer keeps the other in reach.
#[test]
fn a_change_under_unsaved_text_asks() {
    let (_dir, file, mut ui) = open("edit-changed", NOTES.as_bytes(), Script::default());
    type_in(&mut ui, " mine");
    let mine = "one mine\ntwo\nthree\n";
    std::fs::write(&file, "theirs\n").unwrap();
    // Found by the save itself, as nothing read the file since.
    save(&mut ui);
    wait_shown(&mut ui, "files-load");
    assert_eq!(text(&mut ui), mine);
    save(&mut ui);
    ui.settle();
    assert_eq!(read(&file), "theirs\n", "the key answers nothing");
    ui.cx
        .update_window(ui.window, |_, window, _| {
            assert!(!is_visible(window, "files-save"));
        })
        .unwrap();

    // The difference stays over a read that finds nothing new.
    ui.click("files-compare");
    wait_shown(&mut ui, "files-difference");
    ui.click("files-refresh");
    ui.settle();
    wait_shown(&mut ui, "files-difference");
    ui.click("files-compare");
    wait_shown(&mut ui, "files-text");

    // One newer still than the one the notice is about stays too.
    std::fs::write(&file, "newest\n").unwrap();
    ui.click("files-overwrite");
    ui.settle();
    wait_shown(&mut ui, "files-load");
    assert_eq!(read(&file), "newest\n");

    ui.wait_until("the save to end", |window, _, _| {
        window
            .try_find("files-load")
            .is_some_and(|button| button.disabled() != Some(true))
    });
    ui.click("files-load");
    wait_saved(&mut ui);
    assert_eq!(text(&mut ui), "newest\n");
    type_in(&mut ui, "");
    press(&mut ui, "secondary-z");
    wait_shown(&mut ui, "files-unsaved");
    assert_eq!(text(&mut ui), mine, "one undo brings it back");

    std::fs::write(&file, "again\n").unwrap();
    ui.click("files-refresh");
    wait_shown(&mut ui, "files-overwrite");
    ui.click("files-overwrite");
    wait_saved(&mut ui);
    assert_eq!(read(&file), mine);
}

/// Going back to the text the file had doesn't answer what becomes of its new
/// version: the next edit is still over the old one, and a save asks.
#[test]
fn undoing_under_a_change_leaves_it_asking() {
    let (_dir, file, mut ui) = open("edit-undone", NOTES.as_bytes(), Script::default());
    type_in(&mut ui, "x");
    std::fs::write(&file, "theirs\n").unwrap();
    ui.click("files-refresh");
    wait_shown(&mut ui, "files-load");
    press(&mut ui, "backspace");
    ui.settle();
    assert_eq!(text(&mut ui), NOTES);
    wait_shown(&mut ui, "files-load");
    type_in(&mut ui, "y");
    save(&mut ui);
    ui.settle();
    assert_eq!(read(&file), "theirs\n");
}

/// A change a read found while a save was under way shows once the user goes
/// back to the text it was over, and the next edit is over that change.
#[cfg(unix)]
#[test]
fn undoing_a_refused_edit_shows_the_file_as_it_is() {
    use std::os::unix::fs::PermissionsExt as _;
    let (_dir, file, mut ui) = open("edit-refused-undone", NOTES.as_bytes(), Script::default());
    let mode = |mode| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode));
    mode(0o444).unwrap();
    ui.fake().hold(Answers::FileWrites);
    type_in(&mut ui, "x");
    save(&mut ui);
    ui.wait_for_daemon("the save", |daemon| {
        daemon.waiting(Answers::FileWrites) == 1
    });
    mode(0o644).unwrap();
    std::fs::write(&file, "theirs\n").unwrap();
    ui.click("files-refresh");
    ui.settle();
    ui.fake().release(Answers::FileWrites);
    wait_shown(&mut ui, "files-notice");
    press(&mut ui, "backspace");
    ui.wait_until("the file's text", |_, cx, app| {
        app.open_file(cx)
            .is_some_and(|(_, text)| text == "theirs\n")
    });
    type_in(&mut ui, "y");
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), "theirsy\n");
}

/// Loading the new version asks first where undo couldn't bring the user's
/// text back, as while only a Markdown preview has shown it.
#[test]
fn loading_over_text_only_previewed_asks() {
    let (dir, _, mut ui) = open("edit-previewed", NOTES.as_bytes(), Script::default());
    let file = dir.path().join("tally/other.md");
    std::fs::write(&file, "one\n").unwrap();
    ui.click("files-refresh");
    show(&mut ui, "files-entry-other.md");
    ui.click("files-toggle-source");
    wait_shown(&mut ui, "files-text");
    type_in(&mut ui, " mine");
    show(&mut ui, "files-entry-src/notes.txt");
    show(&mut ui, "files-entry-other.md");
    ui.wait_until("the preview of it", |_, cx, app| {
        app.open_file(cx)
            .is_some_and(|(_, text)| text == "one mine\n")
    });
    std::fs::write(&file, "theirs\n").unwrap();
    ui.click("files-refresh");
    wait_shown(&mut ui, "files-load");
    ui.click("files-load");
    wait_shown(&mut ui, "confirm-cancel");
    ui.click("confirm-cancel");
    ui.settle();
    assert_eq!(text(&mut ui), "one mine\n");
    ui.click("files-load");
    wait_shown(&mut ui, "confirm-ok");
    ui.click("confirm-ok");
    ui.wait_until("theirs", |_, cx, app| {
        app.open_file(cx)
            .is_some_and(|(_, text)| text == "theirs\n")
    });
}

/// A page styles and reads less of a long file, but an edit that crosses
/// either limit, the user's or an agent's, can still be undone.
#[test]
fn a_page_undoes_an_edit_across_its_limits() {
    let long = "a line of the file\n".repeat(15_000);
    let (_dir, file, mut ui) = open("edit-limits", long.as_bytes(), Script::default());
    ui.cx.update(|cx| cx.set_global(AsPage));
    show(&mut ui, "files-entry-other.txt");
    show(&mut ui, "files-entry-src/notes.txt");
    ui.click("files-show-all");
    ui.wait_until("all of it", |_, cx, app| {
        app.open_file(cx).is_some_and(|(_, text)| text == long)
    });
    type_in(&mut ui, "");
    press(&mut ui, "secondary-a");
    press(&mut ui, "x");
    ui.settle();
    assert_eq!(text(&mut ui), "x");
    press(&mut ui, "secondary-z");
    ui.settle();
    assert_eq!(text(&mut ui), long);

    std::fs::write(&file, NOTES).unwrap();
    show(&mut ui, "files-entry-other.txt");
    show(&mut ui, "files-entry-src/notes.txt");
    type_in(&mut ui, " mine");
    save(&mut ui);
    wait_saved(&mut ui);
    let mine = read(&file);
    std::fs::write(&file, &long).unwrap();
    ui.click("files-refresh");
    ui.wait_until("the agent's", |_, cx, app| {
        app.open_file(cx).is_some_and(|(_, text)| text == long)
    });
    type_in(&mut ui, "");
    press(&mut ui, "secondary-z");
    wait_shown(&mut ui, "files-unsaved");
    assert_eq!(text(&mut ui), mine);
}

/// An agent may replace a file the user just saved: the panel shows the
/// agent's, and one undo brings the user's back, to save again.
#[test]
fn undo_brings_back_a_save_an_agent_replaced() {
    let (_dir, file, mut ui) = open("edit-replaced", NOTES.as_bytes(), Script::default());
    type_in(&mut ui, " mine");
    save(&mut ui);
    wait_saved(&mut ui);
    let mine = read(&file);
    std::fs::write(&file, "the agent's\n").unwrap();
    ui.click("files-refresh");
    ui.wait_until("the agent's", |_, cx, app| {
        app.open_file(cx)
            .is_some_and(|(_, text)| text == "the agent's\n")
    });
    type_in(&mut ui, "");
    press(&mut ui, "secondary-z");
    wait_shown(&mut ui, "files-unsaved");
    assert_eq!(text(&mut ui), mine);
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), mine);
}

/// Unsaved text outlives its file, keeping its row in the tree, and can be
/// saved as a new one.
#[test]
fn a_deleted_files_text_can_be_saved_anew() {
    let (dir, file, mut ui) = open("edit-deleted", NOTES.as_bytes(), Script::default());
    type_in(&mut ui, " mine");
    std::fs::remove_file(&file).unwrap();
    // The tree has nothing else to list either.
    std::fs::remove_file(dir.path().join("tally/other.txt")).unwrap();
    ui.click("files-refresh");
    wait_shown(&mut ui, "files-overwrite");
    ui.click("files-close");
    show(&mut ui, "files-entry-src/notes.txt");
    assert_eq!(text(&mut ui), "one mine\ntwo\nthree\n");
    wait_shown(&mut ui, "files-overwrite");
    ui.click("files-overwrite");
    wait_saved(&mut ui);
    assert_eq!(read(&file), "one mine\ntwo\nthree\n");
}

/// What is typed while a save is under way isn't taken for saved, and a
/// save asked for meanwhile follows.
#[test]
fn typing_goes_on_during_a_save() {
    let (_dir, file, mut ui) = open("edit-during", NOTES.as_bytes(), Script::default());
    ui.fake().hold(Answers::FileWrites);
    type_in(&mut ui, " a");
    let waits = |ui: &mut Harness| ui.cx.update(|cx| restart_loses_text(cx));
    assert!(!waits(&mut ui), "a restart keeps the text");
    save(&mut ui);
    ui.wait_for_daemon("the save", |daemon| {
        daemon.waiting(Answers::FileWrites) == 1
    });
    assert!(waits(&mut ui), "a restart would cut the save short");
    type_in(&mut ui, " b");
    // A read now finds the text just written, not a stranger's.
    ui.click("files-refresh");
    ui.settle();
    save(&mut ui);
    ui.fake().release(Answers::FileWrites);
    wait_saved(&mut ui);
    assert_eq!(read(&file), "one a b\ntwo\nthree\n");
}

/// A save whose answer was lost settles once the machine is back, whatever
/// file shows: the typed text is saved, or goes on from what landed.
#[test]
fn a_lost_answer_settles_once_connected_again() {
    let (_dir, file, mut ui) = open("edit-lost", NOTES.as_bytes(), Script::default());
    let notes = FileKey {
        machine: MachineId::local(),
        path: path_links::absolute(file.ancestors().nth(2).unwrap(), "src/notes.txt"),
    };
    let cut_off = |ui: &mut Harness, meanwhile: &str| {
        ui.fake().hold(Answers::FileWrites);
        save(ui);
        ui.wait_for_daemon("the save", |daemon| {
            daemon.waiting(Answers::FileWrites) == 1
        });
        if !meanwhile.is_empty() {
            type_in(ui, meanwhile);
        }
        show(ui, "files-entry-other.txt");
        ui.fake().restart();
    };
    type_in(&mut ui, " a");
    cut_off(&mut ui, " b");
    ui.wait_until("what landed", |_, cx, app| {
        (app.unsaved_files().read(cx).get(&notes))
            .is_some_and(|edit| !edit.is_saving() && edit.trouble.is_none())
    });
    assert_eq!(read(&file), "one a\ntwo\nthree\n");
    show(&mut ui, "files-entry-src/notes.txt");
    assert_eq!(text(&mut ui), "one a b\ntwo\nthree\n");
    // Back from the tree, for the key that saves.
    type_in(&mut ui, "");
    cut_off(&mut ui, "");
    ui.wait_until("it is saved", |_, cx, app| {
        app.unsaved_files().read(cx).is_empty()
    });
    assert_eq!(read(&file), "one a b\ntwo\nthree\n");
}

/// A save with no connection says so until there is one, and the text can be
/// saved then.
#[test]
fn a_save_while_away_says_so_until_connected() {
    let (_dir, file, mut ui) = open("edit-away", NOTES.as_bytes(), Script::default());
    ui.fake().crash();
    wait_shown(&mut ui, "retry-local");
    type_in(&mut ui, " mine");
    save(&mut ui);
    wait_shown(&mut ui, "files-notice");
    assert_eq!(read(&file), NOTES);
    ui.click("retry-local");
    ui.wait_until("the notice to go", |window, _, _| {
        !is_visible(window, "files-notice") && is_visible(window, "files-unsaved")
    });
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), "one mine\ntwo\nthree\n");
}

/// A read that began before a save and ends after it holds the old text,
/// which must not show as the file's.
#[test]
fn a_read_from_before_a_save_is_read_again() {
    // Over a mebibyte, whose rest the fake daemon holds.
    let long = format!("one\n{}", "a line of the file\n".repeat(60_000));
    let (_dir, file, mut ui) = open("edit-stale", long.as_bytes(), Script::default());
    type_in(&mut ui, " mine");
    ui.fake().hold(Answers::FileStreams);
    ui.click("files-refresh");
    ui.wait_for_daemon("the read", |daemon| {
        daemon.waiting(Answers::FileStreams) == 1
    });
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), long.replacen("one", "one mine", 1));
    // Only a read from after the save finds this.
    std::fs::write(&file, "since\n").unwrap();
    ui.fake().release(Answers::FileStreams);
    ui.wait_until("the file read again", |_, cx, app| {
        app.open_file(cx).is_some_and(|(_, text)| text == "since\n")
    });
}

/// Unsaved text belongs to the file: it is there after showing another,
/// and after the app is closed and opened again.
#[test]
fn unsaved_text_outlives_the_app() {
    let (dir, file, mut ui) = open("edit-kept", NOTES.as_bytes(), Script::default());
    type_in(&mut ui, " mine");
    show(&mut ui, "files-entry-other.txt");
    assert_eq!(text(&mut ui), "other\n");
    show(&mut ui, "files-entry-src/notes.txt");
    assert_eq!(text(&mut ui), "one mine\ntwo\nthree\n");

    let machines = Machines {
        dir: Some(LaunchDir::Given(dir.path().to_owned())),
        ..Machines::default()
    };
    let row: &'static str = format!("session-local-{}", ui.session().id()).leak();
    let mut ui = ui.reopen_on("edit-kept-again", machines);
    // Its background work goes on.
    ui.open_working();
    wait_shown(&mut ui, row);
    ui.click(row);
    ui.wait_for_session("the session", |session| session.state() == &RunState::Idle);
    wait_shown(&mut ui, "open-surface-files");
    ui.click("open-surface-files");
    wait_shown(&mut ui, "files-entry-src");
    ui.click("files-entry-src");
    show(&mut ui, "files-entry-src/notes.txt");
    assert_eq!(text(&mut ui), "one mine\ntwo\nthree\n");
    type_in(&mut ui, "");
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), "one mine\ntwo\nthree\n");
}

/// A file that can't be saved whole takes no typing, and says why once
/// someone tries: one of which a page read a part, one that isn't UTF-8,
/// and any on a Rho that saves none.
#[test]
fn a_file_that_cant_be_saved_takes_no_typing() {
    let long = "a line of the file\n".repeat(10_000);
    let older = Script {
        host: HostMethods::NoWrite,
        ..Script::default()
    };
    let cases: [(&'static str, &[u8], Script); 3] = [
        ("edit-part", long.as_bytes(), Script::default()),
        ("edit-latin1", b"caf\xe9\n", Script::default()),
        ("edit-older", NOTES.as_bytes(), older),
    ];
    for (name, bytes, script) in cases {
        let part = name == "edit-part";
        let (_dir, file, mut ui) = open(name, bytes, script);
        if part {
            ui.cx.update(|cx| cx.set_global(AsPage));
            show(&mut ui, "files-entry-other.txt");
            show(&mut ui, "files-entry-src/notes.txt");
        }
        let before = text(&mut ui);
        type_in(&mut ui, "");
        press(&mut ui, "x");
        wait_shown(&mut ui, "files-notice");
        save(&mut ui);
        ui.settle();
        assert_eq!(text(&mut ui), before, "{name}");
        assert_eq!(std::fs::read(&file).unwrap(), bytes, "{name}");
        if part {
            ui.click("files-edit-show-all");
            ui.wait_until("all of it", |window, cx, app| {
                !is_visible(window, "files-notice")
                    && app.open_file(cx).is_some_and(|(_, text)| text == long)
            });
            type_in(&mut ui, "!");
            save(&mut ui);
            wait_saved(&mut ui);
            assert_eq!(read(&file), long.replacen('\n', "!\n", 1));
        }
    }
}

/// A save Rho refuses leaves the text where it was typed.
#[cfg(unix)]
#[test]
fn a_refused_save_keeps_the_text() {
    use std::os::unix::fs::PermissionsExt as _;
    let (_dir, file, mut ui) = open("edit-refused", NOTES.as_bytes(), Script::default());
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
    type_in(&mut ui, " mine");
    save(&mut ui);
    wait_shown(&mut ui, "files-notice");
    assert_eq!(text(&mut ui), "one mine\ntwo\nthree\n");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    save(&mut ui);
    wait_saved(&mut ui);
    assert_eq!(read(&file), "one mine\ntwo\nthree\n");
}

/// Unsaved text outlives the session it was typed in: Delete says so, and
/// the next session in the folder has it.
#[test]
fn deleting_a_session_leaves_its_unsaved_text() {
    let (_dir, folder, file) = folder(NOTES.as_bytes());
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_session("mine", &folder, "notes");
    keep(&daemon, &["mine"]);
    let mut ui = launch("edit-delete", folder, daemon);
    ui.click("session-local-mine");
    ui.wait_for_session("the session", |session| session.state() == &RunState::Idle);
    show_notes(&mut ui);
    type_in(&mut ui, " mine");
    wait_shown(&mut ui, "files-unsaved");

    let ask = |ui: &mut Harness, row: &'static str| {
        ui.act(|window, cx| window.right_click(row, cx));
        click_label(ui, "Delete…");
        shot_dialog(ui, "Delete", row);
        let mut said = None;
        ui.act(|window, _| {
            said = (window.elements().iter())
                .filter_map(|element| element.description())
                .find(|said| said.contains("undone"))
                .map(str::to_owned);
        });
        said.expect("what it loses")
    };
    assert_eq!(ask(&mut ui, "session-local-s1"), "This can't be undone.");
    ui.click("confirm-cancel");
    super::configured::wait_gone(&mut ui, "confirm-cancel");
    assert_eq!(
        ask(&mut ui, "session-local-mine"),
        "This can't be undone. Unsaved edits in 1 file stay, and show in any session in this folder."
    );
    ui.click("confirm-ok");
    ui.wait_until("the session gone", |window, _, app| {
        !is_visible(window, "session-local-mine") && app.active_session().is_none()
    });

    start_session(&mut ui);
    show_notes(&mut ui);
    wait_shown(&mut ui, "files-unsaved");
    assert_eq!(text(&mut ui), "one mine\ntwo\nthree\n");
    assert_eq!(read(&file), NOTES);
}

/// Find in a file is Kit's own, with its button to replace. The key that
/// searches conversations stays the app's, though Kit binds it to replace on
/// macOS.
#[test]
fn a_file_has_its_own_find_and_leaves_the_apps_search() {
    let (_dir, _, mut ui) = open("edit-find", NOTES.as_bytes(), Script::default());
    type_in(&mut ui, "");
    press(&mut ui, "secondary-f");
    wait_shown(&mut ui, "replace-mode");
    press(&mut ui, "escape");
    type_in(&mut ui, "");
    press(&mut ui, "secondary-shift-f");
    wait_shown(&mut ui, "session-search");
}
