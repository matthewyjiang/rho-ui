//! The session's suggested next message in the empty composer.

use super::{history::tap, panel_focus::composer_focused, *};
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
    ui.act(|window, cx| window.press("tab", cx));
    assert_eq!(ui.composer_text(), LONG);
    shots(&mut ui, "long-taken");
    ui.act(|window, cx| window.press("tab", cx));
    assert!(!composer_focused(&mut ui), "the next Tab moves on");
    assert_eq!(ui.composer_text(), LONG);
    assert_eq!(ui.fake().prompts(id.as_str()), sent, "nothing is sent");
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
    ui.click("add-to-prompt");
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

/// On a phone, Use puts the suggestion in the box and leaves the keyboard
/// down, and a finger that lands just beside it takes it too.
#[test]
fn use_takes_the_suggestion_on_a_phone() {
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
    scale_window(&mut ui, 100, (390., 844.));
    let height = ui.bounds_of("composer").size.height;
    for (text, name) in [(SHORT, "short"), (LONG, "long")] {
        suggest(&mut ui, text);
        assert_eq!(ui.bounds_of("composer").size.height, height, "{name}");
        shots(&mut ui, name);
        let reach = ui.bounds_of("composer-suggestion-reach");
        let send = ui.bounds_of("composer-send");
        assert!(reach.bottom() <= send.top(), "{reach:?} over {send:?}");
        let reach = reach.size;
        assert!(
            reach.width >= px(44.) && reach.height >= px(44.),
            "{reach:?}"
        );
        tap(&mut ui, &"composer-suggestion-reach".into());
        assert_eq!(ui.composer_text(), text);
        assert!(!composer_focused(&mut ui), "the keyboard stays down");
        shots(&mut ui, &format!("{name}-used"));
        ui.focus_composer();
        ui.act(|window, cx| window.press("secondary-z", cx));
        ui.act(Window::blur);
    }
}
