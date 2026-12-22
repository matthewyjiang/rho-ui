//! The sidebar's list from the keyboard: the search and the list walk a
//! highlight through the rows.

use super::*;

/// The element ID of the row with the highlight.
fn highlighted(ui: &mut Harness) -> Option<String> {
    ui.cx
        .update_window(ui.window, |_, window, _| {
            let highlight = window.try_find("row-highlight")?;
            // The row's hover card shares its ID, so the innermost is read.
            let row = highlight.path().iter().rev().nth(1)?.to_string();
            Some(row.trim_start_matches("context-menu-").to_owned())
        })
        .expect("window is open")
}

fn press(ui: &mut Harness, key: &str) {
    ui.act(|window, cx| window.press(key, cx));
}

/// Whether the sidebar's search has the keyboard.
fn searching(ui: &mut Harness) -> bool {
    let app = ui.app.clone();
    ui.cx
        .update_window(ui.window, |_, window, cx| {
            app.read(cx).sidebar_search(cx).is_focused(window)
        })
        .expect("window is open")
}

/// Opens the app on the sessions `titles`, each its own ID, listed in that
/// order.
fn start(name: &'static str, titles: &[&str]) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    // The one saved last lists first.
    for title in titles.iter().rev() {
        daemon.save_session(title, Path::new("/w"), title);
    }
    keep(&daemon, titles);
    let mut ui = Harness::open(name, daemon.target(), Some(daemon), Projects::default());
    let last = SharedString::from(format!("session-local-{}", titles[titles.len() - 1]));
    ui.wait_until("the sessions", |window, _, _| {
        is_visible(window, last.clone())
    });
    ui
}

/// Ctrl+P, a few letters and Enter open the first match, with the keyboard
/// in its composer; the arrows go to another match first. Escape goes back
/// to the prompt and opens nothing.
#[test]
fn the_search_opens_a_match_from_the_keyboard() {
    let mut ui = start("search-keys", &["parser", "lexer", "parser-tests"]);
    press(&mut ui, "secondary-p");
    assert_eq!(highlighted(&mut ui), None, "nothing typed, nothing to open");
    ui.act(|window, cx| window.input("lex", cx));
    assert_eq!(highlighted(&mut ui).as_deref(), Some("session-local-lexer"));
    press(&mut ui, "enter");
    ui.wait_for_session("the match", |session| session.id().as_str() == "lexer");
    ui.act(|window, cx| window.input("hello", cx));
    assert_eq!(ui.composer_text(), "hello");

    ui.search_sidebar("parser");
    let first = highlighted(&mut ui).expect("a match");
    press(&mut ui, "down");
    let second = highlighted(&mut ui).expect("the other match");
    assert_ne!(first, second);
    press(&mut ui, "down");
    assert_eq!(highlighted(&mut ui).as_ref(), Some(&second), "the last");
    shots(&mut ui, "second-match");
    press(&mut ui, "escape");
    ui.act(|window, cx| window.input("!", cx));
    assert_eq!(ui.composer_text(), "hello!");
    press(&mut ui, "secondary-p");
    press(&mut ui, "down");
    press(&mut ui, "enter");
    let id = second.trim_start_matches("session-local-").to_owned();
    ui.wait_for_session("the second match", |session| session.id().as_str() == id);
}

/// A row's menu opens from the keyboard, and the highlight stays with its
/// session as a pin moves it, then goes to a neighbor once it is deleted.
/// A rename gives the keyboard back, and its Enter doesn't open the row.
#[test]
fn the_highlight_follows_its_session() {
    let mut ui = start("row-highlight", &["a", "b", "c"]);
    press(&mut ui, "secondary-p");
    press(&mut ui, "down");
    let first = highlighted(&mut ui).expect("the first row");
    press(&mut ui, "down");
    let row = highlighted(&mut ui).expect("the second row");
    assert_ne!(first, row);
    let id = row.trim_start_matches("session-local-").to_owned();
    let top = |ui: &mut Harness, row: &str| ui.bounds_of(SharedString::from(row.to_owned())).top();
    assert!(top(&mut ui, &first) < top(&mut ui, &row));

    press(&mut ui, "shift-f10");
    ui.wait_until("the row's menu", |window, _, _| {
        menu_labels(window)
            .first()
            .is_some_and(|item| item == "Rename…")
    });
    ui.shot("menu");
    press(&mut ui, "down");
    press(&mut ui, "down");
    press(&mut ui, "enter");
    ui.wait_for_daemon("the pin", |fake| {
        matches!(fake.mark(&id), Some(SessionMark::Pinned { .. }))
    });
    ui.frame();
    assert!(top(&mut ui, &row) < top(&mut ui, &first), "pinned on top");
    assert!(searching(&mut ui), "the menu gives the keyboard back");
    assert_eq!(highlighted(&mut ui).as_ref(), Some(&row));

    // From the list this time, which a rename's box sits in.
    press(&mut ui, "tab");
    press(&mut ui, "menu");
    press(&mut ui, "down");
    press(&mut ui, "enter");
    ui.act(|window, cx| window.input("Renamed", cx));
    press(&mut ui, "enter");
    ui.wait_for_daemon("the title", |fake| {
        fake.title(&id).as_deref() == Some("Renamed")
    });
    let app = ui.app.clone();
    let open = ui.cx.update(|cx| app.read(cx).active_session().is_some());
    assert!(!open, "Enter saved the title and opened nothing");
    assert_eq!(highlighted(&mut ui).as_ref(), Some(&row));

    press(&mut ui, "shift-f10");
    press(&mut ui, "up");
    press(&mut ui, "enter");
    ui.wait_until("the question", |window, _, _| {
        window.try_find_by_label("Delete").is_some()
    });
    press(&mut ui, "tab");
    press(&mut ui, "enter");
    ui.wait_for_daemon("the deletion", |fake| fake.title(&id).is_none());
    let gone = SharedString::from(row);
    ui.wait_until("the row to go", |window, _, _| {
        window.try_find(gone.clone()).is_none()
    });
    ui.settle();
    assert_eq!(highlighted(&mut ui), Some(first), "the row in its place");
}

/// Tab goes from the search to the list, then past every row and button
/// in it. The shelves' headers fold from there, and Show more goes on to
/// the first session it shows. Collapsing the sidebar takes the keyboard
/// out of it.
#[test]
fn the_list_is_one_tab_stop() {
    let script = Script {
        past_sessions: 30,
        ..Script::default()
    };
    // Long quiet: all 32 sessions start settled.
    let mut ui = Harness::start_with("list-tab-stop", script, &[]);
    ui.wait_until("the settled entry", |window, _, _| {
        is_visible(window, "toggle-settled")
    });
    press(&mut ui, "secondary-p");
    press(&mut ui, "tab");
    assert_eq!(highlighted(&mut ui).as_deref(), Some("toggle-settled"));
    press(&mut ui, "enter");
    for _ in 0..26 {
        press(&mut ui, "down");
    }
    ui.settle();
    assert!(ui.label("more-settled").is_some(), "scrolled into view");
    press(&mut ui, "enter");
    ui.settle();
    assert_eq!(
        highlighted(&mut ui).as_deref(),
        Some("session-local-past-23")
    );
    ui.shot("more");
    press(&mut ui, "tab");
    assert_eq!(highlighted(&mut ui), None, "one Tab leaves the list");
    press(&mut ui, "shift-tab");
    assert_eq!(
        highlighted(&mut ui).as_deref(),
        Some("session-local-past-23"),
        "and one comes back to it"
    );
    press(&mut ui, "shift-tab");
    assert!(searching(&mut ui));
    press(&mut ui, "tab");
    press(&mut ui, "secondary-b");
    ui.settle();
    let app = ui.app.clone();
    let kept = ui.cx.update_window(ui.window, |_, window, cx| {
        app.read(cx).sidebar_has_keyboard(window, cx)
    });
    assert!(!kept.expect("window is open"), "collapsing hides the list");
}
