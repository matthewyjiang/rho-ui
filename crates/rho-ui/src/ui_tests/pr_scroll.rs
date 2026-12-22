//! Layout and scrolling on the Pull request surface (`right_panel/pull_request.rs`).

use gpui_kit::{point, test::ElementSnapshot, ScrollDelta};

use super::*;

/// At a larger UI scale, short column names still fit on one line just
/// like single letters. A wrap pushes the first review thread down.
#[test]
fn scaled_pull_request_table_headers_fit_on_one_line() {
    let pictures = serve_pictures();
    let thread_top = |header: &str| {
        let body = format!("{header}\n| --- | --- |\n| A | B |");
        let (mut ui, key) = open_pr_surface_with("pull-request-table", None, |fake, session| {
            fake.open_pull_request_with_body(session, &pictures, &body);
        });
        scale_window(&mut ui, 110, (1600., 1200.));
        ui.cx.update(|cx| {
            let prs = ui.app.read(cx).pull_requests().read(cx);
            let id = PullRequestId::new("github.com", "acme", "widgets", 12);
            assert_eq!(prs.detail(&key.machine, &id).unwrap().body, body);
        });
        ui.bounds_of("pull-request-thread-0").top()
    };
    assert_eq!(thread_top("| Before | After |"), thread_top("| A | B |"));
}

/// An image in a table uses the same fetch as one outside it. The daemon
/// can refuse a neighbour without leaving an empty cell.
#[test]
fn pull_request_table_pictures_load_through_the_forge() {
    let pictures = picture::test::serve();
    let url = format!("{}/shot-1200x600.png", pictures.address);
    let body = format!(
        "| Before | After |\n| --- | --- |\n\
         | ![Before]({url}) | ![After](https://tracker.example/pixel.png) |\n\n\
         ![Again]({url})"
    );
    let (mut ui, _) = open_pr_surface_with("pull-request-table-images", None, |fake, session| {
        fake.open_pull_request_with_body(session, &pictures.address, &body);
    });
    let row = |alt: &str| SharedString::from(format!("image-{}-0", body.find(alt).unwrap()));
    let before = row("![Before]");
    ui.wait_until("the refusal after the shared screenshot", |window, _, _| {
        window.try_find("picture-link").is_some()
    });
    ui.act(|window, _| {
        let shot = window.within(before.clone()).find("picture").bounds();
        let refused = window.find("picture-failed").bounds();
        let copy = window.within(row("![Again]")).find("picture").bounds();
        assert!(
            shot.size.height > px(0.) && (shot.size.width - shot.size.height * 2.).abs() < px(2.)
        );
        assert!(shot.right() <= refused.left() && refused.bottom() <= copy.top());
        assert!(window.try_find("picture-retry").is_none());
    });
    assert_eq!(
        pictures
            .requests()
            .iter()
            .filter(|path| *path == "/shot-1200x600.png")
            .count(),
        1
    );
    ui.shot("table");
    ui.act(|window, cx| window.within(before.clone()).click("picture", cx));
    ui.wait_until("the table picture opens", |window, _, _| {
        is_visible(window, "lightbox-picture")
    });
}

/// A PR's `data:` images aren't drawn, wherever its text puts them: the
/// Markdown ones and those on their own say so, under a short name. Nor is
/// a WebP it links, whose card has its address.
#[test]
fn a_prs_data_images_and_webps_are_not_drawn() {
    let pictures = serve_pictures();
    let png = crate::attachments::png(640, 320, RED);
    let url = crate::ui_tests::data_url("png", &png);
    let body = format!(
        "![Alone]({url})\n\nIn ![Inline]({url}) a line\n\n<img alt=\"Tag\" src=\"{url}\">\n\n\
         <p>Within <img alt=\"Within\" src=\"{url}\"> HTML</p>\n\n\
         ![Linked]({pictures}/webp.png)\n"
    );
    let (mut ui, _) = open_pr_surface_with("pull-request-data-images", None, |fake, session| {
        fake.open_pull_request_with_body(session, &pictures, &body);
    });
    ui.wait_until("the four cards", |window, _, _| {
        window.find_all("picture-failed").len() == 4
    });
    ui.act(|window, _| {
        assert!(window.try_find("picture").is_none());
        assert_eq!(window.find_all("picture-link").len(), 1);
        // The one in a line is narrow, and about 200 px high as its font
        // has it. One named by its whole URL would be thousands.
        for card in window.find_all("picture-failed") {
            assert!(card.bounds().size.height < px(400.));
        }
    });
    let holds = |cx: &mut App| crate::decoded::test::holds(&png, cx);
    assert!(!ui.cx.update(holds));
    ui.shot("cards");
}

/// A long PR scrolls under Kit's scrollbar, as the transcript does. Once
/// scrolled, a button takes it back to its top; with the keyboard in the
/// page, Home and End (and Ctrl+Home and Ctrl+End, except on macOS) go to
/// its top and its end, while in the comment box they stay the box's.
#[test]
fn a_long_pull_request_shows_a_scrollbar_and_jumps_to_its_top() {
    let pictures = serve_pictures();
    let (mut ui, _) = open_pr_surface_with("pull-request-scroll", None, |fake, session| {
        fake.open_long_pull_request(session, &pictures);
    });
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
    let page = ui.bounds_of("pull-request-body");
    let (left, right) = (f64::from(page.left()), f64::from(page.right()));
    let rows = f64::from(page.top())..f64::from(page.bottom());
    !ui.drawn_rows(left + 1., right - 8.0..right, rows)
        .is_empty()
}

/// Dragging the divider grows just the screenshot, not its small neighbour.
#[test]
fn pull_request_comparison_fills_the_resized_cells() {
    let pictures = picture::test::serve();
    let body = format!(
        "| Screen | Icon |\n| --- | --- |\n\
         | ![Screen]({0}/shot-1600x900.png) | ![Icon]({0}/icon-20x20.png) |",
        pictures.address
    );
    let (mut ui, key) = open_pr_surface_with("pr-comparison", None, |fake, session| {
        fake.open_pull_request_with_body(session, &pictures.address, &body);
    });
    scale_window(&mut ui, 110, (1600., 1200.));
    let row = |alt: &str| SharedString::from(format!("image-{}-0", body.find(alt).unwrap()));
    let screen = row("![Screen]");
    let icon = row("![Icon]");
    ui.wait_until("both pictures loaded", |w, _, _| {
        w.find_all("picture").len() == 2
    });
    for (left, step) in [(1210., "narrow"), (850., "wide")] {
        let edge = ui.bounds_of("right-panel");
        let from = point(edge.left() + px(2.), edge.center().y);
        ui.act(|w, cx| w.drag(from, point(px(left), from.y), cx));
        ui.settle();
        assert_eq!(ui.bounds_of("right-panel").left(), px(left));
        ui.act(|w, _| {
            let shot = w.within(screen.clone()).find("picture").bounds();
            let mark = w.within(icon.clone()).find("picture").bounds();
            let content = w.find("pull-request-title").bounds();
            // Subtract the frame, divider and two px_3 insets. Each edge
            // can round independently to a device pixel.
            let usable = (content.size.width - px(3.)) / 2. - w.rem_size() * 1.5;
            assert!((shot.size.width - usable).abs() < px(2.));
            assert!((shot.size.height - shot.size.width * (9. / 16.)).abs() < px(1.));
            assert_eq!(mark.size, gpui_kit::size(px(20.), px(20.)));
        });
        ui.shot(step);
    }
    ui.cx.update(|cx| {
        let prs = ui.app.read(cx).pull_requests().read(cx);
        let id = PullRequestId::new("github.com", "acme", "widgets", 12);
        assert_eq!(prs.detail(&key.machine, &id).unwrap().body, body);
    });
}
