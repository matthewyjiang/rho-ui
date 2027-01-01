//! **Add to prompt** (`composer/quotes.rs`): what is selected in a change or a
//! file goes in the message. `select_past_view.rs` has the transcript's.

use gpui_kit::{InputEvent as _, KeyUpEvent, Keystroke};
use rho_ui_core::platform;

use super::narrow_window::{finger, PHONE};
use super::*;
use crate::keys::AsPage;
use crate::local::test::git;

const OFFER: &str = "composer-offer";
const SAVED: &str = "one\ntwo\nthree\nfour\nfive\nsix\n";
/// `three` went to the end, and two lines came in its place.
const NOW: &str = "one\ntwo\n3a\n3é\nfour\nfive\nsix\nthree\n";

/// A session in a repository whose `src/a.rs` changed from [`SAVED`] to
/// [`NOW`], its right panel open.
fn open(name: &'static str) -> (tempfile::TempDir, Harness) {
    let dir = tempfile::tempdir().unwrap();
    let folder = platform::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::write(folder.join("src/a.rs"), SAVED).unwrap();
    git(&folder, &["init", "-q", "-b", "main"]);
    git(&folder, &["add", "."]);
    git(&folder, &["commit", "-q", "-m", "x"]);
    std::fs::write(folder.join("src/a.rs"), NOW).unwrap();
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        name,
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(folder)),
            ..Machines::default()
        },
    );
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the session", |session| session.state() == &RunState::Idle);
    // Each change is there at once.
    ui.cx.update(|cx| cx.set_reduce_motion(true));
    // The keyboard selects only in a window in use.
    ui.act(|window, _| window.activate_window());
    ui.toggle_panel_key();
    (dir, ui)
}

fn show_changes(ui: &mut Harness) {
    ui.click("open-surface-diff");
    ui.wait_until("the change", |_, cx, app| {
        app.diff_paths(cx)
            .is_some_and(|paths| paths == ["src/a.rs"])
    });
    ui.settle();
}

/// Where the number of line `line` of `side` is, as Kit's label for it names
/// both.
fn number(ui: &mut Harness, side: &str, line: usize) -> gpui_kit::Point<Pixels> {
    let label = format!("select {side} line {line}");
    let mut at = None;
    ui.act(|window, _| {
        let elements = window.elements();
        let mut numbers = elements.iter().filter(|it| it.visible());
        let number = numbers.find(|it| it.label().is_some_and(|it| it.to_lowercase() == label));
        at = number.map(|it| it.bounds().center());
    });
    at.expect("the line's number")
}

/// Drags over the numbers of lines `from` to `to` of `side`.
fn drag_lines(ui: &mut Harness, side: &str, from: usize, to: usize) {
    let (from, to) = (number(ui, side, from), number(ui, side, to));
    ui.act(|window, cx| {
        window.pointer_move(from, None, cx);
        window.drag(from, to, cx);
    });
}

fn wait(ui: &mut Harness, id: &'static str) {
    ui.wait_until(id, |window, _, _| is_visible(window, id));
}

fn wait_gone(ui: &mut Harness, id: &'static str) {
    ui.wait_until(&format!("{id} gone"), |window, _, _| {
        !is_visible(window, id)
    });
}

fn message(ui: &mut Harness) -> String {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).composer_prompt(cx).text().to_owned()
    })
}

/// Presses `keys`, each let go: Kit's `press` lets go of none.
fn press(ui: &mut Harness, keys: &[&'static str]) {
    for key in keys {
        ui.act(|window, cx| {
            window.press(key, cx);
            let up = KeyUpEvent {
                keystroke: Keystroke::parse(key).expect("a key"),
            };
            window.dispatch_event(up.to_platform_input(), cx);
        });
    }
    ui.settle();
}

/// Lines of a change go in the message one selection after another, by click
/// and by key, with nothing sent, and only while they are on screen.
#[test]
fn lines_of_a_change_go_in_the_message() {
    let (_dir, mut ui) = open("add-lines");
    show_changes(&mut ui);
    drag_lines(&mut ui, "modified", 3, 4);
    wait(&mut ui, OFFER);
    ui.click(OFFER);
    wait(&mut ui, "composer-quote-1");
    ui.act(|window, cx| window.input("why?", cx));
    drag_lines(&mut ui, "original", 3, 3);
    wait(&mut ui, OFFER);
    ui.act(|window, cx| window.press("secondary-shift-l", cx));
    wait(&mut ui, "composer-quote-2");
    ui.shot("added");
    let (new, old) = (
        "> src/a.rs:3-4\n> ```rust\n> 3a\n> 3é\n> ```\n\n",
        "> src/a.rs, removed line 3\n> ```diff\n> -three\n> ```\n\n",
    );
    assert_eq!(message(&mut ui), format!("{new}{old}why?"));
    ui.click("composer-quote-1-remove");
    wait_gone(&mut ui, "composer-quote-1");
    assert_eq!(message(&mut ui), format!("{old}why?"));

    // Lines no one sees any more aren't offered.
    drag_lines(&mut ui, "modified", 5, 6);
    wait(&mut ui, OFFER);
    ui.toggle_panel_key();
    wait_gone(&mut ui, OFFER);
    ui.act(|window, cx| window.press("secondary-shift-l", cx));
    assert_eq!(message(&mut ui), format!("{old}why?"));
}

/// A word is quoted by the line it was selected in, of a line removed and one
/// that reads the same.
#[test]
fn a_word_of_a_change_is_quoted_by_its_line() {
    let (_dir, mut ui) = open("add-word");
    show_changes(&mut ui);
    let numbers = number(&mut ui, "original", 1);
    let letters = numbers.x + px(75.);
    for (side, line, quoted) in [
        (
            "original",
            3,
            "> src/a.rs, removed line 3\n> ```diff\n> -three\n> ```",
        ),
        ("modified", 8, "> src/a.rs:8\n> ```rust\n> three\n> ```"),
    ] {
        let at = gpui_kit::point(letters, number(&mut ui, side, line).y);
        ui.act(|window, cx| {
            window.pointer_move(at, None, cx);
            for click_count in [1, 2] {
                let (button, position) = (MouseButton::Left, at);
                let down = gpui_kit::MouseDownEvent {
                    button,
                    position,
                    click_count,
                    ..Default::default()
                };
                window.dispatch_event(down.to_platform_input(), cx);
                window.pointer_up(at, button, cx);
            }
        });
        wait(&mut ui, OFFER);
        ui.click(OFFER);
        wait_gone(&mut ui, OFFER);
        assert!(message(&mut ui).ends_with(quoted), "{}", message(&mut ui));
    }
}

/// What is typed never runs under the offer: it makes way for the cursor.
#[test]
fn the_offer_makes_way_for_the_cursor() {
    let (_dir, mut ui) = open("offer-makes-way");
    show_changes(&mut ui);
    drag_lines(&mut ui, "modified", 3, 4);
    wait(&mut ui, OFFER);
    ui.focus_composer();
    for typed in 0..40 {
        ui.act(|window, cx| window.input("word ", cx));
        assert_clear(&mut ui, &format!("{typed} words"));
    }
    // The end of a line that wraps is drawn on it, not on the next.
    press(&mut ui, &["home", "up", "up", "up", "up", "end"]);
    assert_clear(&mut ui, "the first line's end");
}

/// The offer isn't over the cursor, or over the text before it.
fn assert_clear(ui: &mut Harness, after: &str) {
    ui.settle();
    let offer = ui.bounds_of(OFFER);
    let app = ui.app.clone();
    let cursor = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).composer_cursor(cx)
    });
    let cursor = cursor.expect("the cursor is drawn");
    assert!(
        offer.bottom() <= cursor.top()
            || offer.top() >= cursor.bottom()
            || cursor.right() < offer.left(),
        "after {after} the cursor is at {cursor:?}, the offer at {offer:?}"
    );
}

/// Text selected in a file by the keyboard goes in by whole lines, and says
/// when it isn't what the agent finds on disk.
#[test]
fn lines_of_a_file_go_in_the_message() {
    let (_dir, mut ui) = open("add-file-lines");
    ui.click("open-surface-files");
    wait(&mut ui, "files-entry-src");
    ui.click("files-entry-src");
    wait(&mut ui, "files-entry-src/a.rs");
    ui.click("files-entry-src/a.rs");
    ui.wait_until("its text", |_, cx, app| app.open_file(cx).is_some());
    ui.settle();
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let editor = app.read(cx).file_editor(cx).expect("a file's text");
        editor.update(cx, |editor, cx| editor.focus(window, cx));
    });
    press(&mut ui, &["down", "down", "shift-down", "shift-end"]);
    wait(&mut ui, OFFER);
    ui.act(|window, cx| window.press("secondary-shift-l", cx));
    wait(&mut ui, "composer-quote-1");
    let saved = "> src/a.rs:3-4\n> ```rs\n> 3a\n> 3é\n> ```\n\n";
    assert_eq!(message(&mut ui), saved.trim_end());

    ui.act(|window, cx| {
        let editor = app.read(cx).file_editor(cx).expect("a file's text");
        editor.update(cx, |editor, cx| editor.focus(window, cx));
    });
    press(&mut ui, &["up", "up", "up", "up", "home"]);
    ui.act(|window, cx| window.input("zero ", cx));
    press(&mut ui, &["shift-home"]);
    wait(&mut ui, OFFER);
    ui.click(OFFER);
    wait(&mut ui, "composer-quote-2");
    ui.shot("unsaved");
    let unsaved = "> src/a.rs:1 (unsaved)\n> ```rs\n> zero one\n> ```";
    assert_eq!(message(&mut ui), format!("{saved}{unsaved}"));
}

/// Over a phone's page the panel hides the message box, so it offers the lines
/// itself, and goes away as they are added.
#[test]
fn on_a_phone_the_panel_offers_its_lines() {
    let (_dir, mut ui) = open("add-on-a-phone");
    ui.cx.update(|cx| cx.set_global(AsPage));
    show_changes(&mut ui);
    scale_window(&mut ui, 100, PHONE);
    let mut is_over = false;
    ui.act(|_, cx| is_over = PanelLayout::is_over(cx));
    if !is_over {
        ui.act(|_, cx| PanelLayout::toggle(cx));
    }
    ui.settle();
    drag_lines(&mut ui, "modified", 3, 4);
    wait(&mut ui, "panel-offer");
    ui.shot("offered");
    finger(&mut ui, "panel-offer", Duration::from_millis(50));
    wait(&mut ui, "composer-quote-1");
    ui.shot("added");
    ui.act(|window, cx| {
        assert!(!PanelLayout::is_over(cx), "the message box is in sight");
        window.input("why?", cx);
    });
    assert!(message(&mut ui).ends_with("\n\nwhy?"));
}
