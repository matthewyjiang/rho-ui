//! The Shared tab: what was sent in a chat.

use gpui_kit::{test::TestWindowExt as _, SharedString};
use rho_ui_core::{
    fake_daemon::{Answers, Delivered, FakeDaemon, HistoryPages, Script},
    SessionId,
};

use crate::right_panel::PanelLayout;

use super::{
    bot::{open_chat_from, open_page},
    click_menu_item, is_usable, is_visible, keep, scale_window, shots, turn_rail, video, Harness,
    Projects, WAIT,
};

const BLUE: [u8; 4] = [59, 130, 246, 255];
const GREEN: [u8; 4] = [34, 197, 94, 255];

fn wait_for_names(ui: &mut Harness, what: &str, want: &[&str]) {
    ui.wait_until(what, |_, cx, app| {
        app.shared_names(cx).is_some_and(|names| names == want)
    });
}

const NAMES: [&str; 7] = [
    "Dragged row, before",
    "Dragged row, after",
    "move-rows.mp4",
    "memory-before-after.md",
    "Guard rules, three layouts",
    "a.dev/board/side-by-side-with-a-long-address",
    "acme/widgets#1268",
];

/// A bot's chat with the tab open, in which [`NAMES`] were shared, and the
/// folder its pictures are in.
fn open_shared(name: &'static str) -> (tempfile::TempDir, Harness) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = rho_ui_core::platform::canonicalize(dir.path()).expect("it resolves");
    std::fs::create_dir(home.join("bot")).expect("make the bot's folder");
    for (name, width, height, color) in [
        ("before.png", 640, 360, BLUE),
        ("after.png", 480, 800, GREEN),
    ] {
        let bytes = crate::attachments::png(width, height, color);
        std::fs::write(home.join("bot").join(name), bytes).expect("write the picture");
    }
    std::fs::create_dir(home.join("bot/clips")).expect("make the clips' folder");
    std::fs::write(home.join("bot/clips/move-rows.mp4"), video::BARS).expect("write the clip");
    let ui = open_page(name);
    ui.fake().set_rho_home(&home);
    let (mut ui, id) = open_chat_from(ui);
    ui.toggle_pane("toggle-right-panel");
    ui.wait_until("the tab", |window, _, _| {
        is_usable(window, "panel-tab-shared")
    });
    ui.click("panel-tab-shared");
    ui.wait_until("none yet", |window, _, _| {
        is_visible(window, "shared-empty")
    });
    ui.settle();
    shots(&mut ui, "empty");
    ui.fake().deliver_messages(
        &id,
        &[
            Delivered::Prompt("Like https://a.dev/board/side-by-side-with-a-long-address?"),
            Delivered::Post(
                "",
                "Up on the tailnet: [Guard rules, three layouts](http://100.75.19.168:8790/guard). \
                 The code is in [#1268](https://github.com/acme/widgets/pull/1268), checks are green.\n\n\
                 ![Dragged row, before](before.png)\n\n![Dragged row, after](after.png)\n\n\
                 ```video\nclips/move-rows.mp4\n```",
                Ok(()),
            ),
            Delivered::Post(
                "",
                "The numbers are in [memory-before-after.md](notes/memory-before-after.md).",
                Ok(()),
            ),
            Delivered::Post("", "Lost: [this](https://a.dev/lost).", Err("No room.")),
        ],
        "My note: [a draft](https://a.dev/draft).",
    );
    wait_for_names(&mut ui, "what was shared", &NAMES);
    ui.settle();
    (dir, ui)
}

/// A bot's chat lists what its person wrote and was sent, and nothing of its
/// own notes nor what it couldn't send: a list with those would bury what was
/// sent. The filters narrow it.
#[test]
fn a_bots_chat_lists_what_was_shared() {
    let (_dir, mut ui) = open_shared("shared-tab");
    let [before, after] = ["before", "after"].map(|name| {
        let id = SharedString::from(format!("shared-picture-{name}.png"));
        ui.bounds_of(id)
    });
    assert_eq!(before.top(), after.top(), "pictures stand side by side");
    shots(&mut ui, "all");
    for (percent, size, step) in [
        (150, (1500., 1000.), "large"),
        (100, (1000., 800.), "window"),
    ] {
        scale_window(&mut ui, percent, size);
        shots(&mut ui, step);
    }

    ui.click("shared-kind-media");
    wait_for_names(&mut ui, "the media", &NAMES[..3]);
    ui.settle();
    shots(&mut ui, "media");
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("dragged after", cx));
    wait_for_names(&mut ui, "the match", &NAMES[1..2]);
    ui.act(|window, cx| window.press("escape", cx));
    wait_for_names(&mut ui, "the media again", &NAMES[..3]);
}

/// The keyboard walks the pictures as they stand, opens one over the window,
/// and opens a link's menu, which is the chat's.
#[test]
fn the_keyboard_opens_what_was_shared() {
    let (_dir, mut ui) = open_shared("shared-tab-keys");
    ui.click("shared-filter");
    for key in ["tab", "tab", "right"] {
        ui.act(|window, cx| window.press(key, cx));
        ui.settle();
    }
    shots(&mut ui, "picture");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the picture, large", |window, _, _| {
        is_visible(window, "lightbox-picture")
    });
    let picture = ui.bounds_of("lightbox-picture").size;
    assert!(
        picture.height > picture.width,
        "the second, which is upright"
    );
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the list again", |window, _, _| {
        !is_visible(window, "lightbox-picture")
    });
    for key in ["down", "down", "shift-f10"] {
        ui.act(|window, cx| window.press(key, cx));
        ui.settle();
    }
    shots(&mut ui, "menu");
    click_menu_item(&mut ui, "Copy link");
    let copied = ui.cx.update(|cx| cx.read_from_clipboard());
    assert_eq!(
        copied.and_then(|item| item.text()).as_deref(),
        Some("http://100.75.19.168:8790/guard")
    );
}

/// A video shows its first picture, and plays over the window, also while it
/// plays in its message: there is one player, which the message gives up.
#[test]
fn a_shared_video_plays_over_the_window() {
    let _turn = video::turn();
    video::start_decoder();
    let (_dir, mut ui) = open_shared("shared-tab-video");
    ui.click("video-play");
    video::wait_playback(&mut ui);
    if video::unavailable(&mut ui) {
        return;
    }
    ui.wait_until("its first picture", |window, _, _| {
        is_visible(window, "shared-plays")
    });
    ui.settle();
    ui.click("shared-video-clips/move-rows.mp4");
    ui.wait_until("the video, large", |window, _, _| {
        is_visible(window, "video-window")
            && is_visible(window, "video-frame")
            && !is_visible(window, "video-close")
    });
    video::pause_or_end(&mut ui);
    ui.settle();
    shots(&mut ui, "open");
    // Another right after it waits for the player.
    ui.act(|window, cx| window.press("escape", cx));
    ui.click("shared-video-clips/move-rows.mp4");
    ui.wait_until("the video again", |window, _, _| {
        is_visible(window, "video-window") && is_visible(window, "video-frame")
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.poll(
        WAIT,
        "the player free, once the dialog has faded",
        |ui| {
            ui.settle();
            let mut is_open = true;
            ui.act(|window, _| is_open = is_visible(window, "video-window"));
            !is_open && rho_ui_media::reserve().is_ok()
        },
        Harness::labels_seen,
    );
}

/// A long chat opens at its newest part: the tab reads on by itself to what
/// was shared before, says when it can't, and then shows what comes at once.
#[test]
fn the_tab_reads_a_long_chat_to_its_start() {
    let daemon = FakeDaemon::start(Script::default());
    let id = SessionId::from("s1");
    keep(&daemon, &["s1"]);
    daemon.deliver_messages(
        &id,
        &[Delivered::Prompt("Where is it?")],
        "In the [old guide](https://a.dev/old).",
    );
    let long = "A long answer that says nothing much. ".repeat(200);
    for _ in 0..30 {
        daemon.deliver_messages(&id, &[Delivered::Prompt("And?")], &long);
    }
    daemon.hold(Answers::HistoryPages);
    let mut ui = Harness::open(
        "shared-tab-long",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.wait_until("the session", |window, _, _| {
        is_usable(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its newest part", |session| {
        !session.is_replaying() && session.earlier().is_some()
    });
    ui.toggle_pane("toggle-right-panel");
    ui.click("open-surface-shared");
    ui.wait_for_daemon("a page", |fake| fake.waiting(Answers::HistoryPages) >= 1);
    ui.fake().history_pages(HistoryPages::Refused);
    ui.fake().release(Answers::HistoryPages);
    ui.wait_until("Retry", |window, _, _| is_usable(window, "shared-retry"));
    shots(&mut ui, "failed");
    ui.fake().history_pages(HistoryPages::Served);
    ui.click("shared-retry");
    wait_for_names(&mut ui, "the oldest link", &["old guide"]);
    let loaded = ui.session().entries().len();
    assert!(loaded < 62, "the chat itself stays as it was: {loaded}");

    ui.fake().deliver_messages(
        &id,
        &[Delivered::Prompt("And the new one?")],
        "[New guide](https://a.dev/new)",
    );
    wait_for_names(&mut ui, "the new link", &["New guide", "old guide"]);
    shows_in_chat(&mut ui);
}

/// The oldest link's message comes with its pages, which a second click
/// calls off, as Escape in the tab does.
fn shows_in_chat(ui: &mut Harness) {
    const SHOW: &str = "shared-page-https://a.dev/old-show";
    let on_its_way = |ui: &mut Harness| ui.on_transcript(crate::transcript::Transcript::seeks);
    ui.fake().hold(Answers::HistoryPages);
    ui.click(SHOW);
    assert!(on_its_way(ui));
    ui.settle();
    shots(ui, "on-its-way");
    ui.click(SHOW);
    assert!(!on_its_way(ui), "a second click stops it");
    ui.click(SHOW);
    ui.act(|window, cx| window.press("escape", cx));
    assert!(!on_its_way(ui), "Escape stops it");

    // In a narrow window the panel lies over the chat. It stays for another
    // tab picked meanwhile, and else gives way to the chat.
    scale_window(ui, 100, (390., 800.));
    ui.toggle_pane("toggle-right-panel");
    let is_over = |ui: &mut Harness| {
        let mut is_over = false;
        ui.act(|_, cx| is_over = PanelLayout::is_over(cx));
        is_over
    };
    assert!(is_over(ui));
    ui.click(SHOW);
    ui.click("panel-surfaces");
    click_menu_item(ui, "Changes");
    ui.fake().release(Answers::HistoryPages);
    ui.wait_for_session("its start", |session| session.entries().len() > 62);
    ui.settle();
    assert!(!on_its_way(ui) && is_over(ui), "Changes stays");
    ui.click("panel-tab-shared");
    ui.settle();
    shots(ui, "over-chat");
    ui.click(SHOW);
    assert!(!is_over(ui), "the chat is in sight");
    ui.settle();
    shots(ui, "in-chat-phone");

    scale_window(ui, 100, (1200., 800.));
    ui.settle();
    ui.click(SHOW);
    ui.settle();
    ui.wait_until("the message", |window, _, _| {
        is_visible(window, "message-highlight")
    });
    shots(ui, "in-chat");
    turn_rail::wheel(ui, -300.);
    ui.act(|window, _| assert!(!is_visible(window, "message-highlight")));
}
