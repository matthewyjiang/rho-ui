//! GIFs that play (`decoded.rs`).

use gpui_kit::Point;

use super::*;
use Frame::{Blue, Red};

const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A GIF of a red frame with no delay, which shows for 100 ms, and a blue
/// one of 200 ms.
pub(super) fn red_then_blue() -> Vec<u8> {
    let picture = |color, delay| {
        let pixels = image::RgbaImage::from_pixel(320, 160, image::Rgba(color));
        let delay = image::Delay::from_numer_denom_ms(delay, 1);
        image::Frame::from_parts(pixels, 0, 0, delay)
    };
    let mut bytes = Vec::new();
    image::codecs::gif::GifEncoder::new(&mut bytes)
        .encode_frames([picture(RED, 0), picture(BLUE, 200)])
        .expect("encode a GIF");
    bytes
}

/// Lets `time` pass, with the display ready to draw every 10 ms.
fn pass(ui: &mut Harness, time: u64) {
    for _ in 0..time / 10 {
        ui.cx.advance_clock(Duration::from_millis(10));
        ui.cx.run_until_parked();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Frame {
    Red,
    Blue,
}

/// The frame of the GIF that shows at `at`.
pub(super) fn frame(ui: &mut Harness, at: Point<Pixels>) -> Frame {
    let scale = ui
        .cx
        .update_window(ui.window, |_, window, _| window.scale_factor())
        .expect("window is open");
    let shown = ui
        .cx
        .capture_screenshot(ui.window)
        .expect("the window renders offscreen");
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a point in the window is a small positive number"
    )]
    let device = |side: Pixels| (f32::from(side) * scale) as u32;
    let [red, _, blue, _] = shown.get_pixel(device(at.x), device(at.y)).0;
    assert_ne!(red, blue, "a frame of the GIF shows at {at:?}");
    if red > blue {
        Red
    } else {
        Blue
    }
}

/// Waits for the GIF at `at` to show `next`.
fn wait_for_frame(ui: &mut Harness, at: Point<Pixels>, next: Frame) {
    ui.poll(
        WAIT,
        "the GIF's next frame",
        |ui| {
            pass(ui, 10);
            frame(ui, at) == next
        },
        |_| format!("not {next:?}"),
    );
}

/// A GIF in a reply plays, each frame for its own delay, and one enlarged
/// does too. With reduced motion it goes back to its first frame, and
/// neither then, nor in a window that isn't active, nor just out of view,
/// nor behind another session does it ask to be drawn again.
#[test]
fn a_gif_plays_only_while_it_can_be_seen() {
    let (_dir, mut ui, [plot, _]) = reply_with_pictures("gif", red_then_blue());
    ui.wait_until("the GIF", |window, _, _| is_visible(window, "picture"));
    ui.poll(
        WAIT,
        "the GIF decoded",
        |ui| {
            ui.frame();
            ui.cx.update(crate::decoded::test::count) > 0
        },
        |_| "not decoded".to_owned(),
    );
    let in_reply = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                window.within(plot).find("picture").bounds().center()
            })
            .expect("window is open")
    };

    let asked = ui.cx.update(crate::decoded::test::count_redraws);
    let asked_in_a_second = |ui: &mut Harness| {
        // For what the change itself draws.
        pass(ui, 500);
        asked.set(0);
        pass(ui, 1000);
        asked.get()
    };
    let come_back = |ui: &mut Harness| {
        ui.click("session-local-new-1");
        ui.wait_until("the GIF again", |window, _, _| {
            is_visible(window, "picture")
        });
        pass(ui, 1000);
    };
    // Its view is a new one then, which is counted.
    ui.click("session-local-s1");
    come_back(&mut ui);
    let at = in_reply(&mut ui);

    assert_eq!(asked_in_a_second(&mut ui), 0, "the window isn't active");
    assert_eq!(frame(&mut ui, at), Red);

    ui.act(|window, _| window.activate_window());
    let frames: Vec<Frame> = (0..7)
        .map(|_| {
            pass(&mut ui, 50);
            frame(&mut ui, at)
        })
        .collect();
    assert_eq!(frames, [Red, Blue, Blue, Blue, Blue, Red, Red]);
    asked.set(0);
    pass(&mut ui, 3000);
    // Two in each 300 ms, but for those due as the caret blinks, which
    // take that draw.
    let asks = asked.get();
    assert!((15..=20).contains(&asks), "it asked {asks} times");

    wait_for_frame(&mut ui, at, Blue);
    shots(&mut ui, "second-frame");
    ui.cx.update(|cx| cx.set_reduce_motion(true));
    assert_eq!(asked_in_a_second(&mut ui), 0, "reduced motion");
    assert_eq!(frame(&mut ui, at), Red);
    ui.cx.update(|cx| cx.set_reduce_motion(false));
    assert!(asked_in_a_second(&mut ui) > 0);

    ui.click("session-local-s1");
    assert_eq!(asked_in_a_second(&mut ui), 0, "behind another session");
    come_back(&mut ui);
    assert!(asked_in_a_second(&mut ui) > 0);

    ui.blur();
    assert_eq!(asked_in_a_second(&mut ui), 0, "another window is active");
    ui.act(|window, _| window.activate_window());
    assert!(asked_in_a_second(&mut ui) > 0);

    ui.act(|window, cx| window.within(plot).click("picture", cx));
    ui.wait_until("the lightbox", |window, _, _| {
        is_visible(window, "lightbox-picture")
    });
    pass(&mut ui, 1000);
    let enlarged = ui.bounds_of("lightbox-picture").center();
    wait_for_frame(&mut ui, enlarged, Red);
    wait_for_frame(&mut ui, enlarged, Blue);
    shots(&mut ui, "enlarged");
    ui.act(|window, cx| window.press("escape", cx));
    pass(&mut ui, 1000);

    // Just above the view, where it is laid out still.
    let id = ui.session().id().clone();
    let lines = "A line.\n\n".repeat(13);
    ui.fake().deliver(&id, &lines);
    ui.wait_for_session("the lines", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(said)) if said.text() == lines)
    });
    pass(&mut ui, 1000);
    let above = in_reply(&mut ui).y;
    assert!(px(-400.) < above && above < px(-80.), "it is at {above:?}");
    assert_eq!(asked_in_a_second(&mut ui), 0, "scrolled out of view");
}
