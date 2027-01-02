//! A request that waits and the message, where a phone's own keyboard leaves
//! little room for them.

use gpui_kit::{point, InputEvent as _, Point, ScrollDelta, ScrollEvent};

use rho_ui_core::fake_daemon::{runtimes::LOST_PROMPT, FakeControl, Pose};

use super::{
    composer_footer::{footer_fits, full_footer},
    history::{tap, tap_at},
    runtimes::draft_on_claude,
    *,
};
use crate::{design::FINGER, keys::AsPage, window_fit::on_phone::OnPhone};

const PAGE: (f32, f32) = (402., 731.);

/// What a keyboard leaves of [`PAGE`].
const TYPING: (f32, f32) = (402., 432.);

/// What a keyboard leaves of a small phone on its side.
const STRIP: (f32, f32) = (667., 149.);

/// A phone's page with a reply on it.
fn start(name: &'static str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    replied(&mut ui);
    ui.cx.update(|cx| cx.set_global(AsPage));
    ui.act(|window, _| window.activate_window());
    scale_window(&mut ui, 100, PAGE);
    ui
}

#[track_caller]
fn assert_whole(ui: &mut Harness, ids: &[&'static str]) {
    for &id in ids {
        assert!(is_whole(ui, id), "{id} leaves the page");
    }
}

/// A failure's notice stays until it is tapped, and leaves the sidebar's first
/// session clear. A tap on it presses nothing of the header under it.
#[test]
fn a_failure_leaves_the_first_session_clear() {
    let mut ui = start("phone-low-failure-sidebar");
    let first = SharedString::from(format!("session-local-{}", ui.session().id().as_str()));
    let tap_notice = |ui: &mut Harness, at: Point<Pixels>| {
        assert!(ui.bounds_of("notification").contains(&at));
        tap_at(ui, at);
        ui.settle();
        ui.act(|window, cx| assert_eq!(window.notifications(cx).len(), 0));
    };

    ui.toggle_pane("toggle-sidebar");
    fail(&mut ui);
    ui.shot("shown");
    let (notice, row) = (ui.bounds_of("notification"), ui.bounds_of(first.clone()));
    assert!(
        notice.bottom() < row.center().y,
        "{notice:?} covers {row:?}"
    );
    tap_notice(&mut ui, notice.center());
    ui.toggle_pane("toggle-sidebar");
    fail(&mut ui);
    let under = ui.bounds_of("toggle-sidebar").center();
    tap_notice(&mut ui, under);
    ui.act(|window, _| {
        assert!(!is_visible(window, first.clone()), "the sidebar is open");
    });
}

/// It leaves the message and a request's buttons clear too, in a low page. On
/// a wide window it lies where Kit puts it.
#[test]
fn a_failure_leaves_the_message_and_a_request_clear() {
    let mut ui = start("phone-low-failure");
    fail(&mut ui);
    ui.type_in("half a message");
    for size in [STRIP, TYPING, (320., 228.)] {
        scale_window(&mut ui, 100, size);
        ui.shot(&format!("{}x{}", size.0, size.1));
        assert_clear_of_notice(&mut ui, "composer");
    }

    ui.act(gpui_kit::component::WindowExt::clear_notifications);
    scale_window(&mut ui, 100, PAGE);
    ui.send(", then list the files");
    ui.wait_until("the request", |window, _, _| {
        is_visible(window, "input-header")
    });
    scale_window(&mut ui, 100, STRIP);
    tap(&mut ui, &"input-header".into());
    ui.settle();
    assert_reached_in_card(&mut ui, "approval-allow-once");
    fail(&mut ui);
    ui.shot("request");
    assert_clear_of_notice(&mut ui, "approval-allow-once");

    scale_window(&mut ui, 100, (1200., 800.));
    let usual = gpui_kit::component::notification::NotificationSettings::default();
    let notice = ui.bounds_of("notification");
    assert_eq!(
        (notice.top(), px(1200.) - notice.right(), notice.size.width),
        (usual.margins.top, usual.margins.right, usual.width)
    );
}

fn fail(ui: &mut Harness) {
    ui.act(|window, cx| {
        let why = "It isn't in the session list; it may have been deleted.";
        crate::failure::tell("Couldn't open the session", why, window, cx);
    });
    ui.settle();
}

/// `id` is whole on the page, and under the notice.
#[track_caller]
fn assert_clear_of_notice(ui: &mut Harness, id: &'static str) {
    assert_whole(ui, &[id]);
    let (notice, at) = (ui.bounds_of("notification"), ui.bounds_of(id));
    assert!(notice.bottom() <= at.top(), "{notice:?} covers {id} {at:?}");
}

/// Where a phone's keyboard leaves room for a request or the message, one
/// that comes while the user writes shows its header and leaves them the
/// keyboard. Opened, it can be read and answered, with the permission mode in
/// sight, and the message is there to go back to.
#[test]
fn a_request_can_be_answered_over_a_phones_keyboard() {
    let cases = [
        (
            "secret",
            "question-reason",
            &["secret-value", "secret-save", "approval-decline"][..],
        ),
        (
            "list the files",
            "approval-subject",
            &["approval-allow-once", "approval-deny"],
        ),
        (
            "questions",
            "question-lang-rust",
            &["questions-next", "approval-decline"],
        ),
    ];
    for (asks, words, answers) in cases {
        let mut ui = start("phone-low");
        ui.send(asks);
        ui.type_in("half a message");
        ui.wait_until("the request", |window, _, _| {
            is_visible(window, "input-header")
        });
        for size in [STRIP, (320., 228.)] {
            let shot = |what: &str| format!("{}-{}x{}-{what}", &asks[..4], size.0, size.1);
            scale_window(&mut ui, 100, size);
            ui.shot(&shot("writing"));
            ui.act(|window, cx| assert!(window.has_focused_input(cx), "{asks} at {size:?}"));
            let (header, composer) = (ui.bounds_of("input-header"), ui.bounds_of("composer"));
            assert!(
                header.bottom() <= composer.top(),
                "the composer covers what waits: {asks} at {size:?}"
            );
            assert_whole(
                &mut ui,
                &["input-header", "composer", "composer-send", "config-mode"],
            );

            tap(&mut ui, &"input-header".into());
            ui.settle();
            scroll_card(&mut ui, px(1000.));
            ui.shot(&shot("asks"));
            assert_whole(&mut ui, &["input-header", "input-card", "input-mode"]);
            let middle = ui.bounds_of("input-card-body").size.height;
            assert!(
                middle >= px(24.),
                "{middle:?} is under a line: {asks} at {size:?}"
            );
            let back = ui.bounds_of("questions-toggle").size;
            assert!(
                back.width >= FINGER && back.height >= FINGER,
                "the way back is {back:?}: {asks} at {size:?}"
            );
            assert_reached_in_card(&mut ui, words);
            for id in answers {
                assert_reached_in_card(&mut ui, id);
            }
            ui.shot(&shot("answers"));

            tap(&mut ui, &"questions-toggle".into());
            ui.settle();
            assert_eq!(ui.composer_text(), "half a message");
        }
        tap(&mut ui, &"questions-toggle".into());
        ui.settle();
        let refuse = answers[answers.len() - 1];
        assert_reached_in_card(&mut ui, refuse);
        ui.click(refuse);
        ui.wait_for_session("the answered turn", |session| {
            session.state() == &RunState::Idle && session.inputs().is_empty()
        });
        assert_eq!(ui.composer_text(), "half a message");
    }
}

/// Above a small phone's keyboard, a request shows the command it asks to run,
/// and nothing lies over its answers: once opened where the page is too low for
/// it and the message, and at once where it isn't. A folder with a long path
/// takes several lines, under the command, and stays there once the keyboard is
/// gone. A long command shows from its start.
#[test]
fn a_request_shows_its_command_on_a_small_phone() {
    let long = "/home/me/projects/manipulation-experiments/.worktrees/fix-gripper-calibration";
    let command = "cargo test --workspace -- --nocapture && git push origin HEAD && gh pr create";
    for (name, path, command) in [
        ("long", long, "cargo test"),
        ("short", "/w/a", "cargo test"),
        ("command", long, command),
    ] {
        shows_its_command(name, path, command);
    }
}

fn shows_its_command(name: &str, path: &str, command: &str) {
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_session("asks", Path::new(path), "Fix the gripper");
    keep(&daemon, &["asks"]);
    let (target, projects) = (daemon.target(), Projects::default());
    let mut ui = Harness::open("phone-small-request", target, Some(daemon), projects);
    ui.wait_until("the session's row", |window, _, _| {
        is_visible(window, "session-local-asks")
    });
    ui.click("session-local-asks");
    ui.wait_for_session("its history", |session| !session.is_replaying());
    ui.cx.update(|cx| cx.set_global(AsPage));
    ui.act(|window, _| window.activate_window());
    let _phone = OnPhone::new();
    run_in_background(&mut ui, 0..1);
    ui.type_in("half a message");
    ui.fake().pose("asks", Pose::Approval(command));
    ui.wait_until("the request", |window, _, _| {
        is_visible(window, "input-header")
    });
    let is_first = |ui: &mut Harness| {
        ui.bounds_of("approval-subject").top() < ui.bounds_of("approval-folder").top()
    };
    assert!(!is_first(&mut ui), "a tall page has the folder first");
    for height in [290., 340., 383., 384.] {
        scale_window(&mut ui, 100, (375., height));
        ui.shot(&format!("{name}-{height}-writing"));
        assert_whole(&mut ui, &["input-header", "composer", "composer-send"]);
        let (mut folded, mut shows) = (false, false);
        ui.act(|window, _| folded = is_visible(window, "questions-toggle"));
        if folded {
            tap(&mut ui, &"questions-toggle".into());
            ui.settle();
            ui.shot(&format!("{name}-{height}-opened"));
        }
        ui.act(|window, _| shows = is_visible(window, "approval-subject"));
        assert!(shows, "the command isn't in view at {height} in {path}");
        let (words, middle) = (
            ui.bounds_of("approval-subject"),
            ui.bounds_of("input-card-body"),
        );
        let seen = middle.intersect(&words).size.height;
        let most = if name == "command" {
            words.size.height.min(px(40.)) // Two lines of it.
        } else {
            words.size.height
        };
        assert!(
            words.top() >= middle.top() && seen >= most - px(1.),
            "{words:?} is cut by {middle:?} at {height} in {path}"
        );
        let (deny, row) = (ui.bounds_of("approval-deny"), ui.bounds_of("background-0"));
        // An opened request's answers scroll with its middle.
        let scrolled = if folded {
            middle.bottom()
        } else {
            deny.bottom()
        };
        assert!(
            deny.bottom().min(scrolled) <= row.top(),
            "{row:?} lies over {deny:?} at {height}"
        );
        assert_reached_in_card(&mut ui, "approval-folder");
        scroll_card(&mut ui, px(1000.));
        if folded {
            tap(&mut ui, &"questions-toggle".into());
            ui.settle();
        }
    }
    scale_window(&mut ui, 100, PAGE);
    ui.shot(&format!("{name}-tall"));
    assert!(is_first(&mut ui), "the folder moves as the keyboard goes");
}

/// Running work leaves an open request its room on a phone's short page: it
/// covers neither the request's header, where the tap that opens the request
/// would stop it, nor the command to approve. All of it is back once the
/// request is answered.
#[test]
fn running_work_leaves_a_request_its_room() {
    let mut ui = start("phone-low-work");
    let _phone = OnPhone::new();
    for (ix, work) in ["subagent", "background"].into_iter().enumerate() {
        ui.send(work);
        ui.wait_for_session("the work", |session| {
            session.state() == &RunState::Idle && session.background().len() == ix + 1
        });
    }
    ui.send("list the files");
    ui.type_in("half a message");
    ui.wait_until("the request", |window, _, _| {
        is_visible(window, "input-header")
    });
    assert_whole(&mut ui, &["background-0", "background-1"]);

    for size in [(750., 149.), (320., 228.)] {
        let shot = |what: &str| format!("{}x{}-{what}", size.0, size.1);
        scale_window(&mut ui, 100, size);
        ui.shot(&shot("writing"));
        assert_whole(&mut ui, &["input-header", "composer"]);
        tap(&mut ui, &"questions-toggle".into());
        ui.settle();
        ui.shot(&shot("opened"));
        assert_reached_in_card(&mut ui, "approval-allow-once");
        tap(&mut ui, &"questions-toggle".into());
        ui.settle();
        assert_eq!(ui.composer_text(), "half a message");
    }

    assert_eq!(running(&mut ui), 2, "opening the request stopped work");

    scale_window(&mut ui, 100, (750., 320.));
    ui.shot("command");
    assert_command_shows(&mut ui);

    // Each Stop is reached, and one scrolled away takes no tap.
    scroll_at(&mut ui, "beside-message", px(-1000.));
    ui.shot("second-row");
    assert_in_area(&mut ui, "background-stop-1");
    tap(&mut ui, &"background-stop-0".into());
    scroll_at(&mut ui, "beside-message", px(1000.));
    ui.settle();
    assert_eq!(running(&mut ui), 2, "a Stop out of sight stops");
    tap(&mut ui, &"background-stop-0".into());
    ui.wait_for_session("the first stopped", |session| {
        session.background()[0].status() == BackgroundStatus::Cancelled
    });
    assert_eq!(running(&mut ui), 1);

    ui.click("approval-allow-once");
    scale_window(&mut ui, 100, (750., 149.));
    ui.wait_until("the row again", |window, _, _| {
        is_visible(window, "background-stop-0")
    });
}

/// Much running work gives way before the message leaves a page: its rows
/// scroll, and the conversation stays where it is. Where all fits, all shows.
#[test]
fn much_running_work_gives_way_to_the_message() {
    const ROWS: usize = 12;
    let mut ui = start("phone-much-work");
    let _phone = OnPhone::new();
    run_in_background(&mut ui, 0..ROWS);
    ui.type_in("one line\ntwo lines\nthree lines");
    ui.settle();
    let all = ui.bounds_of("background").size.height;
    let last = ui.bounds_of("background-stop-11");
    // The last two are taller than any page above a keyboard.
    for size in [
        STRIP,
        (320., 228.),
        (750., 320.),
        TYPING,
        (375., 553.),
        (720., 480.),
    ] {
        scale_window(&mut ui, 100, size);
        let conversation = conversation_at(&mut ui);
        ui.shot(&format!("{}x{}", size.0, size.1));
        assert_whole(&mut ui, &["composer", "composer-send", "background-0"]);
        assert_eq!(shaded_edges(&mut ui), (false, true), "at {size:?}");
        scroll_at(&mut ui, "beside-message", px(-1000.));
        ui.shot(&format!("{}x{}-end", size.0, size.1));
        assert_eq!(conversation_at(&mut ui), conversation, "at {size:?}");
        assert_in_area(&mut ui, "background-stop-11");
        scroll_at(&mut ui, "beside-message", px(1000.));
    }
    scale_window(&mut ui, 100, PAGE);
    assert_eq!(ui.bounds_of("background").size.height, all);
    assert_eq!(ui.bounds_of("background-stop-11"), last);
}

/// Starts background work until `rows` of it run.
fn run_in_background(ui: &mut Harness, rows: std::ops::Range<usize>) {
    for ix in rows {
        ui.send("background");
        ui.wait_for_session("the work", |session| {
            session.state() == &RunState::Idle && session.background().len() == ix + 1
        });
    }
}

/// An edge of the running work and the plan is shaded while more is beyond it,
/// even where the edge lies between two rows, and no other is.
#[test]
fn an_edge_with_more_beyond_it_is_shaded() {
    let mut ui = start("phone-more-beyond");
    let _phone = OnPhone::new();
    let assert_shaded = |ui: &mut Harness, size: (f32, f32)| {
        scale_window(ui, 100, size);
        ui.shot(&format!("{}x{}", size.0, size.1));
        assert_eq!(shaded_edges(ui), (false, true), "at {size:?}");
        scroll_at(ui, "beside-message", px(-1000.));
        ui.shot(&format!("{}x{}-end", size.0, size.1));
        assert_eq!(shaded_edges(ui), (true, false), "at the end, {size:?}");
        scroll_at(ui, "beside-message", px(1000.));
        scale_window(ui, 100, PAGE);
        assert_eq!(shaded_edges(ui), (false, false), "all shows");
    };
    run_in_background(&mut ui, 0..5);
    assert_shaded(&mut ui, (375., 290.));
    run_in_background(&mut ui, 5..9);
    ui.send("flaky");
    ui.wait_until("the plan", |window, _, _| is_visible(window, "plan"));
    assert_shaded(&mut ui, STRIP);
}

/// Whether the top and the bottom edge of the running work and the plan are
/// shaded, seen in the padding before the rows.
fn shaded_edges(ui: &mut Harness) -> (bool, bool) {
    let area = ui.bounds_of("beside-message");
    let [left, top, bottom] = [area.left(), area.top(), area.bottom()].map(f64::from);
    let mut is_shaded = |rows| !ui.drawn_rows(1., left + 4.0..left + 8., rows).is_empty();
    (is_shaded(top..top + 2.), is_shaded(bottom - 2.0..bottom))
}

/// A conversation that can't go on says so, with its way out, on the lowest
/// page and under running work.
#[test]
fn start_fresh_shows_on_a_low_page() {
    let mut ui = Harness::start("phone-low-lost", Script::default());
    draft_on_claude(&mut ui, "default");
    run_in_background(&mut ui, 0..3);
    ui.send(LOST_PROMPT);
    ui.wait_until("the notice", |window, _, _| {
        is_visible(window, "not-restored")
    });
    let _phone = OnPhone::new();
    for size in [STRIP, (375., 290.)] {
        scale_window(&mut ui, 100, size);
        ui.shot(&format!("{}x{}", size.0, size.1));
        assert_whole(&mut ui, &["not-restored", "start-fresh"]);
    }
}

/// `id` is whole in the area between a request and the message.
#[track_caller]
fn assert_in_area(ui: &mut Harness, id: &'static str) {
    let (area, it) = (ui.bounds_of("beside-message"), ui.bounds_of(id));
    assert!(
        it.top() >= area.top() && it.bottom() <= area.bottom() + px(1.),
        "{id} at {it:?} is cut by {area:?}"
    );
}

/// Where the conversation is scrolled to.
fn conversation_at(ui: &mut Harness) -> (usize, f32) {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).scroll_top(cx)
    })
}

/// An open plan gives way to the message too, down to its heading.
#[test]
fn an_open_plan_gives_way_to_the_message() {
    let mut ui = start("phone-plan-gives-way");
    let _phone = OnPhone::new();
    ui.send("flaky");
    ui.wait_until("the plan", |window, _, _| is_visible(window, "plan"));
    ui.click("plan-toggle");
    ui.type_in("half a message");
    ui.settle();
    let all = ui.bounds_of("plan").size.height;
    for size in [STRIP, (320., 228.)] {
        scale_window(&mut ui, 100, size);
        ui.shot(&format!("{}x{}", size.0, size.1));
        assert_whole(&mut ui, &["composer", "composer-send", "plan-toggle"]);
    }
    scroll_at(&mut ui, "beside-message", px(-1000.));
    ui.shot("end");
    assert_in_area(&mut ui, "plan-2");
    scale_window(&mut ui, 100, PAGE);
    assert_eq!(ui.bounds_of("plan").size.height, all);
}

/// An open plan would take all of a request's middle on a phone's side: it
/// gives way to the command to approve, and has its room on a taller page.
#[test]
fn a_plan_gives_way_to_a_request() {
    let mut ui = start("phone-low-plan");
    let _phone = OnPhone::new();
    ui.send("flaky");
    ui.wait_until("the plan", |window, _, _| is_visible(window, "plan"));
    ui.click("plan-toggle");
    let id = active_key(&mut ui).id;
    ui.fake().pose(id.as_str(), Pose::Approval("ls"));
    ui.wait_until("the request", |window, _, _| {
        is_visible(window, "input-card-body")
    });
    scale_window(&mut ui, 100, (750., 320.));
    ui.shot("command");
    assert_command_shows(&mut ui);
    scale_window(&mut ui, 100, PAGE);
    assert_whole(&mut ui, &["plan-0"]);
}

/// A line of the command to approve can be read, over whole answers.
#[track_caller]
fn assert_command_shows(ui: &mut Harness) {
    let middle = ui.bounds_of("input-card-body").size.height;
    assert!(middle >= px(24.), "{middle:?} is under a line");
    assert_reached_in_card(ui, "approval-subject");
    assert_whole(ui, &["approval-allow-once", "approval-deny"]);
}

/// How many pieces of the session's work run.
fn running(ui: &mut Harness) -> usize {
    (ui.session().background().iter())
        .filter(|work| work.status() == BackgroundStatus::Running)
        .count()
}

/// A field that takes the keyboard before it is drawn is drawn: a request that
/// comes to an empty composer, one that follows an answered one, and one that a
/// mouse opens.
#[test]
fn a_request_that_takes_the_keyboard_is_opened_for_it() {
    let mut ui = start("phone-low-takes");
    scale_window(&mut ui, 100, STRIP);
    ui.send("secret");
    assert_opened(&mut ui, "one that comes", Some("secret-value"));

    let id = active_key(&mut ui).id;
    ui.fake().pose(id.as_str(), Pose::Question("Another"));
    ui.wait_for_session("both requests", |session| session.inputs().len() == 2);
    ui.act(|window, cx| {
        window.input("ghp_newer", cx);
        window.press("enter", cx);
    });
    ui.wait_for_session("the first answered", |session| session.inputs().len() == 1);
    assert_opened(&mut ui, "one that follows", None);
    // The first goes to an answer from the question, the next picks one.
    for _ in 0..2 {
        ui.act(|window, cx| window.press("down", cx));
    }
    assert_reached_in_card(&mut ui, "questions-next");
    ui.click("questions-next");
    // Its answers lie under what shows of it.
    ui.wait_until("the next question, once one is picked", |window, _, _| {
        window.try_find("question-checks-fmt").is_some()
    });

    let mut ui = start("phone-low-click");
    ui.send("secret");
    ui.type_in("half a message");
    scale_window(&mut ui, 100, STRIP);
    ui.click("questions-toggle");
    assert_opened(&mut ui, "one that is clicked", Some("secret-value"));
}

/// The request is open and, with a `field` for the user's words, that field has
/// the keyboard.
#[track_caller]
fn assert_opened(ui: &mut Harness, what: &str, field: Option<&'static str>) {
    ui.wait_until(what, |window, _, _| is_visible(window, "questions-toggle"));
    ui.settle();
    ui.act(|window, cx| {
        // The button's label tells the request's shape.
        let shape = window.find("questions-toggle").label().map(str::to_owned);
        let focused = field.map(|id| window.try_find(id).and_then(|field| field.focused()));
        let anywhere = window.focused(cx).is_some();
        assert!(
            is_visible(window, "input-card-body") && focused.is_none_or(|it| it == Some(true)),
            "{what}: the button says {shape:?}, {field:?} focused: {focused:?}, \
             a focus anywhere: {anywhere}"
        );
    });
}

/// The box the user types in shows as a keyboard leaves its request a strip:
/// one that opens there, and one tapped before the keyboard rose.
#[test]
fn a_requests_box_is_in_view_while_typed_in() {
    let mut ui = start("phone-low-secret");
    scale_window(&mut ui, 100, STRIP);
    ui.send("secret");
    assert_in_view(&mut ui, "secret-value");

    for (asks, field) in [("list the files", "input-text"), ("secret", "secret-value")] {
        let mut ui = start("phone-low-tapped");
        scale_window(&mut ui, 100, (667., 320.));
        ui.send(asks);
        ui.wait_until("the request", |window, _, _| is_visible(window, field));
        tap(&mut ui, &field.into());
        scale_window(&mut ui, 100, STRIP);
        assert_in_view(&mut ui, field);
    }
}

#[track_caller]
fn assert_in_view(ui: &mut Harness, field: &'static str) {
    ui.wait_until(field, |window, _, _| window.try_find(field).is_some());
    ui.settle();
    ui.shot("typing");
    let (at, middle) = (ui.bounds_of(field), ui.bounds_of("input-card-body"));
    assert!(
        middle.top() <= at.top() && at.bottom() <= middle.bottom(),
        "{field} at {at:?} is out of {middle:?}"
    );
}

/// A long message takes half of the page at most. A request that comes while the
/// user writes takes more of it, down to a third, so the command it asks about
/// is in sight over all of its answers, and the message loses nothing.
#[test]
fn a_long_message_leaves_a_request_its_words() {
    let message = "A message long enough to wrap in a narrow composer. ".repeat(12);
    for page in [TYPING, (390., 432.)] {
        let mut ui = start("phone-low-long");
        ui.type_in(&message);
        scale_window(&mut ui, 100, page);
        assert_takes(&mut ui, "half", 2., 5.);

        let id = active_key(&mut ui).id;
        ui.fake().pose(id.as_str(), Pose::Approval("cargo test"));
        ui.wait_until("the request", |window, _, _| {
            is_visible(window, "approval-allow-once")
        });
        assert_takes(&mut ui, "third", 3., 2.);
        ui.act(|window, cx| assert!(window.has_focused_input(cx), "the message has the keyboard"));
        assert_eq!(ui.composer_text(), message);
        assert_whole(
            &mut ui,
            &["input-header", "approval-allow-once", "approval-deny"],
        );
        let (command, middle) = (
            ui.bounds_of("approval-subject"),
            ui.bounds_of("input-card-body"),
        );
        let shown = middle.intersect(&command).size.height;
        assert!(
            shown >= px(20.) && command.top() >= middle.top(),
            "{shown:?} of the command at {command:?} in {middle:?}"
        );
    }
}

/// Where the box has no room for what is added to the message, Attach counts it,
/// and it goes with the message all the same.
#[test]
fn what_is_added_to_a_message_gives_way_in_a_low_page() {
    let mut ui = start("phone-low-added");
    for _ in 0..2 {
        ui.paste(pasted_png(320, 180, RED));
    }
    ui.wait_until("the images", |window, _, _| {
        composer_attachments(window).len() == 2
    });
    for (page, drawn) in [
        (TYPING, true),
        // A phone on its side, its keyboard away.
        ((667., 320.), true),
        ((375., 290.), true),
        ((320., 228.), false),
        (STRIP, false),
    ] {
        scale_window(&mut ui, 100, page);
        ui.settle();
        ui.shot(&format!("{}x{}", page.0, page.1));
        assert_whole(&mut ui, &["composer", "composer-send", "composer-attach"]);
        ui.act(|window, _| {
            assert_eq!(composer_attachments(window).len() == 2, drawn, "{page:?}");
            let label = (window.find("composer-attach").label()).map(str::to_owned);
            let counts = (label.as_deref()).is_some_and(|label| label.contains("2 added"));
            assert_eq!(counts, !drawn, "{label:?} at {page:?}");
        });
        if drawn {
            let (image, row) = (
                ui.bounds_of("composer-attachment-1"),
                ui.bounds_of("composer-added"),
            );
            assert_eq!(row.intersect(&image), image, "cut in {row:?} at {page:?}");
        }
        if page == TYPING {
            let height = ui.bounds_of("composer").size.height;
            assert!(height <= px(page.1 / 2.), "{height:?} with images");
        }
    }
    ui.click("composer-send");
    ui.wait_for_session("the images alone sent", |session| {
        session.entries().iter().any(|entry| {
            matches!(entry, Entry::User(sent) if sent.text().is_empty() && sent.attachments().len() == 2)
        })
    });
}

/// A phone on its side shows a line of the command to approve, whatever else
/// stands over the message, which takes one row meanwhile and loses nothing.
#[test]
fn a_message_takes_one_row_under_a_request_on_a_phones_side() {
    const DRAFT: &str = "one line\ntwo lines\nthree lines";
    for beside in ["notice", "work", "nothing"] {
        let mut ui = if beside == "notice" {
            let mut ui =
                super::hooks_notice::open_with("phone-side-notice", &[super::hooks_notice::GUARD]);
            ui.cx.update(|cx| cx.set_global(AsPage));
            ui
        } else {
            start("phone-side")
        };
        let _phone = crate::window_fit::on_phone::OnPhone::new();
        ui.act(|window, _| window.activate_window());
        if beside == "work" {
            ui.send("background");
            ui.wait_for_session("the work", |session| {
                session.state() == &RunState::Idle && !session.background().is_empty()
            });
        }
        scale_window(&mut ui, 100, PAGE);
        ui.send("list the files");
        ui.wait_until("the request", |window, _, _| {
            is_visible(window, "input-card-body")
        });
        ui.settle();
        for size in [(750., 320.), (667., 320.)] {
            scale_window(&mut ui, 100, size);
            ui.settle();
            ui.shot(&format!("{beside}-{}x{}", size.0, size.1));
            let (command, middle) = (
                ui.bounds_of("approval-subject"),
                ui.bounds_of("input-card-body"),
            );
            let shown = middle.intersect(&command).size.height;
            assert!(
                shown >= px(20.),
                "{shown:?} of the command beside {beside} at {size:?}"
            );
            assert_whole(
                &mut ui,
                &["approval-allow-once", "composer", "composer-stop"],
            );
        }

        ui.type_in(DRAFT);
        ui.paste(pasted_png(320, 180, RED));
        ui.wait_until("the image", |window, _, _| {
            window.try_find("composer-attach").is_some_and(|attach| {
                (attach.label()).is_some_and(|label| label.contains("1 added"))
            })
        });
        assert_takes(&mut ui, &format!("{beside}-draft"), 5., 1.);
        assert_whole(&mut ui, &["composer-queue"]);
        let low = ui.bounds_of("composer").size.height;

        ui.click("approval-allow-once");
        ui.wait_until("the request answered", |window, _, _| {
            window.try_find("input-card").is_none()
        });
        ui.settle();
        ui.shot(&format!("{beside}-answered"));
        assert!(ui.bounds_of("composer").size.height > low, "its usual box");
        ui.act(|window, _| {
            assert_eq!(composer_attachments(window).len(), 1, "the image again");
        });
        assert_eq!(ui.composer_text(), DRAFT);
    }
}

/// Where the notice that hooks are off gives way to a request, the request's own
/// line says it, folded and open: that a hook is missing, or that a project's
/// aren't trusted. Where the notice keeps its place, it alone does, however much
/// work runs.
#[test]
fn a_request_says_that_hooks_are_off_on_a_short_page() {
    const MARK: &str = "input-hooks-off";
    for (kind, notice, says) in [
        ("missing", "missing-hooks", "Blocking hook off: guard"),
        ("untrusted", "hooks-notice", "Project hooks are off"),
    ] {
        let mut ui = if kind == "missing" {
            super::hooks_notice::open_with("phone-hook-mark", &[super::hooks_notice::GUARD])
        } else {
            let mut ui = Harness::start("phone-hook-mark", Script::default());
            let old = SessionId::from("old");
            ui.fake().set_hooks_file(&old, ProjectHooks::Untrusted);
            super::hooks_notice::open_old(&mut ui);
            super::hooks_notice::skips_hooks(&mut ui);
            ui
        };
        let _phone = OnPhone::new();
        ui.cx.update(|cx| cx.set_global(AsPage));
        ui.act(|window, _| window.activate_window());
        scale_window(&mut ui, 100, PAGE);
        run_in_background(&mut ui, 0..9);
        ui.type_in("half a message");
        ui.fake().pose("old", Pose::Approval("cargo test"));
        ui.wait_until("the request", |window, _, _| {
            is_visible(window, "input-header")
        });
        for size in [STRIP, (320., 228.), (750., 320.)] {
            scale_window(&mut ui, 100, size);
            for state in ["writing", "opened"] {
                ui.settle();
                ui.shot(&format!("{kind}-{}x{}-{state}", size.0, size.1));
                assert_whole(&mut ui, &[MARK, "input-header"]);
                ui.act(|window, _| {
                    let label = window.find(MARK).label().map(str::to_owned);
                    assert!(
                        label.as_ref().is_some_and(|it| it.starts_with(says)),
                        "{label:?} isn't {says:?}"
                    );
                });
                if size.1 < 300. {
                    tap(&mut ui, &"questions-toggle".into());
                }
            }
        }
        for size in [(375., 553.), PAGE] {
            scale_window(&mut ui, 100, size);
            ui.shot(&format!("{kind}-{}x{}", size.0, size.1));
            assert_whole(&mut ui, &[notice]);
            ui.act(|window, _| assert!(!is_visible(window, MARK), "said twice"));
        }
    }
}

/// What an agent would send another session, however long, leaves its answers on
/// the page of a phone on its side.
#[test]
fn an_agents_prompt_leaves_its_answers_on_a_phones_side() {
    let mut ui = start("phone-side-prompt");
    let _phone = crate::window_fit::on_phone::OnPhone::new();
    let id = active_key(&mut ui).id;
    let prompt = "Port the importer to the new store. ".repeat(40);
    ui.fake().pose(
        id.as_str(),
        Pose::Control(FakeControl {
            action: "prompt",
            session: Some("importer"),
            workspace: "/w/atlas",
            text: Some(&prompt),
            reason: "prompts another session, which acts with its own permissions",
        }),
    );
    ui.wait_until("the request", |window, _, _| {
        is_visible(window, "input-card-body")
    });
    for size in [(750., 320.), (667., 320.)] {
        scale_window(&mut ui, 100, size);
        ui.settle();
        ui.shot(&format!("{}x{}", size.0, size.1));
        let middle = ui.bounds_of("input-card-body");
        for id in ["approval-allow-once", "approval-deny"] {
            let answer = ui.bounds_of(id);
            assert!(
                middle.top() <= answer.top() && answer.bottom() <= middle.bottom(),
                "{id} at {answer:?} leaves {middle:?} at {size:?}"
            );
        }
        assert_whole(&mut ui, &["composer", "composer-stop"]);
    }
}

/// A questionnaire on a phone's side that folds gives the message its usual box
/// back. Opened again, it leaves the conversation where it was.
#[test]
fn a_folded_questionnaire_gives_the_message_its_box_back() {
    let mut ui = start("phone-side-questions");
    let _phone = crate::window_fit::on_phone::OnPhone::new();
    let id = active_key(&mut ui).id;
    ui.fake().pose(id.as_str(), Pose::Question("Another"));
    scale_window(&mut ui, 100, (667., 320.));
    ui.wait_until("the questions", |window, _, _| {
        is_visible(window, "questions-toggle")
    });
    ui.type_in("half a message");
    ui.settle();
    ui.shot("open");
    let low = ui.bounds_of("composer").size.height;
    let app = ui.app.clone();
    let reading_at = |ui: &mut Harness| {
        ui.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            view.read(cx).scroll_top(cx)
        })
    };
    let conversation = reading_at(&mut ui);
    tap(&mut ui, &"questions-toggle".into());
    ui.settle();
    ui.shot("folded");
    assert!(
        ui.bounds_of("composer").size.height > low,
        "beside a header"
    );
    tap(&mut ui, &"questions-toggle".into());
    ui.settle();
    assert_eq!(ui.bounds_of("composer").size.height, low, "opened again");
    assert_eq!(reading_at(&mut ui), conversation, "back in its place");
    assert_eq!(ui.composer_text(), "half a message");
}

/// The message takes one part in `share` of the page at most, and shows `lines`
/// of its text and its caret.
#[track_caller]
fn assert_takes(ui: &mut Harness, shot: &str, share: f32, lines: f32) {
    ui.settle();
    ui.shot(shot);
    assert_whole(ui, &["composer", "composer-send"]);
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let height = window.find("composer").bounds().size.height;
        let page = window.viewport_size().height;
        assert!(height <= page / share, "{height:?} of {page:?} for {shot}");
        let view = app.read(cx).active_session().expect("a session is open");
        let (text, caret) = view.read(cx).composer_box(cx);
        assert!(text.size.height >= px(20. * lines), "{text:?} for {shot}");
        let caret = caret.expect("the caret is drawn");
        assert!(
            text.contains(&caret.origin) && text.contains(&caret.bottom_right()),
            "the caret at {caret:?} is out of {text:?} for {shot}"
        );
    });
}

/// The composer keeps its room while one of its menus has the keyboard, also
/// with find open, and its text keeps its own beside a long model name.
#[test]
fn a_composers_menu_opens_beside_a_waiting_request() {
    let mut ui = full_footer("phone-low-menus");
    ui.send("list files");
    ui.wait_for_session("the request", |session| !session.inputs().is_empty());
    ui.cx.update(|cx| cx.set_global(AsPage));
    scale_window(&mut ui, 100, STRIP);
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "find-bar")));
    assert_whole(&mut ui, &["input-header", "input-mode"]);
    tap(&mut ui, &"questions-toggle".into());
    ui.settle();
    ui.shot("composer");
    ui.act(|window, _| {
        footer_fits(window, px(0.), "composer-stop");
        let text = window.within("composer").find("input-state").bounds();
        assert!(
            text.size.width >= px(128.),
            "the model leaves the message {text:?}"
        );
    });
    for (button, menu) in [
        ("config-mode", "popup-menu"),
        ("config-panel", "config-panel-content"),
        ("mcp-status-button", "mcp-status-servers"),
    ] {
        ui.click(button);
        ui.settle();
        ui.shot(button);
        ui.act(|window, _| {
            assert!(is_visible(window, menu), "{button} opens nothing");
            assert!(is_visible(window, "composer"), "{button} is gone");
        });
        ui.act(|window, cx| window.press("escape", cx));
        ui.settle();
    }
}

/// The card's middle scrolls to show `id` whole, or nothing but `id`.
#[track_caller]
fn assert_reached_in_card(ui: &mut Harness, id: &'static str) {
    let (at, middle) = (ui.bounds_of(id), ui.bounds_of("input-card-body"));
    scroll_card(ui, middle.bottom() - at.bottom());
    let (at, middle) = (ui.bounds_of(id), ui.bounds_of("input-card-body"));
    let shown = middle.intersect(&at).size.height;
    let most = at.size.height.min(middle.size.height);
    assert!(
        shown >= most - px(1.),
        "{shown:?} of {id} at {at:?} in {middle:?}"
    );
}

fn scroll_card(ui: &mut Harness, by: Pixels) {
    scroll_at(ui, "input-card-body", by);
}

pub(super) fn scroll_at(ui: &mut Harness, id: &'static str, by: Pixels) {
    ui.act(|window, cx| {
        let scroll = ScrollEvent {
            position: window.find(id).bounds().center(),
            delta: ScrollDelta::Pixels(point(px(0.), by)),
            ..Default::default()
        };
        window.dispatch_event(scroll.to_platform_input(), cx);
    });
    ui.settle();
}
