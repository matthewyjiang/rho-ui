//! Moving the sidebar's rows by hand: with a mouse, a finger and the
//! keyboard. What moves where is `rho-ui-core`'s `session_list::order`.

use gpui_kit::{point, InputEvent as _, MouseButton, Point, TouchEvent, TouchPhase};
use rho_ui_core::{
    fake_daemon::{Answers, BotMethods, SessionLists},
    Bot, BotFace, RowPlace, SessionMark,
};

use super::narrow_window::PHONE;
use super::sidebar_keys::{highlighted, press};
use super::*;

const TOP: &str = "session-local-top";
const FAR: &str = "session-mac-far";
const LOW: &str = "session-local-low";
const PLAIN: &str = "session-local-plain";
/// The pin of the row "plain" where it hangs from the pointer.
const LIFTED_PIN: &str = "session-local-plain-pinned";
const ROWS: [&str; 4] = [TOP, FAR, LOW, PLAIN];

/// "top" and "low", pinned on this machine, "far", pinned between them on a
/// mac, and "plain", which isn't.
fn start(name: &'static str, script: Script) -> Harness {
    let mac = FakeDaemon::start(Script::default());
    let local = FakeDaemon::start(script);
    for (daemon, id) in [
        (&local, "plain"),
        (&local, "low"),
        (&mac, "far"),
        (&local, "top"),
    ] {
        daemon.save_session(id, Path::new("/w"), id);
    }
    keep(&local, &["plain"]);
    for daemon in [&local, &mac] {
        daemon.set_mark("s1", &NewSessionMark::Done);
    }
    for (at, (daemon, id)) in (100..).zip([(&local, "low"), (&mac, "far"), (&local, "top")]) {
        daemon.pin_at(id, RowPlace::since(at, id));
    }
    let DaemonTarget::Socket(socket) = mac.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("mac")];
    let machines = Machines {
        settings,
        remote_sockets: vec![("mac".to_owned(), socket)],
        ..Machines::default()
    };
    let mut ui = Harness::open_with(name, local.target(), Some(local), machines);
    // It serves for as long as the test runs.
    std::mem::forget(mac);
    ui.wait_until("both machines' sessions", |window, _, _| {
        ROWS.iter().all(|id| is_visible(window, *id))
    });
    ui
}

/// `ids` from the top down, as the list shows them.
pub(super) fn order<T: Clone + Into<ElementId>>(ui: &mut Harness, ids: &[T]) -> Vec<T> {
    let mut rows = ids.to_vec();
    rows.sort_by(|a, b| {
        let [a, b] = [a, b].map(|id| f32::from(ui.bounds_of(id.clone()).top()));
        a.total_cmp(&b)
    });
    rows
}

pub(super) fn shows(ui: &mut Harness, id: &'static str) -> bool {
    let mut shows = false;
    ui.act(|window, _| shows = window.try_find(id).is_some());
    shows
}

/// Presses row `id` and drags it by `down`, in a few moves. Returns where the
/// pointer is.
pub(super) fn drag(ui: &mut Harness, id: impl Into<ElementId>, down: Pixels) -> Point<Pixels> {
    let from = ui.bounds_of(id).center();
    ui.act(|window, cx| {
        window.pointer_move(from, None, cx);
        window.pointer_down(from, MouseButton::Left, cx);
    });
    let mut at = from;
    for part in [0.1, 0.5, 1.] {
        at = from + point(Pixels::ZERO, down * part);
        ui.act(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
        ui.frame();
    }
    at
}

pub(super) fn release(ui: &mut Harness, at: Point<Pixels>) {
    ui.act(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    ui.settle();
}

fn opened(ui: &mut Harness) -> Option<String> {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session()?;
        let id = view.read(cx).session().id().as_str().to_owned();
        Some(id)
    })
}

/// A row dragged up among the pinned ones, next to another machine's, is
/// pinned where the list made room, and its Rho keeps it there. Dragged out,
/// it is unpinned. Escape changes nothing, nor does a hand that shakes, which
/// still opens the session.
#[test]
fn a_row_moves_with_the_mouse() {
    let mut ui = start("moving-mouse", Script::default());
    let height = ui.bounds_of(FAR).size.height;

    drag(&mut ui, PLAIN, -height * 2.);
    assert!(shows(&mut ui, "lifted") && shows(&mut ui, LIFTED_PIN));
    let landing = ui.bounds_of("landing");
    shots(&mut ui, "dragged");
    press(&mut ui, "escape");
    ui.settle();
    assert!(!shows(&mut ui, "lifted"));
    assert_eq!(order(&mut ui, &ROWS), ROWS);
    ui.act(|window, cx| window.pointer_up(landing.center(), MouseButton::Left, cx));

    // A quick flick can deliver just one move between the press and release.
    ui.act(|window, cx| window.hover(PLAIN, cx));
    ui.settle();
    assert!(shows(&mut ui, "session-card"));
    ui.cx.update(|cx| cx.set_reduce_motion(false));
    let before = ui.bounds_of(FAR).top();
    let from = ui.bounds_of(PLAIN).center();
    let at = from - point(Pixels::ZERO, height * 2.);
    ui.act(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    ui.act(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
    assert!(shows(&mut ui, "lifted") && !shows(&mut ui, "session-card"));
    assert_eq!(ui.bounds_of("landing"), landing);
    assert_eq!(
        ui.bounds_of(FAR).top(),
        before,
        "the neighbour starts where it was"
    );
    release(&mut ui, at);
    let moved = [TOP, PLAIN, FAR, LOW];
    assert_eq!(order(&mut ui, &ROWS), moved);
    assert!(landing.contains(&ui.bounds_of(PLAIN).center()), "as shown");
    ui.wait_for_daemon("the pin and its place", |fake| {
        matches!(fake.mark("plain"), Some(SessionMark::Pinned { .. }))
            && fake.place("plain").is_some()
    });

    let at = drag(&mut ui, PLAIN, height * 2.6);
    assert!(!shows(&mut ui, LIFTED_PIN));
    release(&mut ui, at);
    assert_eq!(order(&mut ui, &ROWS), ROWS);
    ui.wait_for_daemon("it unpinned", |fake| {
        matches!(fake.mark("plain"), Some(SessionMark::Kept { .. }))
    });
    assert_eq!(opened(&mut ui), None, "a drag opens nothing");

    let at = drag(&mut ui, PLAIN, px(3.));
    release(&mut ui, at);
    ui.wait_for_session("the session clicked", |session| {
        session.id().as_str() == "plain"
    });
}

/// While a session is dragged, a line shows where the pinned ones end: under
/// the slot it would be pinned in, and over the one it would not. It is there
/// with none pinned too, and gone once the row is let go.
#[test]
fn a_dragged_session_shows_where_the_pinned_ones_end() {
    let mut ui = start("moving-pins-end", Script::default());
    let height = ui.bounds_of(PLAIN).size.height;
    assert!(!shows(&mut ui, "pins-end"));
    let over = |ui: &mut Harness| {
        // The line and the rows are where they go once their motion is over.
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.frame();
        let [line, slot] = ["pins-end", "landing"].map(|id| ui.bounds_of(id).center().y);
        line < slot
    };

    let at = drag(&mut ui, PLAIN, height * 0.2);
    assert!(over(&mut ui) && !shows(&mut ui, LIFTED_PIN));
    shots(&mut ui, "not-pinned");
    release(&mut ui, at);
    assert!(!shows(&mut ui, "pins-end"));

    drag(&mut ui, PLAIN, -height * 0.6);
    assert!(!over(&mut ui) && shows(&mut ui, LIFTED_PIN));
    assert!(ui.bounds_of("pins-end").top() > ui.bounds_of(LOW).bottom());
    shots(&mut ui, "pinned");
    press(&mut ui, "escape");
    ui.settle();
    assert!(!shows(&mut ui, "pins-end"));

    for id in [LOW, FAR, TOP] {
        let down = ui.bounds_of(PLAIN).center().y - ui.bounds_of(id).center().y;
        let at = drag(&mut ui, id, down);
        release(&mut ui, at);
    }
    ui.wait_for_daemon("they unpinned", |fake| {
        ["low", "top"]
            .map(|id| fake.mark(id))
            .iter()
            .all(|mark| matches!(mark, Some(SessionMark::Kept { .. })))
    });
    let rows = order(&mut ui, &ROWS);
    drag(&mut ui, rows[1], height * 0.2);
    assert!(over(&mut ui), "no drop pins it here");
    let line = ui.bounds_of("pins-end").center().y;
    assert!(line < ui.bounds_of(rows[0]).center().y, "none is pinned");
    shots(&mut ui, "none-pinned");
    press(&mut ui, "escape");
    ui.settle();
    drag(&mut ui, rows[1], -height * 1.6);
    assert!(!over(&mut ui), "the first pin");
}

/// A row at a Rho that keeps no order says so as it is dragged, and nothing
/// makes room for it; another machine's rows still move.
#[test]
fn a_row_of_an_older_rho_says_it_cant_move() {
    let script = Script {
        session_lists: SessionLists::Unordered,
        ..Script::default()
    };
    let mut ui = start("moving-older", script);
    let height = ui.bounds_of(FAR).size.height;
    let at = drag(&mut ui, PLAIN, -height * 2.);
    assert!(shows(&mut ui, "lifted-note"));
    // Held at the list's end, the row stops there and its note goes on.
    let end = point(at.x, ui.bounds_of("session-list").bottom());
    ui.act(|window, cx| window.pointer_move(end, Some(MouseButton::Left), cx));
    ui.wait_until("the note at the end", |window, _, _| {
        is_visible(window, "lifted-note")
    });
    shots(&mut ui, "dragged");
    let landing = ui.bounds_of("landing");
    release(&mut ui, at);
    assert!(landing.contains(&ui.bounds_of(PLAIN).center()));
    assert_eq!(order(&mut ui, &ROWS), ROWS);

    let at = drag(&mut ui, FAR, -height);
    release(&mut ui, at);
    assert_eq!(order(&mut ui, &ROWS), [FAR, TOP, LOW, PLAIN]);
}

fn touch(ui: &mut Harness, phase: TouchPhase, position: Point<Pixels>) {
    ui.act(|window, cx| {
        let touch = TouchEvent {
            phase,
            position,
            ..TouchEvent::default()
        };
        window.dispatch_event(touch.to_platform_input(), cx);
    });
    ui.frame();
}

/// On a phone, a long press that moves drags the row in place of its menu.
/// One held still leaves the menu, and a finger that moves at once scrolls.
#[test]
fn a_long_press_that_moves_drags_the_row() {
    const HOLD: Duration = Duration::from_millis(600);
    const MENU: &str = "popup-menu";
    let mut ui = start("moving-finger", Script::default());
    scale_window(&mut ui, 100, PHONE);
    ui.toggle_pane("toggle-sidebar");
    let from = ui.bounds_of(PLAIN).center();
    let up = |rows: f32, ui: &mut Harness| {
        from - point(Pixels::ZERO, ui.bounds_of(TOP).size.height * rows)
    };
    let to = up(3.2, &mut ui);

    touch(&mut ui, TouchPhase::Started, from);
    ui.cx.advance_clock(HOLD);
    ui.frame();
    let nudged = from + point(px(3.), px(3.));
    touch(&mut ui, TouchPhase::Moved, nudged);
    touch(&mut ui, TouchPhase::Ended, nudged);
    ui.settle();
    assert!(shows(&mut ui, MENU));
    press(&mut ui, "escape");
    ui.settle();

    touch(&mut ui, TouchPhase::Started, from);
    ui.cx.advance_clock(HOLD);
    ui.frame();
    let part = up(1., &mut ui);
    for at in [part, to] {
        touch(&mut ui, TouchPhase::Moved, at);
        assert!(shows(&mut ui, "lifted") && !shows(&mut ui, MENU));
    }
    shots(&mut ui, "dragged");
    touch(&mut ui, TouchPhase::Ended, to);
    ui.settle();
    let moved = [PLAIN, TOP, FAR, LOW];
    assert_eq!(order(&mut ui, &ROWS), moved);
    ui.wait_for_daemon("the pin and its place", |fake| {
        matches!(fake.mark("plain"), Some(SessionMark::Pinned { .. }))
            && fake.place("plain").is_some()
    });

    // Nobody hears the finger that lets go of a row no longer shown.
    touch(&mut ui, TouchPhase::Started, from);
    ui.cx.advance_clock(HOLD);
    ui.frame();
    touch(&mut ui, TouchPhase::Moved, part);
    assert!(shows(&mut ui, "lifted"));
    press(&mut ui, "secondary-b");
    touch(&mut ui, TouchPhase::Ended, part);
    ui.settle();
    press(&mut ui, "secondary-b");
    ui.settle();
    assert!(!shows(&mut ui, "lifted"));
    assert_eq!(order(&mut ui, &ROWS), moved);

    touch(&mut ui, TouchPhase::Started, from);
    for at in [up(1., &mut ui), to] {
        touch(&mut ui, TouchPhase::Moved, at);
        assert!(!shows(&mut ui, "lifted"), "it scrolls");
    }
    touch(&mut ui, TouchPhase::Ended, to);
    ui.settle();
    assert_eq!(order(&mut ui, &ROWS), moved);
    assert_eq!(opened(&mut ui), None);
}

/// Alt with the arrows moves the highlighted row, into the pinned ones and
/// out, and the highlight goes with it.
#[test]
fn the_keyboard_moves_the_highlighted_row() {
    let mut ui = start("moving-keys", Script::default());
    press(&mut ui, "secondary-p");
    press(&mut ui, "tab");
    for _ in ROWS {
        if highlighted(&mut ui).as_deref() != Some(PLAIN) {
            press(&mut ui, "down");
        }
    }
    for (key, now) in [
        ("alt-up", [TOP, FAR, LOW, PLAIN]),
        ("alt-up", [TOP, FAR, PLAIN, LOW]),
        ("alt-up", [TOP, PLAIN, FAR, LOW]),
        ("alt-down", [TOP, FAR, PLAIN, LOW]),
        ("alt-down", [TOP, FAR, LOW, PLAIN]),
        ("alt-down", [TOP, FAR, LOW, PLAIN]),
    ] {
        press(&mut ui, key);
        ui.settle();
        assert_eq!(order(&mut ui, &ROWS), now, "{key}");
        let at = highlighted(&mut ui);
        assert_eq!(at.as_deref(), Some(PLAIN), "{key}");
    }
    ui.wait_for_daemon("it unpinned", |fake| {
        matches!(fake.mark("plain"), Some(SessionMark::Kept { .. }))
    });
}

/// A row let go slides on into its place as the next one is taken.
#[test]
fn a_dropped_row_settles_while_another_is_dragged() {
    let mut ui = start("moving-next", Script::default());
    ui.cx.update(|cx| cx.set_reduce_motion(false));
    let height = ui.bounds_of(TOP).size.height;
    let at = drag(&mut ui, TOP, height * 0.8);
    ui.act(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    let dropped = ui.bounds_of(TOP).top();
    drag(&mut ui, PLAIN, px(12.));
    assert!(shows(&mut ui, "lifted"));
    let sliding = ui.bounds_of(TOP).top();
    ui.settle();
    let home = ui.bounds_of(TOP).top();
    assert_ne!(dropped, home, "let go off its place");
    assert_ne!(sliding, home, "still on its way");
}

/// A row held at the end of a list longer than its view scrolls it, but one
/// taken there and carried away doesn't.
#[test]
fn a_row_held_at_the_edge_scrolls_the_list() {
    let daemon = FakeDaemon::start(Script::default());
    let ids: Vec<String> = (10..40).map(|ix| format!("p{ix}")).collect();
    for id in &ids {
        daemon.save_session(id, Path::new("/w"), id);
        daemon.set_mark(id, &NewSessionMark::Pinned);
    }
    let mut ui = Harness::open(
        "moving-edge",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.wait_until("the sessions", |window, _, _| {
        is_visible(window, "session-local-p39")
    });
    let bottom = ui.bounds_of("session-list").bottom();
    let row = ui.bounds_of("session-local-p39");
    let at = drag(
        &mut ui,
        "session-local-p39",
        bottom - row.center().y - px(4.),
    );
    advance_until(
        &mut ui,
        Duration::from_millis(40),
        "the end of the list",
        |ui| {
            shows(ui, "session-local-p10")
                && ui.bounds_of("landing").top() > ui.bounds_of("session-local-p10").top()
        },
    );
    release(&mut ui, at);
    let last = order(&mut ui, &["session-local-p39", "session-local-p10"]);
    assert_eq!(last, ["session-local-p10", "session-local-p39"]);

    // Scrolled to its end, it could go up under whichever row is on top.
    let view = ui.bounds_of("session-list");
    let from = point(view.center().x, view.top() + px(6.));
    let end = ui.bounds_of("session-local-p10").top();
    ui.act(|window, cx| {
        window.pointer_move(from, None, cx);
        window.pointer_down(from, MouseButton::Left, cx);
    });
    let at = from + point(Pixels::ZERO, px(12.));
    for _ in 0..5 {
        ui.act(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
        ui.cx.advance_clock(Duration::from_millis(40));
        ui.frame();
    }
    assert!(shows(&mut ui, "lifted"));
    assert_eq!(ui.bounds_of("session-local-p10").top(), end);
    release(&mut ui, at);
}

/// Bots go in the order the user drags them to, and their Rho keeps it.
#[test]
fn a_bot_moves_among_the_bots() {
    let daemon = FakeDaemon::start(Script {
        bot: BotMethods::Multiple,
        ..Script::default()
    });
    let [ada, bob, cy] = ["Ada", "Bob", "Cy"].map(|name| {
        let id = daemon.add_bot(Bot::new(name, BotFace::Cat, None, None));
        SharedString::from(format!("bot-local:{}", id.as_str()))
    });
    let mut ui = Harness::open(
        "moving-bots",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    let all = [ada, bob, cy];
    ui.wait_until("the bots", |window, _, _| {
        all.iter().all(|id| is_visible(window, id.clone()))
    });
    let [first, second, third] = order(&mut ui, &all).try_into().expect("three");
    let height = ui.bounds_of(first.clone()).size.height;
    let at = drag(&mut ui, first.clone(), height * 1.2);
    shots(&mut ui, "dragged");
    release(&mut ui, at);
    let moved = [second, first, third];
    assert_eq!(order(&mut ui, &all), moved);
    ui.wait_for_daemon("the place", |fake| {
        fake.bots()
            .iter()
            .filter_map(|it| it.bot.as_ref())
            .any(|bot| bot.place.is_some())
    });
    ui.settle();
    assert_eq!(order(&mut ui, &all), moved);

    // What its Rho says before it saved a move doesn't undo it.
    ui.fake().hold(Answers::BotCalls);
    let [second, first, third] = moved;
    let at = drag(&mut ui, first.clone(), height * 1.2);
    release(&mut ui, at);
    let moved = [second, third, first];
    assert_eq!(order(&mut ui, &all), moved);
    let dee = ui.fake().add_bot(Bot::new("Dee", BotFace::Cat, None, None));
    let dee = SharedString::from(format!("bot-local:{}", dee.as_str()));
    ui.wait_until("the new bot", |window, _, _| {
        is_visible(window, dee.clone())
    });
    assert_eq!(order(&mut ui, &all), moved);
    ui.fake().release(Answers::BotCalls);
    ui.settle();
    assert_eq!(order(&mut ui, &all), moved);
}
