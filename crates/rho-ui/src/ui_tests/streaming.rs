use super::*;
use crate::settings::{Settings, Streaming};
use rho_ui_core::fake_daemon::StreamPart::{self, Done, Failed, Reply, Thought, Tool};

fn chunk(ui: &mut Harness, event: StreamPart<'_>, end: &str) {
    ui.fake().stream(&SessionId::from("new-1"), event);
    ui.wait_for_session("chunk in the session", |session| {
        session
            .entries()
            .last()
            .and_then(crate::transcript::streaming::text)
            .is_some_and(|s| s.ends_with(end))
    });
}

pub(super) fn shown(ui: &mut Harness, ix: usize, want: &str) {
    ui.wait_until(&format!("released Markdown {want:?}"), |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).transcript().reply_text(ix, cx).trim() == want)
    });
}

fn start(mode: Streaming) -> Harness {
    let mut ui = Harness::start(
        "streaming",
        Script {
            replay_turns: 6,
            ..Script::default()
        },
    );
    ui.cx
        .update(|cx| cx.global_mut::<Settings>().save_streaming(mode));
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("streaming turn", |session| {
        session.state().is_busy() && !session.entries().is_empty()
    });
    ui
}

/// A blank line split across events releases the paragraph, not the next
/// one. Changing mode reveals a partial fence without ending the block.
#[test]
fn streaming_paragraphs() {
    let mut ui = start(Streaming::Live);
    open_settings(&mut ui);
    ui.act(|window, cx| window.input("output streaming", cx));
    ui.wait_until("streaming choices", |window, _, _| {
        is_visible(window, "stream-Paragraph")
    });
    ui.click("stream-Paragraph");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("setting");
    click_label(&mut ui, "Close");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("back in the session", |window, _, _| {
        !is_visible(window, "settings-view")
    });
    chunk(&mut ui, Reply("\n\nThe build passed.\r\n "), " ");
    chunk(&mut ui, Reply("\t\r"), "\t\r");
    ui.shot("waiting");
    ui.act(|window, _| assert!(!is_visible(window, "reply-1")));
    chunk(&mut ui, Reply("\n```rust\nlet x"), "let x");
    shown(&mut ui, 1, "The build passed.");
    ui.shot("released");
    #[cfg(not(target_os = "macos"))]
    ui.act(|window, cx| window.press("alt-s", cx));
    #[cfg(target_os = "macos")]
    ui.cx.update(|cx| {
        cx.global_mut::<Settings>().cycle_streaming();
    });
    ui.cx
        .update(|cx| assert_eq!(cx.global::<Settings>().streaming(), Streaming::Off));
    shown(&mut ui, 1, "The build passed.\nlet x");
    chunk(&mut ui, Reply(" = 2;\n```"), "```");
    shown(&mut ui, 1, "The build passed.\nlet x");
    ui.fake().stream(
        &SessionId::from("new-1"),
        Done("\n\nThe build passed.\r\n \t\r\n```rust\nlet x = 2;\n```"),
    );
    shown(&mut ui, 1, "The build passed.\nlet x = 2;");
    open_settings(&mut ui);
    ui.act(|window, cx| window.input("output streaming", cx));
    ui.wait_until("temporary selection", |window, _, _| {
        is_visible(window, "stream-Off")
    });
    ui.click("stream-Off");
    ui.cx
        .update(|cx| assert_eq!(cx.global::<Settings>().streaming, Streaming::Off));
}

/// Off releases reasoning at the answer and the answer at a tool, even
/// though the turn is still running.
#[test]
fn streaming_boundaries() {
    let mut ui = start(Streaming::Off);
    chunk(&mut ui, Thought("Checking the build"), "build");
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.wait_until("find", |window, _, _| is_visible(window, "find-bar"));
    ui.act(|window, cx| window.input("Checking", cx));
    ui.wait_for_label("find-count", "No results");
    chunk(&mut ui, Reply("Running tests"), "tests");
    ui.wait_for_label("find-count", "1 of 1");
    shown(&mut ui, 2, "");
    ui.fake().notice(&SessionId::from("new-1"), "Connected");
    ui.fake().stream(&SessionId::from("new-1"), Reply(" now"));
    ui.wait_for_session("continued reply above the notice", |session| matches!(session.entries().get(2), Some(Entry::Agent(message)) if message.text() == "Running tests now"));
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "reply-2")));
    ui.open_old_session();
    let history = ui.session();
    let last = history.entries().len() - 1;
    ui.wait_until(
        "history visible while the other session waits",
        |window, _, _| is_visible(window, format!("reply-{last}")),
    );
    ui.fake().stream(&SessionId::from("new-1"), Tool);
    ui.open_working();
    ui.click("session-local-new-1");
    shown(&mut ui, 2, "Running tests now");
    assert!(ui.session().state().is_busy());
    let id = SessionId::from("new-1");
    ui.fake().stream(&id, Reply(" again"));
    ui.wait_for_session("resumed reply", |session| matches!(session.entries().get(2), Some(Entry::Agent(message)) if message.text().ends_with(" again")));
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "reply-2")));
    shown(&mut ui, 2, "Running tests now");
    ui.fake().stream(&id, Failed);
    shown(&mut ui, 2, "Running tests now again");
}

/// An interrupted answer has no final message chunk to reveal it.
#[test]
fn streaming_interruptions() {
    let mut ui = start(Streaming::Off);
    let id = SessionId::from("new-1");
    ui.fake().stream(&id, StreamPart::Read);
    chunk(&mut ui, Reply("Before failure"), "failure");
    ui.fake().stream(&id, StreamPart::CancelRead);
    ui.wait_for_session("late read cancellation", |session| matches!(&session.entries()[1], Entry::Tool(tool) if tool.status() == rho_ui_core::ToolStatus::Cancelled));
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "reply-2")));
    ui.fake().stream(&SessionId::from("new-1"), Failed);
    shown(&mut ui, 2, "Before failure");
    ui.send("stream");
    ui.wait_for_session("second turn", |session| session.state().is_busy());
    chunk(&mut ui, Reply("Before cancellation"), "cancellation");
    let ix = ui.session().entries().len() - 1;
    ui.act(|window, cx| window.press("escape", cx));
    shown(&mut ui, ix, "Before cancellation");
    ui.fake().restart();
    ui.wait_for_daemon("reattachment", |fake| fake.attaches("new-1") == 2);
    ui.wait_for_session("replay", |session| !session.is_replaying());
    shown(&mut ui, ix, "Before cancellation");
    ui.send("stream");
    ui.wait_for_session("third turn", |session| session.state().is_busy());
    chunk(&mut ui, Reply("Before disconnect"), "disconnect");
    let ix = ui.session().entries().len() - 1;
    ui.fake().stop();
    shown(&mut ui, ix, "Before disconnect");
}
