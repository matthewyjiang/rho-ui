//! The button that goes to what waits for the user on a surface out of view.

use rho_ui_core::{
    fake_daemon::{
        surface::{FAILED_EVENT, REFUSED_EVENT},
        StreamPart,
    },
    surface::Target,
};
use serde_json::{json, Value};

use super::{
    live_line::{is_seen, wheel},
    panel_focus::composer_focused,
    surfaces::{is_enabled, tab_to, BASIC_CATALOG, RHO_CATALOG},
    *,
};
use crate::surface_view::{element_id, Part};

const SESSION: &str = "new-1";
const BUTTON: &str = "jump-to-needs-you";

fn prose(topic: &str, paragraphs: usize) -> String {
    let texts = [
        "The worker for the sign-in page finished its last round. It moved the form out of the dialog, kept the old links working and removed two helpers that nothing used any more.",
        "Start-up on the largest project went from 2.9 to 1.1 seconds. Most of that was reading the index before the first frame; it now loads in the background and the list fills in as it arrives.",
        "Three of the tests that failed by chance waited for the wrong thing. Each now waits for what it checks, and ran two hundred times without a failure.",
        "Next I\'ll look at the export command and at the two guide pages that are still missing their screenshots.",
    ];
    let body = (0..paragraphs).map(|n| texts[n % texts.len()].to_owned());
    std::iter::once(format!("**{topic}**"))
        .chain(body)
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The running turn does `parts`, then ends with the reply `text`.
fn ends(ui: &mut Harness, parts: &[StreamPart<'_>], text: &str) {
    let id = SessionId::from(SESSION);
    for part in parts {
        ui.fake().stream(&id, *part);
    }
    ui.fake().stream(&id, StreamPart::Reply(text));
    ui.fake().stream(&id, StreamPart::Done(text));
    ui.wait_for_session("the turn's end", |session| {
        session.state() == &RunState::Idle
    });
    ui.settle();
}

fn asks(ui: &mut Harness, prompt: &str) {
    ui.send(prompt);
    ui.wait_for_session("the turn", |session| session.state().is_busy());
}

fn section(id: &str) -> SharedString {
    element_id("board", Part::Control(&Target::new(id)))
}

fn sees(ui: &mut Harness, id: &str) -> bool {
    let mut seen = false;
    ui.act(|window, _| seen = is_visible(window, section(id)));
    seen
}

/// A session whose second turn shows `messages`, between long replies.
fn between_replies(name: &'static str, messages: &[Value]) -> Harness {
    let script = Script {
        // For a session to go to and come back.
        replay_turns: 20,
        ..Script::default()
    };
    let mut ui = Harness::start(name, script);
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("the first turn", |session| session.state().is_busy());
    ends(&mut ui, &[], &prose("Last night", 14));
    asks(&mut ui, "stream");
    let shown = StreamPart::Surface("ui-1", "board", messages);
    ends(&mut ui, &[shown], "Three things need a decision from you.");
    asks(&mut ui, "stream");
    ends(&mut ui, &[], &prose("The export command", 12));
    ui
}

/// One of a surface's components.
fn text(id: &str, text: &str) -> Value {
    json!({"id":id,"component":"Text","text":text})
}

/// The components of a section `id` that waits or not, with one button.
fn asks_for(id: &str, waiting: &[&str]) -> [Value; 4] {
    let waits = waiting.contains(&id);
    [
        json!({"id":id,"component":"Collapsible","@catalogId":RHO_CATALOG,"title":id,
            "actions":[format!("{id}_ok")],"content":format!("{id}_body"),"waits":waits}),
        text(&format!("{id}_body"), "More about it."),
        json!({"id":format!("{id}_ok"),"component":"Button","child":format!("{id}_ok_label"),
            "action":{"event":{"name":format!("{id}_ok")}}}),
        text(&format!("{id}_ok_label"), "OK"),
    ]
}

/// The surface "board", of `components`.
fn surface(components: &[Value]) -> Vec<Value> {
    vec![json!({"version":"1.0","createSurface":{"surfaceId":"board",
        "catalogId":BASIC_CATALOG,"components":components}})]
}

/// A board three windows tall, whose first section waits.
fn tall() -> Vec<Value> {
    let ids: Vec<String> = (0..60).map(|n| format!("item{n}")).collect();
    let mut components = vec![json!({"id":"root","component":"Column","children":ids})];
    for id in &ids {
        components.extend(asks_for(id, &["item0"]));
    }
    surface(&components)
}

/// Lets a glide to a part end: it is found, then glides.
fn land(ui: &mut Harness) {
    for _ in 0..4 {
        ui.settle();
    }
}

fn is_open(ui: &mut Harness, id: &str) -> bool {
    let mut open = false;
    ui.act(|window, _| {
        open = (window.try_find(section(id))).is_some_and(|title| title.expanded() == Some(true));
    });
    open
}

fn shortcut(ui: &mut Harness) {
    let key = if cfg!(target_os = "macos") {
        "cmd-shift-u"
    } else {
        "alt-u"
    };
    ui.act(|window, cx| window.press(key, cx));
    land(ui);
}

/// The button is there while no waiting part is in view, also with the rest
/// of its board in view. An answered part doesn't wait, also in the view made
/// as the session is opened again, until its turn ends without taking it off
/// the board.
#[test]
fn the_button_shows_while_what_waits_is_out_of_view() {
    let mut ui = between_replies("needs-you-shows", &tall());
    asks(&mut ui, "stream");
    land(&mut ui);
    assert!(is_seen(&mut ui, BUTTON), "it is above the view");
    ui.click(BUTTON);
    land(&mut ui);
    assert!(sees(&mut ui, "item0"));
    assert!(!is_seen(&mut ui, BUTTON), "it is in view");
    wheel(&mut ui, -900.);
    assert!(sees(&mut ui, "item30") && is_seen(&mut ui, BUTTON));

    ui.click(BUTTON);
    land(&mut ui);
    let answer = section("item0_ok");
    ui.act(|window, cx| window.click(answer.clone(), cx));
    ui.wait_for_daemon("the answer", |fake| {
        fake.surface_actions(&SessionId::from(SESSION)).len() == 1
    });
    wheel(&mut ui, -900.);
    assert!(!is_seen(&mut ui, BUTTON), "it is answered");
    ui.open_old_session();
    ui.open_working();
    ui.click("session-local-new-1");
    ui.wait_for_session("the board again", |session| {
        session.id().as_str() == SESSION && !session.is_replaying()
    });
    land(&mut ui);
    assert!(!is_seen(&mut ui, BUTTON), "it is still answered");
    ends(&mut ui, &[], "Done.");
    land(&mut ui);
    assert!(is_seen(&mut ui, BUTTON), "the agent left it on the board");
}

/// A part waits again if its answer didn't get to the session, but not on a
/// surface the session no longer has, which takes no other.
#[test]
fn a_part_waits_again_if_its_answer_fails() {
    for (name, event, waits) in [
        ("needs-you-failed", FAILED_EVENT, true),
        ("needs-you-stale", REFUSED_EVENT, false),
    ] {
        let mut components = vec![json!({"id":"root","component":"Column","children":["ask"]})];
        components.extend(asks_for("ask", &["ask"]));
        components[3]["action"]["event"]["name"] = event.into();
        let mut ui = between_replies(name, &surface(&components));
        ui.click(BUTTON);
        land(&mut ui);
        let answer = section("ask_ok");
        ui.act(|window, cx| window.click(answer.clone(), cx));
        ui.wait_for_daemon("the answer", |fake| {
            fake.surface_actions(&SessionId::from(SESSION)).len() == 1
        });
        ui.wait_until("its end", |window, _, _| {
            let says = window.find(answer.clone()).label() == Some("OK");
            says && is_enabled(window, &answer) == waits
        });
        wheel(&mut ui, -4000.);
        assert_eq!(is_seen(&mut ui, BUTTON), waits, "{event}");
    }
}

/// As the view scrolls past a part, the button goes once and comes once.
#[test]
fn the_button_does_not_flicker_as_a_part_scrolls_past() {
    let mut ui = between_replies(
        "needs-you-edge",
        &surface(
            &std::iter::once(json!({"id":"root","component":"Column","children":["ask"]}))
                .chain(asks_for("ask", &["ask"]))
                .collect::<Vec<_>>(),
        ),
    );
    let height = ui.bounds_of("transcript").size.height;
    ui.click(BUTTON);
    land(&mut ui);
    let top = |ui: &mut Harness| ui.bounds_of(section("ask")).top();
    let start = top(&mut ui);
    wheel(&mut ui, -80.);
    let mut seen = vec![is_seen(&mut ui, BUTTON)];
    // Up past both edges, by less than a line at a time near each.
    let mut scrolled = px(-80.);
    while scrolled < height + px(80.) {
        let near = start + scrolled < start + px(40.) || scrolled > height - px(120.);
        let step = if near { 6. } else { 60. };
        wheel(&mut ui, step);
        scrolled += px(step);
        seen.push(is_seen(&mut ui, BUTTON));
    }
    seen.dedup();
    assert_eq!(seen, [true, false, true]);
}

/// A board whose waiting parts are in plain sight, in a shut section of a tab
/// that doesn't show, and in a dialog.
fn hidden(waiting: &[&str]) -> Vec<Value> {
    let mut components = vec![
        json!({"id":"root","component":"Column","children":["plain","beside","tabs","dialog"]}),
        json!({"id":"tabs","component":"Tabs","tabs":[
            {"title":"One","child":"first"},{"title":"Two","child":"second"}]}),
        text("first", "Nothing here."),
        json!({"id":"second","component":"Column","children":["outer","aside"]}),
        json!({"id":"outer","component":"Collapsible","@catalogId":RHO_CATALOG,
            "title":"outer","content":"both"}),
        json!({"id":"both","component":"Column","children":["inner","next"]}),
        json!({"id":"dialog","component":"Modal","trigger":"opens","content":"body"}),
        json!({"id":"body","component":"Column","children":["before","asked"]}),
        text("before", &prose("Earlier decisions", 14)),
        text("opens", "More"),
    ];
    for id in ["plain", "beside", "inner", "next", "aside", "asked"] {
        components.extend(asks_for(id, waiting));
    }
    surface(&components)
}

/// A press goes to the next waiting part in the board's order. It opens the
/// part and what hides it, a tab, a section or a dialog, and nothing beside
/// them. The composer keeps its text and the keyboard.
#[test]
fn a_press_brings_out_the_next_part_alone() {
    let mut ui = between_replies("needs-you-press", &hidden(&["plain", "inner", "asked"]));
    ui.type_in("half a thought");
    let press = |ui: &mut Harness| {
        wheel(ui, -4000.);
        ui.click(BUTTON);
        land(ui);
    };
    press(&mut ui);
    assert!(sees(&mut ui, "plain") && is_open(&mut ui, "plain"));
    assert!(!sees(&mut ui, "outer"), "the other tab waits for its turn");
    assert!(composer_focused(&mut ui));

    press(&mut ui);
    assert!(sees(&mut ui, "inner") && is_open(&mut ui, "inner"));
    assert!(composer_focused(&mut ui));

    press(&mut ui);
    let dialog = element_id("board", Part::Modal(&Target::new("dialog")));
    ui.act(|window, _| assert!(is_visible(window, dialog.clone())));
    assert!(sees(&mut ui, "asked") && is_open(&mut ui, "asked"));
    ui.act(|window, cx| window.press("escape", cx));
    land(&mut ui);
    assert!(composer_focused(&mut ui), "once the dialog is shut");

    for beside in ["beside", "next", "aside"] {
        assert!(!is_open(&mut ui, beside), "{beside} stays shut");
    }
    let app = ui.app.clone();
    ui.act(|_, cx| {
        let view = app.read(cx).active_session().expect("the session");
        assert_eq!(view.read(cx).composer_text(cx), "half a thought");
    });
}

/// The question in the dialog is the only one: nothing else on the board
/// could hide the jump while the dialog is open.
#[test]
fn the_jump_returns_when_the_dialog_closes() {
    let mut ui = between_replies("needs-you-dialog", &hidden(&["asked"]));
    ui.click(BUTTON);
    land(&mut ui);
    assert!(sees(&mut ui, "asked"));
    assert!(
        !is_seen(&mut ui, BUTTON),
        "the dialog is showing the question"
    );
    ui.act(|window, cx| window.press("escape", cx));
    land(&mut ui);
    assert!(is_seen(&mut ui, BUTTON), "the question is hidden again");
}

/// A press brings out a part that a long list leaves out: it clears a search
/// that doesn't find the part, but no other, and shows all rows.
#[test]
fn a_press_brings_out_a_row_of_a_long_list() {
    let ids: Vec<String> = (0..30).map(|n| format!("item{n}")).collect();
    let mut components = vec![json!({"id":"root","component":"List","children":ids})];
    for id in &ids {
        components.extend(asks_for(id, &["item25"]));
    }
    let mut ui = between_replies("needs-you-list", &surface(&components));
    let field = element_id("board", Part::Search(&Target::new("root")));
    let mut press_after = |typed: &str| {
        for _ in 0..40 {
            let mut is_there = false;
            ui.act(|window, _| is_there = is_visible(window, field.clone()));
            if is_there {
                break;
            }
            wheel(&mut ui, 200.);
        }
        ui.act(|window, cx| {
            window.click(field.clone(), cx);
            window.press("secondary-a", cx);
            window.input(typed, cx);
        });
        ui.settle();
        assert!(!sees(&mut ui, "item25"), "{typed:?} leaves it out");
        ui.click(BUTTON);
        land(&mut ui);
        assert!(sees(&mut ui, "item25") && is_open(&mut ui, "item25"));
        assert!(!is_seen(&mut ui, BUTTON));
        let mut value = None;
        ui.act(|window, _| value = window.find(field.clone()).value().map(str::to_owned));
        value.unwrap_or_default()
    };
    // Every row says "item", so this one is past the first of those found.
    assert_eq!(press_after("item"), "item");
    assert_eq!(press_after("item3"), "");
}

/// The shortcut goes on with a part in view, and round to the first. The
/// button used from the keyboard takes it along to the part's title.
#[test]
fn the_keyboard_goes_from_part_to_part() {
    let ids = ["one", "two"];
    let mut components = vec![json!({"id":"root","component":"Column","children":ids})];
    components.extend(ids.iter().flat_map(|id| asks_for(id, &ids)));
    let mut ui = between_replies("needs-you-keys", &surface(&components));
    ui.focus_composer();
    shortcut(&mut ui);
    assert_eq!(ids.map(|id| is_open(&mut ui, id)), [true, false]);
    shortcut(&mut ui);
    assert_eq!(ids.map(|id| is_open(&mut ui, id)), [true, true]);
    assert!(composer_focused(&mut ui));

    wheel(&mut ui, -4000.);
    tab_to(&mut ui, &BUTTON.into());
    ui.act(|window, cx| window.press("enter", cx));
    land(&mut ui);
    ui.act(|window, _| assert_eq!(window.find(section("one")).focused(), Some(true)));
}

/// If an update removes both the last stop and an earlier question, the
/// next press still goes forward rather than wrapping to the first one.
#[test]
fn the_next_question_survives_removals() {
    let ids = ["a", "b", "c", "d"];
    let mut components = vec![json!({"id":"root","component":"Column","children":ids})];
    components.extend(ids.iter().flat_map(|id| asks_for(id, &ids)));
    let mut ui = between_replies("needs-you-next", &surface(&components));
    for id in ["a", "b", "c"] {
        shortcut(&mut ui);
        assert!(is_open(&mut ui, id));
    }
    asks(&mut ui, "stream");
    let update = json!({"version":"1.0","updateComponents":{"surfaceId":"board",
        "components":[{"id":"root","component":"Column","children":["a","d"]}]}});
    ends(
        &mut ui,
        &[StreamPart::Surface("ui-2", "board", &[update])],
        "Two left.",
    );
    shortcut(&mut ui);
    assert!(is_open(&mut ui, "d"));
}

/// A call that waits for an answer on its surface counts without a marked
/// part, until it has the answer. The button's arrow is as far from its end
/// as from its top, and stays by the end on a phone's taller button.
#[test]
fn a_call_that_waits_shows_the_button() {
    let mut ui = Harness::start("needs-you-call", Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("the first turn", |session| session.state().is_busy());
    ends(&mut ui, &[], &prose("Last night", 14));
    asks(&mut ui, "ui");
    let form = element_id("deploy", Part::Panel);
    ui.wait_until("the form", |window, _, _| is_visible(window, form.clone()));
    assert!(!is_seen(&mut ui, BUTTON));
    wheel(&mut ui, 4000.);
    assert!(is_seen(&mut ui, BUTTON));
    let arrow_to_end =
        |ui: &mut Harness| ui.bounds_of(BUTTON).right() - ui.bounds_of("needs-arrow").right();
    let arrow_to_top =
        |ui: &mut Harness| ui.bounds_of("needs-arrow").top() - ui.bounds_of(BUTTON).top();
    // A larger scale leaves the button's border as thin as it was.
    for percent in [125, 100] {
        set_ui_scale(&mut ui, percent);
        ui.settle();
        assert_eq!(arrow_to_end(&mut ui), arrow_to_top(&mut ui), "{percent}%");
    }
    let desktop = ui.bounds_of(BUTTON).size;
    let _phone = crate::window_fit::on_phone::OnPhone::new();
    scale_window(&mut ui, 100, (844., 390.));
    land(&mut ui);
    let phone = ui.bounds_of(BUTTON).size;
    assert!(phone.width < desktop.width, "no words on a sideways phone");
    assert!(arrow_to_end(&mut ui) < arrow_to_top(&mut ui));
    assert!(phone.width.min(phone.height) >= crate::design::FINGER);
    tab_to(&mut ui, &BUTTON.into());
    ui.act(|window, cx| window.press("enter", cx));
    land(&mut ui);
    ui.act(|window, _| assert!(is_visible(window, form.clone())));
    ui.act(|window, cx| window.input("api", cx));
    let send = element_id("deploy", Part::Control(&Target::new("deploy")));
    ui.settle();
    ui.act(|window, _| assert!(is_enabled(window, &send), "typing reaches the form"));
    assert!(!is_seen(&mut ui, BUTTON));
    ends(&mut ui, &[], "Never mind.");
    wheel(&mut ui, 4000.);
    assert!(!is_seen(&mut ui, BUTTON), "the call is over");
}
