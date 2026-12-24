//! What the app lets go of as the user goes from session to session: the
//! views of those shown longest ago, and pictures out of sight.

use std::path::Path;

use gpui_kit::{component::message_scroller::MessageScrollerState, ListOffset};

use rho_ui_core::{fake_daemon::StreamPart, surface::Target};

use super::*;
use crate::{
    app::views::KEPT,
    decoded,
    surface_view::{element_id, Part},
};

/// Opens saved session `id`, whose title or project `query` names, as the
/// sidebar shows only so many rows at once.
fn open_saved(ui: &mut Harness, id: &str, query: &str) {
    let row = SharedString::from(format!("session-local-{id}"));
    ui.search_sidebar(query);
    let found = row.clone();
    ui.wait_until("the session found", move |window, _, _| {
        is_usable(window, found.clone())
    });
    ui.act(|window, cx| window.click(row, cx));
    let opened = id.to_owned();
    ui.wait_for_session("the session opened", move |session| {
        session.id().as_str() == opened
    });
}

/// Opens the app on `daemon`, which has every session the test saves: the
/// app may not list one saved later.
fn open(name: &'static str, daemon: FakeDaemon) -> Harness {
    keep(&daemon, &["s1", "old"]);
    Harness::open(name, daemon.target(), Some(daemon), Projects::default())
}

/// Saves `count` more sessions, whose IDs are their titles.
fn save_visits(daemon: &FakeDaemon, count: usize) -> Vec<String> {
    let visits: Vec<String> = (0..count).map(|n| format!("visit-{n:02}")).collect();
    for id in &visits {
        daemon.save_session(id, Path::new("/w/app"), id);
    }
    visits
}

/// The sessions the app has a view of, by ID.
fn viewed(ui: &mut Harness) -> Vec<String> {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let ids = app.read(cx).viewed();
        ids.iter().map(|key| key.id.as_str().to_owned()).collect()
    })
}

/// Scrolls the open session as `by` does.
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

/// The first message on screen in the open session, and where it starts
/// ([`older::places`]). The number of the list's item at the top won't do: it
/// grows with each page of older history, and those come in their own time.
fn read_from(ui: &mut Harness) -> (usize, Pixels) {
    let first = older::places(ui).pop_last();
    first.expect("a message is on screen")
}

/// Waits for the session opened again to be where it was left, paging back to
/// there if it has to.
fn wait_for_place(ui: &mut Harness) {
    ui.wait_until("back where it was left", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| !view.read(cx).seeks_older())
    });
    ui.settle();
}

/// Going through many sessions keeps the views of the last few, and of one
/// with a message typed in it. A session whose view went opens again where
/// it was scrolled, with the sections opened in its surfaces, also if a
/// reply grew below one after the user left.
#[test]
fn only_the_sessions_shown_last_keep_their_view() {
    let daemon = FakeDaemon::start(Script {
        replay_turns: 4,
        // Too short to scroll there until these are parsed, late.
        long_replies: LongReplies::Answers,
        ..Script::default()
    });
    let visits = save_visits(&daemon, KEPT + 4);
    let mut ui = open("views", daemon);
    open_saved(&mut ui, "old", "b");
    scroll(&mut ui, |scroller, cx| {
        scroller.scroll_to_item(4, cx);
    });
    let app = ui.app.clone();
    let reading = read_from(&mut ui);
    let old = ui.cx.update(|cx| {
        let view = app.read(cx).active_session();
        view.expect("a session is open").downgrade()
    });

    open_saved(&mut ui, "s1", "first");
    ui.type_in("half a thought");
    let (sections, visits) = visits.split_first().expect("a visit");
    let title = element_id("details", Part::Control(&Target::new("short")));
    open_saved(&mut ui, sections, sections);
    ui.send("sections");
    ui.wait_until("the section", |window, _, _| {
        is_visible(window, title.clone())
    });
    ui.wait_for_session("the sections turn", |session| {
        session.state() == &RunState::Idle
    });
    ui.send("stream");
    ui.wait_for_session("the next turn", |session| session.state().is_busy());
    ui.settle();
    ui.act(|window, cx| window.click(title.clone(), cx));
    ui.settle();
    let (next, visits) = visits.split_first().expect("a visit");
    open_saved(&mut ui, next, next);
    let reply = "A line of the reply.\n\n".repeat(100);
    ui.fake().stream(
        &SessionId::from(sections.as_str()),
        StreamPart::Done(&reply),
    );
    for id in visits {
        open_saved(&mut ui, id, id);
    }

    ui.wait_until("the first view to go", move |_, _, _| {
        old.upgrade().is_none()
    });
    ui.wait_until("the section's view to go", |_, _, app| {
        !(app.viewed().iter()).any(|key| key.id.as_str() == sections)
    });
    let kept = viewed(&mut ui);
    for gone in ["old", sections.as_str()] {
        assert!(!kept.contains(&gone.to_owned()), "kept: {kept:?}");
    }
    assert!(kept.contains(&"s1".to_owned()), "kept: {kept:?}");
    // The one on screen, the last few, and the one with the message.
    assert!(kept.len() <= KEPT + 2, "kept: {kept:?}");

    open_saved(&mut ui, "old", "b");
    wait_for_place(&mut ui);
    assert_eq!(read_from(&mut ui), reading, "back where it was scrolled");
    open_saved(&mut ui, sections, sections);
    ui.wait_until("the section still open", |window, _, _| {
        (window.try_find(title.clone())).is_some_and(|title| title.expanded() == Some(true))
    });
    wait_for_place(&mut ui);
    ui.act(|window, _| assert!(is_visible(window, title.clone())));
    open_saved(&mut ui, "s1", "first");
    assert_eq!(ui.composer_text(), "half a thought");
}

/// A session left part way through a long reply opens there again. Until its
/// reply is parsed, late, that is past the reply's end.
#[test]
fn a_session_opens_again_part_way_through_a_long_reply() {
    let daemon = FakeDaemon::start(Script {
        // Tall enough not to go to its end at first.
        replay_turns: 9,
        long_replies: LongReplies::Answers,
        ..Script::default()
    });
    let visits = save_visits(&daemon, KEPT + 4);
    let mut ui = open("views-long", daemon);
    open_saved(&mut ui, "old", "b");
    ui.settle();
    ui.load_whole_history();
    ui.settle();
    scroll(&mut ui, |scroller, cx| {
        let place = ListOffset {
            item_ix: 6,
            offset_in_item: px(300.),
        };
        scroller.scroll_to_offset(place, cx);
    });
    ui.settle();
    let reading = read_from(&mut ui);
    assert_eq!(reading.1, px(-300.), "part way through a reply");
    let app = ui.app.clone();
    let old = ui.cx.update(|cx| {
        let view = app.read(cx).active_session();
        view.expect("a session is open").downgrade()
    });
    for id in &visits {
        open_saved(&mut ui, id, id);
    }
    ui.wait_until("the first view to go", move |_, _, _| {
        old.upgrade().is_none()
    });

    open_saved(&mut ui, "old", "b");
    wait_for_place(&mut ui);
    assert_eq!(read_from(&mut ui), reading);
}

/// A session left part way through a turn's steps, which are folded as it
/// opens again, opens at that turn's reply, not as far into it.
#[test]
fn a_session_left_in_steps_opens_again_at_their_turn() {
    let daemon = FakeDaemon::start(Script {
        // Opens whole, so no page of older history moves its rows along.
        replay_turns: 4,
        ..Script::default()
    });
    let visits = save_visits(&daemon, KEPT + 4);
    let mut ui = open("views-steps", daemon);
    open_saved(&mut ui, "old", "b");
    ui.settle();
    let asks = |entry: &Entry| matches!(entry, Entry::User(sent) if sent.id() == "u1");
    let prompt = ui.session().entries().iter().position(asks);
    let work = prompt.expect("turn 1 is loaded") + 1;
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| {
            view.transcript().scroll_to_entry(work - 1, cx);
        });
    });
    ui.settle();
    ui.toggle_turn("worked-1");
    let row = SharedString::from(format!("work-{work}"));
    let below_top = |ui: &mut Harness, id: SharedString| {
        let top = ui.bounds_of("transcript").top();
        ui.bounds_of(id).top() - top
    };
    let into = below_top(&mut ui, row.clone()) + px(100.);
    ui.act(|window, cx| {
        let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), -into));
        window.scroll("session-view", delta, cx);
    });
    ui.settle();
    assert_eq!(below_top(&mut ui, row), px(-100.), "its steps are read");
    let old = ui.cx.update(|cx| {
        let view = app.read(cx).active_session();
        view.expect("a session is open").downgrade()
    });
    for id in &visits {
        open_saved(&mut ui, id, id);
    }
    ui.wait_until("the first view to go", move |_, _, _| {
        old.upgrade().is_none()
    });

    open_saved(&mut ui, "old", "b");
    ui.settle();
    let reply = SharedString::from(format!("reply-{}", work + 6));
    assert_eq!(below_top(&mut ui, reply), Pixels::ZERO);
}

/// A form keeps its session's view while it holds something the session
/// hasn't taken: a value, or text its input refuses and the form's data
/// never gets.
#[test]
fn a_form_filled_in_keeps_its_view() {
    let daemon = FakeDaemon::start(Script::default());
    let visits = save_visits(&daemon, KEPT + 3);
    let mut ui = open("views-forms", daemon);
    let forms = [
        ("s1", "first", "short", "half"),
        ("old", "b", "number", "-"),
    ];
    for (id, query, field, text) in forms {
        let field = element_id("gallery", Part::Control(&Target::new(field)));
        open_saved(&mut ui, id, query);
        ui.send("gallery");
        let form = field.clone();
        ui.wait_until("the form", move |window, _, _| {
            window.try_find(form.clone()).is_some()
        });
        ui.wait_for_session("the turn to finish", |session| {
            session.state() == &RunState::Idle
        });
        // Past the turn's fold, so the click lands where the form stays.
        ui.cx.advance_clock(Duration::from_secs(1));
        let at = ui
            .session()
            .entries()
            .iter()
            .position(|entry| matches!(entry, Entry::Surface(_)))
            .expect("the form's entry");
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            view.update(cx, |view, cx| view.transcript().scroll_to_entry(at, cx));
        });
        ui.frame();
        ui.act(|window, cx| {
            window.click(field, cx);
            window.press("secondary-a", cx);
            window.input(text, cx);
        });
    }
    for id in &visits {
        open_saved(&mut ui, id, id);
    }
    ui.wait_until("a view to go", |_, _, app| {
        !app.viewed().iter().any(|key| key.id.as_str() == "visit-00")
    });
    let kept = viewed(&mut ui);
    for id in ["s1", "old"] {
        assert!(kept.contains(&id.to_owned()), "{id} is gone: {kept:?}");
    }
}

/// Of a session's pictures only those near the view are decoded, and none
/// once another session shows. They keep their room while they are gone,
/// so nothing moves as they come back.
#[test]
fn pictures_out_of_sight_are_let_go() {
    const PICTURES: u8 = 12;
    let dir = tempfile::tempdir().expect("a temporary directory");
    let folder = rho_ui_core::platform::canonicalize(dir.path()).expect("it resolves");
    let reply = (0..PICTURES)
        .map(|n| format!("![Picture {n}](p{n}.png)"))
        .collect::<Vec<_>>()
        .join("\n\n");
    for n in 0..PICTURES {
        let color = [n * 20, 90, 160, 255];
        std::fs::write(
            folder.join(format!("p{n}.png")),
            crate::attachments::png(600, 800, color),
        )
        .expect("write a picture");
    }
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_session("gallery", &folder, "gallery");
    let mut ui = open("views-pictures", daemon);
    ui.cx.update(|cx| decoded::test::set_budget(0, cx));
    open_saved(&mut ui, "gallery", "gallery");
    ui.fake().deliver(&SessionId::from("gallery"), &reply);

    let decoded = |ui: &mut Harness| {
        ui.frame();
        ui.cx.update(decoded::test::count)
    };
    let few = |count: usize| (1..usize::from(PICTURES) / 2).contains(&count);
    let first = format!("image-{}-0", reply.find("![").expect("a picture"));
    let first = SharedString::from(first);
    let bounds = |ui: &mut Harness| {
        let first = first.clone();
        ui.cx
            .update_window(ui.window, |_, window, _| {
                let picture = window.within(first).find("picture");
                picture.bounds()
            })
            .expect("window is open")
    };
    // Scrolled before the reply, the view would follow it to its end.
    ui.wait_for_session("the pictures' reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(said)) if said.text() == reply)
    });
    scroll(&mut ui, |scroller, cx| {
        scroller.scroll_to_item(0, cx);
    });
    let row = first.clone();
    ui.poll(
        WAIT,
        "the first picture",
        |ui| {
            ui.frame();
            let row = row.clone();
            ui.cx
                .update_window(ui.window, |_, window, _| {
                    window.try_find(row.clone()).is_some()
                        && (window.within(row).try_find("picture"))
                            .is_some_and(|picture| picture.visible())
                })
                .expect("window is open")
        },
        Harness::labels_seen,
    );
    ui.poll(
        WAIT,
        "only the pictures near the view decoded",
        |ui| few(decoded(ui)),
        |ui| format!("decoded: {}", decoded(ui)),
    );
    let shown = bounds(&mut ui);
    assert!(
        shown.size.height > px(300.),
        "it shows at its size: {shown:?}"
    );
    ui.shot("first");

    ui.search_sidebar("");
    ui.click("session-local-s1");
    ui.wait_for_session("another session", |session| session.id().as_str() == "s1");
    ui.poll(
        WAIT,
        "every picture let go",
        |ui| decoded(ui) == 0,
        |ui| format!("decoded: {}", decoded(ui)),
    );

    open_saved(&mut ui, "gallery", "gallery");
    assert_eq!(bounds(&mut ui), shown, "nothing moved while they were gone");
    ui.poll(
        WAIT,
        "the pictures back",
        |ui| few(decoded(ui)),
        |ui| format!("decoded: {}", decoded(ui)),
    );
    assert_eq!(bounds(&mut ui), shown, "nor as they came back");
}
