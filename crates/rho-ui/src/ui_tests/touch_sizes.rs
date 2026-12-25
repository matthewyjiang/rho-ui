//! The controls a finger answers, writes and moves with on a phone's page,
//! and the same ones in a wider window.

use gpui_kit::{Bounds, Role};
use rho_ui_core::JobState;

use super::*;
use crate::{design::FINGER, keys::AsPage};

/// A phone upright, the narrowest, and one on its side.
const PHONES: [(f32, f32); 3] = [(402., 731.), (320., 568.), (700., 320.)];

/// What holds the controls, or is one, by element ID.
const HOLDERS: [&str; 6] = [
    "title-bar",
    "limits-back",
    "composer",
    "input-card",
    "toggle-sidebar",
    "toggle-right-panel",
];

/// It keeps its size: a taller one would take a line of the question.
const SMALLER: &str = "questions-toggle";

/// Controls without a role of their own: a link of the bar, the boxes for
/// the user's words, and a question's choices and moves.
const NAMED: [&str; 10] = [
    "title-project",
    "input-text",
    "question-lang-rust",
    "question-lang-go",
    "question-lang-other",
    "question-checks-fmt",
    "question-checks-clippy",
    "question-checks-test",
    "questions-next",
    "questions-previous",
];

struct Control {
    path: Vec<String>,
    bounds: Bounds<Pixels>,
    /// What of it isn't scrolled out of the card's middle.
    shown: Bounds<Pixels>,
}

impl Control {
    fn id(&self) -> &str {
        self.path.last().map_or("", String::as_str)
    }
}

fn start(name: &'static str, phone: (f32, f32)) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    scale_window(&mut ui, 100, phone);
    ui
}

/// Opens session s1, and waits for its settings, which come after it and
/// fill the footer.
fn open_session(ui: &mut Harness) {
    ui.click("session-local-s1");
    ui.wait_until("the session's settings", |window, _, _| {
        is_visible(window, "config-panel") && is_visible(window, "config-mode")
    });
}

/// The controls shown in [`HOLDERS`].
fn controls(ui: &mut Harness) -> Vec<Control> {
    ui.settle();
    let mut controls = Vec::new();
    ui.act(|window, _| {
        let middle = window.try_find("input-card-body").map(|it| it.bounds());
        for it in gpui_kit::base::test_support::snapshots(window) {
            let path: Vec<_> = it.path().iter().map(ToString::to_string).collect();
            let held = path.iter().any(|id| HOLDERS.contains(&id.as_str()));
            let id = path.last().map_or("", String::as_str);
            let pressed = it.role() == Some(Role::Button) || NAMED.contains(&id);
            if held && pressed && it.visible() {
                let bounds = it.bounds();
                let shown = match middle {
                    Some(middle) if path.iter().any(|id| id == "input-card-body") => {
                        bounds.intersect(&middle)
                    }
                    _ => bounds,
                };
                controls.push(Control {
                    path,
                    bounds,
                    shown,
                });
            }
        }
    });
    controls
}

/// Asserts each control shown takes a finger, inside the window, none over
/// another, `seen` among them.
fn a_finger_hits_each(ui: &mut Harness, state: &str, seen: &[&str]) {
    let controls = controls(ui);
    ui.shot(state);
    for id in seen {
        assert!(
            controls.iter().any(|control| control.id() == *id),
            "{state}: no {id} in {:?}",
            controls.iter().map(Control::id).collect::<Vec<_>>()
        );
    }
    let mut right = Pixels::ZERO;
    ui.act(|window, _| right = window.viewport_size().width);
    for (ix, control) in controls.iter().enumerate() {
        let (id, bounds) = (control.id(), control.bounds);
        let least = bounds.size.width.min(bounds.size.height);
        assert!(id == SMALLER || least >= FINGER, "{state}: {id} {bounds:?}");
        assert!(
            bounds.left() >= Pixels::ZERO && bounds.right() <= right,
            "{state}: {id} past the window's side, {bounds:?}"
        );
        for other in &controls[ix + 1..] {
            let nested =
                other.path.starts_with(&control.path) || control.path.starts_with(&other.path);
            let over = control.shown.intersect(&other.shown).size;
            // Neighbours share an edge, which rounding may shift.
            let apart = over.width < px(1.) || over.height < px(1.);
            assert!(nested || apart, "{state}: {id} over {}", other.id());
        }
    }
}

/// On a phone's page a finger hits what answers a request, the composer's
/// footer and the top row, without hitting what is beside it.
#[test]
fn a_finger_hits_a_phones_answers_footer_and_top_row() {
    for phone in PHONES {
        let mut ui = start("touch-sizes", phone);
        ui.toggle_pane("toggle-sidebar");
        ui.click("new-session");
        ui.wait_until("the draft's settings", |window, _, _| {
            is_visible(window, "config-panel")
        });
        let draft = ["toggle-sidebar", "title-project", "config-panel"];
        a_finger_hits_each(&mut ui, "draft", &draft);
        ui.toggle_pane("toggle-sidebar");
        ui.click("open-limits");
        a_finger_hits_each(&mut ui, "limits", &["toggle-sidebar", "limits-back"]);
        ui.toggle_pane("toggle-sidebar");
        open_session(&mut ui);
        let bar = ["toggle-sidebar", "session-menu", "toggle-right-panel"];
        a_finger_hits_each(&mut ui, "session", &bar);
        let footer = [
            "composer-attach",
            "config-mode",
            "config-panel",
            "composer-send",
        ];
        a_finger_hits_each(&mut ui, "session", &footer);
        let toggle = ui.bounds_of("toggle-right-panel");
        ui.toggle_pane("toggle-right-panel");
        let shuts = ui.bounds_of("toggle-right-panel");
        assert_eq!(shuts, toggle, "in the same place over the page");
        ui.toggle_pane("toggle-right-panel");

        ui.send("list files");
        ui.wait_until("the approval", |window, _, _| {
            is_visible(window, "approval-allow-once")
        });
        let answers = ["approval-allow-once", "approval-deny", "input-text"];
        a_finger_hits_each(&mut ui, "approval", &answers);
        ui.click("approval-allow-once");
        ui.wait_until("the turn's end", |window, _, _| {
            is_visible(window, "composer-send")
        });
        ui.send("questions");
        ui.wait_until("the question", |window, _, _| {
            is_visible(window, "question-lang-rust")
        });
        a_finger_hits_each(
            &mut ui,
            "question",
            &[
                SMALLER,
                "question-lang-rust",
                "approval-decline",
                "questions-next",
            ],
        );
        // Where the page is used by touch, Send stays beside Stop.
        ui.cx.update(|cx| cx.set_global(AsPage));
        ui.type_in("wait");
        let both = ["composer-send", "composer-stop", "config-panel"];
        a_finger_hits_each(&mut ui, "steer", &both);
        let [send, stop] = ["composer-send", "composer-stop"].map(|id| ui.bounds_of(id));
        assert!(stop.left() - send.right() >= px(4.), "{send:?} by {stop:?}");
        let model = ui.bounds_of("config-panel").size.width;
        assert!(model >= px(80.), "{model} for some of the model's name");
    }
}

/// On a phone on its side the taller answers leave the card what the user
/// answers: a command under its folder, a question's first choice.
#[test]
fn a_phone_on_its_side_shows_what_it_asks() {
    for width in [700., 667.] {
        let mut ui = start("touch-side", (width, 320.));
        ui.toggle_pane("toggle-sidebar");
        open_session(&mut ui);
        ui.send("list files");
        shows_of_the_card(&mut ui, "approval-subject", px(20.), "approval-allow-once");
        let middle = ui.bounds_of("input-card-body").size.height;
        assert!(middle >= px(64.), "{middle} for a command of two lines");
        ui.click("approval-allow-once");
        ui.wait_until("the turn's end", |window, _, _| {
            is_visible(window, "composer-send")
        });
        ui.send("questions");
        shows_of_the_card(&mut ui, "question-lang-rust", px(32.), "questions-next");
    }
}

/// Asserts the card's middle shows at least `least` of `asked` from its
/// top, and `answer` and the composer's button are in the window.
fn shows_of_the_card(ui: &mut Harness, asked: &'static str, least: Pixels, answer: &'static str) {
    ui.wait_until(asked, |window, _, _| is_visible(window, asked));
    ui.settle();
    ui.shot(asked);
    let [words, middle] = [asked, "input-card-body"].map(|id| ui.bounds_of(id));
    let shown = words.intersect(&middle);
    assert!(
        words.top() >= middle.top() && shown.size.height >= least,
        "{shown:?} of {words:?}"
    );
    for id in [answer, "composer-stop"] {
        assert!(ui.bounds_of(id).bottom() <= px(320.), "{id}");
    }
}

/// With a trigger's button in the bar the title is cut with an ellipsis,
/// inside its room: it, and not the project, stays in the narrowest.
#[test]
fn a_phones_title_stays_beside_a_triggers_button() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_session("tally", Path::new("/srv/tally"), "Count the words");
    keep(&daemon, &["tally"]);
    let trigger = triggers::hourly("count-words", "tally", JobState::Completed);
    daemon.put_trigger(trigger);
    let (name, target) = ("touch-title", daemon.target());
    let mut ui = Harness::open(name, target, Some(daemon), Projects::default());
    ui.wait_until("the session", |window, _, _| {
        is_visible(window, "session-local-tally")
    });
    scale_window(&mut ui, 100, PHONES[0]);
    ui.toggle_pane("toggle-sidebar");
    ui.click("session-local-tally");
    ui.wait_until("the trigger", |window, _, _| {
        is_visible(window, "title-triggers")
    });
    for phone in &PHONES[..2] {
        scale_window(&mut ui, 100, *phone);
        // The bar gives up a part a frame.
        for _ in 0..4 {
            ui.settle();
        }
        a_finger_hits_each(&mut ui, &format!("{}", phone.0), &["title-triggers"]);
        let [title, trigger] = ["title-text", "title-triggers"].map(|id| ui.bounds_of(id));
        assert!(title.right() <= trigger.left(), "{title:?} {trigger:?}");
        assert!(title.size.width >= px(47.), "{title:?} at {phone:?}");
    }
}

/// What ended in the background of [`open_full_row`]'s session.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ended {
    Processes,
    Subagent,
    /// One whose run rho no longer lists, so that Agents has none.
    UnlistedSubagent,
}

/// The top row at its fullest keeps its buttons on the page. The ended
/// work's gives way, as the ⋯ menu opens what it lists.
#[test]
fn a_phones_fullest_top_row_stays_on_the_page() {
    for (ended, listed_in) in [
        (Ended::Processes, "Background work"),
        (Ended::Subagent, "Agents"),
        (Ended::UnlistedSubagent, "Background work"),
    ] {
        let mut ui = open_full_row(ended);
        let row = [
            "toggle-sidebar",
            "title-back",
            "title-pr",
            "title-triggers",
            "session-menu",
            "toggle-right-panel",
        ];
        for width in [360., 390.] {
            scale_window(&mut ui, 100, (width, 731.));
            // The bar gives up a part a frame.
            for _ in 0..4 {
                ui.settle();
            }
            a_finger_hits_each(&mut ui, &format!("{ended:?} {width}"), &row);
            ui.act(|window, _| assert!(!is_visible(window, "background-history-button")));
            ui.click("session-menu");
            ui.wait_until(listed_in, |window, _, _| {
                menu_labels(window).iter().any(|label| label == listed_in)
            });
            ui.shot(&format!("{ended:?} {width} menu"));
            ui.act(|window, cx| window.press("escape", cx));
        }
        if ended == Ended::UnlistedSubagent {
            open_from_menu(&mut ui, listed_in);
            ui.wait_for_label("panel-ended-0", &format!("{SUBAGENT_TASK}: Done"));
            ui.shot("its list");
            ui.click("panel-ended-0");
            ui.wait_for_session("the subagent", |session| session.id().as_str() == "sub-1");
        }
    }
}

/// A session another started, with a pull request, a trigger and `ended`
/// work.
fn open_full_row(ended: Ended) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_session("top", Path::new("/srv/tally"), "Fix the parser");
    keep(&daemon, &["top"]);
    daemon.start_session("top", "worker", "Write the lexer", Started::Idle);
    let worker = SessionId::from("worker");
    let trigger = triggers::hourly("count-words", "worker", JobState::Completed);
    daemon.put_trigger(trigger);
    let mut pr = linked_pr("github.com", 12345, "Lexer", PullRequestLinkOrigin::Agent);
    pr.watched = true;
    daemon.edit_pull_requests(&worker, |set| set.linked.push(pr));
    if ended == Ended::Processes {
        daemon.ended_while_away(&worker, 0);
    }
    let (name, target) = ("touch-full-row", daemon.target());
    let mut ui = Harness::open(name, target, Some(daemon), Projects::default());
    ui.wait_until("the sessions", |window, _, _| {
        is_visible(window, "session-local-top")
    });
    ui.search_sidebar("lexer");
    ui.wait_until("the worker", |window, _, _| {
        is_visible(window, "session-local-worker")
    });
    ui.click("session-local-worker");
    ui.wait_for_session("the worker", |session| session.id() == &worker);
    if ended != Ended::Processes {
        ui.send("subagent");
        ui.wait_for_session("its subagent alone at work", |session| {
            session.state() == &RunState::Idle && !session.background().is_empty()
        });
        ui.fake().finish_subagent(&worker);
    }
    if ended == Ended::UnlistedSubagent {
        let second = Duration::from_secs(1);
        let has_agents = |ui: &mut Harness| {
            let labels = agents_tab::header_menu(ui);
            labels.iter().any(|label| label == "Agents")
        };
        advance_until(&mut ui, second, "the subagent in Agents", has_agents);
        ui.fake().unlist_subagent("sub-1");
        advance_until(&mut ui, second, "it to leave", |ui| !has_agents(ui));
    }
    ui.wait_until("the row", |window, _, _| {
        [
            "background-history-button",
            "title-back",
            "title-pr",
            "title-triggers",
        ]
        .iter()
        .all(|&id| is_visible(window, id))
    });
    ui
}

/// A choice of one line is as tall as any other answer, and at a large UI
/// scale no shorter than in a wide window.
#[test]
fn a_finger_hits_a_choice_of_one_line() {
    // Wide until the first question, whose choices scroll on a phone, is
    // answered.
    let mut ui = start("touch-choices", (1024., 700.));
    open_session(&mut ui);
    ui.send("questions");
    ui.wait_until("the question", |window, _, _| {
        is_visible(window, "question-lang-rust")
    });
    ui.click("question-lang-rust");
    ui.click("questions-next");
    ui.wait_until("the second question", |window, _, _| {
        is_visible(window, "question-checks-fmt")
    });
    scale_window(&mut ui, 100, PHONES[0]);
    let answers = ["question-checks-fmt", "questions-previous"];
    a_finger_hits_each(&mut ui, "checks", &answers);
    let [wide, phone] = [(1024., 700.), PHONES[0]].map(|window| {
        scale_window(&mut ui, 150, window);
        ui.bounds_of("question-checks-fmt").size.height
    });
    assert!(phone >= wide, "{phone:?} on a phone, {wide:?} wide");
}

/// The top row and the footer shrink with the UI scale no further than the
/// buttons in them.
#[test]
fn a_phones_bars_hold_their_buttons_at_a_small_scale() {
    let mut ui = start("touch-scales", PHONES[0]);
    ui.toggle_pane("toggle-sidebar");
    open_session(&mut ui);
    ui.fake()
        .put_trigger(triggers::hourly("check", "s1", JobState::Completed));
    ui.wait_until("the trigger", |window, _, _| {
        is_visible(window, "title-triggers")
    });
    for scale in [80, 90, 100] {
        scale_window(&mut ui, scale, PHONES[0]);
        a_finger_hits_each(&mut ui, &format!("at-{scale}"), &["title-triggers"]);
        for (bar, button) in [
            ("title-bar", "session-menu"),
            ("title-bar", "toggle-sidebar"),
            ("composer", "composer-send"),
        ] {
            let [bar, button] = [bar, button].map(|id| ui.bounds_of(id));
            // Its border takes the last pixel of the row.
            let edge = px(1.);
            assert!(
                button.top() >= bar.top() - edge && button.bottom() <= bar.bottom() + edge,
                "at {scale}: {button:?} out of {bar:?}"
            );
        }
    }
}

/// A narrow window may have a mouse, whose hover says what the controls have
/// no room for: here the reasoning level, cut beside a whole model's name.
#[test]
fn a_mouse_reads_what_a_narrow_footer_cuts() {
    let mut ui = start("touch-mouse", (340., 700.));
    ui.toggle_pane("toggle-sidebar");
    open_session(&mut ui);
    ui.settle();
    let says = |ui: &mut Harness| {
        let app = ui.app.clone();
        let mut says = None;
        ui.act(|_, cx| {
            let view = app.read(cx).active_session().expect("a session");
            let settings = view.read(cx).settings().read(cx);
            says = settings.panel_tooltip(&"Small · Medium".into(), None);
        });
        says
    };
    // A cut shows in the tooltip a frame after it is drawn.
    ui.settle();
    assert_eq!(says(&mut ui).as_deref(), Some("Small · Medium"));
    ui.act(|window, cx| window.hover("config-panel", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("tooltip");
    scale_window(&mut ui, 100, (700., 800.));
    assert_eq!(says(&mut ui), None, "all of it shows");
}

/// A wider window's controls keep their sizes, whatever a phone's take.
#[test]
fn a_wide_windows_controls_keep_their_sizes() {
    let mut ui = start("touch-wide", (1024., 700.));
    open_session(&mut ui);
    ui.settle();
    for id in ["session-menu", "composer-attach", "composer-send"] {
        assert_eq!(ui.bounds_of(id).size, size(px(32.), px(32.)), "{id}");
    }
    assert_eq!(ui.bounds_of("title-bar").size.height, px(44.));
}
