//! Scrolling the Pull request surface (`right_panel/pull_request.rs`).

use gpui_kit::{point, test::ElementSnapshot, ScrollDelta};

use super::*;

/// A long PR scrolls under Kit's scrollbar, as the transcript does. Once
/// scrolled, a button takes it back to its top; with the keyboard in the
/// page, Home and End (and Ctrl+Home and Ctrl+End, except on macOS) go to
/// its top and its end, while in the comment box they stay the box's.
#[test]
fn a_long_pull_request_shows_a_scrollbar_and_jumps_to_its_top() {
    let pictures = serve_pictures();
    let (mut ui, _) = open_pr_surface_with(
        "pull-request-scroll",
        Settings::default(),
        |fake, session| fake.open_long_pull_request(session, &pictures),
    );
    // The title's place, as the page sits at its top.
    let title = |ui: &mut Harness| {
        ui.frame();
        ui.cx
            .update_window(ui.window, |_, window, _| {
                window
                    .try_find("pull-request-title")
                    .filter(ElementSnapshot::visible)
                    .map(|title| title.bounds().top())
            })
            .expect("window is open")
    };
    let top = title(&mut ui).expect("the title shows at the top");
    ui.act(|window, _| assert!(!is_visible(window, "pull-request-to-top")));
    ui.shot("top");

    let down = ScrollDelta::Pixels(point(px(0.), px(-1200.)));
    ui.act(|window, cx| window.scroll("pull-request-body", down, cx));
    assert_eq!(title(&mut ui), None, "the title scrolled away");
    // The scrollbar and the button fade in, and the scrollbar stays for
    // two idle seconds.
    ui.cx.advance_clock(Duration::from_millis(500));
    ui.frame();
    ui.act(|window, _| assert!(is_visible(window, "pull-request-to-top")));
    ui.shot("scrolled");
    assert!(
        scrollbar_drawn(&mut ui),
        "a scrollbar's thumb shows at the page's right edge"
    );

    ui.click("pull-request-to-top");
    assert_eq!(title(&mut ui), Some(top), "back at the top");
    // The button fades out, then is gone.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
    ui.act(|window, _| assert!(!is_visible(window, "pull-request-to-top")));

    // A click on its text gives the page the keyboard.
    ui.act(|window, cx| window.click("pull-request-title", cx));
    let keys = [
        ("end", false),
        ("home", true),
        ("ctrl-end", false),
        ("ctrl-home", true),
    ];
    // The Ctrl ones aren't bound on macOS, as Kit's text fields don't bind them.
    let bound = if cfg!(target_os = "macos") { 2 } else { 4 };
    for (key, at_top) in keys.into_iter().take(bound) {
        ui.act(|window, cx| window.press(key, cx));
        let shown = title(&mut ui);
        assert_eq!(shown == Some(top), at_top, "{key}: the title at {shown:?}");
        if !at_top {
            ui.act(|window, _| {
                assert!(is_visible(window, "pull-request-comment-box"), "{key}");
            });
        }
    }

    // In the comment box, Home is the box's: the page stays at its end.
    ui.act(|window, cx| window.press("end", cx));
    ui.click("pull-request-comment-box");
    ui.act(|window, cx| {
        window.input("Thanks!", cx);
        window.press("home", cx);
    });
    assert_eq!(title(&mut ui), None, "the page stayed at its end");
}

/// Whether a scrollbar is drawn over the Pull request page: on some rows,
/// its right padding, one flat color without it, is unlike its left
/// padding. The scrollbar, wherever Kit draws it, is within the padding's
/// rightmost half: the page's padding is 1 rem, Kit's track 16 px, and the
/// other half takes a hovered row's fill.
fn scrollbar_drawn(ui: &mut Harness) -> bool {
    ui.frame();
    let (page, scale) = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            let page = window.find("pull-request-body").bounds();
            (page, f64::from(window.scale_factor()))
        })
        .expect("window is open");
    let image = ui
        .cx
        .capture_screenshot(ui.window)
        .expect("the window renders offscreen");
    let logical = |device: u32| f64::from(device) / scale;
    let (left, right) = (f64::from(page.left()), f64::from(page.right()));
    let blank = (0..image.width())
        .find(|&x| logical(x) >= left + 1.)
        .expect("the page is in the window");
    let strip = right - 8.0..right;
    let columns: Vec<u32> = (0..image.width())
        .filter(|&x| strip.contains(&logical(x)))
        .collect();
    let rows = f64::from(page.top())..f64::from(page.bottom());
    (0..image.height())
        .filter(|&y| rows.contains(&logical(y)))
        .any(|y| {
            let blank = image.get_pixel(blank, y).0;
            columns.iter().any(|&x| image.get_pixel(x, y).0 != blank)
        })
}
