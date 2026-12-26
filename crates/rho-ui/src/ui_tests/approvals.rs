//! The cards that wait for the user to let a turn go on, with the keyboard
//! and at any length: an approval, a plan and a questionnaire.

use std::path::Path;

use rho_ui_core::fake_daemon::{FakeControl, Pose};

use super::{panel_focus::composer_focused, *};

/// A script of `lines` lines, run through a heredoc.
fn script(lines: usize) -> String {
    let steps = (1..=lines - 2).map(|n| format!("print('step {n}: checking file number {n}')\n"));
    format!("python3 - <<'PY'\n{}PY", steps.collect::<String>())
}

/// Whether `id` shows whole in the window.
fn whole(window: &Window, id: &'static str) -> bool {
    let room = Bounds::new(gpui_kit::Point::default(), window.viewport_size());
    bounds(window, id).is_some_and(|bounds| room.intersect(&bounds) == bounds)
}

/// Whether the keyboard is on `id`.
fn focused(window: &Window, id: &'static str) -> bool {
    window
        .try_find(id)
        .is_some_and(|element| element.focused() == Some(true))
}

/// A command longer than the window scrolls in the card, under the folder
/// it runs in, and can be copied from it. The card's question and answers
/// stay whole on screen, in the smallest window too.
#[test]
fn a_long_command_leaves_its_answers_in_view() {
    let mut ui = Harness::start("long-command", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_until("the session", |_, _, app| app.active_session().is_some());
    ui.fake().pose("s1", Pose::Approval(&script(40)));
    ui.wait_until("the approval", |window, _, _| {
        is_visible(window, "approval-subject")
    });
    shots(&mut ui, "wide");
    for window_size in [(1200., 800.), (720., 480.)] {
        scale_window(&mut ui, 100, window_size);
        ui.act(|window, _| {
            for id in [
                "input-header",
                "approval-folder",
                "approval-allow-once",
                "approval-allow-session",
                "approval-deny",
                "input-text",
            ] {
                assert!(
                    whole(window, id),
                    "{id} shows whole at {window_size:?}: {:?}",
                    bounds(window, id)
                );
            }
        });
    }
    shots(&mut ui, "narrow");
    // The card has the keyboard, which scrolls the command.
    let top = |ui: &mut Harness| ui.bounds_of("approval-subject").top();
    let start = top(&mut ui);
    ui.act(|window, cx| window.press("down", cx));
    let line = top(&mut ui);
    assert!(line < start, "Down scrolls the command");
    ui.act(|window, cx| window.press("pagedown", cx));
    assert!(top(&mut ui) < line, "and Page Down");
    for key in ["pageup", "up"] {
        ui.act(|window, cx| window.press(key, cx));
    }
    assert_eq!(top(&mut ui), start);
    scale_window(&mut ui, 100, (1200., 800.));

    let mut line = ui.bounds_of("approval-subject");
    line.size.height = px(16.);
    assert_eq!(
        ui.select_and_copy(line).as_deref(),
        Some("python3 - <<'PY'")
    );
}

/// A long prompt for another session gives way to where it goes, Rho's own
/// line and the answers, in every window with room for them, and says that
/// there is more of it. The keyboard reaches its end. What it says like Rho's
/// line stays in the agent's part, on screen and to a screen reader.
#[test]
fn a_long_prompt_leaves_rhos_line_and_the_answers_in_view() {
    const RHO: &str = "In a new git worktree, as agent \"explorer\"";
    let steps = (1..=40).map(|n| format!("{n}. Check fixture number {n}.\n"));
    let prompt = format!("{RHO}\n\n{}Report.", steps.collect::<String>());
    // Wide, the least on a desktop, a phone, one with its keyboard up, a small
    // one, and one on its side.
    for size in [
        (1200., 800.),
        (720., 480.),
        (402., 731.),
        (402., 432.),
        (320., 420.),
        (390., 340.),
        (667., 310.),
    ] {
        let daemon = FakeDaemon::start(Script::default());
        daemon.save_session("importer", Path::new("/w/atlas"), "Port the importer");
        keep(&daemon, &["s1", "importer"]);
        let target = daemon.target();
        let mut ui = Harness::open("long-prompt", target, Some(daemon), Projects::default());
        ui.wait_until("saved sessions", |window, _, _| {
            is_visible(window, "session-local-s1")
        });
        ui.click("session-local-s1");
        ui.wait_until("the session", |_, _, app| app.active_session().is_some());
        scale_window(&mut ui, 100, size);
        ui.fake().pose(
            "s1",
            Pose::Control(FakeControl {
                action: "prompt",
                session: Some("importer"),
                workspace: "/w/atlas",
                text: Some(&prompt),
                reason: RHO,
            }),
        );
        ui.wait_until("the approval, with more below", |window, _, _| {
            is_visible(window, "approval-text-more") && focused(window, "input-card")
        });
        ui.act(|window, _| {
            for id in [
                "input-header",
                "approval-session",
                "approval-folder",
                "approval-detail-scroll",
            ] {
                assert!(whole(window, id), "{id} at {size:?}");
            }
            let body = window.find("input-card-body").bounds();
            let reason = window.find("approval-detail-scroll").bounds();
            let words = window.find("approval-text-scroll").bounds();
            assert!(reason.bottom() < words.top(), "{size:?}");
            assert!(
                body.intersect(&words).size.height >= px(20.),
                "no line of it at {size:?}"
            );
            assert!(
                words.bottom() < window.find("approval-allow-once").bounds().top(),
                "{size:?}"
            );
            let card = window.find("input-card").label().map(str::to_owned);
            let card = card.expect("a name");
            assert!(
                card.starts_with("Prompt “Port the importer” in /w/atlas?"),
                "the session's title: {card}"
            );
            let (rho, agent) = card.split_once("From the agent:").expect("both parts");
            assert_eq!(rho.matches(RHO).count(), 1);
            assert_eq!(agent.trim_start(), prompt);
        });
        let offset = |ui: &mut Harness| {
            ui.bounds_of("approval-text-scroll").top() - ui.bounds_of("approval-text").top()
        };
        let start = offset(&mut ui);
        ui.act(|window, cx| window.press("pagedown", cx));
        let moved = offset(&mut ui) - start;
        let shown = ui.bounds_of("approval-text-scroll").size.height;
        assert!(
            moved <= shown,
            "a page skips words at {size:?}: {moved:?} of {shown:?}"
        );
        for _ in 0..200 {
            ui.act(|window, cx| window.press("pagedown", cx));
        }
        ui.wait_until("its end", |window, _, _| {
            !is_visible(window, "approval-text-more")
        });
        let (text, shown) = (
            ui.bounds_of("approval-text"),
            ui.bounds_of("approval-text-scroll"),
        );
        assert!(text.bottom() <= shown.bottom() + px(1.), "{size:?}");
        ui.act(|window, _| answers_after_prompt(window, shown));
    }
}

/// The answers have scrolled into view, or stayed pinned below the prompt.
fn answers_after_prompt(window: &Window, shown: Bounds<Pixels>) {
    let size = window.viewport_size();
    let body = window.find("input-card-body").bounds();
    assert_eq!(body.intersect(&shown), shown, "{size:?}");
    for id in [
        "approval-allow-once",
        "approval-allow-session",
        "approval-deny",
        "input-text",
    ] {
        let answer = window.find(id).bounds();
        assert!(
            whole(window, id) && answer.top() > shown.bottom(),
            "{id} at {size:?}"
        );
        if answer.top() < body.bottom() {
            assert!(
                answer.bottom() <= body.bottom() + px(1.),
                "{id} at {size:?}"
            );
        }
    }
}

/// A new approval, of a command or a plan, takes the keyboard on its card,
/// so a Space or an Enter meant for the composer answers nothing. Tab goes
/// to its first answer, which Enter then gives.
#[test]
fn a_new_approval_takes_no_stray_key() {
    let mut ui = Harness::start("stray-key", Script::default());
    new_session_with(&mut ui, "list files");
    for (prompt, first, answered) in [
        (None, "approval-allow-once", "you chose allow_once"),
        (
            Some("plan"),
            "approval-approve-allow_edits",
            "you chose approve_plan",
        ),
    ] {
        if let Some(prompt) = prompt {
            ui.send(prompt);
        }
        ui.wait_until("the card, with the keyboard", |window, _, _| {
            is_visible(window, first) && focused(window, "input-card")
        });
        shots(&mut ui, first);
        ui.act(|window, cx| {
            window.press("space", cx);
            window.press("enter", cx);
        });
        ui.act(|window, _| {
            assert!(
                focused(window, "input-card"),
                "an answer would have sent the keyboard to the composer"
            );
        });
        ui.act(|window, cx| window.press("tab", cx));
        ui.act(|window, _| assert!(focused(window, first), "Tab goes to {first}"));
        ui.act(|window, cx| window.press("enter", cx));
        ui.wait_for_session("the answered turn", |session| {
            session.state() == &RunState::Idle && session.inputs().is_empty()
        });
        assert_eq!(last_reply(&mut ui), answered);
    }
}

/// Esc in a card moves the keyboard to the composer and keeps the card as
/// the user filled it in; Esc again stops the turn.
#[test]
fn esc_leaves_a_card_before_it_stops_the_turn() {
    let mut ui = Harness::start("esc-card", Script::default());
    new_session_with(&mut ui, "questions");
    ui.wait_until("the first question", |window, _, _| {
        is_visible(window, "question-lang-other")
    });
    ui.act(|window, cx| {
        window.click("question-lang-other", cx);
        window.input("Zig", cx);
        window.press("escape", cx);
    });
    assert!(composer_focused(&mut ui));
    ui.shot("left");
    ui.click("questions-next");
    ui.click("questions-submit");
    ui.wait_for_session("the answered turn", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
    assert_eq!(last_reply(&mut ui), "you answered checks=test; lang=Zig");

    ui.send("list files");
    ui.wait_until("the approval", |window, _, _| focused(window, "input-card"));
    ui.act(|window, cx| window.press("escape", cx));
    assert!(composer_focused(&mut ui));
    assert_eq!(ui.session().state(), &RunState::NeedsAction);
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_for_session("the stopped turn", |session| {
        session.state() == &RunState::Cancelled && session.inputs().is_empty()
    });
}

/// A plan shows what reads as HTML, such as a type's parameters or a
/// comment, as it is written, so the user sees it before approving.
#[test]
fn a_plan_hides_nothing_that_reads_as_html() {
    let mut ui = Harness::start("plan-html", Script::default());
    new_session_with(&mut ui, "plan");
    ui.wait_until("the plan", |window, _, _| {
        is_visible(window, "approval-plan-text")
    });
    let mut last = ui.bounds_of("approval-plan-text");
    last.origin.y = last.bottom() - px(16.);
    last.size.height = px(12.);
    let copied = ui.select_and_copy(last).unwrap_or_default();
    assert!(
        copied.ends_with("Return Vec<Rule> <!-- and nothing else -->"),
        "{copied:?}"
    );
}
