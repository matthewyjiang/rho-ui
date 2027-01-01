//! A surface's images from files, on a paired machine, whose bridge counts
//! what is read there.

use std::path::PathBuf;

use rho_ui_core::{fake_bridge::FakeBridge, fake_daemon::StreamPart, surface::Target};
use serde_json::{json, Value};

use super::surfaces::{BASIC_CATALOG, RHO_CATALOG};
use super::*;
use crate::attachments::png;
use crate::surface_view::{element_id, Part};

const READ: &str = "rho/fs/read";

/// A session on a paired machine, with a turn under way.
struct Board {
    ui: Harness,
    remote: FakeDaemon,
    bridge: FakeBridge,
    session: SessionId,
    /// The session's folder.
    folder: PathBuf,
    _dir: tempfile::TempDir,
}

impl Board {
    fn open(name: &'static str) -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let folder = rho_ui_core::platform::canonicalize(dir.path()).expect("it resolves");
        let local = FakeDaemon::start(Script::default());
        let remote = FakeDaemon::start(Script::default());
        keep(&local, &[]);
        keep(&remote, &[]);
        remote.save_session("board", &folder, "Board");
        let token = "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let bridge = FakeBridge::set_up(&remote, token);
        let id = MachineId::remote("studio");
        let keys = Keychain::memory();
        keys.keep_token(&id.token_account(&bridge.address()), token)
            .expect("it is kept");
        let mut settings = Settings::default();
        settings.machines = vec![RemoteMachine::bridge(id, bridge.address(), Vec::new())];
        let mut ui = Harness::open_with(
            name,
            local.target(),
            Some(local),
            Machines {
                settings,
                keychain: TestKeychain(keys),
                ..Machines::default()
            },
        );
        ui.click("session-studio-board");
        ui.wait_for_session("the saved conversation", |session| {
            !session.is_replaying() && !session.entries().is_empty()
        });
        ui.send("stream");
        ui.wait_for_session("the streaming turn", |session| session.state().is_busy());
        Self {
            session: SessionId::from("board"),
            ui,
            remote,
            bridge,
            folder,
            _dir: dir,
        }
    }

    /// Shows the surface "board" with `components`, by `call`.
    fn show(&self, call: &str, components: &Value) {
        self.call(
            call,
            "createSurface",
            &json!({"surfaceId": "board",
            "catalogId": BASIC_CATALOG, "components": components}),
        );
    }

    /// Shows the surface "board" again, with `components` changed.
    fn update(&self, call: &str, components: &Value) {
        let changed = json!({"surfaceId": "board", "components": components});
        self.call(call, "updateComponents", &changed);
    }

    fn call(&self, call: &str, kind: &str, message: &Value) {
        let messages = [json!({"version": "1.0", kind: message})];
        self.stream(StreamPart::Surface(call, "board", &messages));
    }

    fn stream(&self, part: StreamPart<'_>) {
        self.remote.stream(&self.session, part);
    }

    fn reads(&self) -> usize {
        self.bridge.asked(READ)
    }
}

fn control(component: &str) -> SharedString {
    element_id("board", Part::Control(&Target::new(component)))
}

/// Whether image `component` shows `part`, one of what a picture draws.
fn shows(window: &Window, component: &str, part: &'static str) -> bool {
    let image = ElementId::from(control(component));
    let mut found = window.find_all(part).into_iter();
    found.any(|element| element.path().contains(&image))
}

/// A board reads the picture of the item the reader opens, not all 30, and
/// again once a call shows the board anew, as the file may have changed. A
/// picture on the web stays a link, though it is in sight.
#[test]
fn a_board_reads_the_picture_that_is_opened() {
    let mut board = Board::open("surface-pictures-board");
    let mut components = vec![
        json!({"id": "web", "component": "Image", "url": "https://example.com/web.png"}),
        json!({"id": "root", "component": "Column", "children":
            std::iter::once("web".to_owned())
                .chain((0..30).map(|n| format!("item{n}")))
                .collect::<Vec<_>>()}),
    ];
    for n in 0..30 {
        std::fs::write(board.folder.join(format!("{n}.png")), png(64, 32 + n, RED))
            .expect("write the picture");
        components.extend([
            json!({"id": format!("item{n}"), "component": "Collapsible",
                "@catalogId": RHO_CATALOG, "title": format!("Item {n}"),
                "content": format!("shot{n}")}),
            json!({"id": format!("shot{n}"), "component": "Image",
                "url": format!("{n}.png"), "variant": "largeFeature"}),
        ]);
    }
    let components = Value::from(components);
    board.show("ask", &components);
    board.ui.wait_until("the board", |window, _, _| {
        is_visible(window, control("item29"))
    });
    board.ui.settle();
    assert_eq!(board.reads(), 0, "nothing is open");
    board.ui.act(|window, _| {
        assert!(!shows(window, "web", "picture-failed"), "it's a link");
    });

    board
        .ui
        .act(|window, cx| window.click(control("item29"), cx));
    board.ui.wait_until("its picture", |window, _, _| {
        shows(window, "shot29", "picture")
    });
    board.ui.settle();
    assert_eq!(board.reads(), 1, "only the open one's");

    let blue = png(64, 32, BLUE);
    std::fs::write(board.folder.join("29.png"), &blue).expect("write it again");
    board.update("again", &components);
    board.ui.poll(
        WAIT,
        "the new picture",
        |ui| {
            ui.frame();
            ui.cx.update(|cx| crate::decoded::test::holds(&blue, cx))
        },
        Harness::labels_seen,
    );
    assert_eq!(board.reads(), 2);
}

/// An image keeps its height whether its file isn't there, is or is being
/// read, or what the reader looks at moves. A file the turn wrote shows once
/// the turn ends, and opens in the lightbox with the keyboard.
#[test]
fn an_image_keeps_its_height_whatever_comes_of_its_file() {
    let mut board = Board::open("surface-pictures-states");
    let components = json!([
        {"id": "root", "component": "Image", "url": "shot.png", "variant": "largeFeature"}
    ]);
    board.show("ask", &components);
    board.ui.wait_until("that it isn't there", |window, _, _| {
        shows(window, "root", "picture-failed")
    });
    let missing = board.ui.bounds_of(control("root")).size;

    std::fs::write(board.folder.join("shot.png"), png(800, 100, RED)).expect("write the picture");
    board.stream(StreamPart::Done("Done."));
    board.ui.wait_until("the picture", |window, _, _| {
        shows(window, "root", "picture")
    });
    assert_eq!(board.ui.bounds_of(control("root")).size, missing);
    board.ui.act(|window, cx| {
        for _ in 0..200 {
            if window.within(control("root")).find("picture").focused() == Some(true) {
                return window.press("enter", cx);
            }
            window.press("tab", cx);
        }
        panic!("Tab never reaches the picture");
    });
    board.ui.wait_until("the lightbox", |window, _, _| {
        is_visible(window, "lightbox-picture")
    });
    board.ui.act(|window, cx| window.press("escape", cx));
    board.ui.cx.advance_clock(Duration::from_secs(1));

    board.ui.send("stream");
    board
        .ui
        .wait_for_session("the next turn", |session| session.state().is_busy());
    board.bridge.swallow(READ);
    board.update("again", &components);
    board.ui.wait_until("it is read again", |window, _, _| {
        shows(window, "root", "picture-loading")
    });
    assert_eq!(board.ui.bounds_of(control("root")).size, missing);
}

/// A file written while the answer that it isn't there is on its way shows
/// too once the turn has ended, though the answer comes only then.
#[test]
fn a_late_answer_does_not_hide_a_file_written_since() {
    let mut board = Board::open("surface-pictures-late");
    board.remote.hold(Answers::FileReads);
    board.show(
        "ask",
        &json!([{"id": "root", "component": "Image", "url": "shot.png"}]),
    );
    let remote = &board.remote;
    board.ui.wait_until("the read", |_, _, _| {
        remote.waiting(Answers::FileReads) == 1
    });
    std::fs::write(board.folder.join("shot.png"), png(64, 32, RED)).expect("write the picture");
    board.stream(StreamPart::Done("Done."));
    board
        .ui
        .wait_for_session("the turn's end", |session| !session.state().is_busy());
    board.ui.settle();
    board.remote.release(Answers::FileReads);
    board.ui.wait_until("the picture", |window, _, _| {
        shows(window, "root", "picture")
    });
}

/// On a phone, an image in a centered column shrinks to it, with no gap
/// below, as in a column that stretches what it holds. Its picture stands
/// in the middle, and only a click on it enlarges it, even as it moves.
#[test]
fn an_image_stays_within_a_centered_column() {
    let mut board = Board::open("surface-pictures-centered");
    scale_window(&mut board.ui, 100, (390., 844.));
    std::fs::write(board.folder.join("tall.png"), png(100, 400, RED)).expect("write the picture");
    let image = |id: &str| {
        json!({"id": id, "component": "Image", "url": "tall.png",
            "variant": "header"})
    };
    let column = |id: &str, align: &str, children: [&str; 2]| json!({"id": id, "component": "Column", "align": align, "children": children});
    board.show(
        "ask",
        &json!([
            {"id": "root", "component": "Column", "children": ["stretched", "centered"]},
            column("stretched", "stretch", ["left", "left_below"]),
            column("centered", "center", ["middle", "middle_below"]),
            image("left"), image("left_below"), image("middle"), image("middle_below"),
        ]),
    );
    let images = ["left", "left_below", "middle", "middle_below"];
    board.ui.wait_until("the pictures", |window, _, _| {
        images.iter().all(|image| shows(window, image, "picture"))
    });
    board.ui.halfway();
    let [left, left_below, middle, middle_below] =
        images.map(|image| board.ui.bounds_of(control(image)));
    assert!(left.size.width < px(390.), "it shrinks: {left:?}");
    assert_eq!((middle.left(), middle.size), (left.left(), left.size));
    assert_eq!(
        middle_below.top() - middle.bottom(),
        left_below.top() - left.bottom()
    );
    board.ui.act(|window, _| {
        let mut picture = |image| window.within(control(image)).find("picture").bounds();
        assert_eq!(picture("left").left(), left.left());
        let off = picture("middle").center().x - middle.center().x;
        assert!(off.abs() < px(1.), "off the middle by {off:?}");
    });

    let beside = middle.center() - gpui_kit::point(middle.size.width / 4., px(0.));
    ask_first::click_at(&mut board.ui, beside);
    board.ui.frame();
    board.ui.act(|window, _| {
        assert!(!is_visible(window, "lightbox-picture"), "beside it");
    });
    ask_first::click_at(&mut board.ui, middle.center());
    board.ui.wait_until("the lightbox", |window, _, _| {
        is_visible(window, "lightbox-picture")
    });
}

/// An animated image fills its box with `cover`, as a still one does.
#[test]
fn an_animated_image_covers_its_box() {
    let mut board = Board::open("surface-pictures-gif");
    std::fs::write(board.folder.join("plot.gif"), gif::red_then_blue()).expect("write the GIF");
    board.show(
        "ask",
        &json!([{"id": "root", "component": "Image", "url": "plot.gif",
            "variant": "header", "fit": "cover"}]),
    );
    board.ui.poll(
        WAIT,
        "the GIF",
        |ui| {
            ui.frame();
            ui.cx.update(crate::decoded::test::count) > 0
        },
        Harness::labels_seen,
    );
    board.ui.settle();
    let shown = board.ui.bounds_of(control("root"));
    let left = gpui_kit::point(shown.left() + px(10.), shown.center().y);
    assert_eq!(gif::frame(&mut board.ui, left), gif::Frame::Red);
}

/// A picture whose address the reader changes is forgotten, without another
/// call, and read again if they change it back.
#[test]
fn a_picture_the_reader_leaves_is_forgotten() {
    let mut board = Board::open("surface-pictures-bound");
    std::fs::write(board.folder.join("a.png"), png(64, 32, RED)).expect("write the picture");
    board.show(
        "ask",
        &json!([
            {"id": "root", "component": "Column", "children": ["name", "shot"]},
            {"id": "name", "component": "TextField", "label": "File", "value": {"@path": "/file"}},
            {"id": "shot", "component": "Image", "url": {"@path": "/file"},
                "variant": "largeFeature"},
        ]),
    );
    board.ui.wait_until("the field", |window, _, _| {
        is_visible(window, control("name"))
    });
    board.ui.act(|window, cx| {
        window.click(control("name"), cx);
        window.input("a.png", cx);
    });
    board.ui.wait_until("its picture", |window, _, _| {
        shows(window, "shot", "picture")
    });
    let read = board.reads();
    board.ui.act(|window, cx| window.input("x", cx));
    board
        .ui
        .wait_until("that a.pngx isn't there", |window, _, _| {
            shows(window, "shot", "picture-failed")
        });
    board.ui.act(|window, cx| window.press("backspace", cx));
    board.ui.wait_until("the picture again", |window, _, _| {
        shows(window, "shot", "picture")
    });
    // What isn't there is asked for too.
    assert_eq!(board.reads() - read, 2);
}
