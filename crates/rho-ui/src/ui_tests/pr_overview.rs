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
/// repository must survive both filters and open exactly that PR.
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
    ui.click("pr-search");
    ui.act(|window, cx| window.input("no match", cx));
    ui.wait_for_label("pr-no-match", "No matching pull requests");
    ui.shot("no-match");
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.press("tab", cx);
    });
    ui.act(|window, cx| window.press("tab", cx));
    ui.act(|window, cx| window.press("space", cx));
    ui.wait_for_label("pr-layout", "Switch to list view");
    ui.shot("board-narrow");
    resize(&mut ui, 0.);
    ui.shot("board");
    ui.click("pr-layout");
    ui.shot("list");
    ui.act(|window, cx| window.press("shift-tab", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("PR filters", |window, _, _| {
        menu_labels(window).contains(&"Open".to_owned())
    });
    ui.shot("menu");
    check_agent_filter(&mut ui);
    click_menu_item(&mut ui, "Open");
    ui.click("pr-layout");
    ui.wait_until("only open PRs", |window, _, _| {
        is_visible(window, OTHER) && !is_visible(window, "pr-github.com/acme/widgets#19")
    });
    ui.click("pr-search");
    ui.act(|window, cx| window.input("TOOLS#12", cx));
    ui.wait_until("just tools", |window, _, _| {
        is_visible(window, OTHER) && !is_visible(window, WIDGET)
    });
    assert_eq!(shows(&ui, &key), []);
    for _ in 0..3 {
        ui.act(|window, cx| window.press("tab", cx));
    }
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
    ui.wait_for_label("pr-filter", "Filter pull requests (active)");
    ui.act(|window, _| {
        assert!(
            is_visible(window, "pr-board")
                && is_visible(window, OTHER)
                && !is_visible(window, WIDGET)
        );
    });
    ui.shot("back");
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input("widgets", cx);
    });
    ui.wait_until("Back focused search", |window, _, _| {
        is_visible(window, WIDGET) && !is_visible(window, OTHER)
    });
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

/// The list folds merged and closed PRs under the open ones, folded at
/// first; one opens from there, Back finds the fold as it was, and a
/// search shows what it finds whole.
#[test]
fn done_prs_fold_under_the_open_ones() {
    const MERGED: &str = "pr-github.com/acme/widgets#19";
    let (mut ui, key) = open_pr_session("pr-done", None, |_, _| {});
    ui.toggle_panel_key();
    ui.click("open-surface-pull-request");
    ui.wait_for_label("pr-empty", "No linked pull requests");
    add_links(&ui, &key);
    ui.wait_until("the open PRs over the fold", |window, _, _| {
        is_visible(window, WIDGET) && is_visible(window, "pr-done")
    });
    ui.act(|window, _| {
        assert_eq!(window.find("pr-done").expanded(), Some(false));
        assert!(!is_visible(window, MERGED));
        assert!(
            window
                .find("pr-github.com/acme/widgets#20")
                .bounds()
                .bottom()
                < window.find("pr-done").bounds().top(),
            "the fold is under the open PRs"
        );
    });
    ui.shot("folded");
    ui.click("pr-done");
    ui.settle();
    ui.wait_until("the merged PR", |window, _, _| {
        is_visible(window, MERGED) && window.find("pr-done").expanded() == Some(true)
    });
    ui.shot("open");
    ui.click(MERGED);
    ui.wait_until("the merged PR's detail", |window, _, _| {
        shows_pr(window, "Retire old flags")
    });
    ui.click("pr-back");
    ui.wait_until("the fold still open", |window, _, _| {
        is_visible(window, MERGED)
    });
    ui.click("pr-done");
    ui.settle();
    ui.wait_until("folded again", |window, _, _| !is_visible(window, MERGED));
    ui.click("pr-search");
    ui.act(|window, cx| window.input("flags", cx));
    ui.wait_until("the search finds the merged PR", |window, _, _| {
        is_visible(window, MERGED) && !is_visible(window, "pr-done")
    });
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
    ui.click("pr-filter");
    click_menu_item(ui, "Clear filters");
    ui.wait_until("manual link restored", |window, _, _| {
        is_visible(window, WIDGET)
    });
    ui.click("pr-filter");
}
