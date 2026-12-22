//! Find over output a step doesn't show whole.

use rho_ui_core::fake_daemon::Recording;

use super::*;

const LOCAL: &str = include_str!("../../tests/fixtures/recorded/local.jsonl");

/// The recorded call whose output the tests make long.
const CALL: &str = "toolu_01Ybf5CfzokcaVddPL4A8XEj";

/// How a call shows its output.
#[derive(Clone, Copy)]
enum Shows {
    /// In its card, as code, which a Kit text view draws.
    Code,
    /// As the model read it: the call has no card.
    #[cfg(unix)]
    Plain,
}

/// The lines the call printed. A step shows the last 400 of its 812: from
/// line 413.
fn printed() -> String {
    let word = |n| match n {
        5 => "needleearly",
        780 => "needlelate",
        _ => "ok",
    };
    let lines: Vec<String> = (1..=812)
        .map(|n| format!("log line number {n} {}", word(n)))
        .collect();
    lines.join("\n")
}

/// A daemon whose one recorded turn has a call that printed [`printed`],
/// and that session's ID.
fn daemon(shows: Shows) -> (FakeDaemon, String) {
    let mut id = String::new();
    let lines: Vec<String> = LOCAL
        .lines()
        .map(|line| {
            let mut record: serde_json::Value = serde_json::from_str(line).expect("JSON");
            if record["event"]["event"]["id"] != CALL {
                return record.to_string();
            }
            let sent = &mut record["event"];
            id = sent["session"].as_str().expect("its session").to_owned();
            let event = &mut sent["event"];
            if event["status"] == "completed" {
                event["content"][0]["text"] = printed().into();
            }
            match shows {
                Shows::Code if event["status"] == "completed" => {
                    event["display"]["card"]["body"] = serde_json::json!({
                        "kind": "code",
                        "lines": {
                            "language": "text",
                            "lines": printed().lines().collect::<Vec<_>>(),
                        },
                    });
                }
                Shows::Code => {}
                #[cfg(unix)]
                Shows::Plain => {
                    let update = event.as_object_mut().expect("an update");
                    update.remove("display");
                }
            }
            record.to_string()
        })
        .collect();
    let recording = Recording::parse(&lines.join("\n")).expect("the recording reads");
    let daemon = FakeDaemon::replaying(&recording);
    keep(&daemon, &[&id]);
    (daemon, id)
}

/// Opens session `row` and the find bar on it, and returns the entry of the
/// call that printed [`printed`].
fn open(ui: &mut Harness, row: &str) -> usize {
    let row: &'static str = row.to_owned().leak();
    ui.wait_until("the session's row", |window, _, _| is_visible(window, row));
    ui.click(row);
    ui.wait_for_session("the turn", |session| {
        !session.is_replaying() && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    ui.act(|window, cx| window.press("secondary-f", cx));
    let entries = ui.session().entries().to_vec();
    entries
        .iter()
        .position(|entry| matches!(entry, Entry::Tool(tool) if tool.id() == CALL))
        .expect("the call")
}

/// Types `query` over the last one, and draws frame by frame while the
/// folds around its first match open and the transcript scrolls to it.
fn find(ui: &mut Harness, query: &str) {
    ui.act(|window, cx| {
        window.press("secondary-f", cx);
        window.input(query, cx);
    });
    draw_frames(ui);
}

/// Draws 40 frames, 16 ms apart.
fn draw_frames(ui: &mut Harness) {
    for _ in 0..40 {
        ui.cx.advance_clock(Duration::from_millis(16));
        ui.frame();
    }
}

/// Whether line 780 of step `ix`'s output shows, clear of the fade above the
/// composer.
fn line_780_shows(window: &Window, ix: usize) -> bool {
    let Some(output) = window.try_find(SharedString::from(format!("output-text-{ix}"))) else {
        return false;
    };
    let output = output.bounds();
    // Under the line that says what is hidden, some 24 px: a line more.
    let line = output.bottom() - output.size.height * ((812. - 780.) / 400.);
    let prompt = window.find_by_label("Prompt").bounds();
    let bar = window.find("find-bar").bounds();
    bar.bottom() < line && line < prompt.top() - window.rem_size() * 3.
}

/// Presses Copy all on step `ix`'s `cut`, once scrolled to, and checks it
/// copied every line.
fn copies_all(ui: &mut Harness, ix: usize, cut: &str) {
    let button = SharedString::from(format!("copy-all-{ix}-{cut}"));
    ui.wait_until("Copy all", |window, _, _| {
        is_visible(window, button.clone())
    });
    ui.act(|window, cx| window.click(button, cx));
    let copied = ui
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied, Some(printed()));
}

/// An output past 400 lines shows only its tail: a word above it isn't
/// found, and the bar says why. Copy all copies the whole. A match near the
/// end of the tail, in a text view of Kit's, which asks for no more than
/// its line, lands clear of the fade above the composer.
#[test]
fn find_says_when_a_long_output_hides_lines() {
    let (daemon, id) = daemon(Shows::Code);
    let mut ui = Harness::open(
        "find-hidden",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    let ix = open(&mut ui, &format!("session-local-{id}"));
    find(&mut ui, "needleearly");
    ui.wait_for_label("find-count", "No results · hidden output not searched");
    shots(&mut ui, "early");

    find(&mut ui, "needlelate");
    ui.wait_for_label("find-count", "1 of 1 · hidden output not searched");
    ui.wait_until("line 780", |window, _, _| line_780_shows(window, ix));
    ui.settle();
    shots(&mut ui, "late");

    find(&mut ui, "line number 413 ");
    ui.wait_for_label("find-count", "1 of 1 · hidden output not searched");
    ui.settle();
    shots(&mut ui, "note");
    copies_all(&mut ui, ix, "Body");
}

/// Moving to a match in a step's command opens the step, whose long body
/// gets its height only as its parse lands: the view stays on the command.
#[test]
fn find_stays_on_a_match_above_a_body_still_parsing() {
    let (daemon, id) = daemon(Shows::Code);
    let mut ui = Harness::open(
        "find-above",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    let ix = open(&mut ui, &format!("session-local-{id}"));
    find(&mut ui, "cat src/count.rs");
    ui.wait_for_label("find-count", "1 of 2 · hidden output not searched");
    ui.act(|window, cx| window.press("enter", cx));
    draw_frames(&mut ui);
    ui.wait_for_label("find-count", "2 of 2 · hidden output not searched");
    let (command, output) = (
        SharedString::from(format!("command-text-{ix}")),
        SharedString::from(format!("output-text-{ix}")),
    );
    ui.wait_until("the command, over the whole body", |window, _, _| {
        let (Some(command), Some(output)) = (
            window.try_find(command.clone()),
            window.try_find(output.clone()),
        ) else {
            return false;
        };
        let bar = window.find("find-bar").bounds();
        let prompt = window.find_by_label("Prompt").bounds();
        let line = command.bounds().center().y;
        output.bounds().size.height > prompt.top() && bar.bottom() < line && line < prompt.top()
    });
}

/// A remote machine's daemon keeps a big output until its step opens: find
/// says it wasn't searched, and searches it once it came.
#[cfg(unix)]
#[test]
fn find_says_when_a_remote_output_was_not_loaded() {
    use gpui_kit::{point, InputEvent as _, ScrollDelta, ScrollEvent};

    let (remote, id) = daemon(Shows::Plain);
    let (_dir, remote, _sshd, mut ui) = reconnect::open_box("find-remote", remote);
    let ix = open(&mut ui, &format!("session-box-{id}"));
    find(&mut ui, "needlelate");
    ui.wait_for_label("find-count", "No results · hidden output not searched");
    assert_eq!(remote.output_reads(), 0, "find fetches nothing");

    // A match in the step's line shows it, to open it.
    find(&mut ui, "cat src/count.rs");
    ui.settle();
    let step = SharedString::from(format!("step-{ix}"));
    ui.wait_until("the step", |window, _, _| is_visible(window, step.clone()));
    ui.act(|window, cx| window.within(step).click("step-line", cx));
    ui.wait_for_session("its output", |session| {
        matches!(&session.entries()[ix], Entry::Tool(tool)
            if rho_ui_core::presentation::shown_texts(tool).next().is_some())
    });
    find(&mut ui, "needlelate");
    // Scrolled away from and asked for again at once, the only match comes
    // back, though its text was just asked for that range.
    ui.act(|window, cx| {
        // Over line 780: the output's middle is out of view.
        let prompt = window.find_by_label("Prompt").bounds();
        let wheel = ScrollEvent {
            position: point(prompt.center().x, prompt.top() - window.rem_size() * 5.),
            delta: ScrollDelta::Pixels(point(px(0.), px(2000.))),
            ..ScrollEvent::default()
        };
        window.dispatch_event(wheel.to_platform_input(), cx);
        window.render_frame(cx);
        assert!(!line_780_shows(window, ix), "scrolled away");
        window.press("enter", cx);
    });
    draw_frames(&mut ui);
    ui.wait_for_label("find-count", "1 of 1 · hidden output not searched");
    ui.wait_until("line 780", |window, _, _| line_780_shows(window, ix));
    find(&mut ui, "line number 413 ");
    ui.settle();
    copies_all(&mut ui, ix, "Text(0)");
}
