//! The title bar's way back from a child session to the one it was opened
//! from.

use gpui_kit::{point, ScrollDelta};

use super::*;

/// The Agents tab's row of session `id`.
fn agent_row(id: &str) -> &'static str {
    Box::leak(format!("agents-item-local-{id}").into_boxed_str())
}

fn wait_for_shown(ui: &mut Harness, id: &str) {
    ui.wait_for_session(id, |session| session.id().as_str() == id);
}

/// A lead's Agents tab opens a worker's worker directly, and Back returns
/// to the lead, whose tab is scrolled as it was left.
/// Opened a level at a time instead, each Back goes up one, by the key as
/// by the button, and the lead has none. A child opened from a session
/// that isn't above it goes to its starter, until that is deleted.
#[test]
fn back_goes_to_the_session_above_that_opened_the_child() {
    let (mut ui, _home) = start_lead("back");
    let fake = ui.fake();
    let mut pr = linked_pr("github.com", 1234, "Lexer", PullRequestLinkOrigin::Agent);
    pr.watched = true;
    let others: Vec<String> = (0..30).map(|ix| format!("task-{ix}")).collect();
    for id in &others {
        fake.start_session("new-2", id, id, Started::Idle);
    }
    fake.start_session("new-2", "parser", "Write the parser", Started::Idle);
    fake.start_session("parser", "lexer", "Write the lexer", Started::Working);
    fake.edit_pull_requests(&SessionId::from("lexer"), |set| set.linked.push(pr));
    ui.click("approval-allow-once");
    ui.wait_for_session("the lead's turn to end", |session| {
        session.state() == &RunState::Idle
    });
    ui.toggle_panel_key();
    advance_until(&mut ui, Duration::from_secs(1), "the tree", |ui| {
        ui.label("panel-tab-agents").as_deref() == Some("Agents · 31")
    });
    ui.act(|window, _| assert!(!is_visible(window, "title-back"), "nothing above a lead"));
    let down = ScrollDelta::Pixels(point(px(0.), px(-400.)));
    ui.act(|window, cx| window.scroll("agents", down, cx));
    ui.settle();
    let seen = agent_row("task-15");
    let left_at = ui.bounds_of(seen);
    ui.click(seen);
    wait_for_shown(&mut ui, "task-15");
    ui.click("title-back");
    wait_for_shown(&mut ui, "new-2");
    ui.settle();
    assert_eq!(ui.bounds_of(seen), left_at, "scrolled as it was left");

    let up = ScrollDelta::Pixels(point(px(0.), px(5000.)));
    ui.act(|window, cx| window.scroll("agents", up, cx));
    ui.settle();
    ui.click(agent_row("lexer"));
    wait_for_shown(&mut ui, "lexer");
    // Opened again from its own row, it still goes back there.
    ui.search_sidebar("lexer");
    ui.click("session-local-lexer");
    ui.settle();
    ui.search_sidebar("");
    ui.settle();
    shots(&mut ui, "worker");
    ui.act(|window, cx| window.hover("title-back", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("tooltip");
    stays_in_a_narrow_bar(&mut ui);
    ui.act(|window, cx| window.press(BACK, cx));
    wait_for_shown(&mut ui, "new-2");

    ui.click(agent_row("parser"));
    wait_for_shown(&mut ui, "parser");
    ui.click(agent_row("lexer"));
    wait_for_shown(&mut ui, "lexer");
    // From the composer, which has the keyboard, with a message in it.
    ui.type_in("half a message");
    ui.act(|window, cx| window.press(BACK, cx));
    wait_for_shown(&mut ui, "parser");
    ui.act(|window, cx| window.press(BACK, cx));
    wait_for_shown(&mut ui, "new-2");
    ui.act(|window, cx| window.press(BACK, cx));
    ui.settle();
    wait_for_shown(&mut ui, "new-2");

    ui.search_sidebar("task-3");
    ui.click("session-local-task-3");
    wait_for_shown(&mut ui, "task-3");
    ui.search_sidebar("lexer");
    ui.click("session-local-lexer");
    wait_for_shown(&mut ui, "lexer");
    assert_eq!(ui.composer_text(), "half a message");
    ui.click("title-back");
    wait_for_shown(&mut ui, "parser");
    ui.click(agent_row("lexer"));
    wait_for_shown(&mut ui, "lexer");

    ui.search_sidebar("Write the parser");
    ui.act(|window, cx| window.right_click("session-local-parser", cx));
    click_menu_item(&mut ui, "Delete…");
    click_label(&mut ui, "Delete");
    ui.wait_until("no way back", |window, _, _| {
        !is_visible(window, "title-back")
    });
    wait_for_shown(&mut ui, "lexer");
}

/// At the narrowest window, between the sidebar and the panel held open,
/// the bar gives up its path but not Back, which leaves its PR and menu
/// their room. Leaves the window wide again.
fn stays_in_a_narrow_bar(ui: &mut Harness) {
    let resize = |ui: &mut Harness, width| {
        ui.act(|window, cx| {
            window.resize(size(px(width), px(800.)));
            window.bounds_changed(cx);
        });
        ui.settle();
    };
    resize(ui, 720.);
    ui.shot("narrow-rail");
    ui.act(|window, cx| {
        window.press("secondary-b", cx);
        window.press("secondary-alt-b", cx);
    });
    ui.settle();
    ui.wait_until("the bar without its path", |window, _, _| {
        !is_visible(window, "title-text")
    });
    let (bar, back) = (ui.bounds_of("title-bar"), ui.bounds_of("title-back"));
    let menu = ui.bounds_of("session-menu");
    assert!(bar.left() <= back.left(), "{back:?} in {bar:?}");
    // Its icon, 16 px, shows whole; a wide font may cut the frame around it.
    let icon_right = menu.center().x + px(8.);
    assert!(icon_right <= bar.right(), "{menu:?} in {bar:?}");
    ui.act(|window, _| {
        assert!(is_usable(window, "title-back") && is_visible(window, "title-pr"));
    });
    ui.shot("narrow");
    resize(ui, 1200.);
}

/// The shortcut that goes back.
const BACK: &str = if cfg!(target_os = "macos") {
    "cmd-["
} else {
    "alt-left"
};
