//! What the user has under way on a pull request, and what opens one.

use gpui_kit::{
    Bounds, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
};

use super::*;
use crate::desktop::Handed;

const WIDGET: &str = "pr-github.com/acme/widgets#12";
const OTHER: &str = "pr-github.com/acme/widgets#13";

/// What the comment box of the PR on screen holds.
fn comment(ui: &mut Harness) -> Option<String> {
    show_pr_tab(ui, "Conversation");
    ui.act(|window, cx| {
        let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-3000.)));
        window.scroll("pull-request-body", down, cx);
    });
    ui.settle();
    ui.cx
        .update_window(ui.window, |_, window, _| {
            let boxed = ElementId::from("pull-request-comment-box");
            window
                .elements()
                .iter()
                .filter(|element| element.path().contains(&boxed))
                .find_map(|element| element.value().map(str::to_owned))
        })
        .expect("window is open")
}

pub(super) fn notices(ui: &mut Harness) -> usize {
    ui.frame();
    ui.cx
        .update_window(ui.window, |_, window, cx| window.notifications(cx).len())
        .expect("window is open")
}

/// Goes back to the list, and waits out the button back to the top, which
/// fades over its first row.
pub(super) fn back(ui: &mut Harness) {
    ui.click("pr-back");
    ui.frame();
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the list alone", |window, _, _| {
        is_visible(window, WIDGET) && !is_visible(window, "pull-request-to-top")
    });
}

/// Leaving a PR keeps the comment typed on it. A merge refused once the
/// user went back is a notification, and its reason waits on the PR. A
/// comment posted while leaving has its own PR read again.
#[test]
fn leaving_a_pr_keeps_its_comment_and_tells_of_a_refused_merge() {
    let gh = StubGh::new();
    let (mut ui, key) = open_pr_surface("pr-under-way", Some(&gh));
    ui.fake().edit_pull_requests(&key.id, |set| {
        set.linked.push(linked_pr(
            "github.com",
            13,
            "More widgets",
            PullRequestLinkOrigin::User,
        ));
        // The fake refuses to merge what is no whole commit, as rho does.
        "zzz".clone_into(&mut branch_pr(set).head_oid);
    });
    let id = PullRequestId::new("github.com", "acme", "widgets", 12);
    ui.wait_until("the new head read", |_, cx, app| {
        let prs = app.pull_requests().read(cx);
        prs.detail(&key.machine, &id)
            .is_some_and(|detail| detail.summary.head_oid == "zzz")
    });
    assert_eq!(comment(&mut ui).as_deref(), Some(""));
    ui.click("pull-request-comment-box");
    ui.act(|window, cx| window.input("A long careful review", cx));
    back(&mut ui);
    ui.click(OTHER);
    ui.wait_until("the other PR", |window, _, _| {
        shows_pr(window, "More widgets")
    });
    back(&mut ui);
    ui.click(WIDGET);
    ui.wait_until("the first PR", |window, _, _| {
        shows_pr(window, "Add widgets")
    });
    assert_eq!(comment(&mut ui).as_deref(), Some("A long careful review"));
    ui.shot("comment-kept");

    click_pr_menu_item(&mut ui, "Squash and merge");
    ui.wait_until("the confirmation", |window, _, _| {
        is_visible(window, "pull-request-merge-confirm")
    });
    let before = notices(&mut ui);
    // Back before the refusal can land.
    ui.act(|window, cx| {
        window.click("pull-request-merge-confirm", cx);
        window.click("pr-back", cx);
    });
    ui.poll(
        WAIT,
        "a notification of the refusal",
        |ui| notices(ui) == before + 1,
        Harness::labels_seen,
    );
    ui.settle();
    ui.shot("merge-refused");
    // It covers the list's first row until it goes.
    ui.act(gpui_kit::component::WindowExt::clear_notifications);
    ui.poll(
        WAIT,
        "the notification gone",
        |ui| {
            ui.cx.advance_clock(Duration::from_millis(100));
            notices(ui) == before
        },
        Harness::labels_seen,
    );
    ui.click(WIDGET);
    ui.wait_until("why it wasn't merged", |window, _, _| {
        is_visible(window, "pull-request-action-failed")
    });
    assert_eq!(comment(&mut ui).as_deref(), Some("A long careful review"));

    // Posted as the user goes back, it is read back all the same.
    let fresh = fresh_shows(ui.fake(), &key);
    ui.act(|window, cx| {
        window.click("pull-request-comment", cx);
        window.click("pr-back", cx);
    });
    ui.wait_for_daemon("the PR read after its comment", |fake| {
        fresh_shows(fake, &key) > fresh
    });
}

/// A merge is of the heads the user saw in every repository the PR spans.
/// One that moved since is refused and told, and the PR read again, so the
/// next try is of what shows now; one seen to move withdraws the
/// confirmation, as a new commit does.
#[test]
fn a_merge_is_of_the_heads_seen_in_every_repository() {
    let gh = StubGh::new();
    let (mut ui, key) = open_pr_surface("pr-merge-seen", Some(&gh));
    let sees = |ui: &mut Harness, seen: &str| {
        let id = PullRequestId::new("github.com", "acme", "widgets", 12);
        ui.wait_until("what it is at read", |_, cx, app| {
            let prs = app.pull_requests().read(cx);
            prs.detail(&key.machine, &id)
                .is_some_and(|detail| detail.summary.seen.as_deref() == Some(seen))
        });
    };
    let confirming = |window: &Window| is_visible(window, "pull-request-merge-confirm");
    // Its followers are told.
    let moves_to = |ui: &Harness, seen: &str| {
        ui.fake().edit_pull_requests(&key.id, |set| {
            branch_pr(set).seen = Some(seen.to_owned());
        });
    };
    moves_to(&ui, "heads-1");
    sees(&mut ui, "heads-1");
    click_pr_menu_item(&mut ui, "Squash and merge");
    ui.wait_until("the confirmation", |window, _, _| confirming(window));

    // One no read has told of yet.
    ui.fake().edit_pull_request_details(|detail| {
        detail.summary.seen = Some("heads-2".to_owned());
    });
    // Told before the read after it, which may find nothing to merge.
    ui.fake().hold(Answers::PullRequestShows);
    ui.click("pull-request-merge-confirm");
    ui.wait_until("why it wasn't merged", |window, _, _| {
        is_visible(window, "pull-request-action-failed")
    });
    ui.shot("refused");
    assert_eq!(last_action(ui.fake()), None);
    ui.fake().release(Answers::PullRequestShows);
    sees(&mut ui, "heads-2");

    click_pr_menu_item(&mut ui, "Squash and merge");
    ui.wait_until("the confirmation again", |window, _, _| confirming(window));
    moves_to(&ui, "heads-3");
    ui.wait_until("it withdrawn", |window, _, _| !confirming(window));
    click_pr_menu_item(&mut ui, "Squash and merge");
    ui.click("pull-request-merge-confirm");
    ui.wait_for_daemon("the merge", |fake| last_action(fake).is_some());
    let merged = last_action(ui.fake()).expect("the merge");
    assert!(matches!(
        &merged.action,
        ForgePullRequestAction::Merge { seen: Some(heads), .. } if heads == "heads-3"
    ));
}

/// A link whose summary couldn't be read offers Retry, which has the
/// daemon read it from GitHub; not while reads are paused, as asking again
/// can't help.
#[test]
fn an_unread_link_offers_retry_where_it_can_help() {
    let (mut ui, key) = open_pr_session("pr-retry", None, |fake, session| {
        let unread = |number, trouble| {
            let mut link = linked_pr("github.com", number, "", PullRequestLinkOrigin::User);
            link.summary = None;
            link.trouble = Some(trouble);
            link
        };
        fake.edit_pull_requests(session, |set| {
            set.linked = vec![
                unread(
                    20,
                    PullRequestTrouble::NotInstalled {
                        host: "github.com".to_owned(),
                    },
                ),
                unread(
                    21,
                    PullRequestTrouble::Paused {
                        host: "github.com".to_owned(),
                        remaining: 10,
                        floor: 50,
                        // 2099-01-01.
                        resets_at: 4_070_908_800,
                    },
                ),
            ];
        });
    });
    ui.toggle_panel_key();
    ui.click("open-surface-pull-request");
    ui.wait_until("both links", |window, _, _| {
        is_visible(window, "pr-github.com/acme/widgets#20")
            && is_visible(window, "pr-github.com/acme/widgets#21")
    });
    ui.shot("reasons");
    ui.act(|window, _| {
        assert!(!is_visible(window, "pr-retry-github.com/acme/widgets#21"));
    });
    assert_eq!(shows(&ui, &key), [], "the list reads nothing by itself");
    ui.click("pr-retry-github.com/acme/widgets#20");
    ui.wait_for_daemon("the link read again", |fake| {
        fake.pull_requests_shown(&key.id)
            == [Some(PullRequestId::new(
                "github.com",
                "acme",
                "widgets",
                20,
            ))]
    });
    assert_eq!(shows(&ui, &key), [PullRequestRead::Fresh]);
}

/// A link in the brief to a PR, one of the lead's or not, opens it in the
/// panel, as the transcript's do; with a modifier held, it opens in the
/// browser. The brief is `BRIEF.md`, also beside an older `brief.md`.
#[test]
fn a_briefs_pr_link_opens_in_the_panel() {
    let (mut ui, _rho_home) = start_lead("brief-links");
    let folder = ui.fake().cwd("new-2").expect("the lead's folder");
    let brief = "[Ours](https://github.com/acme/widgets/pull/12/)\n\n\
                 [Theirs](https://github.com/acme/tools/pull/9)\n";
    // Where the names are one file, the second write replaces the first.
    std::fs::write(folder.join("brief.md"), "Old").expect("write the old brief");
    std::fs::write(folder.join("BRIEF.md"), brief).expect("write the brief");
    ui.fake()
        .edit_pull_requests(&SessionKey::local("new-2").id, |set| {
            set.linked.push(linked_pr(
                "github.com",
                12,
                "Add widgets",
                PullRequestLinkOrigin::Agent,
            ));
        });
    ui.wait_until("the lead's approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the lead's turn to end", |session| {
        session.state() == &RunState::Idle
    });
    ui.toggle_panel_key();
    ui.click("panel-tab-brief");
    ui.wait_until("the brief", |window, cx, app| {
        is_visible(window, "brief-text") && app.note_text(cx).as_deref() == Some(brief)
    });

    // Kit's `TextView` names no link, so each is found where it is drawn:
    // the first line and the last.
    let ours_at =
        |text: Bounds<Pixels>| gpui_kit::point(text.left() + px(24.), text.top() + px(22.));
    let theirs_at =
        |text: Bounds<Pixels>| gpui_kit::point(text.left() + px(24.), text.bottom() - px(22.));
    let click = |ui: &mut Harness, at: fn(Bounds<Pixels>) -> Point<Pixels>, modifiers| {
        ui.act(|window, cx| {
            let position = at(window.find("brief-text").bounds());
            window.pointer_move(position, None, cx);
            let down = MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers,
                click_count: 1,
                first_mouse: false,
            };
            window.dispatch_event(down.to_platform_input(), cx);
            let up = MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers,
                click_count: 1,
            };
            window.dispatch_event(up.to_platform_input(), cx);
        });
    };
    let page = |url: &str| Handed::Page(url.to_owned());
    let (ours, theirs) = (
        page("https://github.com/acme/widgets/pull/12/"),
        page("https://github.com/acme/tools/pull/9"),
    );
    click(&mut ui, theirs_at, Modifiers::control());
    click(&mut ui, ours_at, Modifiers::control());
    assert_eq!(*ui.handed.borrow(), [theirs.clone(), ours.clone()]);

    click(&mut ui, theirs_at, Modifiers::default());
    // The fake has no such PR, which the panel says.
    ui.wait_until("their PR's place in the panel", |window, _, _| {
        is_visible(window, "pull-request-open-page")
    });
    ui.click("panel-tab-brief");
    ui.wait_until("the brief again", |window, _, _| {
        is_visible(window, "brief-text")
    });

    click(&mut ui, ours_at, Modifiers::default());
    ui.wait_until("the PR in the panel", |window, _, _| {
        shows_pr(window, "Add widgets")
    });
    assert_eq!(*ui.handed.borrow(), [theirs, ours]);
    ui.shot("panel");
}
