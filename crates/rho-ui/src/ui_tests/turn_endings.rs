//! A turn that was stopped or failed says so in its line, and a failed
//! one offers the way on.

use rho_ui_core::fake_daemon::{Answers, StreamPart};

use super::*;

/// Starts a turn with `prompt`, which the fake streams, that has replied
/// `reply` so far, after a tool call if `tool`.
fn stream(ui: &mut Harness, turns: usize, tool: Option<StreamPart<'_>>, reply: &str) {
    let id = SessionId::from("new-1");
    ui.wait_for_session("the turn under way", |session| {
        let prompts = session.entries().iter();
        session.running_turn().is_some()
            && prompts
                .filter(|entry| matches!(entry, Entry::User(_)))
                .count()
                == turns
    });
    if let Some(tool) = tool {
        ui.fake().stream(&id, tool);
    }
    ui.fake().stream(&id, StreamPart::Reply(reply));
    ui.wait_for_session("its reply so far", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(message)) if message.text() == reply)
    });
}

fn starts(ui: &mut Harness, id: &'static str, want: &str) {
    ui.poll(
        WAIT,
        &format!("{id} to start with {want:?}"),
        |ui| {
            ui.settle();
            ui.label(id).is_some_and(|says| says.starts_with(want))
        },
        |ui| format!("it says {:?}", ui.label(id)),
    );
}

/// Stop shows from the press that it works, and leaves "Stopped" on
/// a turn that only wrote text. A failed turn says Failed, for good, and
/// offers Retry, which sends its message again whole, or once it ran a
/// tool, Continue.
#[test]
fn a_turn_cut_short_says_so_and_a_failed_one_goes_on() {
    let mut ui = Harness::start("turn-endings", Script::default());
    let id = SessionId::from("new-1");
    new_session_with(&mut ui, "stream");
    stream(
        &mut ui,
        1,
        None,
        "Three steps. First, rename the table. Second, ",
    );
    ui.fake().hold(Answers::Cancels);
    ui.click("composer-stop");
    ui.wait_for_label("composer-stop", "Stopping…");
    shots(&mut ui, "stopping");
    ui.fake().release(Answers::Cancels);
    starts(&mut ui, "worked-0", "Stopped, took ");
    shots(&mut ui, "stopped");

    let blue = crate::attachments::png(160, 90, BLUE);
    ui.paste(pasted_png(160, 90, BLUE));
    ui.send("stream");
    stream(&mut ui, 2, None, "Looking at the second table, ");
    ui.fake().stream(&id, StreamPart::Failed);
    starts(&mut ui, "worked-1", "Failed: Interrupted, took ");
    ui.wait_until("Retry", |window, _, _| is_usable(window, "turn-retry"));
    shots(&mut ui, "failed");
    ui.type_in("typed meanwhile");
    ui.click("turn-retry");
    stream(&mut ui, 3, Some(StreamPart::Tool), "Moved the file. Next, ");
    let session = ui.session();
    let sent = (session.entries().iter().rev())
        .find_map(|entry| match entry {
            Entry::User(message) => Some(message),
            _ => None,
        })
        .expect("the message again");
    assert_eq!(sent.text(), "stream");
    assert_eq!(image_bytes(sent.attachments()), [blue.as_slice()]);
    assert_eq!(ui.composer_text(), "typed meanwhile");
    starts(&mut ui, "worked-1", "Failed: Interrupted, took ");

    ui.fake().stream(&id, StreamPart::Failed);
    starts(&mut ui, "worked-2", "Failed: Interrupted · ");
    ui.wait_until("Continue alone", |window, _, _| {
        is_usable(window, "turn-continue") && !is_visible(window, "turn-retry")
    });
    shots(&mut ui, "failed-after-a-tool");
    ui.click("turn-continue");
    ui.wait_for_session("the word sent", |session| {
        let mut entries = session.entries().iter().rev();
        entries.any(|entry| matches!(entry, Entry::User(message) if message.text() == "Continue"))
    });
}

/// A failed turn offers nothing while no connection follows the session.
#[test]
fn a_failed_turn_offers_no_retry_without_a_connection() {
    let mut ui = Harness::start("turn-endings-lost", Script::default());
    new_session_with(&mut ui, "stream");
    stream(&mut ui, 1, None, "First, ");
    ui.fake()
        .stream(&SessionId::from("new-1"), StreamPart::Failed);
    ui.wait_until("Retry", |window, _, _| is_usable(window, "turn-retry"));
    ui.fake().crash();
    ui.wait_until("the failure without Retry", |window, _, _| {
        is_visible(window, "link-notice")
            && is_visible(window, "turn-error")
            && !is_visible(window, "turn-retry")
    });
}

/// Each turn says why it was cut short, also once Rho UI opens again: a
/// refusal as stopped, a failure without what the provider sent, until its
/// line opens and tells it whole, with steps to open or without.
#[test]
fn an_older_turn_says_why_it_was_cut_short() {
    const WHY: &str = "anthropic: request failed: HTTP 529: {\"error\":\n{\"message\":\"Busy\"}}";
    let mut ui = Harness::start("turn-reasons", Script::default());
    let id = SessionId::from("new-1");
    new_session_with(&mut ui, "stream");
    stream(&mut ui, 1, Some(StreamPart::Tool), "Moved the file.");
    ui.fake().stream(&id, StreamPart::Refused);
    starts(&mut ui, "worked-0", "Stopped: content filter · Made 1 edit");
    for (turn, tool) in [(2, None), (3, Some(StreamPart::Tool))] {
        ui.send("stream");
        stream(&mut ui, turn, tool, "Next, ");
        ui.fake().stream(&id, StreamPart::FailedWith(WHY));
        ui.wait_for_session("its end", |session| session.running_turn().is_none());
    }
    ui.send("stream");
    stream(&mut ui, 4, None, "Done.");
    ui.fake().stream(&id, StreamPart::Done("Done."));
    ui.wait_for_session("the answer", |session| session.running_turn().is_none());

    let mut ui = ui.reopen("turn-reasons-again");
    ui.wait_until("the session again", |window, _, _| {
        is_visible(window, "session-local-new-1")
    });
    ui.click("session-local-new-1");
    starts(&mut ui, "worked-0", "Stopped: content filter · Made 1 edit");
    for (line, why, says) in [
        ("worked-1", "why-1", format!("Failed: {WHY}, took ")),
        (
            "worked-2",
            "why-2",
            format!("Failed: {WHY} · Made 1 edit, took "),
        ),
    ] {
        starts(&mut ui, line, &says);
        ui.act(|window, _| assert!(!is_visible(window, why), "{why} waits for a click"));
        ui.toggle_turn(line);
        ui.act(|window, _| assert!(is_visible(window, why), "{why} opened"));
    }
    shots(&mut ui, "open");
    ui.toggle_turn("worked-1");
    ui.wait_until("the reason folded", |window, _, _| {
        !is_visible(window, "why-1") && is_visible(window, "why-2")
    });
}
