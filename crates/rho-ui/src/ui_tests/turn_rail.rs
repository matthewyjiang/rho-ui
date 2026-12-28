//! The rail of the session's turns at the transcript's left edge, and the
//! commands that go from turn to turn.

use std::time::Duration;

use gpui_kit::{
    point, px,
    test::{TestEventExt as _, TestWindowExt as _},
    InputEvent as _, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent,
};
use rho_ui_core::{
    fake_daemon::{tree_start, tree_turn, Answers, MeshMethods, Script, TreeReads},
    Daemon, Entry, RunState, SessionId,
};

use crate::session_view::HistoryShown;

use super::{
    ask_first::click_at,
    is_visible, scale_window,
    select_past_view::{copied, letter_below},
    Harness, LaunchDir, Machines, Send, Settings, SmoothScroll, WAIT,
};

/// The turns of the saved session "old" here, prompts `u0` to `u19`.
const TURNS: usize = 20;

/// The app on "old", whose tree lists all its turns. It opens at its newest
/// ones; the pages of older history wait for [`FakeDaemon::release`].
///
/// [`FakeDaemon::release`]: rho_ui_core::fake_daemon::FakeDaemon::release
fn start(name: &'static str) -> Harness {
    let mut ui = Harness::start(
        name,
        Script {
            replay_turns: TURNS,
            // Names the daemon, so the app reopens its last session.
            mesh: MeshMethods::Served,
            ..Script::default()
        },
    );
    set_turns(&ui, 0);
    ui.fake().hold(Answers::HistoryPages);
    set(&mut ui, |settings| {
        settings.smooth_scroll = SmoothScroll::Off;
    });
    ui
}

/// Gives "old" a tree of its turns from `first` on.
fn set_turns(ui: &Harness, first: usize) {
    let mut rows = vec![tree_start("start")];
    let mut parent = "start".to_owned();
    for turn in first..TURNS {
        let id = format!("u{turn}");
        rows.push(tree_turn(&id, &parent, None));
        parent = id;
    }
    ui.fake().set_tree(&SessionId::from("old"), rows, &parent);
}

fn set(ui: &mut Harness, change: impl FnOnce(&mut Settings)) {
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        change(&mut settings);
        settings.apply(cx);
    });
    ui.frame();
}

/// Opens "old", and waits until the rail has all its turns.
fn open(ui: &mut Harness) {
    ui.open_old_session();
    // With a gutter for the rail.
    scale_window(ui, 100, (1280., 860.));
    ui.wait_until("every turn on the rail", |window, _, _| {
        rail(window).is_some_and(|(_, turns)| turns == TURNS)
    });
    play(ui);
}

/// The turn the rail is at, from 0, and how many it has, as it tells a
/// screen reader.
fn rail(window: &gpui_kit::Window) -> Option<(usize, usize)> {
    let rail = window.try_find("turn-rail")?;
    let value = rail.value()?;
    let (at, rest) = value.strip_prefix("Turn ")?.split_once(" of ")?;
    let (turns, _) = rest.split_once(':')?;
    Some((at.parse::<usize>().ok()? - 1, turns.parse().ok()?))
}

fn at(ui: &mut Harness) -> usize {
    let mut turn = None;
    ui.act(|window, _| turn = rail(window));
    turn.expect("the rail").0
}

/// How many of the session's prompts are loaded.
fn loaded(ui: &mut Harness) -> usize {
    let session = ui.session();
    let prompts = session.entries().iter();
    prompts
        .filter(|entry| matches!(entry, Entry::User(_)))
        .count()
}

/// How many turns the rail has.
fn turns(ui: &mut Harness) -> Option<usize> {
    let mut turns = None;
    ui.act(|window, _| turns = rail(window).map(|(_, turns)| turns));
    turns
}

/// How long a display shows a frame.
const FRAME: Duration = Duration::from_millis(16);

/// Draws 60 frames, 16 ms apart, as a display does, and returns how many
/// were asked for.
fn play(ui: &mut Harness) -> usize {
    pass(ui, FRAME)
}

/// As [`play`], for a tour of many stops: while no frame is asked for, it
/// draws one every 160 ms, for what a timer changes.
fn rest(ui: &mut Harness) {
    pass(ui, FRAME * 10);
}

/// Lets 60 frames' time pass. Draws a frame every [`FRAME`], or every `idle`
/// after a step in which none was asked for. Returns how many were asked for.
fn pass(ui: &mut Harness, idle: Duration) -> usize {
    let (mut left, mut step, mut all) = (FRAME * 60, FRAME, 0);
    while !left.is_zero() {
        ui.cx.advance_clock(step);
        let asked = ui
            .cx
            .update_window(ui.window, |_, window, cx| window.simulate_next_frame(cx))
            .expect("the window is open");
        ui.frame();
        all += asked;
        left -= step;
        step = if asked == 0 { idle.min(left) } else { FRAME };
    }
    all
}

/// Turns the wheel over the transcript, up if positive.
fn wheel(ui: &mut Harness, up: f32) {
    let position = ui.bounds_of("transcript").center();
    ui.act(|window, cx| {
        window.pointer_move(position, None, cx);
        let turn = ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(up))),
            ..ScrollEvent::default()
        };
        window.dispatch_event(turn.to_platform_input(), cx);
    });
}

/// Where turn `turn`'s notch is.
fn notch(ui: &mut Harness, turn: u8) -> Point<Pixels> {
    let rail = ui.bounds_of("turn-rail");
    let rem = ui
        .cx
        .update_window(ui.window, |_, window, _| window.rem_size());
    let apart = rail.size.height / f32::from(u8::try_from(TURNS).expect("few turns"));
    point(
        ui.bounds_of("transcript").left() + rem.expect("the window is open"),
        rail.top() + apart * (f32::from(turn) + 0.5),
    )
}

/// How far below the transcript's top prompt `u{turn}` is, if it is on
/// screen.
fn prompt_at(ui: &mut Harness, turn: usize) -> Option<Pixels> {
    let id = format!("u{turn}");
    let entry = ui
        .session()
        .entries()
        .iter()
        .position(|entry| matches!(entry, Entry::User(message) if message.id() == id))?;
    let prompt = ui.entry_id("user", entry);
    let mut at = None;
    ui.act(|window, _| {
        let top = window.find("transcript").bounds().top();
        let row = window.try_find(prompt);
        let row = row.filter(gpui_kit::test::ElementSnapshot::visible);
        at = row.map(|row| row.bounds().top() - top);
    });
    at
}

/// Checks that the transcript is at turn `turn`: its prompt is near the top
/// of the view, and the rail says so.
fn assert_landed(ui: &mut Harness, turn: usize) {
    let top = prompt_at(ui, turn).unwrap_or_else(|| {
        let shot = ui.save_shot("not-landed");
        panic!(
            "turn {turn} is not on screen, at {}: {}",
            at(ui),
            shot.display()
        )
    });
    assert!(top > px(0.) && top < px(80.), "turn {turn} is at {top}");
    assert_eq!(at(ui), turn);
}

/// The rail's turn is the one read, however the transcript scrolls there: by
/// the wheel, a click on a notch, a command, or the rail's own keys. With
/// nothing moving it asks for no frame.
#[test]
fn the_rail_is_at_the_turn_read_and_goes_to_others() {
    let mut ui = start("rail");
    ui.fake().release(Answers::HistoryPages);
    open(&mut ui);
    ui.load_whole_history();
    wheel(&mut ui, 100_000.);
    play(&mut ui);
    assert_eq!(at(&mut ui), 0, "at the top");
    let mut read = vec![0];
    while read.last() != Some(&(TURNS - 1)) {
        wheel(&mut ui, -300.);
        ui.frame();
        ui.frame();
        let now = at(&mut ui);
        if read.last() != Some(&now) {
            read.push(now);
        }
        assert!(read.len() <= TURNS, "it went back: {read:?}");
    }
    assert_eq!(read, (0..TURNS).collect::<Vec<_>>());

    let twelfth = notch(&mut ui, 12);
    click_at(&mut ui, twelfth);
    play(&mut ui);
    assert_landed(&mut ui, 12);
    ui.act(|window, cx| window.press("alt-up", cx));
    play(&mut ui);
    assert_landed(&mut ui, 11);
    ui.act(|window, cx| {
        window.press("alt-down", cx);
        window.press("alt-down", cx);
    });
    play(&mut ui);
    assert_landed(&mut ui, 13);

    ui.act(|window, cx| {
        for _ in 0..200 {
            if window.find("turn-rail").focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
        }
        assert_eq!(window.find("turn-rail").focused(), Some(true));
        window.press("home", cx);
        window.press("down", cx);
    });
    assert_eq!(at(&mut ui), 1, "the keyboard's turn");
    assert!(prompt_at(&mut ui, 13).is_some(), "nothing scrolled yet");
    ui.act(|window, cx| {
        window.press("enter", cx);
        window.press("escape", cx);
        assert_eq!(window.find("turn-rail").focused(), Some(false));
    });
    play(&mut ui);
    assert_landed(&mut ui, 1);

    // Kit's scrollbar fades by the wall clock, some time later.
    ui.poll(
        WAIT,
        "a second with no frame asked for",
        |ui| play(ui) == 0,
        Harness::labels_seen,
    );
}

/// With a selection out of view, whose rows are drawn past the transcript's
/// edges, the rail reads the same turns, its notches stay and a jump lands
/// where it does without one. A jump leaves the selection too.
#[test]
fn a_selection_out_of_view_changes_nothing_on_the_rail() {
    let mut ui = start("rail-selected");
    ui.fake().release(Answers::HistoryPages);
    open(&mut ui);
    ui.load_whole_history();
    let left = ui.bounds_of("transcript").left();
    // Where the rail and the prompts are, all the way down and at each jump.
    let tour = |ui: &mut Harness, text: Option<&str>| {
        let mut seen = Vec::new();
        let mut see = |ui: &mut Harness| {
            let read = at(ui);
            seen.push((read, ui.bounds_of("turn-rail"), prompt_at(ui, read)));
            if let Some(text) = text {
                assert_eq!(copied(ui), text, "at turn {read}");
            }
        };
        for _ in 0..40 {
            wheel(ui, -300.);
            rest(ui);
            see(ui);
        }
        // The strip that takes clicks goes past the first notch.
        let first = notch(ui, 0) - point(px(0.), px(6.));
        click_at(ui, first);
        rest(ui);
        see(ui);
        let twelfth = notch(ui, 12);
        click_at(ui, twelfth);
        rest(ui);
        assert_landed(ui, 12);
        see(ui);
        for (key, turn) in [("alt-up", 11), ("alt-down", 12), ("alt-down", 13)] {
            ui.act(|window, cx| window.press(key, cx));
            rest(ui);
            assert_landed(ui, turn);
            see(ui);
        }
        ui.act(|window, _| assert!(!is_visible(window, "add-to-prompt")));
        seen
    };
    let to_top = |ui: &mut Harness| {
        wheel(ui, 100_000.);
        rest(ui);
    };
    to_top(&mut ui);
    let without = tour(&mut ui, None);

    // From a letter, and from the left edge above the rail.
    for from_edge in [false, true] {
        to_top(&mut ui);
        let letter = letter_below(&mut ui, point(left + px(200.), px(150.)));
        let from = if from_edge {
            point(left + px(20.), letter.y)
        } else {
            letter
        };
        assert!(from.y < ui.bounds_of("turn-rail").top());
        let to = letter_below(&mut ui, letter + point(px(20.), px(60.)));
        ui.act(|window, cx| {
            window.pointer_down(from, MouseButton::Left, cx);
            window.pointer_move(letter, Some(MouseButton::Left), cx);
            window.pointer_move(to, Some(MouseButton::Left), cx);
            window.pointer_up(to, MouseButton::Left, cx);
        });
        let text = copied(&mut ui);
        assert_ne!(text, "nothing");
        assert_eq!(
            tour(&mut ui, Some(&text)),
            without,
            "from the edge: {from_edge}"
        );
    }
}

/// A click on a turn that isn't loaded leaves what is read where it is while
/// its page comes in, and then goes there, unless the user scrolled, pressed
/// Escape or sent a prompt meanwhile. The page moves no notch.
#[test]
fn a_turn_not_loaded_is_gone_to_once_it_is() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Meanwhile {
        Waits,
        Scrolls,
        Escapes,
        Sends,
    }
    for meanwhile in [
        Meanwhile::Waits,
        Meanwhile::Scrolls,
        Meanwhile::Escapes,
        Meanwhile::Sends,
    ] {
        let mut ui = start("rail-seek");
        open(&mut ui);
        play(&mut ui);
        assert!(prompt_at(&mut ui, 2).is_none(), "not loaded");
        let last = prompt_at(&mut ui, TURNS - 1);
        let strip = ui.bounds_of("turn-rail");
        let second = notch(&mut ui, 2);
        click_at(&mut ui, second);
        ui.wait_for_daemon("the page asked for", |fake| {
            fake.waiting(Answers::HistoryPages) == 1
        });
        play(&mut ui);
        assert_eq!(prompt_at(&mut ui, TURNS - 1), last, "{meanwhile:?}");
        match meanwhile {
            Meanwhile::Waits => {}
            Meanwhile::Scrolls => wheel(&mut ui, 40.),
            Meanwhile::Escapes => ui.act(|window, cx| window.press("escape", cx)),
            Meanwhile::Sends => {
                ui.send("list files");
                ui.wait_until("the turn's approval", |window, _, _| {
                    is_visible(window, "approval-allow-once")
                });
            }
        }
        play(&mut ui);
        let (read, left_at) = (at(&mut ui), prompt_at(&mut ui, TURNS - 1));
        let opened = ui.session().entries().len();
        ui.fake().release(Answers::HistoryPages);
        ui.wait_for_session("the page", |session| session.entries().len() > opened);
        play(&mut ui);
        if meanwhile == Meanwhile::Waits {
            ui.wait_until("the turn loaded", |window, _, _| {
                rail(window).is_some_and(|(turn, _)| turn == 2)
            });
            play(&mut ui);
            assert_landed(&mut ui, 2);
        } else {
            assert_eq!(at(&mut ui), read, "{meanwhile:?}");
            assert_eq!(prompt_at(&mut ui, TURNS - 1), left_at, "{meanwhile:?}");
        }
        if meanwhile != Meanwhile::Sends {
            assert_eq!(ui.bounds_of("turn-rail"), strip);
        }
    }
}

/// Turned off in Settings, the rail is gone from the open session at once,
/// and the commands still go from turn to turn. In a window with no gutter
/// for it, it leaves clicks to the transcript, and on a phone's page it
/// isn't drawn, as the text starts right there.
#[test]
fn the_rail_is_there_only_when_wanted_and_takes_clicks_only_with_room() {
    let mut ui = start("rail-off");
    ui.fake().release(Answers::HistoryPages);
    open(&mut ui);
    let twelfth = notch(&mut ui, 12);
    click_at(&mut ui, twelfth);
    ui.wait_until("turn 12", |window, _, _| {
        rail(window).is_some_and(|(turn, _)| turn == 12)
    });
    play(&mut ui);
    set(&mut ui, |settings| settings.turn_ticks = false);
    ui.act(|window, _| assert!(!is_visible(window, "turn-rail"), "gone at once"));
    ui.act(|window, cx| window.press("alt-up", cx));
    play(&mut ui);
    set(&mut ui, |settings| settings.turn_ticks = true);
    play(&mut ui);
    assert_landed(&mut ui, 11);

    for (width, drawn) in [(760., true), (390., false)] {
        scale_window(&mut ui, 100, (width, 700.));
        play(&mut ui);
        let read = at(&mut ui);
        let edge = ui.bounds_of("transcript").left();
        let rail = ui.bounds_of("turn-rail");
        for x in [4., 12.] {
            click_at(&mut ui, point(edge + px(x), rail.top() + px(4.)));
            play(&mut ui);
            assert_eq!(at(&mut ui), read);
        }
        wheel(&mut ui, 40.);
        ui.settle();
        let from_edge = |x: f32| f64::from(edge) + f64::from(x);
        let rows = f64::from(rail.top())..f64::from(rail.bottom());
        let ticks = ui.drawn_rows(from_edge(1.), from_edge(4.)..from_edge(12.), rows);
        assert_eq!(!ticks.is_empty(), drawn, "{width} wide");
    }
}

/// A session opened while it works has every turn on its rail if its rho
/// reads the tree during a turn, and else the loaded ones until the turn
/// ends. Either way History shows its tree only then.
#[test]
fn a_session_opened_at_work_asks_for_its_turns() {
    for (reads, then) in [
        (TreeReads::Always, Some(TURNS + 1)),
        (TreeReads::BetweenTurns, None),
    ] {
        let mut ui = start("rail-busy");
        ui.fake().tree_reads(reads);
        ui.wait_until("saved sessions", |window, _, _| {
            is_visible(window, "session-local-old")
        });
        ui.send_from_elsewhere("old", "list files", Send::Prompt);
        ui.wait_for_daemon("the turn", |fake| fake.prompts("old") == 1);
        ui.open_old_session();
        ui.wait_until("the turn's approval", |window, _, _| {
            is_visible(window, "approval-allow-once")
        });
        let few = loaded(&mut ui);
        assert!(few < TURNS, "{few} turns opened");
        let turns = then.unwrap_or(few);
        ui.wait_until("the turns on the rail", |window, _, _| {
            rail(window).is_some_and(|(_, of)| of == turns)
        });
        for _ in 0..3 {
            play(&mut ui);
        }
        ui.act(|window, _| assert_eq!(rail(window).map(|(_, of)| of), Some(turns), "{reads:?}"));
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            let history = view.read(cx).history_shown();
            assert!(matches!(history, HistoryShown::Waiting), "{reads:?}");
        });
        ui.click("approval-allow-once");
        ui.wait_for_session("the turn's end", |session| {
            session.state() == &RunState::Idle
        });
        ui.wait_until("every turn on the rail", |window, _, _| {
            rail(window).is_some_and(|(_, of)| of == TURNS + 1)
        });
    }
}

/// Starts the app again on `ui`'s daemon, which reads trees as `reads` says.
/// The app reopens "old", whose tree waits for a release.
fn start_again(ui: Harness, name: &'static str, reads: TreeReads) -> Harness {
    let machines = Machines {
        dir: Some(LaunchDir::Default(None)),
        ..Machines::default()
    };
    ui.fake().tree_reads(reads);
    ui.fake().hold(Answers::HistoryPages);
    ui.fake().hold(Answers::Trees);
    let mut ui = ui.reopen_on(name, machines);
    set(&mut ui, |settings| {
        settings.smooth_scroll = SmoothScroll::Off;
    });
    ui.wait_for_daemon("the tree asked for", |fake| {
        fake.waiting(Answers::Trees) != 0
    });
    scale_window(&mut ui, 100, (1280., 860.));
    play(&mut ui);
    ui
}

/// Checks that the view only observes "old", and offers no history to move
/// along.
fn assert_observed(ui: &mut Harness, attaches: usize) {
    assert_eq!(ui.fake().attaches("old"), attaches);
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        let history = view.read(cx).history_shown();
        assert!(matches!(history, HistoryShown::Refused(_)));
    });
}

/// The session the app reopens as it starts, which it only observes, has all
/// its turns on the rail if its rho reads the tree of one it hasn't loaded,
/// and a click goes to any without joining the session. An older rho refuses,
/// which leaves the loaded ones.
#[test]
fn the_session_reopened_at_launch_has_its_turns_without_joining() {
    for reads in [TreeReads::Always, TreeReads::BetweenTurns] {
        let mut ui = start("rail-first");
        open(&mut ui);
        // Unloads the session.
        ui.fake().restart();
        let mut ui = start_again(ui, "rail-start", reads);
        let few = loaded(&mut ui);
        assert!(few < TURNS, "{few} turns opened");
        assert_eq!(turns(&mut ui), Some(few));
        let attaches = ui.fake().attaches("old");
        ui.fake().release(Answers::Trees);
        ui.wait_for_daemon("the tree's answer", |fake| {
            fake.waiting(Answers::Trees) == 0
        });
        if reads == TreeReads::Always {
            ui.wait_until("every turn on the rail", |window, _, _| {
                rail(window).is_some_and(|(_, turns)| turns == TURNS)
            });
            let second = notch(&mut ui, 2);
            ui.act(|window, cx| window.pointer_move(second, None, cx));
            play(&mut ui);
            ui.shot("started");
            click_at(&mut ui, second);
            ui.wait_for_daemon("the page asked for", |fake| {
                fake.waiting(Answers::HistoryPages) == 1
            });
            ui.fake().release(Answers::HistoryPages);
            ui.wait_until("the turn loaded", |window, _, _| {
                rail(window).is_some_and(|(turn, _)| turn == 2)
            });
            play(&mut ui);
            assert_landed(&mut ui, 2);
        } else {
            for _ in 0..3 {
                play(&mut ui);
            }
            assert_eq!(turns(&mut ui), Some(few));
        }
        assert_observed(&mut ui, attaches);
    }
}

/// The rail keeps its turns while a newer tree is on its way or can't be
/// read: as the connection comes back, and as the user joins the session.
/// The new tree then takes away the turns it no longer has.
#[test]
fn the_rail_keeps_its_turns_until_a_newer_tree_is_there() {
    let mut ui = start("rail-kept-first");
    open(&mut ui);
    let mut ui = start_again(ui, "rail-kept", TreeReads::Always);
    ui.fake().release(Answers::Trees);
    ui.wait_until("every turn on the rail", |window, _, _| {
        rail(window).is_some_and(|(_, turns)| turns == TURNS)
    });
    let asked_again = |ui: &mut Harness| {
        ui.poll(
            WAIT,
            "the tree asked for again",
            |ui| {
                ui.cx.advance_clock(Duration::from_millis(16));
                ui.frame();
                assert_eq!(turns(ui), Some(TURNS));
                ui.fake().waiting(Answers::Trees) == 1
            },
            Harness::labels_seen,
        );
    };

    ui.fake().tree_reads(TreeReads::BetweenTurns);
    ui.fake().restart();
    ui.fake().hold(Answers::HistoryPages);
    ui.fake().hold(Answers::Trees);
    asked_again(&mut ui);
    ui.fake().release(Answers::Trees);
    ui.wait_for_daemon("the refusal", |fake| fake.waiting(Answers::Trees) == 0);
    play(&mut ui);
    assert_eq!(turns(&mut ui), Some(TURNS), "refused");

    // Another client's rewind left the last ten.
    set_turns(&ui, 10);
    ui.fake().hold(Answers::Trees);
    ui.click("session-local-old");
    asked_again(&mut ui);
    ui.fake().release(Answers::Trees);
    ui.wait_until("the turns left", |window, _, _| {
        rail(window).is_some_and(|(_, turns)| turns == 10)
    });
}

/// A turn that runs as the app starts is only watched if rho refuses the
/// app's join. An older rho is busy until it ends, and is then asked again.
#[test]
fn a_watched_turn_that_ends_has_the_tree_read_again() {
    let mut ui = start("rail-watched-first");
    open(&mut ui);
    ui.send_from_elsewhere("old", "list files", Send::Prompt);
    ui.wait_until("the turn's approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.fake().refuse_attaches(&SessionId::from("old"));
    let mut ui = start_again(ui, "rail-watched", TreeReads::BetweenTurns);
    ui.wait_for_daemon("the refused join", |fake| fake.refused_attaches("old") == 1);
    let few = loaded(&mut ui);
    let attaches = ui.fake().attaches("old");
    ui.fake().release(Answers::Trees);
    ui.wait_for_daemon("the refusal", |fake| fake.waiting(Answers::Trees) == 0);
    play(&mut ui);
    assert_eq!(turns(&mut ui), Some(few));

    // What else happens in the turn has nothing asked again.
    ui.fake().hold(Answers::Trees);
    ui.fake().notice(&SessionId::from("old"), "Connected");
    ui.wait_for_session("the notice", |session| {
        matches!(session.entries().last(), Some(Entry::Notice(_)))
    });
    play(&mut ui);
    assert_eq!(ui.fake().waiting(Answers::Trees), 0, "asked again");
    ui.fake().release(Answers::Trees);

    let target = ui.target.clone();
    ui.cx.update(|cx| {
        cx.spawn(async move |_| {
            let (daemon, _events) = Daemon::connect(target)
                .await
                .expect("a second client connects");
            let stopped = daemon.cancel(&SessionId::from("old"), None).await;
            stopped.expect("the turn stops");
        })
        .detach();
    });
    ui.wait_until("every turn on the rail", |window, _, _| {
        rail(window).is_some_and(|(_, turns)| turns == TURNS + 1)
    });
    assert_observed(&mut ui, attaches);
}
