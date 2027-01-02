//! The order of the active leads: the user's alone, as a fake daemon keeps
//! it. How a row is held and let go is `moving.rs`'s to test.

use gpui_kit::{point, MouseButton};
use rho_ui_core::{
    fake_daemon::{Pose, SessionLists},
    RowPlace, SessionMark,
};

use super::moving::{drag, order, release, shows};
use super::sidebar_keys::{highlighted, press};
use super::*;

const A: &str = "session-local-lead-a";
const B: &str = "session-local-lead-b";
const C: &str = "session-local-lead-c";

/// Three leads nobody pinned or moved, "a" the newest. "b" works in a project,
/// so its row is taller than the others.
fn open(name: &'static str, script: Script, arrange: impl FnOnce(&FakeDaemon)) -> Harness {
    let daemon = FakeDaemon::start(script);
    for (id, projects) in [
        ("lead-c", vec![]),
        ("lead-b", vec![PathBuf::from("/w/b")]),
        ("lead-a", vec![]),
    ] {
        daemon.save_lead(id, Path::new("/w/lead"), id, &projects);
    }
    keep(&daemon, &["s1"]);
    arrange(&daemon);
    let mut ui = Harness::open_with(name, daemon.target(), Some(daemon), Machines::default());
    ui.wait_until("the leads", |window, _, _| {
        [A, B, C].iter().all(|id| is_visible(window, *id))
    });
    ui
}

/// Retitles lead `id`, so that a wait for `title` is one for the next list.
fn relist(ui: &mut Harness, id: &str, title: &str) {
    ui.fake().retitle(id, title);
    ui.fake().say_sessions_changed();
    let label = format!("session-local-{id}-title");
    advance_until(ui, Duration::from_secs(1), "the next list", |ui| {
        ui.label(label.clone()).as_deref() == Some(title)
    });
}

/// A lead dragged anywhere among the leads lands where the list made room,
/// and stays there: through the next list, another lead's turn and a question
/// of its own. One made since comes in on top.
#[test]
fn a_lead_stays_where_it_is_dragged() {
    let mut ui = open("lead-order", Script::default(), |_| {});
    let all = [A, B, C];
    assert_eq!(order(&mut ui, &all), all, "the newest on top");
    let [short, tall] = [A, B].map(|id| ui.bounds_of(id).size.height);
    assert!(short < tall, "rows of different heights");

    for (row, down, after) in [
        (A, tall * 0.6, [B, A, C]),
        (B, tall + short, [A, C, B]),
        (C, -short * 0.6, [C, A, B]),
        (B, -(tall + short), [B, C, A]),
    ] {
        let at = drag(&mut ui, row, down);
        let slot = ui.bounds_of("landing");
        release(&mut ui, at);
        assert_eq!(order(&mut ui, &all), after, "{row} by {down}");
        assert_eq!(ui.bounds_of(row), slot, "{row} lands in its slot");
        let id = row.trim_start_matches("session-local-");
        ui.wait_for_daemon("its place", |fake| fake.place(id).is_some());
        assert_eq!(ui.fake().mark(id), None, "it is not pinned");
    }

    let after = [B, C, A];
    relist(&mut ui, "lead-a", "Listed again");
    assert_eq!(order(&mut ui, &all), after, "the next list");
    ui.fake().pose("lead-a", Pose::Working);
    relist(&mut ui, "lead-a", "At work");
    ui.fake().finish("lead-a");
    relist(&mut ui, "lead-a", "Done");
    assert_eq!(order(&mut ui, &all), after, "another lead's turn");
    ui.fake().pose("lead-c", Pose::Question("Which one?"));
    relist(&mut ui, "lead-c", "Asks");
    assert_eq!(order(&mut ui, &all), after, "a question");

    let fake = ui.fake();
    fake.save_lead("lead-d", Path::new("/w/lead"), "lead-d", &[]);
    fake.say_sessions_changed();
    let new = "session-local-lead-d";
    advance_until(&mut ui, Duration::from_secs(1), "the new lead", |ui| {
        shows(ui, new)
    });
    assert_eq!(order(&mut ui, &[new, A, B, C]), [new, B, C, A]);
    ui.shot("moved");
}

/// Alt with the arrows moves a lead one place, and no further than the ends.
/// It takes off a pin an earlier Rho UI gave it, by which Rho wouldn't say it
/// is done.
#[test]
fn the_keyboard_moves_a_lead_by_one() {
    let mut ui = open("lead-order-keys", Script::default(), |daemon| {
        daemon.pin_at("lead-c", RowPlace::since(1, "lead-c"));
    });
    let all = [A, B, C];
    assert_eq!(order(&mut ui, &all), all);
    press(&mut ui, "secondary-p");
    press(&mut ui, "tab");
    for _ in 0..8 {
        if highlighted(&mut ui).as_deref() != Some(C) {
            press(&mut ui, "down");
        }
    }
    for (key, after) in [
        ("alt-down", [A, B, C]),
        ("alt-up", [A, C, B]),
        ("alt-up", [C, A, B]),
        ("alt-up", [C, A, B]),
        ("alt-down", [A, C, B]),
    ] {
        press(&mut ui, key);
        ui.settle();
        assert_eq!(order(&mut ui, &all), after, "{key}");
        assert_eq!(highlighted(&mut ui).as_deref(), Some(C), "{key}");
    }
    ui.wait_for_daemon("it unpinned", |fake| {
        matches!(fake.mark("lead-c"), Some(SessionMark::Kept { .. }))
    });
}

/// At a Rho that keeps no lead's place, a dragged one says so and goes back.
#[test]
fn a_lead_of_an_older_rho_says_it_cant_move() {
    let script = Script {
        session_lists: SessionLists::Unordered,
        ..Script::default()
    };
    let mut ui = open("lead-order-older", script, |_| {});
    let from = ui.bounds_of(A).center();
    let to = from + point(Pixels::ZERO, ui.bounds_of(B).size.height * 2.);
    drag(&mut ui, A, to.y - from.y);
    let note = ui.label("lifted-note");
    assert_eq!(note.as_deref(), Some("Update Rho on local to move this"));
    ui.act(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    ui.settle();
    assert_eq!(order(&mut ui, &[A, B, C]), [A, B, C]);
}
