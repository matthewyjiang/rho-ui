//! A session's Agents tab (`right_panel/agents.rs`): when it opens, what
//! leaves the Background tab for it, and its rows.

use rho_ui_core::fake_daemon::{Pose, AGENTS_SESSION, AGENTS_SESSION_TITLE};

use super::sidebar_keys::{highlighted, press};
use super::*;

/// A session's title wider than the panel.
const LONG_TITLE: &str =
    "Test the parser against every grammar in the corpus and report each failure";

/// The row of session `id` in the Agents tab.
fn agent_row(id: &str) -> String {
    format!("agents-item-local-{id}")
}

/// The labels of the session's ⋯ menu, which it opens and closes.
pub(super) fn header_menu(ui: &mut Harness) -> Vec<String> {
    ui.click("session-menu");
    ui.wait_until("the menu", |window, _, _| !menu_labels(window).is_empty());
    let labels = ui
        .cx
        .update_window(ui.window, |_, window, _| menu_labels(window))
        .expect("window is open");
    ui.act(|window, cx| window.press("escape", cx));
    labels
}

/// Whether `labels` offer Background work, counted or not.
fn offers_background(labels: &[String]) -> bool {
    labels
        .iter()
        .any(|label| label.starts_with("Background work"))
}

/// Waits until each of `ids` shows, advancing the app's clock a second at a
/// time, as the daemon's jobs are polled each second.
fn wait_for_rows(ui: &mut Harness, what: &str, ids: &[String]) {
    advance_until(ui, Duration::from_secs(1), what, |ui| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                ids.iter().all(|id| is_visible(window, id.clone()))
            })
            .expect("window is open")
    });
}

/// A session that isn't a lead opens Agents by itself with its first agent,
/// showing a subagent and a session it started on Claude
/// Code, each with what it runs in, and its ⋯ menu offers Agents, but not
/// Background work for a subagent. A subagent whose run ends folds away
/// behind "Finished · 1", and stays out of the panel's Background tab,
/// until rho no longer lists its run. Once the user closes Agents, it stays
/// closed.
#[test]
fn a_sessions_agents_open_with_its_first_agent() {
    let mut ui = Harness::start("agents-tab", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.toggle_panel_key();
    ui.send("agents");
    ui.wait_for_session("the turn to end with both children working", |session| {
        session.state() == &RunState::Idle
            && session
                .entries()
                .iter()
                .filter(|entry| matches!(entry, Entry::Child(_)))
                .count()
                == 2
    });
    let parent = ui.session().id().clone();
    let rows = [agent_row("sub-1"), agent_row(AGENTS_SESSION)];
    wait_for_rows(&mut ui, "both agents", &rows);
    ui.act(|window, _| {
        assert!(!is_visible(window, "agents-filter"));
        assert!(!is_visible(window, "agents-layout"));
    });
    let app = ui.app.clone();
    ui.act(|_, cx| assert_eq!(app.read(cx).panel_tabs(cx), [Surface::Agents]));
    let runtime = format!("{}-runtime", agent_row(AGENTS_SESSION));
    ui.act(|window, _| assert!(is_visible(window, runtime), "Claude Code's mark"));
    ui.shot("working");
    // Its ⋯ menu offers Agents now, and its running subagent isn't
    // background work there.
    let labels = header_menu(&mut ui);
    assert!(labels.iter().any(|label| label == "Agents"), "{labels:?}");
    assert!(!offers_background(&labels), "{labels:?}");

    ui.fake().finish_subagent(&parent);
    ui.wait_for_label("agents-finished", "Finished · 1");
    ui.act(|window, _| {
        assert!(!is_visible(window, agent_row("sub-1")), "folded away");
    });
    ui.shot("finished");
    // Nor is it once ended.
    let labels = header_menu(&mut ui);
    assert!(!offers_background(&labels), "{labels:?}");

    // A workflow brings Background work to the menu; the ended subagent
    // stays out of its tab.
    ui.fake().start_workflow(&parent);
    ui.wait_until("the workflow", |window, _, _| {
        is_visible(window, "background-0")
    });
    open_from_menu(&mut ui, "Background work · 1 running");
    let ended = ui.session().ended_background().to_vec();
    assert!(
        ended
            .iter()
            .any(|work| work.kind() == BackgroundKind::Subagent),
        "the session's ended work holds the subagent"
    );
    ui.act(|window, _| {
        assert!(is_visible(window, "panel-tab-background"));
        assert!(
            !is_visible(window, "panel-finished"),
            "its Background tab doesn't"
        );
    });

    // Once rho no longer lists its run, Agents drops it, and its Background
    // tab has it.
    ui.fake().unlist_subagent("sub-1");
    wait_for_rows(
        &mut ui,
        "the subagent to leave Agents",
        &["panel-finished".to_owned()],
    );
    ui.click("panel-finished");
    let ended = ["panel-ended-0".to_owned()];
    wait_for_rows(&mut ui, "the subagent among the ended work", &ended);

    // Closed, Agents stays closed as the sidebar changes and the user comes
    // back.
    ui.act(|window, cx| window.hover("panel-tab-agents", cx));
    ui.click("close-panel-tab-agents");
    ui.click("session-local-s1");
    ui.wait_for_session("s1", |session| session.id().as_str() == "s1");
    ui.click(Box::leak(
        format!("session-local-{parent}").into_boxed_str(),
    ));
    ui.wait_for_session("back", |session| session.id() == &parent);
    ui.act(|_, cx| {
        assert_eq!(app.read(cx).panel_tabs(cx), [Surface::Background]);
    });
}

/// A lead with two workstreams, `nsh` and `settings`, a worker of its own and
/// a finished one, in a window as wide as the whole app. `nsh` has agents at
/// work and finished, and `settings` one that asks.
fn start_phone_lead(name: &'static str, home: &Path) -> Harness {
    let folder = home.join("leads").join("phone");
    std::fs::create_dir_all(&folder).expect("the lead's folder");
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_lead("lead", &folder, "Ship the phone app", &[]);
    let start = |starter, id, title, pr: Option<(u32, PullRequestState)>| {
        daemon.start_session(starter, id, title, Started::Idle);
        let Some((number, state)) = pr else { return };
        let mut link = linked_pr("github.com", number, title, PullRequestLinkOrigin::Agent);
        link.summary.as_mut().expect("a read link").state = state;
        daemon.edit_pull_requests(&SessionId::from(id), |set| set.linked.push(link));
    };
    let (open, merged) = (PullRequestState::Open, PullRequestState::Merged);
    start(
        "lead",
        "sign-in",
        "Move the sign-in page",
        Some((85, merged)),
    );
    start("lead", "notes", "Write the release notes", None);
    start("lead", "settings", "Settings on the new toolkit", None);
    start(
        "settings",
        "notify",
        "Turn notifications on per machine",
        Some((97, open)),
    );
    start(
        "settings",
        "machines",
        "List the machines and add one",
        Some((96, open)),
    );
    start("lead", "nsh", "Terminal on the new toolkit", None);
    for (id, number, title) in [
        ("keys", 87, "Send the arrow keys"),
        ("paste", 88, "Paste into the shell"),
        ("colors", 89, "Match the terminal colors"),
        ("font", 90, "Bundle the terminal font"),
    ] {
        start("nsh", id, title, Some((number, merged)));
    }
    start("nsh", "battery", "Measure the battery use", None);
    start("nsh", "scroll", SCROLL_TITLE, Some((91, open)));
    daemon.set_mark("sign-in", &NewSessionMark::Done);
    for id in ["notes", "settings", "machines", "nsh", "scroll"] {
        daemon.pose(id, Pose::Working);
    }
    daemon.pose(
        "notify",
        Pose::Question("Ask for permission at first start, or when it is turned on?"),
    );
    daemon.prompt_from_starter("battery", "background");
    keep(&daemon, &["s1"]);
    let machines = Machines {
        rho_home: Some(home.to_path_buf()),
        window: Some(size(px(1440.), px(900.))),
        ..Machines::default()
    };
    let mut ui = Harness::open_with(name, daemon.target(), Some(daemon), machines);
    ui.wait_until("the lead", |window, _, _| {
        is_visible(window, "session-local-lead")
    });
    ui.act(|window, cx| window.right_click("session-local-lead", cx));
    click_menu_item(&mut ui, "Open Agents");
    ui.wait_for_panel();
    ui.wait_for_label("agents-item-local-battery-rollup", "Waiting");
    ui
}

/// A name that takes two lines.
const SCROLL_TITLE: &str = "Scroll back through long output without losing your place";

/// On the board a workstream with agents at two stages has a card in each
/// column, and the arrows go through both as they show: a second card with
/// the key of the first would send the highlight back up. Either title opens
/// the workstream, and in both layouts a long name shows whole.
#[test]
fn a_workstream_has_a_card_in_each_column_its_agents_are_in() {
    let home = tempfile::tempdir().expect("a rho home");
    let mut ui = start_phone_lead("agents-cards", home.path());
    let whole = |ui: &mut Harness| {
        let long = ui.bounds_of("agents-item-local-scroll-title").size.height;
        let short = ui.bounds_of("agents-item-local-battery-title").size.height;
        assert_eq!(long, short * 2., "two lines");
    };
    whole(&mut ui);
    shots(&mut ui, "list");

    // Out of view, its row still gets the height of its name in a wider
    // panel: of those between these two, only that name wraps.
    let tall = |ui: &mut Harness| {
        ui.bounds_of("agents-finished").top() - ui.bounds_of("agents-item-local-settings").top()
    };
    scale_window(&mut ui, 100, (1440., 320.));
    let two_lines = tall(&mut ui);
    ui.act(|window, cx| {
        let panel = window.find("right-panel").bounds();
        let from = gpui_kit::point(panel.left() + px(2.), panel.center().y);
        window.drag(from, gpui_kit::point(px(700.), from.y), cx);
    });
    ui.settle();
    assert!(tall(&mut ui) < two_lines, "one line");
    scale_window(&mut ui, 100, (1440., 900.));
    ui.act(|window, cx| {
        let panel = window.find("right-panel").bounds();
        let from = gpui_kit::point(panel.left() + px(2.), panel.center().y);
        window.drag(from, gpui_kit::point(px(1056.), from.y), cx);
    });
    ui.settle();

    ui.click("agents-show-board");
    ui.wait_for_label("agents-needs-you", "Needs you · 1");
    ui.wait_for_label("agents-in-progress", "In progress · 4");
    ui.wait_for_label("agents-finished", "Finished · 5");
    whole(&mut ui);
    shots(&mut ui, "board");
    tab_to(&mut ui, "agents-board");
    let mut walked = Vec::from_iter(highlighted(&mut ui));
    for _ in 0..12 {
        press(&mut ui, "down");
        walked.extend(highlighted(&mut ui));
    }
    let want = [
        "settings-agents-needs-you",
        "notify",
        "settings",
        "machines",
        "nsh",
        "battery",
        "scroll",
        "notes",
        "nsh-agents-finished",
        "font",
        "colors",
        "paste",
        "keys",
    ]
    .map(|row| format!("agents-row-local-{row}"));
    assert_eq!(walked, want);
    for _ in 0..4 {
        press(&mut ui, "up");
    }
    press(&mut ui, "enter");
    ui.wait_for_session("the workstream", |session| session.id().as_str() == "nsh");
}

/// A session another started that waits for a slot in the agent budget
/// says its place in line in its rows and its card, open here or not. Its
/// own transcript says its turn waits, until it gets the slot.
#[test]
fn a_queued_session_says_where_it_waits() {
    let mut ui = Harness::start("agents-queued", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.toggle_panel_key();
    ui.send("agents");
    ui.wait_for_session("the turn to end with both children", |session| {
        session.state() == &RunState::Idle
            && session
                .entries()
                .iter()
                .filter(|entry| matches!(entry, Entry::Child(_)))
                .count()
                == 2
    });
    let ix = ui
        .session()
        .entries()
        .iter()
        .position(|entry| {
            matches!(entry, Entry::Child(call)
                if call.link().session().map(SessionId::as_str) == Some(AGENTS_SESSION))
        })
        .expect("the started session's card");
    let card: &'static str = Box::leak(format!("child-{ix}-status").into_boxed_str());
    let status = format!("{}-rollup", agent_row(AGENTS_SESSION));
    let status: &'static str = Box::leak(status.into_boxed_str());

    ui.fake().queue_session(AGENTS_SESSION, 2);
    advance_until(&mut ui, Duration::from_secs(1), "the place in line", |ui| {
        ui.label(status).as_deref() == Some("Queued · 1 ahead")
    });
    ui.wait_for_label(card, "Queued · 1 ahead");
    ui.shot("queued");

    let open: &'static str = Box::leak(format!("child-{ix}-open").into_boxed_str());
    ui.click(open);
    ui.wait_for_session("the queued session", |session| {
        session.id().as_str() == AGENTS_SESSION
    });
    let line = |window: &Window| {
        let found = window.try_find("live-line");
        found.and_then(|found| found.label().map(str::to_owned))
    };
    ui.wait_until("its turn waiting", |window, _, _| {
        line(window).is_some_and(|label| label == "Waiting for a slot")
    });
    assert_eq!(ui.session().delay(), Some(Delay::Queued));
    // In search its row still says its place in line.
    ui.search_sidebar(AGENTS_SESSION_TITLE);
    let row = format!("session-local-{AGENTS_SESSION}");
    let status: &'static str = Box::leak(format!("{row}-status").into_boxed_str());
    ui.wait_for_label(status, "Queued · 1 ahead");
    ui.shot("queued-session");

    // Its slot comes: it works, and its row says so.
    ui.fake().admit_session(AGENTS_SESSION);
    ui.wait_until("its turn running", |window, _, _| {
        line(window).is_some_and(|label| label != "Waiting for a slot")
    });
    assert_eq!(ui.session().delay(), None);
    ui.wait_for_label(status, "Working");
}

/// Filtering a stream keeps just its matching workers, including when the
/// board groups them by their own status instead of by stream.
#[test]
fn lead_filters_follow_workers_between_layouts() {
    let (mut ui, _home) = start_lead("agents-filter");
    start_workers(&ui);
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the lead's turn", |session| {
        session.state() == &RunState::Idle
    });
    ui.toggle_panel_key();
    wait_for_rows(
        &mut ui,
        "the stream",
        &[agent_row("tests"), agent_row("lexer")],
    );
    ui.wait_for_label("agents-filter", "Filter agents");
    ui.wait_for_label("agents-show-board", "Switch to board view");
    ui.act(|window, cx| window.hover("agents-show-board", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("list");
    tab_to(&mut ui, "agents-show-list");
    ui.act(|window, cx| window.press("right", cx));
    ui.wait_until("two lanes", |window, _, _| {
        is_visible(window, "agents-in-progress") && is_visible(window, "agents-finished")
    });
    ui.shot("board");
    ui.act(|window, cx| {
        let panel = window.find("right-panel").bounds();
        let from = gpui_kit::point(panel.left() + px(2.), panel.center().y);
        window.drag(from, gpui_kit::point(px(0.), from.y), cx);
    });
    ui.frame();
    ui.shot("wide");
    ui.act(|window, _| {
        let first = window.find("agents-in-progress").bounds();
        let last = window.find("agents-finished").bounds();
        assert!(first.right() <= last.left(), "{first:?} and {last:?}");
    });
    ui.act(|window, cx| window.press("shift-tab", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("both filters", |window, _, _| {
        menu_labels(window).contains(&"Open".to_owned())
    });
    click_menu_item(&mut ui, "In progress");
    ui.wait_for_label("agents-filter", "Filter agents (active)");
    ui.click("agents-filter");
    ui.shot("menu");
    click_menu_item(&mut ui, "Open");
    for target in ["agents-show-list", "agents-show-board"] {
        ui.click(target);
        ui.act(|window, _| {
            assert!(is_visible(window, agent_row("lexer")));
            for id in ["parser", "tests", "docs"] {
                assert!(!is_visible(window, agent_row(id)), "{id}");
            }
        });
    }
    ui.act(|window, cx| window.hover("agents-filter", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("filtered");
    ui.click("agents-filter");
    click_menu_item(&mut ui, "Merged");
    ui.wait_until("no merged agent in progress", |window, _, _| {
        !is_visible(window, "agents-board")
    });
    ui.shot("empty");
    ui.click("agents-filter");
    click_menu_item(&mut ui, "Clear filters");
    wait_for_rows(
        &mut ui,
        "all workers",
        &[agent_row("tests"), agent_row("lexer"), agent_row("docs")],
    );
    ui.click("agents-filter");
    click_menu_item(&mut ui, "No PR");
    ui.act(|window, _| {
        assert!(is_visible(window, agent_row("parser")));
        assert!(
            !is_visible(window, agent_row("tests")),
            "an unread PR is still linked"
        );
    });
    ui.click("agents-filter");
    click_menu_item(&mut ui, "Open");
    tab_to(&mut ui, "agents-board");
    // Past its card's title.
    press(&mut ui, "down");
    press(&mut ui, "enter");
    ui.wait_for_session("the worker", |session| session.id().as_str() == "lexer");
    // Tab goes on from its card to the number in it, which opens the PR.
    ui.click("title-back");
    ui.wait_for_session("the lead again", |session| session.id().as_str() == "new-2");
    tab_to(&mut ui, "agents-item-local-lexer-pr");
    // Escape leaves the list from there too.
    ui.act(|window, cx| window.press("escape", cx));
    ui.act(|window, cx| window.input("hi", cx));
    assert_eq!(ui.composer_text(), "hi");
    tab_to(&mut ui, "agents-item-local-lexer-pr");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_session("the worker", |session| session.id().as_str() == "lexer");
    ui.wait_for_label("pull-request-title", "lexer");
}

pub(super) fn tab_to(ui: &mut Harness, id: &'static str) {
    for _ in 0..40 {
        if ui
            .cx
            .update_window(ui.window, |_, window, _| window.find(id).focused())
            .expect("open window")
            == Some(true)
        {
            return;
        }
        ui.act(|window, cx| window.press("tab", cx));
    }
    panic!("Tab never reached {id}");
}

fn start_workers(ui: &Harness) {
    let fake = ui.fake();
    fake.start_session("new-2", "parser", "Write the parser", Started::Working);
    fake.start_session("parser", "lexer", "Write the lexer", Started::Working);
    fake.start_session("parser", "tests", LONG_TITLE, Started::Working);
    fake.start_session("new-2", "docs", "Publish docs", Started::Idle);
    let mut unread = linked_pr("github.com", 15, "Tests", PullRequestLinkOrigin::Agent);
    unread.summary = None;
    fake.edit_pull_requests(&SessionKey::local("tests").id, |set| {
        set.linked.push(unread);
    });
    for (id, number, state) in [
        ("lexer", 13, PullRequestState::Open),
        ("docs", 14, PullRequestState::Merged),
    ] {
        let mut pr = linked_pr("github.com", number, id, PullRequestLinkOrigin::Agent);
        pr.summary.as_mut().expect("a read link").state = state;
        fake.edit_pull_requests(&SessionKey::local(id).id, |set| set.linked.push(pr));
    }
}
