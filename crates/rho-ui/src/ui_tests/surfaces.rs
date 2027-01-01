//! The surfaces a session's `ui` tool shows, drawn and operated in the
//! transcript. The fake daemon's prompt "ui" shows a form its call waits
//! on, "widen" changes it, and "gallery" shows every component of the
//! basic catalog.

use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::{
    point, InputEvent as _, KeyDownEvent, Keystroke, ListOffset, MouseMoveEvent, Point,
    ScrollDelta, ScrollEvent,
};
use rho_ui_core::{
    fake_daemon::{surface::REFUSED_EVENT, StreamPart},
    session_list::LiveSession,
    surface::Target,
};
use serde_json::json;

use super::{panel_focus::composer_focused, *};
use crate::surface_view::{element_id, Part};

pub(super) const BASIC_CATALOG: &str =
    "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";
pub(super) const RHO_CATALOG: &str = "https://matthewyjiang.github.io/rho/a2ui/v1/catalog.json";

fn streaming(name: &'static str) -> (Harness, SessionId) {
    let mut ui = Harness::start(name, Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("the streaming turn", |session| session.state().is_busy());
    let session = ui.session().id().clone();
    (ui, session)
}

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
pub(super) fn is_enabled(window: &Window, id: &SharedString) -> bool {
    window
        .try_find(id.clone())
        .is_some_and(|button| button.disabled() != Some(true))
}

/// Presses Tab until `title`, a section's, has the keyboard.
pub(super) fn tab_to(ui: &mut Harness, title: &SharedString) {
    ui.act(|window, cx| {
        for _ in 0..200 {
            if window.find(title.clone()).focused() == Some(true) {
                return;
            }
            window.press("tab", cx);
        }
        panic!("Tab never reaches the title");
    });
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
pub(super) fn scroll_to_end(ui: &mut Harness) {
    scroll(ui, MessageScrollerState::scroll_to_end);
}

/// Scrolls the transcript as `by` does.
pub(super) fn scroll(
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

/// Space and Enter act on the same title after the panel changes height.
/// They disclose the body to the reader, not an answer to the session.
#[test]
fn a_section_opens_from_the_keyboard_without_answering() {
    let mut ui = Harness::start("surface-sections", Script::default());
    let title = control("details", "short");
    new_session_with(&mut ui, "sections");
    ui.wait_until("the title", |window, _, _| {
        is_visible(window, title.clone())
    });
    ui.act(|window, _| {
        assert_eq!(window.find(title.clone()).expanded(), Some(false));
    });
    tab_to(&mut ui, &title);
    for (key, expanded) in [("space", true), ("enter", false)] {
        ui.act(|window, cx| window.press(key, cx));
        ui.wait_until("the section changed", |window, _, _| {
            window.find(title.clone()).expanded() == Some(expanded)
        });
    }
    let session = ui.session().id().clone();
    let sent = ui.fake().surface_actions(&session);
    assert!(sent.is_empty(), "opening sends nothing: {sent:?}");
}

/// The buttons of a board's rows share both edges, also past a heading, and
/// go under the titles on a phone, where they would leave those too little.
/// A row whose labels don't fit side by side is as tall on its first frame
/// as it stays, or what the reader sees jumps as a surface appears.
#[test]
fn a_board_lays_out_its_buttons_as_it_appears() {
    let (mut ui, session) = streaming("surface-board");
    let (narrow, phone, wide) = ((340., 700.), (430., 700.), (1320., 700.));
    scale_window(&mut ui, 100, narrow);
    ui.fake().stream(&session, StreamPart::Surface("ask", "access", &[json!({
        "version":"1.0", "createSurface":{"surfaceId":"access",
        "catalogId":BASIC_CATALOG, "components":[
            {"id":"root","component":"Column","children":["access","merge","heading","docs"]},
            {"id":"merge","component":"Collapsible","@catalogId":RHO_CATALOG,
                "title":"Merge it?","actions":["yes","hold"],"content":"heading"},
            {"id":"yes","component":"Button","child":"yes_label","action":{"event":{"name":"yes"}}},
            {"id":"yes_label","component":"Text","text":"Merge"},
            {"id":"hold","component":"Button","child":"hold_label","action":{"event":{"name":"hold"}}},
            {"id":"hold_label","component":"Text","text":"Hold"},
            {"id":"heading","component":"Text","text":"## Action items"},
            {"id":"docs","component":"Collapsible","@catalogId":RHO_CATALOG,
                "title":"Update the docs","actions":["ok"],"content":"heading"},
            {"id":"ok","component":"Button","child":"ok_label","action":{"event":{"name":"ok"}}},
            {"id":"ok_label","component":"Text","text":"OK"},
            {"id":"access","component":"Collapsible","@catalogId":RHO_CATALOG,
                "title":"Who can access the preview?","actions":["invited","everyone"],"content":"invited_label"},
            {"id":"invited","component":"Button","child":"invited_label","action":{"event":{"name":"invited"}}},
            {"id":"invited_label","component":"Text","text":"Only invited people"},
            {"id":"everyone","component":"Button","child":"everyone_label","action":{"event":{"name":"everyone"}}},
            {"id":"everyone_label","component":"Text","text":"Everyone"}
        ]}}
    )]));
    let (first, second) = (control("access", "invited"), control("access", "everyone"));
    let below =
        |ui: &mut Harness| ui.bounds_of(second.clone()).top() - ui.bounds_of(first.clone()).top();
    // `wait_until` and `act` draw one frame, then look.
    ui.wait_until("the buttons", |window, _, _| is_drawn(window, &second));
    let stacked = below(&mut ui);
    assert!(stacked > px(0.), "each has a line as it appears");
    for ((width, height), expected) in [(wide, px(0.)), (phone, px(0.)), (narrow, stacked)] {
        ui.act(|window, cx| {
            window.resize(size(px(width), px(height)));
            window.bounds_changed(cx);
        });
        assert_eq!(below(&mut ui), expected, "at once at {width} px");
        let title = ui.bounds_of(control("access", "merge"));
        let [yes, hold, ok] = ["yes", "hold", "ok"].map(|id| ui.bounds_of(control("access", id)));
        let is_under = yes.top() >= title.bottom();
        assert_eq!(is_under, width < wide.0, "at {width} px");
        assert!((ok.left() - yes.left()).abs() < px(0.5), "{ok:?} {yes:?}");
        assert!(
            (ok.right() - hold.right()).abs() < px(0.5),
            "{ok:?} {hold:?}"
        );
    }
    ui.settle();
    assert_eq!(below(&mut ui), stacked, "and it stays");
}

/// A row given just the room its buttons take side by side keeps them on
/// one line at a display scale that ends that room within a device pixel,
/// also where some of them are a picker's options.
#[test]
fn a_row_with_room_for_its_buttons_keeps_one_line_at_every_display_scale() {
    let (mut ui, session) = streaming("surface-scales");
    let button = |id: &str| {
        [
            json!({"id":id,"component":"Button","child":format!("{id}_label"),
                "action":{"event":{"name":id}}}),
            json!({"id":format!("{id}_label"),"component":"Text","text":id}),
        ]
    };
    // An option is wider than a button of the same label. Were it not, the
    // picker would have room to spare, and could ask for more than its share.
    let sizes = ["S", "M", "L"].map(|size| json!({"label":size,"value":size}));
    let picker = json!({"id":"size","component":"ChoicePicker","displayStyle":"chips",
        "variant":"mutuallyExclusive","value":{"@path":"/size"},
        "options":sizes});
    let buttons = ["Now", "Soon", "Later"];
    let rows = [
        ("when", json!(buttons), buttons.map(button).concat()),
        (
            "size",
            json!(["size", "M"]),
            [vec![picker], button("M").to_vec()].concat(),
        ),
    ];
    for (surface, actions, mut components) in rows {
        components.push(json!({"id":"root","component":"Collapsible",
            "@catalogId":RHO_CATALOG,"title":"Which?","actions":actions,"content":"more"}));
        components.push(json!({"id":"more","component":"Text","text":"More"}));
        let create = json!({"version":"1.0", "createSurface":{"surfaceId":surface,
            "catalogId":BASIC_CATALOG, "components":components}});
        (ui.fake()).stream(&session, StreamPart::Surface(surface, surface, &[create]));
    }
    let option = |ix| element_id("size", Part::Option(&Target::new("size"), ix));
    let rows = [
        ("when", buttons.map(|id| control("when", id)).to_vec()),
        (
            "size",
            vec![option(0), option(1), option(2), control("size", "M")],
        ),
    ];
    ui.wait_until("both rows", |window, _, _| {
        (rows.iter().flat_map(|(_, row)| row)).all(|id| is_drawn(window, id))
    });
    scale_window(&mut ui, 100, (1320., 700.));
    for scale in [1., 1.25, 1.5, 1.75] {
        ui.cx.simulate_window_scale_factor_change(ui.window, scale);
        ui.frame();
        for (surface, row) in &rows {
            let title = ui.bounds_of(control(surface, "root"));
            for id in row {
                let bounds = ui.bounds_of(id.clone());
                assert!(
                    bounds.left() > title.right() && bounds.top() < title.bottom(),
                    "{id} is beside the title at {scale}: {bounds:?} {title:?}"
                );
            }
        }
    }
}

/// An update to a nested question must not release the outer answer,
/// even if the reader edited that answer's form in the meantime. Nor does an
/// edit open what they shut, also not a section that is in two tabs.
#[test]
fn a_section_keeps_its_answer_until_its_own_update() {
    let (mut ui, session) = streaming("surface-answers");
    let update = |id: &str, text: &str| {
        json!({"version":"1.0", "updateComponents": {
        "surfaceId":"plan", "components":[{"id":id,"component":"Text","text":text}]}})
    };
    let accept = control("plan", "accept");
    let reject = control("plan", "reject");
    ui.fake().stream(&session, StreamPart::Surface("ask", "plan", &[json!({
        "version":"1.0", "createSurface":{"surfaceId":"plan", "catalogId":BASIC_CATALOG, "components":[
            {"id":"root","component":"Collapsible","@catalogId":RHO_CATALOG,"title":"1. [Deploy?](https://example.org)","actions":["accept"],"content":"body","open":true},
            {"id":"accept","component":"Button","child":"yes","action":{"event":{"name":"deploy"}}},
            {"id":"yes","component":"Text","text":"Yes"},
            {"id":"body","component":"Column","children":["notify","reject","tabs"]},
            {"id":"notify","component":"CheckBox","label":"Notify","value":{"@path":"/notify"}},
            {"id":"reject","component":"Button","child":"no","action":{"event":{"name":"cancel"}}},
            {"id":"no","component":"Text","text":"No"},
            {"id":"tabs","component":"Tabs","tabs":[{"title":"All","child":"more"},{"title":"New","child":"more"}]},
            {"id":"more","component":"Collapsible","@catalogId":RHO_CATALOG,"title":"Logs","content":"log","open":true},
            {"id":"log","component":"Text","text":"Initial"}
        ]}}
    )]));
    ui.wait_until("the answer", |w, _, _| is_visible(w, reject.clone()));
    ui.act(|w, cx| {
        assert_eq!(w.find(control("plan", "root")).label(), Some("1. Deploy?"));
        w.click(accept.clone(), cx);
    });
    ui.wait_for_daemon("the answer arrived", |fake| {
        fake.surface_actions(&session).len() == 1
    });
    let more = control("plan", "more");
    ui.act(|w, cx| w.click(more.clone(), cx));
    ui.act(|w, cx| w.click(control("plan", "notify"), cx));
    ui.act(|w, _| assert_eq!(w.find(more.clone()).expanded(), Some(false)));
    ui.fake().stream(
        &session,
        StreamPart::Surface("logs", "plan", &[update("log", "Updated")]),
    );
    ui.wait_for_session("the nested update", |session| {
        session
            .entries()
            .iter()
            .any(|entry| matches!(entry,Entry::Surface(shown) if shown.call() == "logs"))
    });
    ui.act(|w, _| assert!(!is_enabled(w, &reject)));
    ui.fake().stream(
        &session,
        StreamPart::Surface("choice", "plan", &[update("no", "Cancel instead")]),
    );
    ui.wait_until("the changed answer", |w, _, _| is_enabled(w, &reject));
    assert_eq!(ui.fake().surface_actions(&session).len(), 1);
}

/// Choices beside titles send nothing by themselves. The button that sends
/// them locks each until its item changes or the turn ends; an item without a
/// choice stays open.
#[test]
fn choices_beside_titles_are_sent_together() {
    let (mut ui, session) = streaming("surface-choices");
    let item = |id: &str, title: &str| {
        json!({"id":id,"component":"Collapsible","@catalogId":RHO_CATALOG,
            "title":title,"actions":[format!("{id}_choice")],"content":"more"})
    };
    let picker = |id: &str| {
        json!({"id":format!("{id}_choice"),"component":"ChoicePicker","displayStyle":"chips",
            "variant":"mutuallyExclusive","value":{"@path":format!("/a/{id}")},
            "options":[{"label":"Yes","value":"yes"},{"label":"Later","value":"later"}]})
    };
    ui.fake().stream(&session, StreamPart::Surface("ask", "plan", &[json!({
        "version":"1.0", "createSurface":{"surfaceId":"plan", "catalogId":BASIC_CATALOG, "components":[
            {"id":"root","component":"Column","children":["merge","tag","docs","send"]},
            item("merge", "Merge it?"), picker("merge"),
            item("tag", "Tag it?"), picker("tag"),
            item("docs", "Update the docs"),
            {"id":"docs_choice","component":"Row","children":["done"]},
            {"id":"done","component":"CheckBox","label":"Done","value":{"@path":"/a/docs"}},
            {"id":"more","component":"Text","text":"More"},
            {"id":"send","component":"Button","child":"send_label","variant":"primary",
                "action":{"event":{"name":"send","context":{"a":{"@path":"/a"}}}}},
            {"id":"send_label","component":"Text","text":"Send"}
        ]}}
    )]));
    let option = |id: &str, ix| element_id("plan", Part::Option(&Target::new(id), ix));
    let [yes, later] = [0, 1].map(|ix| option("merge_choice", ix));
    let (tag, done) = (option("tag_choice", 1), control("plan", "done"));
    ui.wait_until("the choices", |window, _, _| {
        is_visible(window, done.clone())
    });
    ui.focus_composer();
    ui.act(|window, cx| window.click(control("plan", "merge"), cx));
    assert!(
        composer_focused(&mut ui),
        "a title beside a picker takes no keys"
    );
    ui.act(|window, cx| window.click(yes.clone(), cx));
    ui.act(|window, cx| window.click(later.clone(), cx));
    ui.act(|window, cx| window.click(done.clone(), cx));
    assert_eq!(ui.fake().surface_actions(&session).len(), 0);
    ui.act(|window, cx| window.click(control("plan", "send"), cx));
    ui.wait_for_daemon("the choices arrived", |fake| {
        fake.surface_actions(&session).len() == 1
    });
    assert_eq!(
        ui.fake().surface_actions(&session)[0].action["action"]["context"],
        json!({"a": {"merge": ["later"], "docs": true}})
    );
    let assert_open = |ui: &mut Harness, expected: [bool; 3]| {
        ui.act(|window, _| {
            let open = [&yes, &tag, &done].map(|id| is_enabled(window, id));
            assert_eq!(open, expected);
        });
    };
    assert_open(&mut ui, [false, true, false]);

    let retitled = json!({"version":"1.0", "updateComponents":{
        "surfaceId":"plan", "components":[item("merge", "Merge it on Monday?")]}});
    ui.fake()
        .stream(&session, StreamPart::Surface("next", "plan", &[retitled]));
    ui.wait_until("the changed item", |window, _, _| is_enabled(window, &yes));
    assert_open(&mut ui, [true, true, false]);

    ui.fake().stream(&session, StreamPart::Done(""));
    ui.wait_until("the turn's end", |window, _, _| is_enabled(window, &done));
}

/// A template's rows are known only by their place. The row that moves up
/// into an answered one's place starts shut and unanswered, also if only
/// what its button sends tells the two apart.
#[test]
fn a_row_does_not_take_the_answer_of_the_one_it_replaces() {
    let (mut ui, session) = streaming("surface-rows");
    let first = |component: &str| {
        SharedString::from(format!(
            "surface \"plan\" control {component:?} at \"/prs/0\""
        ))
    };
    let prs = |numbers: [u32; 2]| {
        json!({"version":"1.0", "updateDataModel": {"surfaceId":"plan",
            "value":{"prs": numbers.map(|number| json!({"number": number}))}}})
    };
    let rows = json!({"version":"1.0", "createSurface":{"surfaceId":"plan",
        "catalogId":BASIC_CATALOG, "components":[
        {"id":"root","component":"List","children":{"componentId":"pr","path":"/prs"}},
        {"id":"pr","component":"Collapsible","title":"Ready?","actions":["merge"],"content":"checks",
            "@catalogId":RHO_CATALOG},
        {"id":"checks","component":"Text","text":"All checks passed."},
        {"id":"merge","component":"Button","child":"yes",
            "action":{"event":{"name":"merge","context":{"pr":{"@path":"number"}}}}},
        {"id":"yes","component":"Text","text":"Merge"}
    ]}});
    ui.fake().stream(
        &session,
        StreamPart::Surface("ask", "plan", &[rows, prs([1, 2])]),
    );
    ui.wait_until("the rows", |w, _, _| is_visible(w, first("merge")));
    ui.act(|w, cx| w.click(first("pr"), cx));
    ui.act(|w, cx| w.click(first("merge"), cx));
    ui.act(|w, _| {
        assert_eq!(w.find(first("pr")).expanded(), Some(true));
        assert!(!is_enabled(w, &first("merge")));
    });
    ui.fake().stream(
        &session,
        StreamPart::Surface("merged", "plan", &[prs([2, 3])]),
    );
    ui.wait_until("the next row", |w, _, _| {
        is_enabled(w, &first("merge")) && w.find(first("pr")).expanded() == Some(false)
    });
}

/// A waiting `ui` call's form draws under the call, its button disabled
/// until the form's check passes, and while a number field holds text
/// that is not a number, which stays out of the data model. What the user
/// types and picks reaches the session with the button's event. The form
/// stays in the transcript and reopens when its turn ends;
/// a later call changes it and lets it send again. It says so once the session
/// refuses an action from it.
#[test]
fn a_form_sends_once_until_the_turn_ends_or_the_form_changes() {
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
    let size = ui.bounds_of(deploy.clone()).size;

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

    ui.act(|window, _| assert!(is_enabled(window, &deploy)));
    widen(&mut ui, &session);
    ui.wait_until("the answer receipt", |window, _, _| {
        window.find(deploy.clone()).label() == Some("Deploy, sent")
    });
    assert_eq!(ui.bounds_of(deploy.clone()).size, size, "the check fits");
    let cancel = control("deploy", "cancel");
    ui.act(|window, _| {
        assert!(!is_enabled(window, &deploy));
        assert!(!is_enabled(window, &cancel));
    });
    shots(&mut ui, "sent");
    refuse_answer(&mut ui, &session);
}

/// A fresh call reopens the buttons, but the session can close the form.
fn refuse_answer(ui: &mut Harness, session: &SessionId) {
    ui.send("widen");
    let refuse = control("deploy", "stale");
    ui.wait_until("a fresh set of choices", |window, _, _| {
        is_enabled(window, &refuse)
    });
    ui.act(|window, cx| window.click(refuse.clone(), cx));
    ui.wait_for_daemon("the refused action", |fake| {
        fake.surface_actions(session).len() == 3
    });
    let names: Vec<_> = ui
        .fake()
        .surface_actions(session)
        .iter()
        .map(|sent| sent.action["action"]["name"].clone())
        .collect();
    assert_eq!(names, ["deploy", "deploy", REFUSED_EVENT]);
    // The line is the panel's last, which can sit below the window.
    let stale = element_id("deploy", Part::Stale);
    ui.wait_until("the form to say it is out of date", |window, _, _| {
        is_drawn(window, &stale)
    });
    let deploy = control("deploy", "deploy");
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

/// Runs `act`, then draws the next frame as the app does: only the views that
/// changed, where [`Harness::frame`] draws them all. Returns how many
/// callers had asked for that frame.
fn next_frame(ui: &mut Harness, act: impl FnOnce(&mut Window, &mut App)) -> usize {
    ui.cx
        .update_window(ui.window, |_, window, cx| {
            act(window, cx);
            window.simulate_next_frame(cx)
        })
        .expect("window is open")
}

/// Moves the pointer to `position`.
fn point_at(ui: &mut Harness, position: Point<Pixels>) {
    let to = MouseMoveEvent {
        position,
        ..MouseMoveEvent::default()
    };
    next_frame(ui, |window, cx| {
        window.dispatch_event(to.to_platform_input(), cx);
    });
}

/// Rests the pointer at `position` until nothing asks for another frame.
pub(super) fn rest_at(ui: &mut Harness, position: Point<Pixels>) {
    point_at(ui, position);
    ui.poll(
        WAIT,
        "the window at rest",
        |ui| {
            ui.cx.advance_clock(Duration::from_millis(16));
            next_frame(ui, |_, _| ()) == 0
        },
        Harness::labels_seen,
    );
}

/// Turns the wheel by `delta` at `position`, where the pointer is.
fn wheel(ui: &mut Harness, position: Point<Pixels>, delta: ScrollDelta) {
    let turn = ScrollEvent {
        position,
        delta,
        ..ScrollEvent::default()
    };
    next_frame(ui, |window, cx| {
        window.dispatch_event(turn.to_platform_input(), cx);
    });
}

/// Presses at `position`, where the pointer is.
fn press(ui: &mut Harness, position: Point<Pixels>) {
    ui.act(|window, cx| {
        window.pointer_down(position, MouseButton::Left, cx);
        window.pointer_up(position, MouseButton::Left, cx);
    });
}

/// Draws frames until the wheel's turn has brought button `id` to
/// `position`, however long it glides for. Each frame has a turn by `run_on`
/// of its own, as the system sends them after a touchpad's swipe.
fn wait_for_button_at(
    ui: &mut Harness,
    id: &SharedString,
    position: Point<Pixels>,
    run_on: Option<ScrollDelta>,
) {
    ui.poll(
        WAIT,
        "the button under the pointer",
        |ui| {
            match run_on {
                Some(delta) => wheel(ui, position, delta),
                None => {
                    next_frame(ui, |_, _| ());
                }
            }
            ui.bounds_of(id.clone()).contains(&position)
        },
        Harness::labels_seen,
    );
}

/// Opens a session with the gallery, at the transcript's end.
fn gallery_at_end(ui: &mut Harness) {
    new_session_with(ui, "gallery");
    let plain = control("gallery", "plain");
    ui.wait_until("the button", |window, _, _| is_enabled(window, &plain));
    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle
    });
    // Past the turn's fold.
    ui.cx.advance_clock(Duration::from_secs(1));
    scroll_to_end(ui);
}

/// The session on screen.
fn shown(ui: &mut Harness) -> LiveSession {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).live()
    })
}

/// Presses at `position`, on button `id`, and asserts that nothing was sent
/// and that the window says so.
#[track_caller]
pub(super) fn press_misses(ui: &mut Harness, id: &SharedString, position: Point<Pixels>) {
    assert!(ui.bounds_of(id.clone()).contains(&position));
    press(ui, position);
    ui.act(|window, cx| {
        let told = window.notifications(cx).len();
        assert_eq!(told, 1, "it says nothing was sent");
        assert!(is_enabled(window, id), "an answer would lock it");
        window.clear_notifications(cx);
    });
}

/// Presses at `position`, and waits for the session's one action.
fn press_counts(ui: &mut Harness, position: Point<Pixels>) {
    press(ui, position);
    let session = ui.session().id().clone();
    ui.wait_for_daemon("the one action", |fake| {
        fake.surface_actions(&session).len() == 1
    });
}

/// A button that slides under the resting pointer by itself takes no press
/// until the pointer moves, even right after a wheel step: one elsewhere, which
/// leaves the session as it was drawn, one that scrolled, one that still
/// glides at the transcript's end, and one another session was opened on.
#[test]
fn a_press_misses_a_button_that_came_by_itself_after_a_wheel_step() {
    let mut ui = Harness::start("surface-slide", Script::default());
    replied(&mut ui);
    let other = shown(&mut ui);
    gallery_at_end(&mut ui);
    // The button slides to where it is a little above the end.
    let mut near = ListOffset::default();
    scroll(&mut ui, |scroller, _| near = scroller.logical_scroll_top());
    near.offset_in_item -= px(60.);
    let slide = |ui: &mut Harness| {
        scroll(ui, |scroller, cx| {
            scroller.scroll_to_offset(near, cx);
        });
    };
    slide(&mut ui);
    let plain = control("gallery", "plain");
    let spot = ui.bounds_of(plain.clone()).center();
    let sidebar = ui.bounds_of("sidebar").center();
    let step = ScrollDelta::Pixels(point(px(0.), px(-10.)));
    for over in [sidebar, spot] {
        scroll_to_top(&mut ui);
        rest_at(&mut ui, over);
        wheel(&mut ui, over, step);
        point_at(&mut ui, spot);
        assert!(!ui.bounds_of(plain.clone()).contains(&spot));
        slide(&mut ui);
        // A hand's tremor is still at rest.
        press_misses(&mut ui, &plain, spot + point(px(1.), px(1.)));
    }

    let scroller = ui.on_transcript(|transcript| transcript.scroller().clone());
    let come = move |cx: &mut App| {
        scroller.update(cx, |scroller, cx| scroller.scroll_to_offset(near, cx));
    };
    scroll_to_end(&mut ui);
    rest_at(&mut ui, spot);
    // Short, as the transcript corrects a frame's step that is longer than
    // what it lays out past the view, and with it the slide.
    wheel(&mut ui, spot, ScrollDelta::Lines(point(0., -10.)));
    assert!(!ui.bounds_of(plain.clone()).contains(&spot));
    let after_the_step = come.clone();
    ui.cx
        .update_window(ui.window, |_, window, cx| {
            window.simulate_next_frame(cx);
            // Before that frame is drawn.
            cx.defer(after_the_step);
        })
        .expect("window is open");
    press_misses(&mut ui, &plain, spot);

    // It comes while the other session is shown.
    scroll_to_top(&mut ui);
    rest_at(&mut ui, spot);
    let gallery = shown(&mut ui);
    let app = ui.app.clone();
    let open = |session: LiveSession, window: &mut Window, cx: &mut App| {
        app.update(cx, |app, cx| {
            let LiveSession { id, cwd, .. } = session;
            app.open_session(id, cwd, None, Kind::Session, window, cx);
        });
    };
    next_frame(&mut ui, |window, cx| {
        let step = ScrollEvent {
            position: spot,
            delta: step,
            ..ScrollEvent::default()
        };
        window.dispatch_event(step.to_platform_input(), cx);
        open(other, window, cx);
    });
    rest_at(&mut ui, spot);
    ui.cx.update(come);
    next_frame(&mut ui, |window, cx| open(gallery, window, cx));
    press_misses(&mut ui, &plain, spot);

    let aimed = spot + point(px(8.), px(0.));
    point_at(&mut ui, aimed);
    press_counts(&mut ui, aimed);
}

/// A button the wheel brings under the resting pointer takes a press there,
/// while the step still glides, and as a touchpad's swipe runs on.
#[test]
fn a_press_counts_on_a_button_the_wheel_brought() {
    let mut ui = Harness::start("surface-wheel", Script::default());
    let far = ScrollDelta::Pixels(point(px(0.), px(-5000.)));
    let notches = ScrollDelta::Lines(point(0., -200.));
    let swipe = ScrollDelta::Pixels(point(px(0.), px(-20.)));
    for (turn, run_on) in [(far, None), (notches, None), (swipe, Some(swipe))] {
        // Its answer locks the button for the rest of the session.
        gallery_at_end(&mut ui);
        let plain = control("gallery", "plain");
        let spot = ui.bounds_of(plain.clone()).center();
        scroll_to_top(&mut ui);
        rest_at(&mut ui, spot);
        assert!(!ui.bounds_of(plain.clone()).contains(&spot));
        wheel(&mut ui, spot, turn);
        wait_for_button_at(&mut ui, &plain, spot, run_on);
        press_counts(&mut ui, spot);
    }
}

/// A section's button or choice too takes no press where a section opened
/// above it pushed it, but a button does where the wheel brought it.
#[test]
fn a_press_misses_a_button_that_an_opened_section_pushed() {
    let (mut ui, session) = streaming("surface-pushed");
    ui.fake().stream(&session, StreamPart::Surface("ask", "plan", &[json!({
        "version":"1.0", "createSurface":{"surfaceId":"plan", "catalogId":BASIC_CATALOG, "components":[
            {"id":"root","component":"Column","children":["above","logs","merge","below"]},
            {"id":"above","component":"Text","text":"A result.\n\n".repeat(40)},
            {"id":"below","component":"Text","text":"A result.\n\n".repeat(8)},
            {"id":"logs","component":"Collapsible","@catalogId":RHO_CATALOG,"title":"Logs","content":"log"},
            {"id":"log","component":"Text","text":"A line.\n\n".repeat(4)},
            {"id":"merge","component":"Collapsible","@catalogId":RHO_CATALOG,"title":"Merge it?","actions":["yes","after"],"content":"log"},
            {"id":"yes","component":"Button","child":"yes_label","action":{"event":{"name":"yes"}}},
            {"id":"yes_label","component":"Text","text":"Merge"},
            {"id":"after","component":"CheckBox","label":"Delete it after","value":{"@path":"/after"}}
        ]}}
    )]));
    let [logs, yes, after] = ["logs", "yes", "after"].map(|id| control("plan", id));
    ui.wait_until("the button", |window, _, _| {
        window.try_find(yes.clone()).is_some()
    });
    ui.settle();
    scroll_to_end(&mut ui);
    for pushed in [&yes, &after] {
        tab_to(&mut ui, &logs);
        ui.act(|window, cx| window.press("space", cx));
        ui.settle();
        let spot = ui.bounds_of(pushed.clone()).center();
        ui.act(|window, cx| window.press("space", cx));
        ui.settle();
        rest_at(&mut ui, spot);
        assert!(!ui.bounds_of(pushed.clone()).contains(&spot));
        next_frame(&mut ui, |window, cx| window.press("space", cx));
        press_misses(&mut ui, pushed, spot);
        ui.act(|window, cx| window.press("space", cx));
        ui.settle();
    }
    ui.act(|window, _| assert_eq!(window.find(after.clone()).checked(), Some(false)));

    scroll_to_end(&mut ui);
    let spot = ui.bounds_of(yes.clone()).center();
    scroll_to_top(&mut ui);
    rest_at(&mut ui, spot);
    let far = ScrollDelta::Pixels(point(px(0.), px(-5000.)));
    wheel(&mut ui, spot, far);
    wait_for_button_at(&mut ui, &yes, spot, None);
    press_counts(&mut ui, spot);
}

/// So does one in a dialog that scrolls, but not one that Tab brings there, or
/// the window's new size as the wheel turns at the dialog's end.
#[test]
fn a_press_counts_on_a_button_the_wheel_brought_in_a_dialog() {
    let mut ui = Harness::start("surface-wheel-dialog", Script::default());
    gallery_at_end(&mut ui);
    let confirm = control("gallery", "confirm");
    let mut middle = Point::default();
    ui.act(|window, cx| {
        middle = Bounds::new(middle, window.viewport_size()).center();
        window.click(control("gallery", "modal"), cx);
    });
    ui.wait_until("the modal", |window, _, _| is_drawn(window, &confirm));
    // Past the dialog's fade in.
    ui.cx.advance_clock(Duration::from_secs(1));
    let turn = |lines| ScrollDelta::Lines(point(0., lines));

    rest_at(&mut ui, middle);
    wheel(&mut ui, middle, turn(-200.));
    rest_at(&mut ui, middle);
    let spot = ui.bounds_of(confirm.clone()).center();
    let away = |ui: &mut Harness| {
        rest_at(ui, middle);
        wheel(ui, middle, turn(200.));
        rest_at(ui, spot);
        assert!(!ui.bounds_of(confirm.clone()).contains(&spot));
    };

    away(&mut ui);
    let tab = KeyDownEvent {
        keystroke: Keystroke::parse("tab").expect("a key"),
        is_held: false,
        prefer_character_input: false,
    };
    ui.poll(
        WAIT,
        "Tab to reach the button",
        |ui| {
            // One more step, which has nothing left to scroll.
            wheel(ui, spot, ScrollDelta::Pixels(point(px(0.), px(10.))));
            next_frame(ui, |window, cx| {
                window.dispatch_event(tab.clone().to_platform_input(), cx);
            });
            ui.bounds_of(confirm.clone()).contains(&spot)
        },
        Harness::labels_seen,
    );
    press_misses(&mut ui, &confirm, spot);

    away(&mut ui);
    wheel(&mut ui, spot, turn(-200.));
    rest_at(&mut ui, middle);
    let resize = |window: &mut Window, cx: &mut App, width| {
        window.resize(size(px(width), px(800.)));
        window.bounds_changed(cx);
    };
    ui.act(|window, cx| resize(window, cx, 1400.));
    let there = ui.bounds_of(confirm.clone()).center();
    ui.act(|window, cx| resize(window, cx, 1200.));
    rest_at(&mut ui, there);
    assert!(!ui.bounds_of(confirm.clone()).contains(&there));
    next_frame(&mut ui, |window, cx| {
        let turn = ScrollEvent {
            position: there,
            delta: turn(-200.),
            ..ScrollEvent::default()
        };
        window.dispatch_event(turn.to_platform_input(), cx);
        resize(window, cx, 1400.);
        // A test's window forgets where the pointer is as its size changes.
        let back = MouseMoveEvent {
            position: there,
            ..MouseMoveEvent::default()
        };
        window.dispatch_event(back.to_platform_input(), cx);
    });
    press_misses(&mut ui, &confirm, there);
    ui.act(|window, cx| resize(window, cx, 1200.));

    away(&mut ui);
    wheel(&mut ui, spot, turn(-200.));
    wait_for_button_at(&mut ui, &confirm, spot, None);
    press_counts(&mut ui, spot);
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
    ui.wait_until("the modal", |window, _, _| {
        is_visible(window, modal.clone())
    });
    // Past the dialog's fade in, so the shot shows it whole.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("modal");
    ui.act(|window, cx| window.press("escape", cx));
    // Past its fade out, so the clicks below reach the transcript.
    ui.cx.advance_clock(Duration::from_secs(1));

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

/// If a single incoming form fills the viewport, its last control must
/// already be in place on the first frame, before any animation ticks.
#[test]
fn a_tall_form_shows_its_end_immediately() {
    use rho_ui_core::fake_daemon::surface;
    let (mut ui, session) = streaming("surface-tall");
    scale_window(&mut ui, 100, (430., 480.));
    ui.fake().stream(
        &session,
        StreamPart::Surface("ask", "deploy", &surface::form()),
    );
    let button = control("deploy", "deploy");
    ui.wait_until("the form", |w, _, _| is_drawn(w, &button));
    let first = ui.bounds_of(button.clone());
    assert!(ui.bounds_of("transcript").contains(&first.center()));
    ui.settle();
    assert_eq!(first, ui.bounds_of(button));
    let sent = ui.fake().surface_actions(&session);
    assert!(sent.is_empty(), "opening sends nothing: {sent:?}");
}

// The straight edge records the displayed height and opacity, unlike
// the layout box which takes its final size at once.
fn card_edge(ui: &mut Harness) -> (Pixels, Point<Pixels>, Vec<image::Rgba<u8>>) {
    ui.frame();
    let card = ui.bounds_of(element_id("travel", Part::Panel));
    let scale = ui
        .cx
        .update_window(ui.window, |_, w, _| w.scale_factor())
        .unwrap();
    let image = ui.cx.capture_screenshot(ui.window).unwrap();
    let x = u32::from(card.left().scale(scale));
    let y = u32::from(card.top().scale(scale));
    let edge = (y..image.height())
        .map(|y| (image.get_pixel(x, y), image.get_pixel(x - 1, y)))
        .skip_while(|(a, b)| a == b)
        .take_while(|(a, b)| a != b)
        .map(|(a, _)| *a)
        .collect::<Vec<_>>();
    assert!(!edge.is_empty(), "missing outline at {card:?}");
    let choice = ui.bounds_of(control("travel", "bike"));
    (card.top(), choice.origin - card.origin, edge)
}

/// A choice row turns into the picked answer, not a second set of live
/// controls. Once the turn ends, the original choices work again.
#[test]
fn a_choice_moves_into_its_receipt_until_the_turn_ends() {
    let (mut ui, session) = streaming("surface-choice");
    ui.fake().stream(&session, StreamPart::Surface("ask", "travel", &[json!({
        "version":"1.0", "createSurface":{"surfaceId":"travel", "catalogId":BASIC_CATALOG, "components":[
            {"id":"root","component":"Card","child":"options"},
            {"id":"options","component":"Row","children":["rail","bike"]},
            {"id":"rail","component":"Button","child":"train","action":{"event":{"name":"rail"}}},
            {"id":"train","component":"Text","text":"Train"},
            {"id":"bike","component":"Button","child":"ride","action":{"event":{"name":"cycle"}}},
            {"id":"ride","component":"Text","text":"Bicycle"}
        ]}}
    )]));
    let (first, picked) = (control("travel", "rail"), control("travel", "bike"));
    ui.wait_until("the alternatives", |w, _, _| is_drawn(w, &picked));
    let resize = |ui: &mut Harness, width| {
        ui.act(|w, cx| {
            w.resize(size(px(width), px(800.)));
            w.bounds_changed(cx);
        });
    };
    for event in ["grow", "shrink", "resize", "rewrap", "answer"] {
        ui.cx.advance_clock(Duration::from_millis(80));
        let before = card_edge(&mut ui);
        match event {
            "answer" => {
                ui.act(|w, cx| w.click(picked.clone(), cx));
                ui.wait_until("the receipt", |w, _, _| {
                    !is_drawn(w, &first) && is_drawn(w, &picked)
                });
            }
            "resize" => resize(&mut ui, 610.),
            "rewrap" => resize(&mut ui, 390.),
            _ => {
                let title = if event == "grow" {
                    "Which ticket should I book?\n\nPick one."
                } else {
                    "Which ticket should I book for the trip to the conference?"
                };
                ui.fake().stream(&session,StreamPart::Surface(event,"travel",&[json!({"version":"1.0","updateComponents":{"surfaceId":"travel","components":[
                    {"id":"root","component":"Card","child":"body"},
                    {"id":"body","component":"Column","children":["title","options"]},
                    {"id":"title","component":"Text","text":title}]}})]));
                ui.wait_for_session(event, |s| {
                    s.entries()
                        .iter()
                        .any(|e| matches!(e,Entry::Surface(r) if r.call()==event))
                });
            }
        }
        assert_eq!(before, card_edge(&mut ui), "{event}");
    }
    let button = ui.bounds_of(picked.clone());
    ui.cx.advance_clock(Duration::from_millis(80));
    ui.frame();
    let moving = ui.bounds_of(picked.clone());
    ui.cx.update(|cx| cx.set_reduce_motion(true));
    ui.frame();
    let settled = ui.bounds_of(picked.clone());
    ui.settle();
    assert_eq!(settled, ui.bounds_of(picked.clone()));
    ui.cx.update(|cx| cx.set_reduce_motion(false));
    assert!(
        button.left() > moving.left() && moving.left() > settled.left(),
        "{button:?} {moving:?} {settled:?}"
    );
    assert_eq!(moving.size, settled.size);
    // At rest the new wrapping and the outline are immediate.
    resize(&mut ui, 610.);
    let resized = card_edge(&mut ui);
    ui.settle();
    assert_eq!(resized, card_edge(&mut ui));
    let sent = ui.fake().surface_actions(&session);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].action["action"]["name"], "cycle");
    ui.fake().stream(&session, StreamPart::Done(""));
    ui.wait_until("unlocked", |w, _, _| {
        is_drawn(w, &first) && is_enabled(w, &picked)
    });
}
