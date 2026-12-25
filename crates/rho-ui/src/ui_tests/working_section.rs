//! Sessions at work move to Working, at the end of the sidebar's list, and
//! come back once they need the user or end.

use gpui_kit::{point, InputEvent as _, ScrollDelta, ScrollEvent};
use rho_ui_core::fake_daemon::Pose;

use super::*;

fn shows(ui: &mut Harness, id: &'static str) -> bool {
    let mut shows = false;
    ui.act(|window, _| shows = is_visible(window, id));
    shows
}

/// Whether `row` shows above Working, not kept under its closed header.
fn stays_above(ui: &mut Harness, row: &'static str) -> bool {
    shows(ui, row) && ui.bounds_of(row).top() < ui.bounds_of("toggle-working").top()
}

/// A turn that has run a while moves its row to Working in every rho-ui of
/// the daemon, but for the one whose user has it open. What the user must
/// see brings it back.
#[test]
fn a_working_session_moves_but_not_from_under_its_reader() {
    const ROW: &str = "session-local-old";
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_session("later", Path::new("/w/a"), "Later");
    keep(&daemon, &["s1", "old", "later"]);
    let target = daemon.target();
    let mut reads = Harness::open(
        "working-reads",
        target.clone(),
        Some(daemon),
        Projects::default(),
    );
    let mut other = Harness::open("working", target, None, Projects::default());
    for ui in [&mut reads, &mut other] {
        ui.wait_until("the sessions", |window, _, _| is_visible(window, ROW));
    }
    reads.click(ROW);
    reads.wait_for_session("its history", |session| !session.is_replaying());
    // The one that began later moves in both, so "old" was due before it.
    for id in ["old", "later"] {
        reads.fake().pose(id, Pose::Working);
        for ui in [&mut reads, &mut other] {
            ui.wait_until("its work", |window, _, _| {
                says(window, &format!("session-local-{id}"), "Working")
            });
        }
    }
    reads.wait_for_label("toggle-working", "Working · 1");
    assert!(stays_above(&mut reads, ROW), "it is being read");
    other.wait_for_label("toggle-working", "Working · 2");
    assert!(!shows(&mut other, ROW), "its part is closed");
    other.shot("closed");
    other.click("toggle-working");
    assert!(shows(&mut other, "session-local-old-ran"));
    other.shot("open");

    reads.click("session-local-s1");
    reads.wait_for_label("toggle-working", "Working · 2");

    reads.fake().pose("old", Pose::Approval("make deploy"));
    for ui in [&mut reads, &mut other] {
        ui.wait_for_label("session-local-old-status", "Needs you");
        ui.wait_for_label("toggle-working", "Working · 1");
    }
}

/// The session on screen stays in Working though one under it asks. Its row
/// says so, in place of how long its turn has run.
#[test]
fn a_row_kept_in_working_says_that_one_under_it_needs_the_user() {
    let mut ui = Harness::start_with("working-asks", Script::default(), &["s1", "old"]);
    ui.wait_until("the sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.fake()
        .start_session("old", "child", "Read the logs", Started::Working);
    ui.fake().pose("old", Pose::Working);
    ui.wait_for_label("session-local-old-status", "Working");
    ui.open_working();
    ui.click("session-local-old");
    ui.wait_until("how long it ran", |window, _, _| {
        is_visible(window, "session-local-old-ran")
    });
    ui.fake().pose("child", Pose::Approval("make deploy"));
    ui.wait_for_label("session-local-old-status", "1 needs you");
    assert!(shows(&mut ui, "toggle-working"), "it stays there");
}

/// The title typed meanwhile is saved whole, and the row moves after.
#[test]
fn a_row_being_renamed_stays_until_its_title_is_saved() {
    let mut ui = Harness::start_with("working-rename", Script::default(), &["s1", "old"]);
    ui.wait_until("the sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.fake().pose("old", Pose::Working);
    ui.wait_for_label("session-local-old-status", "Working");
    ui.act(|window, cx| window.right_click("session-local-old", cx));
    click_label(&mut ui, "Rename…");
    ui.act(|window, cx| window.input("Parser", cx));
    // One that began later moves meanwhile.
    ui.fake().pose("s1", Pose::Working);
    ui.wait_for_label("toggle-working", "Working · 1");
    assert!(
        stays_above(&mut ui, "session-local-old"),
        "it is being renamed"
    );
    ui.act(|window, cx| {
        window.input(" work", cx);
        window.press("enter", cx);
    });
    ui.wait_for_daemon("the title saved", |fake| {
        fake.title("old").as_deref() == Some("Parser work")
    });
    ui.wait_for_label("toggle-working", "Working · 2");
}

/// While its daemon is gone, a row stays in Working, though nothing says how
/// long its turn has run.
#[test]
fn a_daemon_that_went_away_leaves_its_rows_in_working() {
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1", "old"]);
    let mut ui = Harness::open(
        "working-away",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.wait_until("the sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its history", |session| !session.is_replaying());
    ui.fake().pose("old", Pose::Working);
    ui.wait_for_label("session-local-old-status", "Working");
    ui.open_working();
    ui.wait_until("how long it ran", |window, _, _| {
        is_visible(window, "session-local-old-ran")
    });

    ui.fake().crash();
    ui.wait_until("the way back", |window, _, _| {
        is_usable(window, "link-reconnect")
    });
    ui.wait_for_label("toggle-working", "Working · 1");
    assert!(shows(&mut ui, "session-local-old"));
    assert!(!shows(&mut ui, "session-local-old-ran"));
    ui.shot("away");

    ui.click("link-reconnect");
    ui.wait_until("its turn again", |window, _, _| {
        assert_eq!(
            label_of(window, "toggle-working").as_deref(),
            Some("Working · 1")
        );
        is_visible(window, "session-local-old-ran")
    });
}

/// In a list the user scrolled, the rows in view stay in place as another
/// moves above them.
#[test]
fn rows_in_view_stay_as_one_above_goes_and_comes_back() {
    let daemon = FakeDaemon::start(Script::default());
    let ids: Vec<String> = (10..50).map(|ix| format!("n{ix}")).collect();
    for id in &ids {
        daemon.save_session(id, Path::new("/w/a"), id);
    }
    keep(&daemon, &ids.iter().map(String::as_str).collect::<Vec<_>>());
    let mut ui = Harness::open(
        "working-scrolled",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.wait_until("the sessions", |window, _, _| {
        is_visible(window, "session-local-n49")
    });
    let position = ui.bounds_of("sidebar").center();
    ui.act(|window, cx| {
        let turn = ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-300.))),
            ..ScrollEvent::default()
        };
        window.dispatch_event(turn.to_platform_input(), cx);
    });
    ui.settle();
    assert!(!shows(&mut ui, "session-local-n49"), "it is above");
    let stays = "session-local-n38";
    let was = ui.bounds_of(stays).top();
    for id in ["n49", "n35"] {
        ui.fake().pose(id, Pose::Working);
    }
    ui.wait_for_label("session-local-n35-status", "Working");
    // "n49" began first, so it has gone too.
    advance_until(&mut ui, Duration::from_millis(500), "n35 gone", |ui| {
        !shows(ui, "session-local-n35")
    });
    assert_eq!(ui.bounds_of(stays).top(), was, "one above went");
    ui.fake().finish("n49");
    ui.wait_until("it back, above", |window, _, _| {
        label_of(window, "toggle-working").is_none_or(|label| label == "Working · 1")
    });
    ui.settle();
    assert_eq!(ui.bounds_of(stays).top(), was, "it came back");
}
