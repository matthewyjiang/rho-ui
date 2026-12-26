//! A session's Agents tab (`right_panel/agents.rs`): when it opens, what
//! leaves the Background tab for it, and its rows.

use rho_ui_core::fake_daemon::{AGENTS_SESSION, AGENTS_SESSION_TITLE};

use super::*;
use crate::design;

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
/// counting them in its tab: a subagent and a session it started on Claude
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
    assert_eq!(ui.label("panel-tab-agents").as_deref(), Some("Agents · 2"));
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
            !is_visible(window, "panel-ended-0"),
            "its Background tab doesn't"
        );
    });

    // Once rho no longer lists its run, Agents drops it, and its Background
    // tab has it.
    ui.fake().unlist_subagent("sub-1");
    let ended = ["panel-ended-0".to_owned()];
    wait_for_rows(&mut ui, "the subagent among the ended work", &ended);
    assert_eq!(ui.label("panel-tab-agents").as_deref(), Some("Agents · 1"));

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

/// Every row of a lead's Agents tab is one line of [`design::LIST_ROW`],
/// whatever it holds: its workstreams' titles start at one edge, and a
/// worker's sits in under its workstream's. A long title is cut before its
/// marks and what it comes to, which give way from the last only when a
/// narrow row can't keep them whole. A workstream with a PR says its number
/// and its checks; an orchestrator counts its workers' merged PRs.
#[test]
fn a_leads_agents_rows_share_one_height() {
    let (mut ui, _rho_home) = start_lead("agents-rows");
    let fake = ui.fake();
    fake.start_session("new-2", "w1", "Write the parser", Started::Working);
    fake.start_session("new-2", "w2", LONG_TITLE, Started::Working);
    fake.start_session("new-2", "w3", "Ship the parser", Started::Idle);
    fake.start_session("w1", "w4", "Write the lexer", Started::Working);
    let lexer = linked_pr(
        "github.com",
        13,
        "Write the lexer",
        PullRequestLinkOrigin::Agent,
    );
    fake.edit_pull_requests(&SessionKey::local("w4").id, |set| set.linked.push(lexer));
    fake.run_on_claude("w2");
    let mut link = linked_pr(
        "github.com",
        14,
        "Ship the parser",
        PullRequestLinkOrigin::Agent,
    );
    let summary = link.summary.as_mut().expect("a read link");
    summary.rollup = PullRequestRollup::Passing;
    fake.edit_pull_requests(&SessionKey::local("w3").id, |set| set.linked.push(link));
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the lead's turn to end", |session| {
        session.state() == &RunState::Idle
    });
    ui.toggle_panel_key();
    let streams = ["w1", "w2", "w3"].map(agent_row);
    let worker = agent_row("w4");
    wait_for_rows(
        &mut ui,
        "the tree",
        &[&streams[..], std::slice::from_ref(&worker)].concat(),
    );
    ui.wait_for_label(
        "agents-item-local-w1-rollup",
        "0 of 1 merged, checks passing · Working",
    );
    ui.wait_for_label("agents-item-local-w3-rollup", "#14 · CI passed");
    ui.act(|window, _| {
        let height = design::LIST_ROW.to_pixels(window.rem_size());
        let title_left = |id: &String| window.find(format!("{id}-title")).bounds().left();
        for id in streams.iter().chain([&worker]) {
            let row = window.find(id.clone()).bounds();
            assert_eq!(row.size.height, height, "{id} is one row tall");
        }
        for id in &streams {
            assert_eq!(title_left(id), title_left(&streams[0]), "{id}'s title");
        }
        assert!(
            title_left(&worker) > title_left(&streams[0]),
            "the worker sits in"
        );
    });

    // Beside its worker's question, the first one's progress gives way too.
    ui.fake().pose("w4", Pose::Question("Which tokens?"));
    ui.wait_for_label(
        "agents-item-local-w1-rollup",
        "0 of 1 merged, checks passing · Working · 1 agent · 1 needs you",
    );
    marks_give_way_only_when_narrow(&mut ui, &streams);
}

/// The panel's rows `rows`, at the default widths and at their narrowest,
/// with the first's progress a mark and the second on Claude Code: see
/// [`rows_keep_their_titles`]. The progress goes whole, its checks' dot
/// with it. The shots are taken in both appearances.
fn marks_give_way_only_when_narrow(ui: &mut Harness, rows: &[String]) {
    let rows: Vec<_> = rows.iter().map(|id| (id.clone(), "rollup")).collect();
    ui.act(|window, _| rows_keep_their_titles(window, &rows));
    ui.act(|window, _| {
        let w2 = format!("{}-runtime", rows[1].0);
        assert!(is_visible(window, w2), "room for the runtime's mark");
    });
    let progress = |ui: &mut Harness| {
        let shown = ["progress", "checks"].map(|part| format!("{}-{part}", rows[0].0));
        let mut seen = [false; 2];
        ui.act(|window, _| seen = shown.map(|id| is_visible(window, id)));
        seen
    };
    assert_eq!(progress(ui), [true; 2], "room for the progress");
    for (shot, appearance) in [("dark", Appearance::Dark), ("light", Appearance::Light)] {
        ui.cx.update(|cx| {
            let mut settings = cx.global::<Settings>().clone();
            settings.appearance = appearance;
            settings.apply(cx);
        });
        ui.shot(shot);
    }

    ui.act(|window, cx| {
        let panel = window.find("right-panel").bounds();
        let from = gpui_kit::point(panel.left() + px(2.), panel.center().y);
        window.drag(from, gpui_kit::point(panel.right(), from.y), cx);
    });
    ui.frame();
    ui.act(|window, _| rows_keep_their_titles(window, &rows));
    assert_eq!(progress(ui), [false; 2], "the progress gives way");
    ui.shot("narrow");
}

/// Each of `rows`, a row's ID with the part that says its state, keeps its
/// state, its PR mark and the marks it shows whole, after its title, which
/// reaches them. A mark shows only while the title keeps
/// [`design::ROW_TITLE_LEAST`].
fn rows_keep_their_titles(window: &Window, rows: &[(String, &str)]) {
    let shows = |id: String| {
        let found = window.try_find(id)?;
        found.visible().then(|| found.bounds())
    };
    let least = design::ROW_TITLE_LEAST.to_pixels(window.rem_size());
    for (id, state) in rows {
        let row = window.find(id.clone()).bounds();
        let title = window.find(format!("{id}-title")).bounds();
        let mark = |part| shows(format!("{id}-{part}"));
        let marks: Vec<_> = ["agent", "runtime", "progress"]
            .into_iter()
            .filter_map(mark)
            .collect();
        let after: Vec<_> = marks
            .iter()
            .copied()
            .chain(mark("pr"))
            .chain(mark(state))
            .collect();
        for part in &after {
            assert!(title.right() <= part.left(), "{id}: {title:?} {part:?}");
            assert!(part.right() <= row.right(), "{id}: {part:?} {row:?}");
        }
        // The title reaches what follows it: the space before it and a
        // pill's frame, 11 px, and none of the room a dropped mark left,
        // which is at least an icon's 12 px.
        if let Some(next) = after.iter().map(Bounds::left).reduce(Pixels::min) {
            let gap = next - title.right();
            assert!(gap < px(12.), "{id}: {gap:?} after its title");
        }
        if !marks.is_empty() {
            assert!(title.size.width >= least - px(0.5), "{id}: {title:?}");
        }
    }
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
    ui.wait_for_label("agents-layout", "Switch to board view");
    ui.act(|window, cx| window.hover("agents-layout", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("list");
    tab_to(&mut ui, "agents-layout");
    ui.act(|window, cx| window.press("space", cx));
    ui.wait_for_label("agents-layout", "Switch to list view");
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
    for target in ["Switch to board view", "Switch to list view"] {
        ui.click("agents-layout");
        ui.wait_for_label("agents-layout", target);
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
    ui.act(|window, cx| window.press("enter", cx));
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
