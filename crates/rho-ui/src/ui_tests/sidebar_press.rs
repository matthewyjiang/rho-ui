//! A press in the sidebar whose row moves before the release, as when a new
//! lead lists above it.

use gpui_kit::{point, MouseButton, Point};
use rho_ui_core::fake_daemon::Pose;

use super::*;

const LEAD: &str = "session-local-lead";
const PLAIN: &str = "session-local-plain";
const HEADER: &str = "sessions-header";

/// Lead "lead" over worker "w1", and "plain" and "other" under Sessions.
fn start(name: &'static str) -> (Harness, tempfile::TempDir) {
    let home = tempfile::tempdir().expect("a rho home");
    let folder = home.path().join("leads").join("lead");
    std::fs::create_dir_all(&folder).expect("the lead's folder");
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_lead("lead", &folder, "Ship the parser", &[]);
    daemon.start_session("lead", "w1", "Write the grammar", Started::Idle);
    for id in ["other", "plain"] {
        daemon.save_session(id, Path::new("/w"), id);
    }
    keep(&daemon, &["lead", "plain", "other"]);
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with(name, daemon.target(), Some(daemon), machines);
    ui.wait_until("the sessions", |window, _, _| {
        [LEAD, PLAIN, HEADER]
            .iter()
            .all(|id| is_visible(window, *id))
    });
    (ui, home)
}

/// Presses `id` near its top edge, and says where.
fn press(ui: &mut Harness, id: &'static str) -> Point<Pixels> {
    let at = ui.bounds_of(id).origin + point(px(20.), px(3.));
    ui.act(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
    });
    at
}

fn release(ui: &mut Harness, at: Point<Pixels>) {
    ui.act(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
}

/// Another lead starts, whose row pushes `id` off `at`.
fn push_away(ui: &mut Harness, id: &'static str, at: Point<Pixels>) {
    let folder = Path::new("/nonexistent/rho/leads/second");
    ui.fake().save_lead("second", folder, "Ship the lexer", &[]);
    ui.fake().set_mark("second", &NewSessionMark::Kept);
    // The turn that starts has the sidebar read the daemon's list again.
    ui.fake().pose("w1", Pose::Working);
    advance_until(ui, Duration::from_secs(1), "the row to move", |ui| {
        !ui.bounds_of(id).contains(&at)
    });
}

fn opened(ui: &mut Harness) -> Option<String> {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session()?;
        let id = view.read(cx).session().id().as_str().to_owned();
        Some(id)
    })
}

/// The header or session pressed takes the click, once, though the list
/// moved another under the pointer.
#[test]
fn a_click_acts_on_what_was_pressed_though_the_list_moves() {
    let (mut ui, _home) = start("press-header");
    let at = press(&mut ui, HEADER);
    push_away(&mut ui, HEADER, at);
    release(&mut ui, at);
    ui.act(|window, _| assert!(!is_visible(window, PLAIN), "the header folded"));
    assert_eq!(opened(&mut ui), None, "and opened nothing");

    let (mut ui, _home) = start("press-session");
    let at = press(&mut ui, PLAIN);
    push_away(&mut ui, PLAIN, at);
    release(&mut ui, at);
    ui.wait_for_session("the session pressed", |session| {
        session.id().as_str() == "plain"
    });
}

/// A click whose pointer or row went away does nothing, to the row pressed
/// or to the one under the pointer.
#[test]
fn a_press_that_loses_its_row_does_nothing() {
    let (mut ui, _home) = start("press-moved");
    let at = press(&mut ui, PLAIN);
    push_away(&mut ui, PLAIN, at);
    release(&mut ui, at - point(px(0.), px(12.)));
    assert_eq!(opened(&mut ui), None, "the pointer left it");

    let at = press(&mut ui, PLAIN);
    ui.fake().set_mark("plain", &NewSessionMark::Done);
    // The worker's turn ends, so the sidebar reads the daemon's list again.
    ui.fake().finish("w1");
    advance_until(&mut ui, Duration::from_secs(1), "it settled", |ui| {
        ui.label(PLAIN).is_none()
    });
    release(&mut ui, at);
    assert_eq!(opened(&mut ui), None, "it left the list");
}

/// A match that names the lead it is under has room for that line.
#[test]
fn a_match_has_room_to_name_its_lead() {
    const TAG: &str = "session-local-w1-from";
    let (mut ui, _home) = start("match-lead");
    ui.search_sidebar("grammar");
    ui.wait_until("the lead's name", |window, _, _| is_visible(window, TAG));
    shots(&mut ui, "worker");
    let (row, tag) = (ui.bounds_of("session-local-w1"), ui.bounds_of(TAG));
    assert!(row.contains(&tag.origin) && row.contains(&tag.bottom_right()));
}
