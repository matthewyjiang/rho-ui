//! The transcript from the keyboard: what folds in it is one Tab stop, and
//! Page Up and Page Down scroll it.

use gpui_kit::{Pixels, SharedString};

use super::agents_tab::tab_to;
use super::sidebar_keys::{highlighted, press};
use super::*;

/// Checks the highlighted line is whole in the transcript's view.
fn assert_in_view(ui: &mut Harness, what: &str) {
    let line = ui.bounds_of("row-highlight");
    let view = ui.bounds_of("transcript");
    assert!(
        line.top() >= view.top() && line.bottom() <= view.bottom(),
        "{what}: {line:?} in {view:?}"
    );
}

/// A finished turn opens from its header, its work from its summary, and a
/// step from its line, each still in view once what it opened has grown.
/// Escape goes to the prompt, and a click on a line takes the keyboard from
/// there.
#[test]
fn a_turns_work_opens_from_the_keyboard() {
    let script = Script {
        replay_turns: 3,
        ..Script::default()
    };
    let mut ui = Harness::start("transcript-keys", script);
    ui.open_old_session();
    ui.settle();
    tab_to(&mut ui, "transcript");
    assert_eq!(
        highlighted(&mut ui).as_deref(),
        Some("worked-2"),
        "the header nearest the prompt"
    );
    press(&mut ui, "up");
    assert_eq!(highlighted(&mut ui).as_deref(), Some("worked-1"));
    press(&mut ui, "down");

    press(&mut ui, "enter");
    ui.settle();
    ui.settle();
    assert_eq!(highlighted(&mut ui).as_deref(), Some("worked-2"));
    assert_in_view(&mut ui, "the open turn's header");
    press(&mut ui, "down");
    assert_eq!(highlighted(&mut ui).as_deref(), Some("work-summary"));
    press(&mut ui, "space");
    press(&mut ui, "down");
    assert_eq!(highlighted(&mut ui).as_deref(), Some("step-line"));
    press(&mut ui, "enter");
    ui.settle();
    assert_in_view(&mut ui, "the open step");
    ui.act(|window, _| {
        let step = window.find("row-highlight").bounds();
        let open = (0..40).any(|ix| {
            let id = SharedString::from(format!("details-{ix}"));
            is_visible(window, id.clone()) && window.find(id).bounds().top() >= step.top()
        });
        assert!(open, "the step's details show");
    });
    shots(&mut ui, "step");

    press(&mut ui, "escape");
    assert_eq!(highlighted(&mut ui), None);
    ui.act(|window, cx| window.input("hello", cx));
    assert_eq!(ui.composer_text(), "hello");
    ui.click("work-summary");
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        assert!(view.read(cx).view_focus_handle().is_focused(window));
    });
}

/// As a turn's working folds, the highlight goes from a step in it to its
/// header.
#[test]
fn the_highlight_goes_to_the_header_its_step_folds_behind() {
    let mut ui = Harness::start("transcript-keys-fold", Script::default());
    ui.click("new-session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the process to run", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    // The daemon's own turn thinks and answers, then runs on until a steer.
    ui.fake().finish_background(&SessionId::from("new-1"), 0);
    ui.wait_until("its thought", |window, _, _| {
        window.try_find("step-line").is_some()
    });
    tab_to(&mut ui, "transcript");
    assert_eq!(highlighted(&mut ui).as_deref(), Some("step-line"));
    ui.send_from_elsewhere("new-1", "thanks", Send::Steer);
    ui.wait_for_session("the turn's end", |session| {
        session.state() == &RunState::Idle
    });
    ui.frame();
    assert_eq!(highlighted(&mut ui).as_deref(), Some("worked-1"));
}

/// The row that folds cards opens to the first of them, and a card to its
/// body.
#[test]
fn cards_open_from_the_keyboard() {
    let script = Script {
        old_cards: true,
        ..Script::default()
    };
    let mut ui = Harness::start("card-keys", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    let fold = "rail-fold-card-n-pr-102";
    ui.wait_until("the cards", |window, _, _| is_visible(window, fold));
    tab_to(&mut ui, "transcript");
    for _ in 0..12 {
        if highlighted(&mut ui).as_deref() == Some(fold) {
            break;
        }
        press(&mut ui, "up");
    }
    assert_eq!(highlighted(&mut ui).as_deref(), Some(fold));
    press(&mut ui, "enter");
    ui.frame();
    let card = highlighted(&mut ui).expect("a card that was folded");
    let key = card.strip_suffix("-line-0").expect("a card's first row");
    let body = SharedString::from(format!("{key}-detail"));
    press(&mut ui, "enter");
    ui.frame();
    ui.act(|window, _| assert!(is_visible(window, body), "{card} opens"));
    shots(&mut ui, "open");
}

/// Page Up and Page Down in the composer scroll the transcript, over many
/// short rows too, and back to its end; but in a text longer than the
/// composer shows, they move through that. Enter opens no line they scrolled
/// away, but brings the highlight to one on screen.
#[test]
fn page_keys_in_the_composer_scroll_the_transcript() {
    let script = Script {
        replay_turns: 12,
        ..Script::default()
    };
    let mut ui = Harness::start("page-keys", script);
    ui.open_old_session();
    // Older history would number the turns anew.
    ui.load_whole_history();
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        let scroller = view.read(cx).transcript().scroller().clone();
        scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
    });
    ui.settle();
    let scrolled = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            let scroller = view.read(cx).transcript().scroller().clone();
            scroller.read(cx).is_scrolled_up()
        })
    };
    // The headers on screen, and where.
    let headers = |ui: &mut Harness| -> Vec<(usize, Pixels)> {
        let shown = ui.cx.update_window(ui.window, |_, window, _| {
            let shown = (0..12).filter_map(|turn| {
                let id = SharedString::from(format!("worked-{turn}"));
                is_visible(window, id.clone()).then(|| (turn, window.find(id).bounds().top()))
            });
            shown.collect()
        });
        shown.expect("window is open")
    };
    let end = headers(&mut ui);
    press(&mut ui, "pageup");
    ui.settle();
    assert!(scrolled(&mut ui), "a page up from the end");
    let page = ui.bounds_of("transcript").size.height - px(48.);
    let up = headers(&mut ui);
    for (turn, top) in &up {
        if let Some((_, was)) = end.iter().find(|(at, _)| at == turn) {
            assert_eq!(*top, *was + page, "turn {turn}");
        }
    }
    assert!(up[0].0 < end[0].0, "older turns show: {up:?} after {end:?}");
    press(&mut ui, "pagedown");
    ui.settle();
    assert!(!scrolled(&mut ui), "back at the end");
    assert_eq!(headers(&mut ui), end);

    let text = ["line"; 20].join("\n");
    ui.act(|window, cx| window.input(&text, cx));
    ui.settle();
    press(&mut ui, "pageup");
    ui.settle();
    assert!(!scrolled(&mut ui), "the composer's own text scrolls");

    tab_to(&mut ui, "transcript");
    let last = |ui: &mut Harness| headers(ui).last().map(|(turn, _)| format!("worked-{turn}"));
    let end = last(&mut ui);
    assert_eq!(highlighted(&mut ui), end);
    press(&mut ui, "pageup");
    press(&mut ui, "pageup");
    ui.settle();
    let nearest = last(&mut ui);
    assert_ne!(nearest, end);
    press(&mut ui, "enter");
    ui.settle();
    assert_eq!(highlighted(&mut ui), nearest);
    assert_in_view(&mut ui, "the nearest header");
    ui.act(|window, _| assert!(!is_visible(window, "work-summary"), "nothing opens"));
}

/// With reduced motion a turn opens in one frame, which pushes its header
/// out of the view that follows the end; the header comes back.
#[test]
fn a_header_stays_in_view_as_its_turn_opens_at_once() {
    let script = Script {
        replay_turns: 3,
        ..Script::default()
    };
    let mut ui = Harness::start("transcript-keys-still", script);
    ui.cx.update(|cx| cx.set_reduce_motion(true));
    ui.open_old_session();
    // Every step's details open, more than the list draws out of view.
    tab_to(&mut ui, "transcript");
    for key in ["enter", "down", "enter"] {
        press(&mut ui, key);
        ui.settle();
    }
    for _ in 0..5 {
        press(&mut ui, "down");
        press(&mut ui, "enter");
        ui.settle();
    }
    for _ in 0..6 {
        press(&mut ui, "up");
    }
    assert_eq!(highlighted(&mut ui).as_deref(), Some("worked-2"));
    press(&mut ui, "enter");
    ui.settle();
    for _ in 0..3 {
        press(&mut ui, "pagedown");
        ui.settle();
    }
    // The last header right at the top.
    let above = ui.bounds_of("worked-2").top() - ui.bounds_of("transcript").top();
    ui.act(|window, cx| {
        let mut fits = window.viewport_size();
        fits.height -= above - px(8.);
        window.resize(fits);
        window.bounds_changed(cx);
    });
    ui.settle();
    tab_to(&mut ui, "transcript");
    assert_in_view(&mut ui, "the shut turn's header");
    press(&mut ui, "enter");
    for _ in 0..3 {
        ui.frame();
    }
    assert_eq!(highlighted(&mut ui).as_deref(), Some("worked-2"));
    assert_in_view(&mut ui, "the open turn's header");
}
