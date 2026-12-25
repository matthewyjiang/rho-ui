//! Layout and scrolling on the Pull request surface (`right_panel/pull_request.rs`).

use gpui_kit::{point, test::ElementSnapshot, ScrollDelta};

use super::*;

/// At a larger UI scale, short column names still fit on one line just
/// like single letters. A wrap pushes what is under the table down.
#[test]
fn scaled_pull_request_table_headers_fit_on_one_line() {
    let pictures = serve_pictures();
    let under_top = |header: &str| {
        let under = "![Under](https://tracker.example/pixel.png)";
        let body = format!("{header}\n| --- | --- |\n| A | B |\n\n{under}");
        let (mut ui, key) = open_pr_surface_with("pull-request-table", None, |fake, session| {
            fake.open_pull_request_with_body(session, &pictures, &body);
        });
        scale_window(&mut ui, 110, (1600., 1200.));
        ui.cx.update(|cx| {
            let prs = ui.app.read(cx).pull_requests().read(cx);
            let id = PullRequestId::new("github.com", "acme", "widgets", 12);
            assert_eq!(prs.detail(&key.machine, &id).unwrap().body, body);
        });
        ui.wait_until("the link under it", |window, _, _| {
            is_visible(window, "picture-link")
        });
        ui.bounds_of("picture-link").top()
    };
    assert_eq!(under_top("| Before | After |"), under_top("| A | B |"));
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

/// A PR many screens long in both tabs.
fn open_long_pr(name: &'static str) -> (Harness, SessionKey) {
    let pictures = serve_pictures();
    open_pr_surface_with(name, None, |fake, session| {
        fake.open_long_pull_request(session, &pictures);
        fake.edit_pull_request_details(|detail| {
            let post = detail.posts[0].clone();
            detail.posts.extend((0..40).map(|n| {
                let mut post = post.clone();
                post.url = format!("{}-{n}", post.url);
                post
            }));
        });
    })
}

/// Each tab of a long PR scrolls under Kit's scrollbar, as the transcript
/// does. Once scrolled, a button takes it back to its top; with the keyboard
/// in the page, Home and End (and Ctrl+Home and Ctrl+End, except on macOS)
/// go to its top and its end, while in the comment box they stay the box's.
#[test]
fn a_long_pull_request_shows_a_scrollbar_and_jumps_to_its_top() {
    let (mut ui, _) = open_long_pr("pull-request-scroll");
    for (tab, first) in [
        ("Overview", "pull-request-check-0"),
        ("Conversation", "pull-request-thread-t1"),
    ] {
        show_pr_tab(&mut ui, tab);
        // The first row's place, as the page sits at its top.
        let place = |ui: &mut Harness| {
            ui.frame();
            ui.cx
                .update_window(ui.window, |_, window, _| {
                    window
                        .try_find(first)
                        .filter(ElementSnapshot::visible)
                        .map(|row| row.bounds().top())
                })
                .expect("window is open")
        };
        let top = place(&mut ui).expect("the first row shows at the top");
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.frame();
        ui.act(|window, _| assert!(!is_visible(window, "pull-request-to-top")));

        let down = ScrollDelta::Pixels(point(px(0.), px(-1200.)));
        ui.act(|window, cx| window.scroll("pull-request-body", down, cx));
        assert_eq!(place(&mut ui), None, "{tab}: the first row scrolled away");
        // The scrollbar and the button fade in, and the scrollbar stays for
        // two idle seconds.
        ui.cx.advance_clock(Duration::from_millis(500));
        ui.frame();
        ui.act(|window, _| assert!(is_visible(window, "pull-request-to-top")));
        ui.shot(tab);
        assert!(
            scrollbar_drawn(&mut ui),
            "{tab}: a scrollbar's thumb shows at the page's right edge"
        );

        ui.click("pull-request-to-top");
        assert_eq!(place(&mut ui), Some(top), "{tab}: back at the top");
        // The button fades out, then is gone.
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.frame();
        ui.act(|window, _| assert!(!is_visible(window, "pull-request-to-top")));

        // A click on it gives the page the keyboard.
        ui.act(|window, cx| {
            let page = window.find("pull-request-body").bounds();
            // Past the panel's edge, which resizes it.
            let at = point(page.left() + px(12.), page.top() + px(4.));
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        });
        let keys = [
            ("end", false),
            ("home", true),
            ("ctrl-end", false),
            ("ctrl-home", true),
        ];
        // The Ctrl ones aren't bound on macOS, as Kit's text fields don't
        // bind them.
        let bound = if cfg!(target_os = "macos") { 2 } else { 4 };
        for (key, at_top) in keys.into_iter().take(bound) {
            ui.act(|window, cx| window.press(key, cx));
            let shown = place(&mut ui);
            assert_eq!(shown == Some(top), at_top, "{tab}, {key}: at {shown:?}");
        }
        ui.act(|window, cx| window.press("end", cx));
    }

    // In the comment box, Home is the box's: the page stays at its end.
    ui.click("pull-request-comment-box");
    ui.act(|window, cx| {
        window.input("Thanks!", cx);
        window.press("home", cx);
        assert!(is_visible(window, "pull-request-comment-box"));
    });
}

/// Each tab stays where the user scrolled it: past the other tab, the list
/// and another tab of the panel, and while the daemon looks for the PR again.
#[test]
fn each_tab_of_a_pr_keeps_its_place() {
    let (mut ui, key) = open_long_pr("pull-request-places");
    let diagram = SharedString::from(format!(
        "diagram-{}",
        PULL_REQUEST_BODY.find("```mermaid").expect("a diagram")
    ));
    ui.wait_until("the diagram", |window, _, _| {
        is_visible(window, diagram.clone())
    });
    let scroll = |ui: &mut Harness, by: f32| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-by)));
        ui.act(|window, cx| window.scroll("pull-request-body", down, cx));
        ui.settle();
    };
    let top = |window: &Window, id: SharedString| Some(window.try_find(id)?.bounds().top());
    let keeps = |ui: &mut Harness, what: &str, id: SharedString, at: Option<Pixels>| {
        ui.wait_until(what, |window, _, _| top(window, id.clone()) == at);
    };
    let place = |ui: &mut Harness, id: SharedString| Some(ui.bounds_of(id).top());

    scroll(&mut ui, 150.);
    let overview = place(&mut ui, diagram.clone());
    show_pr_tab(&mut ui, "Conversation");
    let post = SharedString::from("pull-request-post-c1-2");
    scroll(&mut ui, 330.);
    let conversation = place(&mut ui, post.clone());

    show_pr_tab(&mut ui, "Overview");
    keeps(&mut ui, "Overview's place", diagram.clone(), overview);
    pr_under_way::back(&mut ui);
    ui.click("pr-github.com/acme/widgets#12");
    keeps(&mut ui, "its place after Back", diagram.clone(), overview);
    ui.toggle_panel_key();
    ui.toggle_panel_key();
    keeps(&mut ui, "its place once hidden", diagram.clone(), overview);

    let branch = ui.fake().pull_requests(&key.id).branch;
    ui.fake().edit_pull_requests(&key.id, |set| {
        set.branch.as_mut().unwrap().lookup = BranchLookup::Looking;
    });
    ui.wait_until("rediscovering the branch", |window, _, _| {
        !is_visible(window, "pull-request-title")
    });
    ui.fake()
        .edit_pull_requests(&key.id, |set| set.branch = branch);
    keeps(&mut ui, "its place found again", diagram, overview);
    show_pr_tab(&mut ui, "Conversation");
    keeps(&mut ui, "Conversation's place", post, conversation);
}

/// A link to a comment still being read doesn't take the user from where
/// they went since: the PR opened from the list, or by a link to all of it.
#[test]
fn opening_a_pr_again_forgets_the_comment_a_link_led_to() {
    let (mut ui, key) = open_long_pr("pull-request-link-left");
    let down = ScrollDelta::Pixels(point(px(0.), px(-150.)));
    ui.act(|window, cx| window.scroll("pull-request-body", down, cx));
    ui.settle();
    let part = SharedString::from(format!(
        "diagram-{}",
        PULL_REQUEST_BODY.find("```mermaid").expect("a diagram")
    ));
    ui.wait_until("the diagram", |window, _, _| {
        is_visible(window, part.clone())
    });
    let place = ui.bounds_of(part.clone()).top();

    for (late, from_the_list) in [("late-1", true), ("late-2", false)] {
        // Said since the PR was read, so its link has it read again.
        ui.fake().edit_pull_request_details(|detail| {
            let mut post = detail.posts[0].clone();
            post.url = post.url.replace("#c1", &format!("#{late}"));
            detail.posts.push(post);
        });
        ui.fake().hold(Answers::PullRequestShows);
        pr_tree::open_link(&mut ui, &format!("acme/widgets/pull/12#{late}"));
        ui.wait_for_daemon("the PR read again", |fake| {
            fake.waiting(Answers::PullRequestShows) > 0
        });
        if from_the_list {
            pr_under_way::back(&mut ui);
            ui.click("pr-github.com/acme/widgets#12");
        } else {
            pr_tree::open_link(&mut ui, "acme/widgets/pull/12");
        }
        ui.fake().release(Answers::PullRequestShows);
        let id = PullRequestId::new("github.com", "acme", "widgets", 12);
        ui.wait_until("the comment read", |_, cx, app| {
            let prs = app.pull_requests().read(cx);
            let detail = prs.detail(&key.machine, &id);
            detail.is_some_and(|detail| detail.posts.iter().any(|post| post.url.ends_with(late)))
        });
        ui.settle();
        ui.act(|window, _| {
            let at = window
                .try_find(part.clone())
                .map(|part| part.bounds().top());
            assert_eq!(at, Some(place), "{late}");
        });
    }
}

/// On a phone turned on its side with its keyboard up, the PR stays open, and
/// its page scrolls to the button that posts the comment. What the PR is
/// scrolls with it, and its tabs keep Home and End for themselves.
#[test]
fn a_comment_can_be_posted_above_a_sideways_phones_keyboard() {
    let (mut ui, _) = open_long_pr("pull-request-sideways");
    let _phone = crate::window_fit::on_phone::OnPhone::new();
    scale_window(&mut ui, 100, (375., 560.));
    // The window that became a phone's shut the panel.
    ui.toggle_panel_key();
    let to_the_end = |ui: &mut Harness| {
        ui.act(|window, cx| {
            let down = ScrollDelta::Pixels(point(px(0.), px(-20_000.)));
            window.scroll("pull-request-body", down, cx);
        });
        ui.settle();
    };
    show_pr_tab(&mut ui, "Conversation");
    to_the_end(&mut ui);
    ui.click("pull-request-comment-box");
    ui.act(|window, cx| window.input("Thanks!", cx));
    scale_window(&mut ui, 100, (667., 149.));
    to_the_end(&mut ui);
    ui.shot("comment");
    let page = ui.bounds_of("pull-request-body");
    let post = ui.bounds_of("pull-request-comment");
    assert!(
        post.top() >= page.top() && post.bottom() <= page.bottom() && page.bottom() <= px(149.),
        "{post:?} is in {page:?}"
    );

    // The keyboard down again, which leaves room for the tabs.
    scale_window(&mut ui, 100, (667., 375.));
    ui.act(|window, cx| {
        let up = ScrollDelta::Pixels(point(px(0.), px(20_000.)));
        window.scroll("pull-request-body", up, cx);
    });
    ui.settle();
    show_pr_tab(&mut ui, "Overview");
    ui.settle();
    let title = ui.bounds_of("pull-request-title");
    ui.act(|window, cx| window.press("end", cx));
    ui.settle();
    assert_eq!(ui.bounds_of("pull-request-title"), title, "End in the tabs");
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
