use super::*;

const WIDGET: &str = "pr-github.com/acme/widgets#12";
const OTHER: &str = "pr-github.com/acme/tools#12";

/// Drags the right panel's left edge to `to`, in px from the window's left.
pub(super) fn resize(ui: &mut Harness, to: f32) {
    ui.act(|window, cx| {
        let panel = window.find("right-panel").bounds();
        let from = gpui_kit::point(panel.left() + px(2.), panel.center().y);
        window.drag(from, gpui_kit::point(px(to), from.y), cx);
    });
    ui.frame();
}

/// An overview update must not open a detail. The same number in another
/// repository must survive both filters and open exactly that PR, and Back
/// keeps them.
#[test]
fn linked_prs_open_by_identity_and_back_keeps_the_search() {
    let (mut ui, key) = open_pr_session("pr-overview", None, |_, _| {});
    ui.toggle_panel_key();
    #[cfg(target_os = "macos")]
    ui.act(|window, cx| window.press("cmd-t", cx));
    #[cfg(not(target_os = "macos"))]
    ui.act(|window, cx| window.press("ctrl-shift-t", cx));
    ui.shot("chooser");
    resize(&mut ui, 2000.);
    ui.shot("chooser-narrow");
    ui.click("open-surface-pull-request");
    ui.wait_for_label("pr-empty", "No linked pull requests");
    ui.shot("empty");
    ui.click("pull-request-link-here");
    ui.wait_until("manual link", |window, _, _| {
        is_visible(window, "pull-request-link-input")
    });
    ui.click("pull-request-link-cancel");
    let id = add_links(&ui, &key);
    ui.wait_until("both repositories", |window, _, _| {
        is_visible(window, OTHER) && is_visible(window, WIDGET)
    });
    ui.shot("list-narrow");
    ui.act(|window, _| assert!(!is_visible(window, "pr-search")));
    // Too low for them all.
    scale_window(&mut ui, 100, (1200., 420.));
    click_pr_search(&mut ui);
    ui.act(|window, cx| window.input("no match", cx));
    ui.wait_for_label("pr-no-match", "No matching pull requests");
    ui.shot("no-match");
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
    scale_window(&mut ui, 100, (1200., 800.));

    // The menu, from the keyboard.
    ui.act(|window, cx| window.press("shift-tab", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the list's menu", |window, _, _| {
        let labels = menu_labels(window);
        ["Open", "Show as board", "Link a pull request"]
            .iter()
            .all(|&label| labels.contains(&label.to_owned()))
    });
    ui.shot("menu");
    check_agent_filter(&mut ui);
    click_menu_item(&mut ui, "Show as board");
    ui.wait_until("the board", |window, _, _| is_visible(window, "pr-board"));
    ui.shot("board-narrow");
    resize(&mut ui, 0.);
    ui.shot("board");
    ui.click("pr-more");
    click_menu_item(&mut ui, "Show as list");
    ui.wait_until("the list", |window, _, _| !is_visible(window, "pr-board"));
    ui.shot("list");
    ui.click("pr-more");
    click_menu_item(&mut ui, "Open");
    ui.wait_until("only open PRs", |window, _, _| {
        is_visible(window, OTHER) && !is_visible(window, "pr-github.com/acme/widgets#19")
    });
    click_pr_search(&mut ui);
    ui.act(|window, cx| window.input("TOOLS#12", cx));
    ui.wait_until("just tools", |window, _, _| {
        is_visible(window, OTHER) && !is_visible(window, WIDGET)
    });
    assert_eq!(shows(&ui, &key), []);
    ui.act(|window, cx| window.press("tab", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the tools PR", |window, _, _| {
        shows_pr(window, "Update the toolchain")
    });
    ui.wait_for_daemon("the detail request", |fake| {
        fake.pull_requests_shown(&key.id)
            .contains(&Some(id.clone()))
    });
    ui.shot("detail");
    ui.click("pr-back");
    ui.wait_for_label("pr-more", "Filter and more (filtered)");
    ui.act(|window, _| {
        assert!(is_visible(window, OTHER) && !is_visible(window, WIDGET));
    });
    ui.shot("back");
}

/// Detail has its own scroll; opening a lower result must not reset the list.
#[test]
fn back_returns_to_the_same_linked_pr() {
    use gpui_kit::{point, ScrollDelta};
    let (mut ui, _) = open_pr_session("pr-position", None, |fake, session| {
        fake.edit_pull_requests(session, |set| {
            set.linked = (1..=40)
                .map(|n| {
                    linked_pr(
                        "github.com",
                        n,
                        &format!("Change {n}"),
                        PullRequestLinkOrigin::User,
                    )
                })
                .collect();
        });
    });
    ui.toggle_panel_key();
    ui.click("open-surface-pull-request");
    ui.wait_until("links", |window, _, _| is_visible(window, "pr-results"));
    let down = ScrollDelta::Pixels(point(px(0.), px(-600.)));
    ui.act(|window, cx| window.scroll("pr-results", down, cx));
    ui.settle();
    let row = "pr-github.com/acme/widgets#16";
    let before = ui.bounds_of(row);
    ui.click(row);
    ui.wait_until("change 16", |window, _, _| shows_pr(window, "Change 16"));
    ui.click("pr-back");
    ui.settle();
    assert_eq!(ui.bounds_of(row), before);
    ui.shot("back");
}

fn add_links(ui: &Harness, key: &SessionKey) -> PullRequestId {
    let mut other = linked_pr(
        "github.com",
        12,
        "Update the toolchain",
        PullRequestLinkOrigin::Agent,
    );
    other.id.name = "tools".into();
    other.url = "https://github.com/acme/tools/pull/12".into();
    other.summary.as_mut().unwrap().url.clone_from(&other.url);
    other.summary.as_mut().unwrap().id = other.id.clone();
    let id = other.id.clone();
    ui.fake().edit_pull_requests(&key.id, |set| {
        let mut merged = linked_pr(
            "github.com",
            19,
            "Retire old flags",
            PullRequestLinkOrigin::User,
        );
        merged.summary.as_mut().unwrap().state = PullRequestState::Merged;
        let mut unread = linked_pr("github.com", 20, "", PullRequestLinkOrigin::Agent);
        unread.summary = None;
        unread.trouble = Some(PullRequestTrouble::NotInstalled);
        set.linked = vec![
            linked_pr("github.com", 12, "Add widgets", PullRequestLinkOrigin::User),
            other,
            merged,
            unread,
        ];
    });
    id
}

fn check_agent_filter(ui: &mut Harness) {
    click_menu_item(ui, "In progress");
    ui.wait_until("only agent links", |window, _, _| {
        is_visible(window, OTHER) && !is_visible(window, WIDGET)
    });
    ui.click("pr-more");
    click_menu_item(ui, "Clear filters");
    ui.wait_until("manual link restored", |window, _, _| {
        is_visible(window, WIDGET)
    });
    ui.click("pr-more");
}
