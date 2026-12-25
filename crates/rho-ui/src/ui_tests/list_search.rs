//! The search the app adds to a long `List` in a surface.

use gpui_kit::component::message_scroller::MessageScrollerState;
use rho_ui_core::{fake_daemon::StreamPart, surface::Target};
use serde_json::{json, Value};

use super::surfaces::{
    is_enabled, press_misses, rest_at, scroll, scroll_to_end, BASIC_CATALOG, RHO_CATALOG,
};
use super::*;
use crate::surface_view::{element_id, Part};

const SURFACE: &str = "board";

fn control(component: &str) -> SharedString {
    element_id(SURFACE, Part::Control(&Target::new(component)))
}

fn field() -> SharedString {
    element_id(SURFACE, Part::Search(&Target::new("list")))
}

fn rest() -> SharedString {
    element_id(SURFACE, Part::ShowAll(&Target::new("list")))
}

/// The parts of the questions `numbers`: each has a button, and its reason
/// is in its details.
fn questions(numbers: Range<usize>) -> Vec<Value> {
    numbers
        .flat_map(|i| {
            [
                json!({"id":format!("q{i}"),"component":"Collapsible","@catalogId":RHO_CATALOG,
                    "title":format!("Question {i}"),"actions":[format!("yes{i}")],
                    "content":format!("why{i}")}),
                json!({"id":format!("why{i}"),"component":"Text","text":format!("Reason-{i}.")}),
                json!({"id":format!("yes{i}"),"component":"Button","child":format!("label{i}"),
                    "action":{"event":{"name":format!("yes{i}")}}}),
                json!({"id":format!("label{i}"),"component":"Text","text":"Yes"}),
            ]
        })
        .collect()
}

fn list(rows: impl Iterator<Item = String>) -> Value {
    json!({"id":"list","component":"List","children":rows.collect::<Vec<_>>()})
}

/// A surface of `parts`, whose root is a column of `children`.
fn surface(children: &[&str], parts: Vec<Value>) -> Value {
    let mut all = vec![json!({"id":"root","component":"Column","children":children})];
    all.extend(parts);
    json!({"version":"1.0","createSurface":{
        "surfaceId":SURFACE,"catalogId":BASIC_CATALOG,"components":all}})
}

/// `count` questions in a list, between two texts of so many lines.
fn board(count: usize, above: usize, below: usize) -> Value {
    let mut parts = questions(0..count);
    parts.push(list((0..count).map(|i| format!("q{i}"))));
    for (id, lines) in [("above", above), ("below", below)] {
        parts.push(json!({"id":id,"component":"Text","text":"A result.\n\n".repeat(lines)}));
    }
    surface(&["above", "list", "below"], parts)
}

fn stream(ui: &mut Harness, call: &str, messages: &[Value]) {
    let session = ui.session().id().clone();
    ui.fake()
        .stream(&session, StreamPart::Surface(call, SURFACE, messages));
}

/// A session whose running turn showed `board`.
fn open(name: &'static str, board: Value) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("the streaming turn", |session| session.state().is_busy());
    stream(&mut ui, "ask", &[board]);
    ui.wait_until("the search", |window, _, _| {
        window.try_find(field()).is_some()
    });
    ui.settle();
    ui
}

/// The questions drawn, by number.
fn shown(ui: &mut Harness) -> Vec<usize> {
    let mut shown = Vec::new();
    ui.act(|window, _| {
        shown.extend((0..100).filter(|i| window.try_find(control(&format!("q{i}"))).is_some()));
    });
    shown
}

/// Has the keyboard in the search and types `text`.
fn search(ui: &mut Harness, text: &str) {
    ui.act(|window, cx| {
        window.click(field(), cx);
        window.input(text, cx);
    });
    ui.settle();
}

fn press(ui: &mut Harness, key: &str) {
    ui.act(|window, cx| window.press(key, cx));
    ui.settle();
}

/// A search finds every word a row holds, in any order and case, in shut
/// details too. What the reader opened and answered in a row it hides is
/// there again after.
#[test]
fn a_search_keeps_what_the_rows_it_hides_hold() {
    let mut ui = open("list-search", board(30, 1, 1));
    assert_eq!(shown(&mut ui), (0..10).collect::<Vec<_>>());
    ui.act(|window, cx| window.click(control("q3"), cx));
    ui.act(|window, cx| window.click(control("yes3"), cx));
    let session = ui.session().id().clone();
    ui.wait_for_daemon("the answer", |fake| {
        fake.surface_actions(&session).len() == 1
    });
    ui.wait_until("the answer kept", |window, _, _| {
        window.find(control("yes3")).label() == Some("Yes, sent")
    });

    search(&mut ui, "REASON-27 question");
    assert_eq!(shown(&mut ui), [27]);
    ui.act(|window, _| assert_eq!(window.find(control("q27")).expanded(), Some(false)));
    ui.act(|window, cx| window.input(" zebra", cx));
    assert_eq!(shown(&mut ui), Vec::<usize>::new());

    press(&mut ui, "escape");
    assert_eq!(shown(&mut ui), (0..10).collect::<Vec<_>>());
    ui.act(|window, _| {
        assert_eq!(window.find(control("q3")).expanded(), Some(true));
        assert_eq!(window.find(control("yes3")).label(), Some("Yes, sent"));
        assert!(!is_enabled(window, &control("yes3")), "it can't go twice");
    });
    assert_eq!(ui.fake().surface_actions(&session).len(), 1);
}

/// Escape clears the search, then leaves it. Neither stops the turn, as it
/// does elsewhere in the session.
#[test]
fn escape_in_a_search_leaves_the_turn_running() {
    let mut ui = open("list-search-escape", board(30, 1, 1));
    search(&mut ui, "27");
    for focused in [true, false] {
        press(&mut ui, "escape");
        assert_eq!(shown(&mut ui).len(), 10);
        ui.act(|window, _| {
            assert_eq!(window.find(field()).focused(), Some(focused));
            assert_eq!(window.find("composer-stop").label(), Some("Stop"));
        });
    }
}

/// The field stays where it is as a search shortens the list and as the
/// reader asks for all of it: at the transcript's end, which would come up or
/// be followed down, and in the middle.
#[test]
fn the_search_stays_in_place_as_the_list_changes_height() {
    for (place, back) in [("end", 0.), ("middle", 40.)] {
        let mut ui = open("list-search-still", board(60, 60, 1));
        scroll_to_end(&mut ui);
        if back > 0. {
            scroll(&mut ui, |scroller, cx| {
                let mut at = scroller.logical_scroll_top();
                at.offset_in_item -= px(back);
                scroller.scroll_to_offset(at, cx);
            });
        }
        let top = ui.bounds_of(field()).top();
        let stays = |ui: &mut Harness, what: &str| {
            let now = ui.bounds_of(field()).top();
            assert!(
                (now - top).abs() <= px(1.),
                "{place}, {what}: {top:?} {now:?}"
            );
        };
        ui.act(|window, cx| window.click(rest(), cx));
        ui.settle();
        stays(&mut ui, "all");
        assert_eq!(shown(&mut ui).len(), 60);
        // A new search shows its first matches, though the list was whole.
        for (typed, rows) in [("reason", 10), (" 27", 1), (" zebra", 0)] {
            search(&mut ui, typed);
            stays(&mut ui, typed);
            assert_eq!(shown(&mut ui).len(), rows, "{typed}");
        }
        press(&mut ui, "escape");
        stays(&mut ui, "cleared");
        assert_eq!(shown(&mut ui).len(), 60);
    }
}

/// "Show all" goes as it is pressed. A keyboard that was on it goes on to the
/// first row that comes. After a click it stays in the field the reader types
/// in, rather than on a button that the next Space would press.
#[test]
fn asking_for_all_moves_only_the_keyboard_that_asked() {
    for (name, by_key, focused) in [
        ("list-search-all-click", false, field()),
        ("list-search-all-key", true, control("q10")),
    ] {
        let mut ui = open(name, board(30, 1, 1));
        ui.act(|window, cx| {
            window.click(field(), cx);
            if !by_key {
                return window.click(rest(), cx);
            }
            for _ in 0..40 {
                if window.find(rest()).focused() == Some(true) {
                    return window.press("enter", cx);
                }
                window.press("tab", cx);
            }
            panic!("Tab never reaches the button");
        });
        ui.settle();
        assert_eq!(shown(&mut ui).len(), 30);
        ui.act(|window, _| {
            assert_eq!(window.find(focused).focused(), Some(true), "{name}");
        });
    }
}

/// A list in a dialog is searched there, and an Escape with nothing left to
/// clear closes the dialog, as it does from any field in one.
#[test]
fn a_list_in_a_dialog_has_its_search_there() {
    let mut parts = questions(0..30);
    parts.push(list((0..30).map(|i| format!("q{i}"))));
    parts.extend([
        json!({"id":"more","component":"Modal","trigger":"open","content":"list"}),
        json!({"id":"open","component":"Text","text":"Questions"}),
    ]);
    let mut ui = Harness::start("list-search-dialog", Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("the streaming turn", |session| session.state().is_busy());
    stream(&mut ui, "ask", &[surface(&["more"], parts)]);
    ui.wait_until("the dialog's button", |window, _, _| {
        window.try_find(control("more")).is_some()
    });
    ui.act(|window, cx| window.click(control("more"), cx));
    // Past the dialog's fade in.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();

    search(&mut ui, "reason-27");
    assert_eq!(shown(&mut ui), [27]);
    press(&mut ui, "escape");
    assert_eq!(shown(&mut ui).len(), 10);
    press(&mut ui, "escape");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
    ui.act(|window, _| {
        assert!(window.try_find(field()).is_none(), "the dialog closed");
        assert_eq!(window.find("composer-stop").label(), Some("Stop"));
    });
}

/// An update during a search adds the rows that match, and doesn't take the
/// field from under the reader's words where the list gets too short for one.
#[test]
fn a_search_goes_on_as_its_list_changes() {
    let mut ui = open("list-search-update", board(30, 1, 1));
    search(&mut ui, "reason-3");
    assert_eq!(shown(&mut ui), [3]);
    let update = |rows: Range<usize>| {
        let mut parts = questions(rows.clone());
        parts.push(list(rows.map(|i| format!("q{i}"))));
        json!({"version":"1.0","updateComponents":{"surfaceId":SURFACE,"components":parts}})
    };
    stream(&mut ui, "more", &[update(0..39)]);
    ui.wait_until("the rows that came", |window, _, _| {
        window.try_find(control("q38")).is_some()
    });
    assert_eq!(shown(&mut ui), [3, 30, 31, 32, 33, 34, 35, 36, 37, 38]);

    stream(&mut ui, "fewer", &[update(0..5)]);
    ui.wait_until("the rows that went", |window, _, _| {
        window.try_find(control("q30")).is_none()
    });
    assert_eq!(shown(&mut ui), [3]);
    ui.act(|window, _| assert_eq!(window.find(field()).focused(), Some(true)));
    press(&mut ui, "escape");
    assert_eq!(shown(&mut ui), [0, 1, 2, 3, 4]);
}

/// A search is for a vertical list of 20 rows, not counting the rules between
/// them, and never hides an input, which could hold up its form unseen.
#[test]
fn only_a_long_list_without_inputs_has_a_search() {
    let rows = |count: usize| (0..count).map(|i| format!("q{i}"));
    let ruled = || rows(19).flat_map(|row| [row, "rule".to_owned()]);
    let with = |mut list: Value, key: &str, value: &str| {
        list[key] = json!(value);
        list
    };
    let check = json!({"id":"why7","component":"CheckBox","label":"Sure",
        "value":{"@path":"/sure"}});
    let cases = [
        ("20 rows", list(rows(20)), None, true),
        ("19 rows", list(rows(19)), None, false),
        ("19 rows and rules", list(ruled()), None, false),
        (
            "a column",
            with(list(rows(20)), "component", "Column"),
            None,
            false,
        ),
        (
            "a row",
            with(list(rows(20)), "direction", "horizontal"),
            None,
            false,
        ),
        (
            "an input in shut details",
            list(rows(20)),
            Some(check),
            false,
        ),
    ];
    let mut ui = Harness::start("list-search-which", Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("the streaming turn", |session| session.state().is_busy());
    for (call, (what, list, instead, has_search)) in cases.into_iter().enumerate() {
        let mut parts = questions(0..20);
        parts.retain(|part| instead.as_ref().is_none_or(|new| new["id"] != part["id"]));
        parts.extend(instead);
        parts.push(list);
        parts.push(json!({"id":"rule","component":"Divider"}));
        parts.push(json!({"id":"end","component":"CheckBox","label":what,
            "value":{"@path":"/end"}}));
        let gone = json!({"version":"1.0","deleteSurface":{"surfaceId":SURFACE}});
        let shows = surface(&["list", "end"], parts);
        let messages = if call == 0 {
            vec![shows]
        } else {
            vec![gone, shows]
        };
        stream(&mut ui, &format!("call-{call}"), &messages);
        ui.wait_until(what, |window, _, _| {
            (window.try_find(control("end"))).is_some_and(|end| end.label() == Some(what))
        });
        ui.act(|window, _| {
            assert_eq!(window.try_find(field()).is_some(), has_search, "{what}");
        });
    }
}

/// A row's button that a search took away and brings back under the resting
/// pointer takes no press there.
#[test]
fn a_press_misses_a_button_a_cleared_search_brought_back() {
    let mut ui = open("list-search-pointer", board(30, 1, 1));
    scroll(&mut ui, MessageScrollerState::scroll_to_end);
    let yes = control("yes3");
    let spot = ui.bounds_of(yes.clone()).center();
    search(&mut ui, "Reason-27");
    rest_at(&mut ui, spot);
    press(&mut ui, "escape");
    press_misses(&mut ui, &yes, spot);
}
