//! The session's suggested next message in the empty composer.

use gpui_kit::{point, InputEvent as _, MouseButton, ScrollDelta, ScrollEvent};

use super::{history::tap_at, panel_focus::composer_focused, *};
use crate::{keys::AsPage, window_fit::on_phone::OnPhone};

const SHORT: &str = "run the whole suite, then commit it";
const LONG: &str = "run the whole suite, fix whatever fails, then commit it with a message that \
    names the bug and push it to a branch of its own for me to look at";

/// The button that takes the suggestion, there while the box shows one.
const TAKE: &str = "composer-suggestion";

fn suggest(ui: &mut Harness, text: &str) {
    let id = ui.session().id().clone();
    ui.fake().suggest(&id, Some(text));
    ui.wait_for_session("the suggestion", |session| {
        session.suggestion() == Some(text)
    });
    ui.settle();
}

fn shows(ui: &mut Harness) -> bool {
    let mut shows = false;
    ui.act(|window, _| shows = is_visible(window, TAKE));
    shows
}

/// Tab puts the whole suggestion in the box and no more, however long it is
/// held: the focus leaves the box on the next press, and one undo empties
/// it. Neither the suggestion's coming nor its going changes the box's
/// height, and nothing is sent.
#[test]
fn tab_takes_the_suggestion_once() {
    let mut ui = Harness::start("suggestion", Script::default());
    replied(&mut ui);
    let id = ui.session().id().clone();
    let sent = ui.fake().prompts(id.as_str());
    ui.focus_composer();
    let height = ui.bounds_of("composer").size.height;
    suggest(&mut ui, SHORT);
    assert_eq!(ui.bounds_of("composer").size.height, height);
    shots(&mut ui, "short");
    ui.act(|window, cx| {
        window.key_down("tab", false, cx);
        window.key_down("tab", true, cx);
        window.key_down("tab", true, cx);
    });
    assert_eq!(ui.composer_text(), SHORT);
    assert!(composer_focused(&mut ui), "a held Tab stays in the box");
    assert_eq!(ui.bounds_of("composer").size.height, height);
    shots(&mut ui, "short-taken");
    ui.act(|window, cx| {
        window.key_up("tab", cx);
        window.press("secondary-z", cx);
    });
    assert_eq!(ui.composer_text(), "");
    assert!(shows(&mut ui), "the box is empty again");

    suggest(&mut ui, LONG);
    assert_eq!(ui.bounds_of("composer").size.height, height);
    shots(&mut ui, "long");
    for (width, scale) in [(1200., 100), (390., 100), (1200., 150)] {
        scale_window(&mut ui, scale, (width, 844.));
        let key = ui.bounds_of(TAKE).center();
        let text = point(ui.bounds_of("composer").center().x, key.y);
        for (where_, at) in [("text", text), ("key", key)] {
            ui.act(|window, cx| window.pointer_move(at, None, cx));
            ui.cx.advance_clock(Duration::from_secs(1));
            ui.settle();
            shots(&mut ui, &format!("long-{width}-{scale}-{where_}"));
            assert_eq!(ui.label("suggestion-preview").as_deref(), Some(LONG));
            let preview = ui.bounds_of("suggestion-preview");
            let composer = ui.bounds_of("composer");
            assert!(
                preview.left() >= composer.left()
                    && preview.right() <= composer.right()
                    && preview.bottom() < composer.top(),
                "{preview:?} above {composer:?}"
            );
            assert_eq!(ui.composer_text(), "");
        }
    }
    scale_window(&mut ui, 100, (1200., 800.));
    ui.act(|window, cx| window.press("tab", cx));
    assert_eq!(ui.composer_text(), LONG);
    shots(&mut ui, "long-taken");
    ui.act(|window, cx| window.press("tab", cx));
    assert!(!composer_focused(&mut ui), "the next Tab moves on");
    assert_eq!(ui.composer_text(), LONG);
    assert_eq!(ui.fake().prompts(id.as_str()), sent, "nothing is sent");
}

/// Rho allows up to 200 characters. A short window at a large scale can
/// fit only part of that above the composer.
#[test]
fn the_end_of_a_tall_preview_is_in_reach() {
    let mut ui = Harness::start("suggestion-scroll", Script::default());
    replied(&mut ui);
    scale_window(&mut ui, 150, (390., 480.));
    suggest(&mut ui, &"compare both plans, ".repeat(10));
    let key = ui.bounds_of(TAKE).center();
    ui.act(|window, cx| window.pointer_move(key, None, cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
    ui.shot("start");
    let preview = ui.bounds_of("suggestion-preview");
    assert!(
        preview.top() >= px(0.) && preview.bottom() < ui.bounds_of("composer").top(),
        "{preview:?}"
    );
    let text = ui.bounds_of("suggestion-words");
    assert!(text.bottom() > preview.bottom());
    ui.act(|window, cx| {
        // Straight up from the key, over the preview's Tab hint.
        let position = point(key.x, preview.center().y);
        window.pointer_move(position, None, cx);
        let scroll = ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), -text.size.height)),
            ..Default::default()
        };
        window.dispatch_event(scroll.to_platform_input(), cx);
    });
    ui.settle();
    ui.shot("end");
    assert!(ui.bounds_of("suggestion-words").bottom() <= preview.bottom());
}

/// The key sits right after the suggestion's last letter, or after the "…"
/// of a long one, at any UI scale, and only it takes a click: beside it, the
/// click is the text box's.
#[test]
fn the_key_follows_the_text() {
    let mut ui = Harness::start("suggestion-key", Script::default());
    replied(&mut ui);
    for percent in [100, 150] {
        set_ui_scale(&mut ui, percent);
        suggest(&mut ui, SHORT);
        let key = ui.bounds_of(TAKE);
        let y = key.center().y;
        for x in [key.left() - px(30.), key.right() + px(30.)] {
            ui.act(Window::blur);
            ui.act(|window, cx| {
                window.pointer_move(point(x, y), None, cx);
                window.pointer_down(point(x, y), MouseButton::Left, cx);
                window.pointer_up(point(x, y), MouseButton::Left, cx);
            });
            assert_eq!(ui.composer_text(), "", "{percent}%");
            assert!(composer_focused(&mut ui), "{percent}%");
        }

        ui.click(TAKE);
        assert_eq!(ui.composer_text(), SHORT);
        ui.frame();
        let app = ui.app.clone();
        let end = ui.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            view.read(cx).composer_text_end(SHORT.len(), cx)
        });
        let end = end.expect("the text is drawn");
        let gap = (key.left() - end.left()) * 100. / f32::from(percent);
        assert!(gap >= px(7.) && gap <= px(9.5), "{percent}%: {gap:?}");
        assert!((y - end.center().y).abs() <= px(1.), "{percent}%");
        ui.act(|window, cx| window.press("secondary-z", cx));

        suggest(&mut ui, LONG);
        let (long, row) = (ui.bounds_of(TAKE), ui.bounds_of("composer"));
        assert_eq!(long.size, key.size, "{percent}%");
        assert!(long.right() < row.right() && long.left() > key.left());
    }
}

/// The box shows a suggestion only while it is empty, and only its own
/// session's, until a turn starts.
#[test]
fn a_suggestion_gives_way() {
    let mut ui = Harness::start("suggestion-gives-way", Script::default());
    new_session_with(&mut ui, "list files");
    ui.wait_for_session("the approval", |session| !session.inputs().is_empty());
    ui.click("approval-allow-once");
    ui.wait_for_session("the reply", |session| session.state() == &RunState::Idle);
    suggest(&mut ui, SHORT);
    let row = SharedString::from(format!("session-local-{}", ui.session().id().as_str()));

    ui.type_in(" ");
    assert!(!shows(&mut ui), "a space is typed");
    ui.act(|window, cx| window.press("backspace", cx));
    assert!(shows(&mut ui), "it is deleted");

    let message = ui.bounds_of("user-0");
    ui.select_and_copy(message);
    ui.click("composer-offer");
    assert!(!shows(&mut ui), "a passage is quoted");
    ui.click("composer-quote-1-remove");
    assert!(shows(&mut ui), "the quote is removed");

    ui.click("session-local-old");
    ui.wait_for_session("the other session", |session| {
        session.id().as_str() == "old" && !session.is_replaying()
    });
    assert!(!shows(&mut ui), "another session is open");
    ui.act(|window, cx| window.click(row.clone(), cx));
    ui.wait_until("the suggestion again", |window, _, _| {
        is_visible(window, TAKE)
    });

    ui.send("list files");
    ui.wait_for_session("the approval", |session| !session.inputs().is_empty());
    assert!(!shows(&mut ui), "a turn runs");
    assert_eq!(ui.session().suggestion(), None);
}

/// On a phone, the arrow puts the suggestion in the box and leaves the
/// keyboard down, and a finger that lands just below it does too.
#[test]
fn a_tap_takes_the_suggestion_on_a_phone() {
    let _phone = OnPhone::new();
    let mut ui = Harness::start("suggestion-phone", Script::default());
    ui.wait_until("the page", |window, _, _| {
        is_visible(window, "toggle-sidebar")
    });
    ui.cx.update(|cx| cx.set_global(AsPage));
    ui.toggle_pane("toggle-sidebar");
    ui.click("session-local-old");
    ui.wait_until("the session, open to change", |window, _, _| {
        is_usable(window, "config-panel")
    });
    let id = ui.session().id().clone();
    let prompts = ui.fake().prompts(id.as_str());
    // Upright, and what the keyboard leaves of one on its side, where the text
    // shares the row of the buttons.
    for (page, size) in [("", (390., 844.)), ("strip-", (667., 149.))] {
        scale_window(&mut ui, 100, size);
        let height = ui.bounds_of("composer").size.height;
        for (text, name) in [(SHORT, "short"), (LONG, "long")] {
            let name = format!("{page}{name}");
            suggest(&mut ui, text);
            assert_eq!(ui.bounds_of("composer").size.height, height, "{name}");
            shots(&mut ui, &name);
            let key = ui.bounds_of(TAKE);
            let reach = ui.bounds_of("composer-suggestion-reach");
            ui.act(|window, _| {
                let row = window.within("composer").find("input-state").bounds();
                assert!(
                    reach.left() >= row.left() && reach.right() <= row.right(),
                    "{name}: {reach:?} leaves {row:?} for the buttons beside it"
                );
            });
            if page.is_empty() {
                let send = ui.bounds_of("composer-send");
                assert!(reach.bottom() <= send.top(), "{reach:?} over {send:?}");
            }
            assert!(
                reach.size.width >= px(44.) && reach.size.height >= px(44.),
                "{reach:?}"
            );
            tap_at(&mut ui, point(key.center().x, reach.bottom() - px(1.)));
            assert_eq!(ui.composer_text(), text);
            assert_eq!(ui.fake().prompts(id.as_str()), prompts);
            assert!(!composer_focused(&mut ui), "the keyboard stays down");
            shots(&mut ui, &format!("{name}-used"));
            ui.focus_composer();
            ui.act(|window, cx| window.press("secondary-z", cx));
            ui.act(Window::blur);
        }
    }
}
