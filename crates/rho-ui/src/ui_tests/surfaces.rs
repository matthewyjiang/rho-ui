//! The surfaces a session's `ui` tool shows, drawn and operated in the
//! transcript. The fake daemon's prompt "ui" shows a form its call waits
//! on, "widen" changes it, "gallery" shows every component of the basic
//! catalog, and "board" a lead's bulletin board.

use gpui_kit::component::message_scroller::MessageScrollerState;
use rho_ui_core::{
    fake_daemon::surface::{BOARD_SURFACE, REFUSED_EVENT},
    surface::Target,
};
use serde_json::json;

use super::*;
use crate::surface_view::{element_id, Part};

/// The ID of what draws the component `component` of `surface`.
fn control(surface: &str, component: &str) -> SharedString {
    element_id(surface, Part::Control(&Target::new(component)))
}

/// Whether element `id` is drawn at all. A surface is one transcript row,
/// so a tall one is drawn whole while only part of it is in view.
fn is_drawn(window: &Window, id: &SharedString) -> bool {
    window.try_find(id.clone()).is_some()
}

/// Whether button `id` is drawn and can be pressed.
fn is_enabled(window: &Window, id: &SharedString) -> bool {
    window
        .try_find(id.clone())
        .is_some_and(|button| button.disabled() != Some(true))
}

/// Scrolls the transcript to its first row, so the top of a surface taller
/// than the window is in view.
fn scroll_to_top(ui: &mut Harness) {
    scroll(ui, |scroller, cx| {
        scroller.scroll_to_item(0, cx);
    });
}

/// Scrolls the transcript to its end, so the foot of a surface taller than
/// the window is in view.
fn scroll_to_end(ui: &mut Harness) {
    scroll(ui, MessageScrollerState::scroll_to_end);
}

/// Scrolls the transcript as `by` does.
fn scroll(
    ui: &mut Harness,
    by: impl FnOnce(&mut MessageScrollerState, &mut gpui_kit::Context<'_, MessageScrollerState>),
) {
    let app = ui.app.clone();
    let scroller = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).transcript().scroller().clone()
    });
    ui.cx.update(|cx| scroller.update(cx, by));
    ui.frame();
}

/// A waiting `ui` call's form draws under the call, its button disabled
/// until the form's check passes, and while a number field holds text
/// that is not a number, which stays out of the data model. What the user
/// types and picks reaches the session with the button's event. The form
/// stays in the transcript, usable, after its turn folds; a later call
/// that changes it changes its controls, and it says so once the session
/// refuses an action from it.
#[test]
fn a_form_sends_what_the_user_entered_and_stays_usable() {
    let mut ui = Harness::start("surface-form", Script::default());
    let (name, deploy) = (control("deploy", "name"), control("deploy", "deploy"));
    new_session_with(&mut ui, "ui");
    ui.wait_until("the form", |window, _, _| {
        is_visible(window, name.clone()) && is_visible(window, deploy.clone())
    });
    ui.act(|window, _| {
        assert!(!is_enabled(window, &deploy), "the service has no name yet");
    });
    shots(&mut ui, "empty");

    ui.act(|window, cx| {
        window.click(name.clone(), cx);
        window.input("api", cx);
    });
    ui.wait_until("the check to pass", |window, _, _| {
        is_enabled(window, &deploy)
    });
    ui.act(|window, cx| window.click(control("deploy", "notify"), cx));
    let production = element_id("deploy", Part::Option(&Target::new("env"), 1));
    ui.act(|window, cx| window.click(production, cx));

    let (timeout, problem) = (
        control("deploy", "timeout"),
        element_id("deploy", Part::Problem(&Target::new("timeout"))),
    );
    // Kit's number input masks what it takes, so the text that is not
    // yet a number is a lone sign, in place of the "30" the form holds.
    // Its text is centred, so the click lands mid-text: move to the end
    // before deleting.
    ui.act(|window, cx| {
        window.click(timeout.clone(), cx);
        window.press("right", cx);
        window.press("right", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.input("-", cx);
    });
    ui.wait_until("the number field to refuse the text", |window, _, _| {
        // Cancel too: each event of this form sends its whole data model.
        is_visible(window, problem.clone())
            && !is_enabled(window, &deploy)
            && !is_enabled(window, &control("deploy", "cancel"))
    });
    shots(&mut ui, "not-a-number");
    ui.act(|window, cx| {
        window.press("backspace", cx);
        window.input("30", cx);
    });
    ui.wait_until("the number field to take the text", |window, _, _| {
        !is_drawn(window, &problem) && is_enabled(window, &deploy)
    });
    shots(&mut ui, "filled");

    ui.act(|window, cx| window.click(deploy.clone(), cx));
    let session = ui.session().id().clone();
    ui.wait_for_daemon("the action", |fake| {
        !fake.surface_actions(&session).is_empty()
    });
    let sent = ui.fake().surface_actions(&session).remove(0);
    assert_eq!(sent.surface, "deploy");
    assert_eq!(sent.action["action"]["name"], "deploy");
    assert_eq!(
        sent.action["action"]["context"],
        json!({"name": "api", "env": ["production"]})
    );
    let model = sent.data_model.expect("the form sends its data model");
    let model = &model["surfaces"]["deploy"];
    assert_eq!(
        (&model["notify"], &model["timeout"]),
        (&json!(false), &json!("30")),
        "the number field kept its text out of the model"
    );

    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle
    });
    assert_eq!(last_reply(&mut ui), "you sent deploy");
    // The turn's working folds; the form does not fold with it.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the working folded", |window, _, _| {
        !is_visible(window, "step-1") && is_visible(window, name.clone())
    });

    widen(&mut ui, &session);

    // The form takes no action while one is on its way.
    let refuse = control("deploy", "stale");
    ui.wait_until("the second action answered", |window, _, _| {
        is_enabled(window, &refuse)
    });
    ui.act(|window, cx| window.click(refuse.clone(), cx));
    ui.wait_for_daemon("the refused action", |fake| {
        fake.surface_actions(&session).len() == 3
    });
    let names: Vec<_> = ui
        .fake()
        .surface_actions(&session)
        .iter()
        .map(|sent| sent.action["action"]["name"].clone())
        .collect();
    assert_eq!(names, ["deploy", "deploy", REFUSED_EVENT]);
    // The line is the panel's last, which can sit below the window.
    let stale = element_id("deploy", Part::Stale);
    ui.wait_until("the form to say it is out of date", |window, _, _| {
        is_drawn(window, &stale)
    });
    ui.act(|window, _| {
        assert!(
            !is_enabled(window, &deploy),
            "a stale form takes no more actions"
        );
    });
    ui.shot("stale");
}

/// While a number field holds text that is not a number, a button whose
/// event reads what the user entered is disabled, and one whose event reads
/// none of it, as a form's Cancel, still sends it.
#[test]
fn a_button_that_sends_no_input_works_while_a_number_is_invalid() {
    let mut ui = Harness::start("surface-cancel", Script::default());
    let (submit, cancel) = (control("gallery", "primary"), control("gallery", "plain"));
    let number = control("gallery", "number");
    let problem = element_id("gallery", Part::Problem(&Target::new("number")));
    new_session_with(&mut ui, "gallery");
    ui.wait_until("the gallery", |window, _, _| is_drawn(window, &number));
    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle
    });
    // Past the turn's fold, so the clicks land where the form stays.
    ui.cx.advance_clock(Duration::from_secs(1));
    scroll_to_top(&mut ui);
    ui.act(|window, cx| {
        window.click(number.clone(), cx);
        window.press("right", cx);
        window.press("right", cx);
        window.press("backspace", cx);
        window.press("backspace", cx);
        window.input("-", cx);
    });
    ui.wait_until("the number field to refuse the text", |window, _, _| {
        is_drawn(window, &problem) && !is_enabled(window, &submit)
    });
    ui.act(|window, _| assert!(is_enabled(window, &cancel)));

    scroll_to_end(&mut ui);
    ui.act(|window, cx| window.click(cancel.clone(), cx));
    let session = ui.session().id().clone();
    ui.wait_for_daemon("the action", |fake| {
        !fake.surface_actions(&session).is_empty()
    });
    let sent = ui.fake().surface_actions(&session).remove(0);
    assert_eq!(sent.action["action"]["name"], "plain");
    assert_eq!(sent.data_model, None);
}

/// Sends the prompt "widen", whose call raises the form's replicas to 20
/// and names the service's example `web`: the form moves under it, its
/// controls changed. The form's middle replica, sent with Deploy, is about
/// 10 of 1 to 20; of the old 1 to 10, it was about 5.
fn widen(ui: &mut Harness, session: &SessionId) {
    let (name, deploy) = (control("deploy", "name"), control("deploy", "deploy"));
    let replicas = control("deploy", "replicas");
    ui.send("widen");
    ui.wait_until("the widened form", |window, _, _| {
        window
            .try_find(name.clone())
            .is_some_and(|name| name.placeholder() == Some("web"))
            && is_visible(window, replicas.clone())
    });
    ui.act(|window, cx| window.click(replicas.clone(), cx));
    ui.act(|window, cx| window.click(deploy.clone(), cx));
    ui.wait_for_daemon("the second action", |fake| {
        fake.surface_actions(session).len() == 2
    });
    let sent = ui.fake().surface_actions(session).remove(1);
    let model = sent.data_model.expect("the form sends its data model");
    let slid = model["surfaces"]["deploy"]["replicas"].as_f64();
    assert!(
        slid.is_some_and(|replicas| (10.0..=11.0).contains(&replicas)),
        "{slid:?}"
    );
}

/// Every component of the basic catalog draws, in tabs that switch. A
/// session the daemon detached as fallen behind carries on from its
/// cursor in the same view, and across a restart, after its saved turn:
/// the tab picked and the turn unfolded stay, and the surface is drawn
/// once.
#[test]
fn the_gallery_draws_and_survives_falling_behind_and_restarts() {
    let mut ui = Harness::start("surface-gallery", Script::default());
    new_session_with(&mut ui, "gallery");
    let short = control("gallery", "short");
    let inputs = [
        short.clone(),
        control("gallery", "secret"),
        control("gallery", "agree"),
        element_id("gallery", Part::Option(&Target::new("one"), 1)),
        element_id("gallery", Part::Option(&Target::new("many"), 1)),
        // A toggle group does not register itself; its chips do.
        element_id("gallery", Part::Option(&Target::new("chips"), 0)),
        element_id("gallery", Part::SliderValue(&Target::new("volume"))),
        control("gallery", "primary"),
        control("gallery", "modal"),
    ];
    ui.wait_until("the gallery", |window, _, _| is_drawn(window, &short));
    // Each input is drawn with the surface; `find` names one that is not,
    // with every element that is.
    ui.act(|window, _| {
        for id in inputs {
            let _found = window.find(id);
        }
    });
    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "inputs");

    ui.act(|window, cx| window.click(control("gallery", "modal"), cx));
    let modal = element_id("gallery", Part::Modal(&Target::new("modal")));
    ui.wait_until("the modal", |window, _, _| is_drawn(window, &modal));
    ui.shot("modal");

    scroll_to_top(&mut ui);
    ui.act(|window, cx| window.within(control("gallery", "tabs")).click(1usize, cx));
    let picture = control("gallery", "picture");
    ui.wait_until("the media tab", |window, _, _| {
        is_drawn(window, &picture) && !is_drawn(window, &short)
    });
    shots(&mut ui, "media");

    ui.toggle_turn("worked-0");
    // The `ui` call, a step of its own.
    ui.wait_until("the turn's working", |window, _, _| {
        is_visible(window, "step-1")
    });
    let app = ui.app.clone();
    let view = ui
        .cx
        .update(|cx| app.read(cx).active_session().expect("a session is open"));
    let session = ui.session().id().clone();
    ui.fake().fall_behind(&session);
    ui.wait_for_daemon("the session attached again", |fake| {
        fake.attaches(session.as_str()) == 2
    });
    ui.wait_for_session("the session caught up", |session| !session.is_replaying());
    ui.frame();
    let same = ui
        .cx
        .update(|cx| app.read(cx).active_session() == Some(view.clone()));
    assert!(same, "the same view follows the session");
    let panel = element_id("gallery", Part::Panel);
    ui.act(|window, _| {
        assert!(is_drawn(window, &picture), "the media tab stays picked");
        assert!(!is_drawn(window, &short));
        assert!(is_visible(window, "step-1"), "the turn stays unfolded");
        assert_eq!(window.find_all(panel.clone()).len(), 1);
    });
    ui.shot("caught-up");

    ui.fake().restart();
    ui.wait_for_daemon("the session resumed after its turn", |fake| {
        fake.resumes(session.as_str()) == 1
    });
    ui.wait_for_session("the session caught up", |session| !session.is_replaying());
    ui.frame();
    ui.act(|window, _| {
        assert!(is_drawn(window, &picture), "the media tab stays picked");
        assert!(is_visible(window, "step-1"), "the turn stays unfolded");
        assert_eq!(window.find_all(panel.clone()).len(), 1);
    });
}

/// A lead's bulletin board, as rho's `ui` host sends it: it shows as a
/// short list, a line an item, and a click opens an item under its line,
/// in the board, without a word to the daemon, and in view though the
/// transcript follows its end. The diagram fits the board. A line's answer
/// sends the action the lead reads.
#[test]
fn a_leads_board_opens_its_items_in_place() {
    let mut ui = open_board("surface-board");
    let panel = element_id(BOARD_SURFACE, Part::Panel);
    let recommended = control(BOARD_SURFACE, "q1_children_1");
    let [q1, workstreams] = ["q1_more", "workstreams"].map(Target::new);
    ui.act(|window, _| {
        let board = window.find(panel.clone()).bounds();
        assert!(board.size.height < px(COLLAPSED_BOARD), "{board:?}");
        assert!(!is_open(window, &q1) && !is_open(window, &workstreams));
    });
    shots(&mut ui, "collapsed");
    scroll_to_end(&mut ui);

    let was = top_of(&mut ui, &q1);
    toggle(&mut ui, &q1);
    ui.act(|window, _| {
        let board = window.find(panel.clone()).bounds();
        let line = window.find(recommended.clone()).bounds();
        let details = window.find(details(&q1)).bounds();
        let next = window.find(control(BOARD_SURFACE, "q2_more")).bounds();
        assert!(
            line.bottom() <= details.top()
                && details.bottom() <= next.top()
                && board.left() <= details.left()
                && details.right() <= board.right(),
            "between its line {line:?} and the next {next:?} of {board:?}: {details:?}"
        );
    });
    assert_eq!(
        top_of(&mut ui, &q1),
        was,
        "its line stays under the pointer"
    );
    shots(&mut ui, "expanded");
    toggle(&mut ui, &q1);

    toggle(&mut ui, &workstreams);
    let text = ElementId::from(control(BOARD_SURFACE, "workstreams_content"));
    // Kit's text view and the one it wraps both carry the text's ID, so
    // its figure is found by its path rather than within it.
    let in_text = |window: &Window, id: &'static str| {
        window
            .find_all(id)
            .into_iter()
            .find(|found| found.path().contains(&text))
    };
    ui.wait_until("the board's diagram", |window, _, _| {
        in_text(window, "diagram-0").is_some()
    });
    ui.act(|window, _| {
        let board = window.find(panel.clone()).bounds();
        let figure = in_text(window, "picture")
            .expect("the diagram's picture")
            .bounds();
        assert!(
            figure.size.height > px(0.)
                && figure.left() >= board.left()
                && figure.right() <= board.right(),
            "the diagram fits the board {board:?}: {figure:?}"
        );
        let view = window.find("transcript").bounds();
        let line = window
            .find(element_id(BOARD_SURFACE, Part::Control(&workstreams)))
            .bounds();
        assert!(
            line.top() >= view.top() && figure.bottom() <= view.bottom(),
            "the diagram scrolls into {view:?} under its line {line:?}: {figure:?}"
        );
    });
    shots(&mut ui, "workstreams");
    toggle(&mut ui, &workstreams);

    ui.act(|window, cx| window.click(recommended.clone(), cx));
    let session = ui.session().id().clone();
    ui.wait_for_daemon("the answer", |fake| {
        !fake.surface_actions(&session).is_empty()
    });
    let sent = ui.fake().surface_actions(&session);
    let sent: Vec<_> = sent.iter().map(|sent| &sent.action["action"]).collect();
    let [answer] = sent.as_slice() else {
        panic!("opening an item sends nothing: {sent:?}");
    };
    assert_eq!(answer["name"], "answer");
    assert_eq!(answer["surfaceId"], BOARD_SURFACE);
    assert_eq!(answer["sourceComponentId"], "q1_children_1");
    assert_eq!(
        answer["context"],
        json!({"item": "q1", "choice": "keyring"})
    );
}

/// What is open on a lead's board stays open as calls move the board under
/// them, or change it, which rho's `ui` host does by deleting it and
/// creating it again. An item that went while it was open comes back shut.
#[test]
fn a_leads_board_keeps_its_items_open_as_calls_change_it() {
    let mut ui = open_board("surface-board-calls");
    let panel = element_id(BOARD_SURFACE, Part::Panel);
    let recommended = control(BOARD_SURFACE, "q1_children_1");
    let [q1, q3] = ["q1_more", "q3_more"].map(Target::new);
    toggle(&mut ui, &q3);
    pin(&mut ui, &panel);
    ui.act(|window, _| assert!(is_open(window, &q3), "a call that moves the board"));

    toggle(&mut ui, &q1);
    ui.send("board answered");
    ui.wait_until("the answered question gone", |window, _, _| {
        !is_drawn(window, &recommended)
    });
    settle_board(&mut ui);
    ui.act(|window, _| {
        assert!(is_open(window, &q3), "a call that rebuilds the board");
        assert!(!is_open(window, &q1));
    });
    shots(&mut ui, "patch-kept-open");

    pin(&mut ui, &panel);
    ui.act(|window, _| {
        assert!(!is_drawn(window, &recommended), "the answer stays gone");
        assert!(is_open(window, &q3), "a call that moves the rebuilt board");
    });
    shots(&mut ui, "noop-move");

    ui.send("board again");
    ui.wait_until("the question back", |window, _, _| {
        is_drawn(window, &recommended)
    });
    ui.act(|window, _| {
        assert!(!is_open(window, &q1), "it went while it was open");
        assert!(is_open(window, &q3));
    });
}

/// What the board stays under with its ten items shut, in px: a line an
/// item, close together under their headings.
const COLLAPSED_BOARD: f32 = 600.;

/// A session of a window where the prompt "board" showed the board, its
/// turn finished.
fn open_board(name: &'static str) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1", "old"]);
    let machines = Machines {
        window: Some(size(px(1200.), px(800.))),
        ..Machines::default()
    };
    let mut ui = Harness::open_with(name, daemon.target(), Some(daemon), machines);
    new_session_with(&mut ui, "board");
    let panel = element_id(BOARD_SURFACE, Part::Panel);
    ui.wait_until("the board", |window, _, _| is_drawn(window, &panel));
    settle_board(&mut ui);
    ui
}

/// The ID of what the modal `modal` of the board shows.
fn details(modal: &Target) -> SharedString {
    element_id(BOARD_SURFACE, Part::Modal(modal))
}

/// Whether the modal `modal` of the board is open.
fn is_open(window: &Window, modal: &Target) -> bool {
    is_drawn(window, &details(modal))
}

/// Where the line of the modal `modal` of the board starts.
fn top_of(ui: &mut Harness, modal: &Target) -> Pixels {
    let line = element_id(BOARD_SURFACE, Part::Control(modal));
    let mut top = px(0.);
    ui.act(|window, _| top = window.find(line).bounds().top());
    top
}

/// Clicks the line of the modal `modal` of the board, and waits for it to
/// open, or shut.
fn toggle(ui: &mut Harness, modal: &Target) {
    let mut was = false;
    ui.act(|window, cx| {
        was = is_open(window, modal);
        window.click(element_id(BOARD_SURFACE, Part::Control(modal)), cx);
    });
    ui.wait_until("the item to turn", |window, _, _| {
        is_open(window, modal) != was
    });
}

/// Sends the prompt "board pinned", whose call changes nothing on the
/// board but shows it again: the board moves under it, drawn once.
fn pin(ui: &mut Harness, panel: &SharedString) {
    ui.send("board pinned");
    let prompt = settle_board(ui);
    ui.wait_until("the board under the newest call", |window, _, _| {
        let prompt = window.try_find(prompt.clone());
        let board = window.try_find(panel.clone());
        prompt
            .zip(board)
            .is_some_and(|(prompt, board)| board.bounds().top() > prompt.bounds().bottom())
    });
    ui.act(|window, _| assert_eq!(window.find_all(panel.clone()).len(), 1));
}

/// Waits for the board's turn to finish and fold, then scrolls its prompt,
/// the newest, to the top, the board in view under it. Returns the
/// prompt's ID.
fn settle_board(ui: &mut Harness) -> SharedString {
    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    let at = ui
        .session()
        .entries()
        .iter()
        .rposition(|entry| matches!(entry, Entry::User(_)))
        .expect("the prompt");
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| view.transcript().scroll_to_entry(at, cx));
    });
    ui.settle();
    SharedString::from(format!("user-{at}"))
}
