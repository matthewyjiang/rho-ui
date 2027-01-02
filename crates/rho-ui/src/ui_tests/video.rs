use super::{agents_tab::tab_to, sidebar_keys::press, *};
use crate::desktop::Handed;
use rho_ui_core::fake_daemon::StreamPart;

pub(super) const BARS: &[u8] = include_bytes!("../../../rho-ui-media/tests/bars.mp4");
const REPLY: &str = "The white bar moves to the right.\n\n```video\nbars.mp4\n```";

/// A streamed example never reads a file. Play reads the finished reply's
/// current file and Close gives up its decoder and playback slot.
#[test]
fn video_in_a_reply() {
    let _turn = turn();
    start_decoder();
    let dir = tempfile::tempdir().unwrap();
    let folder = rho_ui_core::platform::canonicalize(dir.path())
        .unwrap()
        .join("Motion");
    std::fs::create_dir(&folder).unwrap();
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1", "old"]);
    let mut ui = Harness::open_with(
        "video",
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(folder.clone())),
            ..Machines::default()
        },
    );
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("stream", |s| s.state() != &RunState::Idle);
    let id = SessionId::from("new-1");
    ui.fake().stream(&id, StreamPart::Reply(REPLY));
    ui.wait_for_session(
        "streaming",
        |s| matches!(s.entries().last(), Some(Entry::Agent(m)) if m.text() == REPLY),
    );
    ui.settle();
    ui.act(|w, _| assert!(!is_visible(w, "video-play")));
    ui.fake().stream(&id, StreamPart::Done(REPLY));
    ui.wait_for_session("movie reply", |s| {
        s.state() == &RunState::Idle
            && matches!(s.entries().last(), Some(Entry::Agent(m)) if m.text() == REPLY)
    });
    ui.settle();
    ui.wait_until("ready", |w, _, _| is_visible(w, "video-play"));
    ui.shot("ready");
    std::fs::write(folder.join("bars.mp4"), BARS).unwrap();
    ui.click("video-play");
    wait_playback(&mut ui);
    if unavailable(&mut ui) {
        return;
    }
    pause_or_end(&mut ui);
    ui.click("video-track");
    wait_control(&mut ui, "video-resume");
    wait_stripe(&mut ui, 4, |[r, _, _, _]| r > 220);
    ui.shot("paused");
    assert!(stripe(&mut ui, 0)[0] < 30);
    std::fs::remove_file(folder.join("bars.mp4")).unwrap();
    ui.click("video-resume");
    wait_control(&mut ui, "video-replay");
    wait_stripe(&mut ui, 7, |[r, _, _, _]| r > 220);
    ui.click("video-replay");

    ui.click("video-close");
    released(&mut ui);
    ui.click("video-play");
    ui.wait_until("missing file", |w, _, _| is_visible(w, "video-error"));
    ui.act(|w, _| assert!(is_visible(w, "video-missing") && !is_visible(w, "video-open")));
    ui.shot("missing");
}

/// A clip that can't be played opens in the system's app, but only as the
/// MP4 it is in the end: a reply can name a link to a program too.
#[test]
fn a_refused_video_opens_in_another_app() {
    let _turn = turn();
    let dir = tempfile::tempdir().unwrap();
    let folder = rho_ui_core::platform::canonicalize(dir.path()).unwrap();
    let clip = folder.join("bars.mp4");
    std::fs::write(&clip, b"nothing to play").unwrap();
    let mut ui = replied("video-elsewhere", &folder, REPLY);
    ui.click("video-play");
    ui.wait_until("refused", |w, _, _| is_visible(w, "video-open"));
    ui.shot("refused");
    assert_eq!(opened_elsewhere(&mut ui), clip);
    #[cfg(unix)]
    {
        let real = folder.join("real.mp4");
        std::fs::rename(&clip, &real).unwrap();
        std::os::unix::fs::symlink(&real, &clip).unwrap();
        assert_eq!(opened_elsewhere(&mut ui), real);
        let program = folder.join("program.sh");
        std::fs::rename(&real, &program).unwrap();
        std::fs::remove_file(&clip).unwrap();
        std::os::unix::fs::symlink(&program, &clip).unwrap();
        let before = link_menu::notices(&mut ui);
        ui.click("video-open");
        ui.poll(
            WAIT,
            "why it doesn't open",
            |ui| link_menu::notices(ui) > before,
            Harness::labels_seen,
        );
        assert!(ui.handed.borrow().is_empty(), "a program doesn't open");
    }
}

/// Clicks the way out of a clip that can't be played: the file it opens.
fn opened_elsewhere(ui: &mut Harness) -> std::path::PathBuf {
    let handed = Rc::clone(&ui.handed);
    ui.click("video-open");
    ui.poll(
        WAIT,
        "the clip handed to its app",
        |ui| {
            ui.frame();
            !handed.borrow().is_empty()
        },
        Harness::labels_seen,
    );
    match &handed.take()[..] {
        [Handed::File(path)] => path.clone(),
        other => panic!("one file opened: {other:?}"),
    }
}

/// A session in `folder` whose one turn ended with `reply`.
fn replied(name: &'static str, folder: &std::path::Path, reply: &str) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        name,
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(folder.to_owned())),
            ..Machines::default()
        },
    );
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("stream", |s| s.state() != &RunState::Idle);
    ui.fake()
        .stream(&SessionId::from("new-1"), StreamPart::Done(reply));
    ui.wait_for_session("the reply", |s| s.state() == &RunState::Idle);
    ui.settle();
    ui
}

/// A video whose row a selection keeps drawn out of view pauses there, and
/// plays on from there once it is back.
#[test]
fn a_video_pauses_out_of_view() {
    /// 20 s of white in silence, encoded as `bars.mp4`: far from its end when
    /// it leaves the view, however slow the machine.
    const LONG: &[u8] = include_bytes!("../../../rho-ui-media/tests/long.mp4");
    let _turn = turn();
    start_decoder();
    let dir = tempfile::tempdir().unwrap();
    let folder = rho_ui_core::platform::canonicalize(dir.path()).unwrap();
    std::fs::write(folder.join("bars.mp4"), LONG).unwrap();
    let reply = format!("{REPLY}\n\n{}", "Under the video.\n\n".repeat(400));
    let mut ui = replied("video-held", &folder, reply.trim_end());
    let to_top = |ui: &mut Harness| {
        let scroller = ui.on_transcript(|transcript| transcript.scroller().clone());
        ui.cx
            .update(|cx| scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx)));
        ui.settle();
    };
    to_top(&mut ui);
    ui.click("video-play");
    wait_playback(&mut ui);
    if unavailable(&mut ui) {
        return;
    }
    let start = ui.bounds_of("reply-1").origin;
    let letter = select_past_view::letter_below(&mut ui, start);
    select_past_view::clicks_at(&mut ui, letter, gpui_kit::Modifiers::none(), 2);
    let selected = select_past_view::copied(&mut ui);
    ui.act(|w, _| assert!(is_visible(w, "video-pause"), "it plays"));
    for _ in 0..5 {
        select_past_view::wheel(&mut ui, -400.);
    }
    ui.wait_until("paused out of view", |w, _, _| {
        w.try_find("video-resume")
            .is_some_and(|resume| !resume.visible())
    });
    assert_eq!(select_past_view::copied(&mut ui), selected);
    to_top(&mut ui);
    ui.click("video-resume");
    wait_control(&mut ui, "video-pause");
    ui.click("video-close");
    released(&mut ui);
}

/// The four quarters of `aperture.mp4` have a color each. Turned a quarter
/// clockwise, as a phone held upright says in the track's matrix, the lower
/// left one comes first.
#[test]
fn a_turned_video_stands_upright() {
    let _turn = turn();
    start_decoder();
    let mut clip = include_bytes!("../../../rho-ui-media/tests/aperture.mp4").to_vec();
    let header = clip.windows(4).position(|name| name == b"tkhd").unwrap() + 4;
    for (i, value) in [(0, 0_i32), (1, 1), (3, -1), (4, 0)] {
        let value = (value << 16).to_be_bytes();
        clip[header + 40 + 4 * i..][..4].copy_from_slice(&value);
    }
    let dir = tempfile::tempdir().unwrap();
    let folder = rho_ui_core::platform::canonicalize(dir.path()).unwrap();
    std::fs::write(folder.join("bars.mp4"), clip).unwrap();
    let mut ui = replied("video-turned", &folder, REPLY);
    ui.click("video-play");
    wait_playback(&mut ui);
    if unavailable(&mut ui) {
        return;
    }
    pause_or_end(&mut ui);
    ui.shot("upright");
    let corners =
        [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)].map(|(x, y)| pixel(&mut ui, x, y));
    let strong = corners.map(|[r, g, b, _]| (r > 128, g > 200, b > 128));
    // Stored below left, above left, below right and above right.
    let [blue, green, purple, orange] = [
        (false, true, true),
        (false, false, false),
        (true, false, true),
        (true, false, false),
    ];
    assert_eq!(strong, [blue, green, purple, orange]);
    ui.click("video-close");
    released(&mut ui);
}

/// Held by each test that presses Play: there is one player for all of them.
pub(super) fn turn() -> std::sync::MutexGuard<'static, ()> {
    static PLAYER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    PLAYER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Decodes a clip before a test times one. A process's first decode loads the
/// system's codecs: on Windows CI that alone took up to 10.3 s, all of
/// [`WAIT`]. Whether there is a decoder is the test's to find, not this one's.
pub(super) fn start_decoder() {
    /// Only a stuck decoder takes this long: over 5 times the slowest start seen.
    const STUCK: Duration = Duration::from_secs(60);
    let permit = rho_ui_media::reserve()
        .unwrap_or_else(|error| panic!("{error}; decoder: {}", rho_ui_media::progress()));
    let job = permit.decode(BARS.to_vec()).unwrap();
    let (done, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // The clip holds the playback slot: drop it before the test goes on.
        drop(futures::executor::block_on(job));
        while rho_ui_media::reserve().is_err() {
            std::thread::yield_now();
        }
        let _ = done.send(());
    });
    let ended = ended.recv_timeout(STUCK);
    assert!(
        ended.is_ok(),
        "the decoder is stuck: {}",
        rho_ui_media::progress()
    );
}

/// Waits for the picture or an error. A timeout names the decode step that
/// was running: a spinner looks the same whichever call is slow or stuck.
pub(super) fn wait_playback(ui: &mut Harness) {
    ui.poll(
        WAIT,
        "playback",
        |ui| {
            ui.frame();
            ui.cx
                .update_window(ui.window, |_, w, _| {
                    is_visible(w, "video-frame") || is_visible(w, "video-error")
                })
                .unwrap()
        },
        |ui| {
            let decoder = rho_ui_media::progress();
            format!("decoder: {decoder}; {}", ui.labels_seen())
        },
    );
}

pub(super) fn unavailable(ui: &mut Harness) -> bool {
    let mut failed = false;
    ui.act(|w, _| failed = is_visible(w, "video-error"));
    if failed {
        ui.shot("unavailable");
        let decoder = rho_ui_media::progress();
        let seen = ui.labels_seen();
        ui.act(|w, _| {
            assert!(
                is_visible(w, "video-unavailable"),
                "decoder: {decoder}; {seen}"
            );
        });
        // As rho-ui-media's tests (its tests/decoder/mod.rs).
        assert!(
            std::env::var("RHO_UI_REQUIRE_MEDIA").as_deref() != Ok("1"),
            "no decoder: {seen}"
        );
        std::io::Write::write_all(
            &mut std::io::stderr(),
            b"video: no system decoder; fallback verified\n",
        )
        .unwrap();
    }
    failed
}
// A slow runner can present the last picture before we get to Pause.
// Both Ended and Paused seek without starting output.
pub(super) fn pause_or_end(ui: &mut Harness) {
    ui.act(|w, cx| {
        if is_visible(w, "video-pause") {
            w.click("video-pause", cx);
        }
    });
    ui.poll(
        WAIT,
        "paused or ended",
        |ui| {
            ui.act(|w, cx| {
                w.simulate_next_frame(cx);
            });
            ui.cx
                .update_window(ui.window, |_, w, _| {
                    is_visible(w, "video-replay") || is_visible(w, "video-resume")
                })
                .unwrap()
        },
        Harness::labels_seen,
    );
}
fn wait_control(ui: &mut Harness, id: &'static str) {
    ui.poll(
        WAIT,
        id,
        |ui| {
            ui.act(|w, cx| {
                w.simulate_next_frame(cx);
            });
            ui.cx
                .update_window(ui.window, |_, w, _| is_visible(w, id))
                .unwrap()
        },
        Harness::labels_seen,
    );
}
pub(super) fn released(ui: &mut Harness) {
    ui.wait_until("video released", |w, _, _| {
        !is_visible(w, "video-frame") && rho_ui_media::reserve().is_ok()
    });
}
// Output can confirm a paused seek before its BGRA upload is ready.
fn wait_stripe(ui: &mut Harness, n: u32, ready: impl Fn([u8; 4]) -> bool) {
    ui.poll(
        WAIT,
        "the picture at the confirmed position",
        |ui| {
            ui.frame();
            ready(stripe(ui, n))
        },
        Harness::labels_seen,
    );
}

fn stripe(ui: &mut Harness, n: u32) -> [u8; 4] {
    pixel(ui, (f32::from(u16::try_from(n).unwrap()) + 0.5) / 8., 0.5)
}

/// The color shown at so much of the video's width and height.
fn pixel(ui: &mut Harness, x: f32, y: f32) -> [u8; 4] {
    let b = ui.bounds_of("video-frame");
    let image = ui.cx.capture_screenshot(ui.window).unwrap();
    let pixel = |p: Pixels| u32::try_from((p * 2.).round().to_i32()).unwrap();
    let (x, y) = (b.left() + b.size.width * x, b.top() + b.size.height * y);
    image.get_pixel(pixel(x), pixel(y)).0
}

/// A saved reply on a paired machine must not probe on replay or read
/// the local session's namesake. Leaving it must retire the player.
#[test]
fn video_on_a_bridge() {
    use rho_ui_core::fake_bridge::FakeBridge;
    let _turn = turn();
    start_decoder();
    let dir = tempfile::tempdir().unwrap();
    let root = rho_ui_core::platform::canonicalize(dir.path()).unwrap();
    let folder = root.join("Remote");
    std::fs::create_dir(&folder).unwrap();
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    keep(&local, &[]);
    keep(&remote, &[]);
    local.save_session("motion", &root, "Local bars");
    remote.save_session("motion", &folder, "Remote bars");
    remote.deliver(&SessionId::from("motion"), REPLY);
    std::fs::write(root.join("bars.mp4"), BARS).unwrap();
    std::fs::write(
        folder.join("bars.mp4"),
        include_bytes!("../../../rho-ui-media/tests/chroma.mp4"),
    )
    .unwrap();
    let token = "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let bridge = FakeBridge::set_up(&remote, token);
    let id = MachineId::remote("studio");
    let keys = Keychain::memory();
    keys.keep_token(&id.token_account(&bridge.address()), token)
        .unwrap();
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::bridge(id, bridge.address(), Vec::new())];
    let mut ui = Harness::open_with(
        "bridge-video",
        local.target(),
        Some(local),
        Machines {
            settings,
            keychain: TestKeychain(keys),
            ..Machines::default()
        },
    );
    ui.click("session-studio-motion");
    ui.wait_until("remote video", |w, _, _| is_visible(w, "video-play"));
    assert_eq!(bridge.asked("rho/fs/read"), 0);
    ui.click("video-play");
    wait_playback(&mut ui);
    let no_decoder = unavailable(&mut ui);
    assert_eq!(bridge.asked("rho/fs/read"), 1);
    if !no_decoder {
        pause_or_end(&mut ui);
        ui.click("video-track");
        wait_control(&mut ui, "video-resume");
        wait_stripe(&mut ui, 0, |[r, _, b, _]| r > 180 && b < 80);
    }
    let attached = remote.attaches("motion");
    remote.restart();
    remote.hold(Answers::Attaches);
    ui.wait_until("play disabled during reattach", |w, _, _| {
        remote.waiting(Answers::Attaches) == 1
            && is_visible(w, "video-play")
            && w.find("video-play").disabled() == Some(true)
    });
    released(&mut ui);
    ui.shot("reattaching");
    remote.release(Answers::Attaches);
    ui.wait_until("ready on the replacement connection", |w, _, _| {
        remote.attaches("motion") > attached && is_usable(w, "video-play")
    });
    assert_eq!(bridge.asked("rho/fs/read"), 1);
    ui.click("video-play");
    wait_playback(&mut ui);
    let no_decoder = unavailable(&mut ui);
    assert_eq!(bridge.asked("rho/fs/read"), 2);
    if !no_decoder {
        ui.shot("reconnected");
    }
    ui.click("video-close");
    released(&mut ui);

    // One that can't be played opens as a copy, not as its local namesake.
    std::fs::write(folder.join("bars.mp4"), b"nothing to play").unwrap();
    ui.click("video-play");
    ui.wait_until("refused", |w, _, _| is_visible(w, "video-open"));
    ui.shot("refused");
    let copy = opened_elsewhere(&mut ui);
    assert_eq!(std::fs::read(copy).unwrap(), b"nothing to play");
    ui.click("video-close");

    let read = bridge.asked("rho/fs/read");
    bridge.swallow("rho/fs/read");
    ui.click("video-play");
    ui.wait_until("blocked remote read", |_, _, _| {
        bridge.asked("rho/fs/read") == read + 1
    });
    ui.click("session-local-motion");
    released(&mut ui);
    assert_eq!(bridge.asked("rho/fs/read"), read + 1);
}

/// Each button goes as it is pressed, and the next in its place has the
/// keyboard, Play after Close too. The slider has Page Up from the
/// transcript, which would scroll.
#[test]
fn a_video_plays_from_the_keyboard() {
    let _turn = turn();
    start_decoder();
    let dir = tempfile::tempdir().unwrap();
    let folder = rho_ui_core::platform::canonicalize(dir.path()).unwrap();
    // Lasts 20 s.
    let long = include_bytes!("../../../rho-ui-media/tests/long.mp4");
    std::fs::write(folder.join("bars.mp4"), long).unwrap();
    let reply = format!("{}{REPLY}", "Above the video.\n\n".repeat(100));
    let mut ui = replied("video-keyboard", &folder, &reply);
    let app = ui.app.clone();
    tab_to(&mut ui, "video-play");
    press(&mut ui, "space");
    wait_playback(&mut ui);
    if unavailable(&mut ui) {
        return;
    }
    for next in ["video-resume", "video-pause", "video-resume"] {
        press(&mut ui, "space");
        wait_control(&mut ui, next);
    }
    press(&mut ui, "tab");
    let bar = ui.bounds_of("video-bar");
    // A key that is held steps on before the clip has followed.
    for (key, times, at) in [
        ("home", 1, 0.),
        ("right", 1, 100.),
        ("pageup", 1, 1_100.),
        ("right", 9, 2_000.),
        ("end", 1, 20_000.),
        ("pagedown", 1, 19_000.),
    ] {
        for _ in 0..times {
            press(&mut ui, key);
        }
        ui.poll(
            WAIT,
            key,
            |ui| {
                let mut there = None;
                ui.act(|w, _| {
                    there = w.find_all_by_role(gpui_kit::Role::Slider)[0].numeric_value();
                });
                there == Some(at)
            },
            Harness::labels_seen,
        );
    }
    ui.shot("sought");
    assert_eq!(ui.bounds_of("video-bar"), bar, "nothing scrolls");
    press(&mut ui, "tab");
    press(&mut ui, "enter");
    released(&mut ui);
    press(&mut ui, "space");
    wait_playback(&mut ui);

    // A click on Close leaves the message the keyboard.
    ui.act(|w, cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        w.focus(&view.read(cx).composer_focus_handle(cx), cx);
    });
    ui.click("video-close");
    released(&mut ui);
    assert!(panel_focus::composer_focused(&mut ui));
}

/// A clip opened low in the view comes into view with its bar, but not if the
/// user scrolls while it loads.
#[test]
fn a_video_comes_into_view_as_it_opens() {
    let _turn = turn();
    start_decoder();
    let dir = tempfile::tempdir().unwrap();
    let folder = rho_ui_core::platform::canonicalize(dir.path()).unwrap();
    std::fs::write(folder.join("bars.mp4"), BARS).unwrap();
    let lines = "A line.\n\n".repeat(60);
    let reply = format!("{lines}{REPLY}\n\n{lines}");
    let mut ui = replied("video-in-view", &folder, reply.trim_end());
    let end = ui.bounds_of("transcript").bottom();
    for scrolls in [false, true] {
        // Scrolling up, it comes in at the top.
        select_past_view::wheel_until(&mut ui, 50., |ui| {
            let mut play = None;
            ui.act(|w, _| play = w.try_find("video-play").map(|play| play.bounds().origin));
            play.filter(|play| play.y > end - px(150.))
        });
        ui.act(|w, cx| {
            w.click("video-play", cx);
            // At once: a short clip can load within a frame.
            if scrolls {
                select_past_view::turn_wheel(10., w, cx);
            }
        });
        wait_playback(&mut ui);
        if unavailable(&mut ui) {
            return;
        }
        ui.settle();
        ui.shot(if scrolls { "left" } else { "shown" });
        ui.act(|w, _| {
            let bar = w.find("video-bar");
            let whole = bar.visible() && bar.bounds().bottom() <= end;
            assert_eq!(whole, !scrolls, "{:?} in a view to {end:?}", bar.bounds());
            assert!(is_visible(w, "video-frame"));
        });
        // Out of view the button takes no click.
        select_past_view::wheel(&mut ui, -400.);
        ui.click("video-close");
        released(&mut ui);
    }
}
