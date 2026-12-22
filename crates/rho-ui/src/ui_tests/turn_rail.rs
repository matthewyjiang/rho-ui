//! PROTOTYPE. Draws the turn rail's pictures and clip for a look at the
//! design; it checks nothing. Run with `--ignored turn_rail`: the pictures
//! go to `target/ui-shots/`, the clip's frames to `target/rail-frames/`.

use std::fmt::Write as _;

use gpui_kit::{
    point, InputEvent as _, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollDelta, ScrollEvent,
};
use rho_ui_core::{
    fake_daemon::{tree_start, tree_turn, Recording},
    SessionId,
};
use serde_json::{json, Value};

use super::*;

/// The parts of the made-up project its session works on, each with its
/// file.
const PARTS: [(&str, &str); 15] = [
    ("the parser", "src/parser.rs"),
    ("the CSV export", "src/export.rs"),
    ("the config loader", "src/config.rs"),
    ("the file watcher", "src/watch.rs"),
    ("the search index", "src/index.rs"),
    ("the cache", "src/cache.rs"),
    ("the retry queue", "src/queue.rs"),
    ("the date column", "src/dates.rs"),
    ("the login page", "src/login.rs"),
    ("the progress bar", "src/progress.rs"),
    ("the diff view", "src/diff.rs"),
    ("the importer", "src/import.rs"),
    ("the scheduler", "src/schedule.rs"),
    ("the log reader", "src/logs.rs"),
    ("the archive command", "src/archive.rs"),
];

/// What the person asks of a part, and what the agent answers: `{part}` and
/// `{file}` stand for it.
const TURNS: [(&str, &str); 20] = [
    (
        "How does {part} work? I haven't touched it in months.",
        "It lives in `{file}` and does its work in two passes. The first reads the input into small records and checks each one; the second joins the records that belong together and hands them on.\n\nThe parts worth knowing:\n\n- **Reading** stops at the first bad record and says which line it was on.\n- **Joining** keeps the order of the input, which the tests rely on.\n- Nothing is written until both passes are done, so a failure leaves the old result in place.\n\nThe only surprise is that the first pass runs twice when the input comes from a pipe, because it can't seek back to the start.",
    ),
    (
        "Add a test for the empty case.",
        "Added `an_empty_input_gives_an_empty_result` to `{file}`. It passes, and so do the other 41.",
    ),
    (
        "{part} is slow on the big folder, about 6 seconds. Can you find out why?",
        "It's one line. `{file}` opened every file again for each of its neighbors, so 400 files meant 160,000 opens.\n\nI made it read each file once and keep what it needs:\n\n```rust\nlet texts: Vec<String> = paths\n    .iter()\n    .map(fs::read_to_string)\n    .collect::<Result<_, _>>()?;\n```\n\nThe big folder now takes 0.3 seconds, down from 6.1. Memory goes up by the size of the files, 18 MB there.",
    ),
    (
        "Nice. Commit that.",
        "Committed as `perf: read each file once`.",
    ),
    (
        "Rename the option to `--only`, and keep the old name working for now.",
        "`--only` is the name in the help text now. The old one still works and prints a line saying it will go in the next major version.\n\nI changed three places in the README that used the old name.",
    ),
    (
        "What happens in {part} if the disk is full?",
        "Today it leaves half a file behind and reports success, which is the worst of both.\n\n1. The write goes straight to the final path in `{file}`.\n2. The error from closing the file is dropped.\n\nI'd write to a temporary file beside it, check the close, and rename at the end. That is about ten lines. Shall I?",
    ),
    ("Yes please.", "Done. A full disk now gives this, and the old file stays as it was:\n\n```text\nerror: couldn't write report.csv: no space left on device\n```\n\nI tested it against a 1 MB disk image, since nothing in the suite can fill one."),
    (
        "The error message there is confusing. It says \"invalid input\" and nothing else.",
        "It now names the file, the line and what it expected:\n\n```text\nnotes.md:14: expected a date like 2026-03-01, found \"soon\"\n```\n\nThe message is built where the error happens, in `{file}`, so the callers didn't change.",
    ),
    (
        "Can we drop a dependency here? {part} pulls in a lot.",
        "Two of them, yes.\n\n| Crate | Used for | Instead |\n| --- | --- | --- |\n| `itertools` | one `join` | the standard library's |\n| `once_cell` | one static | `std::sync::LazyLock` |\n\nA clean build goes from 48 to 41 seconds. `regex` has to stay: the patterns come from the user's config.",
    ),
    (
        "Do it, then run everything once more.",
        "Both are gone, and all 42 tests pass. Clippy has no complaints either.",
    ),
    (
        "Write a short section on {part} for the docs.",
        "Added to `docs/guide.md`, under the options:\n\n> The result is written only once all of the input was read. If something goes wrong part way, the last good result stays where it is.\n\nI left out how it works inside. Someone reading the guide wants to know what they can rely on, and the comments in `{file}` cover the rest.",
    ),
    (
        "One of the tests fails about one time in ten on CI.",
        "It was a race. The test waited 50 ms for the work to finish, which is plenty here and not enough on a busy runner.\n\nIt now waits for the thing itself, with a limit of ten seconds that only a hang would reach. I ran it 500 times with the CPU loaded, and it passed every time.",
    ),
    (
        "Is there anything left in {part} that we don't use?",
        "Three functions in `{file}` have no callers: `peek`, `reset_all` and `with_depth`. The last one was used by the old importer, which went in March.\n\nI removed all three, 74 lines in total.",
    ),
    ("Good. What's next on the list?", "Two things are left from this morning:\n\n- the `--json` output, which needs a decision on how dates look\n- the Windows paths, which I can fix without you\n\nI'd start with the paths."),
    (
        "Go ahead with the paths.",
        "Backslashes work now, and so do drive letters. `{file}` compared paths as text; it compares their parts instead.\n\nI can't run Windows here, so I added the cases to the tests and CI will tell us in about eight minutes.",
    ),
    (
        "For the dates, use ISO 8601 with the time zone.",
        "Every date in the JSON looks like `2026-03-01T09:30:00-08:00` now. A date without a time stays `2026-03-01`, so nobody mistakes midnight for a real time.",
    ),
    (
        "Could {part} keep going after an error, and list them all at the end?",
        "Yes, and it reads better that way. It carries on past a bad record and prints the list when it is done:\n\n```text\n3 problems in 2 files\n  notes.md:14   not a date: \"soon\"\n  notes.md:31   not a date: \"tbd\"\n  plan.md:2     missing title\n```\n\nThe exit code is still 1 if there was any. After 100 problems it stops, since by then the input is likely the wrong file altogether.",
    ),
    (
        "Undo the last change to {part}, I want to think about it first.",
        "Undone. `{file}` is as it was before, and the new version is on the branch `keep-going` if you want it back.",
    ),
    (
        "Look at the open issues and tell me which ones this fixes.",
        "Two of the five:\n\n- **#31**, the confusing message, is fixed.\n- **#28**, slow on large folders, is fixed too. The reporter's folder is about the size I measured.\n\n#19 looks related, but it is about the order of the output, which didn't change.",
    ),
    (
        "Bump the version and write the release notes.",
        "Version 0.9.0, as the option's new name is worth a minor bump. The notes have four lines: the speed, the full disk, the messages and the new option. They're in the draft release; I haven't published anything.",
    ),
];

/// A session of `turns` turns, as a daemon sends it.
fn conversation(turns: usize) -> FakeDaemon {
    let mut lines = vec![json!({"daemon": {"version": "3.18.0"}})];
    let session = |id: &str, title: &str, age: u64| json!({"session": {"id": id, "cwd": "/home/dev/code/tidy", "title": title, "age_secs": age}});
    lines.push(session("tidy", "Get tidy ready for 0.9", 0));
    lines.push(session("blog", "Draft the release post", 5_400));
    lines.push(session("fonts", "Try the new font in the terminal", 9_300));
    let mut seq = 0_u64;
    let mut at = 1_797_940_000_000_u64;
    let mut send = |event: Value, after: u64| {
        seq += 1;
        at += after;
        lines.push(json!({"event": {"session": "tidy", "seq": seq, "event": event, "at": at}}));
    };
    for turn in 0..turns {
        let (part, file) = PARTS[turn / TURNS.len() % PARTS.len()];
        let (asked, answered) = TURNS[turn % TURNS.len()];
        let fill = |text: &str| text.replace("{part}", part).replace("{file}", file);
        let mut asked = fill(asked);
        asked[..1].make_ascii_uppercase();
        send(
            json!({"type": "user_message", "message": format!("u{turn}"),
                "content": [{"type": "text", "text": asked}]}),
            30_000,
        );
        let mut call = |id: &str, command: String| {
            send(
                json!({"type": "tool_call", "id": format!("t{turn}-{id}"), "title": "bash",
                    "kind": "other", "status": "completed", "display": {"card": {
                        "status": "completed", "family": "file_command",
                        "header": {"kind": "shell", "prompt": "$", "command": command}}}}),
                4_000 + 700 * (turn as u64 % 9),
            );
        };
        call("read", format!("cat {file}"));
        call("test", "cargo test".to_owned());
        send(
            json!({"type": "agent_message_chunk", "message": format!("r{turn}"),
                "text": fill(answered)}),
            6_000,
        );
    }
    let mut jsonl = String::new();
    for line in lines {
        writeln!(jsonl, "{line}").expect("a string takes writes");
    }
    let daemon = FakeDaemon::replaying(&Recording::parse(&jsonl).expect("the recording reads"));
    keep(&daemon, &["tidy", "blog", "fonts"]);
    list_turns(&daemon, "tidy", turns);
    daemon
}

/// Gives `session` a tree of `turns` prompts, `u0` and on.
pub(super) fn list_turns(daemon: &FakeDaemon, session: &str, turns: usize) {
    let mut rows = vec![tree_start("start")];
    let mut before = "start".to_owned();
    for turn in 0..turns {
        let id = format!("u{turn}");
        rows.push(tree_turn(&id, &before, None));
        before = id;
    }
    daemon.set_tree(&SessionId::from(session), rows, &before);
}

/// The app at `width` by `height` on a session of `turns` turns, open and
/// at its end, with scrolls applied as they come.
pub(super) fn open_turns(name: &'static str, turns: usize, (width, height): (f32, f32)) -> Harness {
    let daemon = conversation(turns);
    let machines = Machines {
        window: Some(size(px(width), px(height))),
        ..Machines::default()
    };
    let mut ui = Harness::open_with(name, daemon.target(), Some(daemon), machines);
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.smooth_scroll = SmoothScroll::Off;
        settings.apply(cx);
    });
    ui.wait_until("the session's row", |window, _, _| {
        is_visible(window, "session-local-tidy")
    });
    ui.click("session-local-tidy");
    ui.wait_for_session("the session", |session| {
        session.entries().len() >= turns * 4
    });
    for _ in 0..5 {
        ui.settle();
    }
    ui
}

/// Where the transcript is drawn.
pub(super) fn transcript(ui: &mut Harness) -> Bounds<Pixels> {
    ui.bounds_of("transcript")
}

pub(super) fn scroll_to_turn(ui: &mut Harness, turn: usize) {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.update(cx, |view, cx| {
            let entry = (view.session().entries().iter())
                .position(|entry| matches!(entry, Entry::User(m) if m.id() == format!("u{turn}")))
                .expect("the turn is loaded");
            view.transcript().scroll_to_entry(entry, cx);
        });
    });
    ui.settle();
}

/// Steps the clock and draws a frame, as a display does every `step`.
pub(super) fn tick(ui: &mut Harness, step: Duration) -> usize {
    ui.cx.advance_clock(step);
    ui.cx.run_until_parked();
    let asked = ui
        .cx
        .update_window(ui.window, |_, window, cx| window.simulate_next_frame(cx))
        .expect("window is open");
    ui.frame();
    asked
}

pub(super) fn send_event(ui: &mut Harness, event: gpui_kit::PlatformInput) {
    ui.cx
        .update_window(ui.window, |_, window, cx| {
            window.dispatch_event(event, cx);
        })
        .expect("window is open");
}

pub(super) fn wheel(ui: &mut Harness, up: f32) {
    let position = transcript(ui).center();
    send_event(
        ui,
        ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(up))),
            ..Default::default()
        }
        .to_platform_input(),
    );
}

pub(super) fn pointer(ui: &mut Harness, position: gpui_kit::Point<Pixels>) {
    send_event(
        ui,
        MouseMoveEvent {
            position,
            ..Default::default()
        }
        .to_platform_input(),
    );
}

pub(super) fn click_at(ui: &mut Harness, position: gpui_kit::Point<Pixels>) {
    let down = MouseDownEvent {
        button: MouseButton::Left,
        position,
        click_count: 1,
        ..Default::default()
    };
    let up = MouseUpEvent {
        button: MouseButton::Left,
        position,
        click_count: 1,
        ..Default::default()
    };
    send_event(ui, down.to_platform_input());
    send_event(ui, up.to_platform_input());
}

/// A 60 Hz display's frame.
pub(super) const FRAME: Duration = Duration::from_micros(16_667);

/// Scrolls a little and lets the rail come in: the state the pictures show.
pub(super) fn scroll_some(ui: &mut Harness, frames: usize, up: f32) {
    for _ in 0..frames {
        wheel(ui, up);
        tick(ui, FRAME);
    }
    for _ in 0..12 {
        tick(ui, FRAME);
    }
}

/// Where turn `turn` of `turns` is on a rail the prototype draws whole.
pub(super) fn notch(ui: &mut Harness, turn: usize, turns: usize) -> gpui_kit::Point<Pixels> {
    let at = transcript(ui);
    let rem = ui
        .cx
        .update_window(ui.window, |_, window, _| window.rem_size())
        .expect("window is open");
    let last = turns as f32 - 1.;
    let apart = (rem / 2.).min(at.size.height * 0.6 / last);
    point(
        at.left() + rem * 1.2,
        at.center().y + apart * (turn as f32 - last / 2.),
    )
}

fn appear(ui: &mut Harness, appearance: Appearance) {
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.appearance = appearance;
        settings.apply(cx);
    });
    ui.settle();
}

#[test]
#[ignore = "draws the prototype's pictures"]
fn turn_rail_pictures() {
    let mut ui = open_turns("rail", 60, (1280., 860.));
    ui.save_shot("rest");
    for (name, appearance) in [("dark", Appearance::Dark), ("light", Appearance::Light)] {
        appear(&mut ui, appearance);
        scroll_to_turn(&mut ui, 24);
        scroll_some(&mut ui, 6, -30.);
        ui.save_shot(name);
    }
    appear(&mut ui, Appearance::Dark);
    scroll_to_turn(&mut ui, 24);
    scroll_some(&mut ui, 6, -30.);
    let at = notch(&mut ui, 42, 60);
    pointer(&mut ui, at);
    for _ in 0..30 {
        tick(&mut ui, FRAME);
    }
    ui.save_shot("hover");
    // The first turn and the last each get their time.
    pointer(&mut ui, point(px(700.), px(400.)));
    scroll_to_turn(&mut ui, 1);
    scroll_some(&mut ui, 6, 2_000.);
    ui.save_shot("top");
    scroll_some(&mut ui, 40, -8_000.);
    ui.save_shot("end");
    drop(ui);

    let mut ui = open_turns("rail", 60, (1280., 860.));
    scale_window(&mut ui, 100, (760., 760.));
    scroll_to_turn(&mut ui, 24);
    scroll_some(&mut ui, 6, -30.);
    ui.save_shot("narrow");
    drop(ui);

    let mut ui = open_turns("rail", 300, (1280., 860.));
    scroll_to_turn(&mut ui, 170);
    scroll_some(&mut ui, 6, -30.);
    ui.save_shot("many");
}

/// The clip, at 24 frames a second: what the pointer does goes to
/// `pointer.txt`, as the window draws none.
#[test]
#[ignore = "draws the prototype's clip"]
fn turn_rail_clip() {
    const CLIP: Duration = Duration::from_micros(41_667);
    let turns = 32;
    // A window this small has no room for the sidebar the session opens from.
    let mut ui = open_turns("rail-clip", turns, (1280., 860.));
    // For tuning the clip without a rebuild.
    let knob = |name: &str, usual: f32| {
        let set = std::env::var(name).ok();
        set.and_then(|set| set.parse().ok()).unwrap_or(usual)
    };
    let window = (knob("RAIL_WIDE", 912.), knob("RAIL_TALL", 560.));
    scale_window(&mut ui, knob("RAIL_SCALE", 80.) as u16, window);
    let (slow, fast) = (knob("RAIL_SLOW", 11.), knob("RAIL_FAST", 220.));
    let notches = ["RAIL_FAR", "RAIL_OVER", "RAIL_NEAR"];
    let [far, over, near] = std::array::from_fn(|ix| knob(notches[ix], [27., 23., 4.][ix]));
    ui.save_shot("start");
    scroll_to_turn(&mut ui, knob("RAIL_START", 9.) as usize);
    for _ in 0..4 {
        ui.settle();
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/rail-frames");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the frames' directory");
    let pane = transcript(&mut ui);
    println!("transcript at {pane:?}");
    let away = point(pane.left() + px(330.), pane.top() + px(250.));
    let far = notch(&mut ui, far as usize, turns);
    let over = notch(&mut ui, over as usize, turns);
    let near = notch(&mut ui, near as usize, turns);
    let mut mouse = away;
    let mut log = String::new();
    let ease = |t: f32| t * t * (3. - 2. * t);
    let between = |a: gpui_kit::Point<Pixels>, b: gpui_kit::Point<Pixels>, t: f32| {
        a + (b - a) * ease(t.clamp(0., 1.))
    };
    for frame in 0..186_u16 {
        let since =
            |start: u16, long: u16| f32::from(frame.saturating_sub(start)) / f32::from(long);
        match frame {
            // Slowly down, then fast.
            8..=66 => wheel(&mut ui, -slow * (since(8, 8).min(1.))),
            67..=84 => wheel(&mut ui, -fast * ease(1. - (since(67, 17) * 2. - 1.).abs())),
            // Onto the rail, along it, and a click far up.
            90..=101 => mouse = between(away, far, since(90, 11)),
            102..=112 => mouse = between(far, over, since(102, 10)),
            118..=126 => mouse = between(over, near, since(118, 8)),
            134 => click_at(&mut ui, mouse),
            148..=156 => mouse = between(near, away, since(148, 8)),
            _ => {}
        }
        pointer(&mut ui, mouse);
        tick(&mut ui, CLIP);
        writeln!(
            log,
            "{} {} {}",
            f32::from(mouse.x),
            f32::from(mouse.y),
            u8::from((134..=137).contains(&frame))
        )
        .expect("a string takes writes");
        let image = ui.cx.capture_screenshot(ui.window).expect("it renders");
        image
            .save(dir.join(format!("{frame:04}.png")))
            .expect("save the frame");
    }
    std::fs::write(dir.join("pointer.txt"), log).expect("save the pointer's way");
}
