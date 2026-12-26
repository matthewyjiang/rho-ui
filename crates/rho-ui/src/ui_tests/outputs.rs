//! Big tool output that a remote machine's daemon leaves out of a
//! session's events until a step that shows it opens. Unix only: the fake
//! sshd runs the machine's `rho`, a shell script.

#![cfg(unix)]

use rho_ui_core::{
    fake_daemon::{OldOutputs, StreamPart, ToolOutputs},
    Session, ToolContent,
};

use super::open_scroll::follows;
use super::reconnect::open_old_on_box;
use super::*;

/// On a remote machine, a step's big image and diff come only once the
/// step opens, each in its own frame with its size while it comes. A
/// failed fetch says so with a Retry, and one Retry fetches every failed
/// item again.
#[test]
fn a_remote_steps_big_output_comes_as_the_step_opens() {
    let (_dir, remote, _sshd, mut ui) = open_old_on_box("outputs", big_outputs());
    assert_eq!(
        deferred(&ui.session()),
        3,
        "the image, the diff and the edit's receipt came deferred",
    );
    assert_eq!(remote.output_reads(), 0, "nothing is fetched while closed");

    remote.hold(Answers::ToolOutputs);
    let [read, edit] = open_steps(&mut ui);
    ui.wait_until("the read's placeholder", |window, _, _| {
        is_visible(window, id(format!("deferred-{read}-0")))
    });
    ui.wait_until("both fetches", |_, _, _| {
        remote.waiting(Answers::ToolOutputs) == 2
    });
    ui.shot("loading");

    remote.tool_outputs(ToolOutputs::Failing);
    remote.release(Answers::ToolOutputs);
    for ix in [read, edit] {
        ui.wait_until("each item failed", |window, _, _| {
            is_visible(window, id(format!("deferred-{ix}-0-retry")))
        });
    }
    ui.shot("failed");

    remote.tool_outputs(ToolOutputs::Served);
    ui.act(|window, cx| window.click(id(format!("deferred-{read}-0-retry")), cx));
    ui.wait_for_session("both items fetched", |session| deferred(session) == 1);
    ui.wait_until("the image in its step", |window, _, _| {
        is_visible(window, id(format!("step-{read}-image-0")))
            && !is_visible(window, id(format!("deferred-{edit}-0")))
    });
    ui.shot("loaded");
}

/// A step's line stays as its output comes, though the end was in view, and
/// so followed, until then.
#[test]
fn a_steps_line_stays_as_its_output_comes() {
    let (_dir, remote, _sshd, mut ui) = open_old_on_box("outputs-line", big_outputs());
    remote.hold(Answers::ToolOutputs);
    let [_, edit] = open_steps(&mut ui);
    ui.wait_until("both fetches", |_, _, _| {
        remote.waiting(Answers::ToolOutputs) == 2
    });
    // A window with 10 px to spare under the transcript.
    let tall = 2400.;
    scale_window(&mut ui, 100, (1200., tall));
    let foot = ui.on_transcript(crate::transcript::Transcript::foot);
    let mut spare = Pixels::ZERO;
    ui.act(|window, _| {
        let end = foot.at(window).expect("the end is in view");
        spare = foot.view().bottom() - end.bottom();
    });
    scale_window(&mut ui, 100, (1200., tall - f32::from(spare) + 10.));
    assert!(follows(&mut ui), "the end is in view");
    let line = id(format!("step-{edit}"));
    let was = ui.bounds_of(line.clone()).top();
    remote.release(Answers::ToolOutputs);
    ui.wait_for_session("both items fetched", |session| deferred(session) == 1);
    ui.settle();
    assert!(!follows(&mut ui), "the diff takes the end out of view");
    let moved = ui.bounds_of(line).top() - was;
    assert!(moved.abs() <= px(1.), "it moved by {moved}");
}

/// A fetch that outlives its open step no longer holds the transcript still.
#[test]
fn closing_while_the_output_comes_follows_the_reply_again() {
    let (_dir, remote, _sshd, mut ui) = open_old_on_box("outputs-closed", big_outputs());
    ui.send("stream");
    ui.wait_for_session("the turn", |session| session.state().is_busy());
    scale_window(&mut ui, 100, (1200., 1600.));
    remote.hold(Answers::ToolOutputs);
    open_steps(&mut ui);
    ui.wait_until("both fetches", |_, _, _| {
        remote.waiting(Answers::ToolOutputs) == 2
    });
    ui.toggle_turn("worked-0");
    ui.settle();
    assert!(follows(&mut ui));
    let reply = "Another line.\n\n".repeat(100);
    remote.stream(&SessionId::from("old"), StreamPart::Reply(&reply));
    ui.wait_for_session("the reply", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(text)) if text.text().contains(&reply))
    });
    ui.settle();
    assert!(follows(&mut ui));
    remote.release(Answers::ToolOutputs);
}

/// Items on their way when the link stalls are asked for again over the
/// fresh link that takes over, which resumes the session rather than
/// replaying it: no Retry needed.
#[test]
fn a_fetch_cut_off_by_a_stall_goes_again_over_the_fresh_link() {
    let (_dir, remote, sshd, mut ui) = open_old_on_box("outputs-stall", big_outputs());
    remote.hold(Answers::ToolOutputs);
    let [read, edit] = open_steps(&mut ui);
    ui.wait_until("both fetches", |_, _, _| {
        remote.waiting(Answers::ToolOutputs) == 2
    });

    sshd.stall();
    ui.wait_until("following again over a fresh link", |_, _, _| {
        remote.attaches("old") == 2
    });
    // One at a time: the first waits on the hold.
    ui.wait_until("asked again", |_, _, _| remote.output_reads() == 3);
    assert_eq!(remote.tails("old"), 1, "it resumed rather than replayed");
    remote.release(Answers::ToolOutputs);
    ui.wait_for_session("both items fetched", |session| deferred(session) == 1);
    ui.wait_until("the image in its step", |window, _, _| {
        is_visible(window, id(format!("step-{read}-image-0")))
            && !is_visible(window, id(format!("deferred-{edit}-0")))
    });
}

/// An item the daemon no longer holds says so, with no Retry: asking
/// again can't bring it back. Text a card shows in its place isn't asked
/// for at all.
#[test]
fn output_the_daemon_dropped_says_it_is_gone() {
    let (_dir, remote, _sshd, mut ui) = open_old_on_box("outputs-gone", big_outputs());
    remote.tool_outputs(ToolOutputs::Gone);
    let steps = open_steps(&mut ui);
    for ix in steps {
        ui.wait_until("the item gone", |window, _, _| {
            window
                .try_find(id(format!("deferred-{ix}-0")))
                .and_then(|item| item.label().map(|label| label == "No longer available"))
                .unwrap_or(false)
        });
    }
    ui.act(|window, _| {
        let retry = window.try_find(id(format!("deferred-{}-0-retry", steps[0])));
        assert!(retry.is_none(), "no Retry");
    });
    assert_eq!(
        remote.output_reads(),
        2,
        "the edit's receipt, which its card shows instead, isn't fetched",
    );
    ui.shot("gone");
}

/// An item too large for one answer says so up front, and is never asked
/// for: rho would only fail the call.
#[test]
fn output_too_large_for_an_answer_says_so_without_asking() {
    let script = Script {
        old_outputs: OldOutputs::Huge,
        ..Script::default()
    };
    let (_dir, remote, _sshd, mut ui) = open_old_on_box("outputs-huge", script);
    let read = ui
        .session()
        .entries()
        .iter()
        .position(|entry| matches!(entry, Entry::Tool(tool) if tool.id() == "t-huge-read"))
        .expect("the read");
    ui.toggle_turn("worked-0");
    ui.wait_until("the read", |window, _, _| {
        is_visible(window, id(format!("step-{read}")))
    });
    ui.act(|window, cx| {
        window
            .within(id(format!("step-{read}")))
            .click("step-line", cx);
    });
    ui.wait_until("the image too large", |window, _, _| {
        window
            .try_find(id(format!("deferred-{read}-0")))
            .and_then(|item| {
                item.label()
                    .map(|label| label == "Too large to load · 18.0 MB")
            })
            .unwrap_or(false)
    });
    ui.act(|window, _| {
        let retry = window.try_find(id(format!("deferred-{read}-0-retry")));
        assert!(retry.is_none(), "no Retry");
    });
    assert_eq!(remote.output_reads(), 0, "never asked for");
    ui.shot("too-large");
}

/// The element id `text`.
fn id(text: String) -> ElementId {
    ElementId::Name(text.into())
}

/// "old" ending with a turn whose read and edit carry a big image and a
/// big diff.
fn big_outputs() -> Script {
    Script {
        old_outputs: OldOutputs::Big,
        ..Script::default()
    }
}

/// How many items of the session's steps came deferred.
fn deferred(session: &Session) -> usize {
    session
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            Entry::Tool(tool) => Some(tool.content()),
            _ => None,
        })
        .flatten()
        .filter(|content| matches!(content, ToolContent::Deferred(_)))
        .count()
}

/// Opens the last turn, its work row and the details of its read and edit steps, and
/// returns their entry indexes.
fn open_steps(ui: &mut Harness) -> [usize; 2] {
    let session = ui.session();
    let ix = |id: &str| {
        session
            .entries()
            .iter()
            .position(|entry| matches!(entry, Entry::Tool(tool) if tool.id() == id))
            .expect("the step")
    };
    let steps = [ix("t-big-read"), ix("t-big-edit")];
    ui.toggle_turn("worked-0");
    for step in steps {
        ui.wait_until("the step", |window, _, _| {
            is_visible(window, id(format!("step-{step}")))
        });
        ui.act(|window, cx| {
            window
                .within(id(format!("step-{step}")))
                .click("step-line", cx);
        });
    }
    steps
}
