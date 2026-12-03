//! A session's Agents tab (`right_panel/agents.rs`): when it opens, what
//! leaves the Background tab for it, and its rows.

use rho_ui_core::fake_daemon::AGENTS_SESSION;

use super::*;
use crate::design;

/// A session's title wider than the panel.
const LONG_TITLE: &str =
    "Test the parser against every grammar in the corpus and report each failure";

/// The row of session `id` in the Agents tab.
fn agent_row(id: &str) -> String {
    format!("agents-item-local-{id}")
}

/// The row of PR `number` in a lead's Agents tab.
fn pr_row(number: u32) -> String {
    format!("agents-pr-acme/widgets#{number}")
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
/// Code, each with what it runs in. A subagent whose run ends folds away
/// behind "Finished · 1", and leaves the panel's Background tab, which
/// keeps only processes and workflows. Once the user closes Agents, it
/// stays closed.
#[test]
fn a_sessions_agents_open_with_its_first_agent() {
    let mut ui = Harness::start("agents-tab", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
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
    let app = ui.app.clone();
    ui.act(|_, cx| assert_eq!(app.read(cx).panel_tabs(cx), [Surface::Agents]));
    assert_eq!(ui.label("panel-tab-agents").as_deref(), Some("Agents · 2"));
    let runtime = format!("{}-runtime", agent_row(AGENTS_SESSION));
    ui.act(|window, _| assert!(is_visible(window, runtime), "Claude Code's chip"));
    ui.shot("working");

    ui.fake().finish_subagent(&parent);
    ui.wait_for_label("agents-finished", "Finished · 1");
    ui.act(|window, _| {
        assert!(!is_visible(window, agent_row("sub-1")), "folded away");
    });
    ui.shot("finished");

    ui.click("panel-surfaces");
    click_label(&mut ui, "Background work");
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
/// whatever it holds; an agent's title starts at the same edge as the
/// other agents', and a long one is cut before its marks and status, which
/// give way from the last only when a narrow row can't keep them whole. Below them, the
/// lead's PRs show once each, its sessions' first: an eye marks each one
/// the agent watches, and no other.
#[test]
fn a_leads_agents_rows_share_one_height() {
    use PullRequestRollup::{Failing, Passing, Pending};
    use PullRequestState::{Draft, Open};
    let (mut ui, _rho_home) = start_lead("agents-rows");
    let lead = SessionKey::local("new-2");
    let fake = ui.fake();
    fake.start_session("new-2", "w1", "Write the parser", Started::Working);
    fake.start_session("new-2", "w2", LONG_TITLE, Started::Working);
    fake.start_session("new-2", "w3", "Read the lexer's issues", Started::Idle);
    fake.give_worktree("w1", "rho/parser");
    fake.run_on_claude("w2");
    fake.give_worktree("w2", "rho/corpus");
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the lead's turn to end", |session| {
        session.state() == &RunState::Idle
    });
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    // The session at rest is finished, and folds away until opened.
    ui.wait_for_label("agents-finished", "Finished · 1");
    ui.click("agents-finished");
    wait_for_rows(&mut ui, "the agents", &["w1", "w2", "w3"].map(agent_row));
    ui.wait_for_label("agents-item-local-w1-status", "Working");
    // A title wider than the row is cut, and its state stays in the row.
    ui.act(|window, _| {
        let id = agent_row("w2");
        let row = window.find(id.clone()).bounds();
        let title = window.find(format!("{id}-title")).bounds();
        let state = window.find(format!("{id}-status")).bounds();
        assert!(title.right() <= state.left(), "{title:?} {state:?}");
        assert!(state.right() <= row.right(), "{state:?} {row:?}");
    });

    // A session that has its own PR, which the lead links too; one at rest
    // that watches its own PR, which the lead doesn't link; and PRs the
    // lead links that no session has: a draft, one failing, one watched.
    ui.fake()
        .start_session("new-2", "w4", "Ship the parser", Started::Working);
    ui.fake()
        .start_session("new-2", "w5", "Fix the lexer", Started::Idle);
    let pr = |number, title, state, rollup| {
        let mut link = linked_pr("github.com", number, title, PullRequestLinkOrigin::Agent);
        let summary = link.summary.as_mut().expect("a read link");
        (summary.state, summary.rollup) = (state, rollup);
        link
    };
    let own = pr(14, "Ship the parser", Open, Passing);
    let mut watched = pr(17, "Speed up the lexer", Open, Passing);
    watched.watched = true;
    let links = [
        own.clone(),
        pr(15, "Draft the grammar", Draft, Pending),
        pr(16, "Fix the tokenizer", Open, Failing),
        watched,
    ];
    let mut watched_own = pr(18, "Fix the lexer", Open, Pending);
    watched_own.watched = true;
    ui.fake()
        .edit_pull_requests(&SessionKey::local("w4").id, |set| set.linked.push(own));
    ui.fake()
        .edit_pull_requests(&SessionKey::local("w5").id, |set| {
            set.linked.push(watched_own);
        });
    ui.fake()
        .edit_pull_requests(&lead.id, |set| set.linked.extend(links));
    let agents = ["w1", "w2", "w3", "w4", "w5"].map(agent_row);
    let prs = [14, 18, 15, 16, 17].map(pr_row);
    wait_for_rows(
        &mut ui,
        "the agents and PRs",
        &[&agents[..], &prs[..]].concat(),
    );
    ui.act(|window, _| {
        let height = design::LIST_ROW.to_pixels(window.rem_size());
        let title_left = |id: &String| window.find(format!("{id}-title")).bounds().left();
        for id in agents.iter().chain(&prs) {
            let row = window.find(id.clone()).bounds();
            assert_eq!(row.size.height, height, "{id} is one row tall");
        }
        for id in &agents {
            assert_eq!(title_left(id), title_left(&agents[0]), "{id}'s title");
        }
        // The sessions' PRs, then the lead's own.
        let top = |id: &String| window.find(id.clone()).bounds().top();
        let (sessions, leads) = prs.split_at(2);
        let last_session = sessions.iter().map(top).max();
        assert!(leads.iter().all(|id| Some(top(id)) > last_session));
        for id in agents.iter().chain(&prs) {
            let eye = is_visible(window, format!("{id}-watched"));
            assert_eq!(eye, [pr_row(18), pr_row(17)].contains(id), "{id}'s eye");
        }
    });

    marks_give_way_only_when_narrow(&mut ui, &agents);
}

/// The sidebar's rows of the panel's rows `agents`, one line each too, at
/// the default widths and at their narrowest, with the second agent on
/// Claude Code in a worktree, with a PR: see [`rows_keep_their_titles`].
/// At their narrowest, the sidebar's has no room left for its marks, and
/// keeps its PR mark. The shots are taken in both appearances.
fn marks_give_way_only_when_narrow(ui: &mut Harness, agents: &[String]) {
    ui.click("session-local-new-2-fold");
    let sidebar = ["w1", "w2"].map(|id| format!("session-local-{id}"));
    wait_for_rows(ui, "the sidebar's rows", &sidebar);
    let w2 = SessionKey::local("w2");
    let link = linked_pr(
        "github.com",
        19,
        "Run the corpus",
        PullRequestLinkOrigin::Agent,
    );
    ui.fake()
        .edit_pull_requests(&w2.id, |set| set.linked.push(link));
    wait_for_rows(ui, "w2's PR mark", &["session-local-w2-pr".to_owned()]);
    let rows = agents.iter().map(|id| (id.clone(), "status"));
    let rows: Vec<_> = rows
        .chain(sidebar.iter().map(|id| (id.clone(), "busy")))
        .collect();
    assert_eq!(rows.len(), 7);
    ui.act(|window, _| rows_keep_their_titles(window, &rows));
    ui.act(|window, _| {
        let w1 = format!("{}-worktree", sidebar[0]);
        assert!(is_visible(window, w1), "room for a short title's mark");
    });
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
        let sidebar = window.find("sidebar").bounds();
        let from = gpui_kit::point(sidebar.right() - px(2.), sidebar.center().y);
        window.drag(from, gpui_kit::point(px(0.), from.y), cx);
    });
    ui.frame();
    ui.act(|window, _| {
        rows_keep_their_titles(window, &rows);
        let shows = |part: &str| is_visible(window, format!("{}-{part}", sidebar[1]));
        assert!(!shows("runtime") && !shows("worktree"), "no room left");
        assert!(shows("pr"), "the PR mark stays");
    });
    ui.shot("narrow");
}

/// Each of `rows`, a row's ID with the part that says its state, keeps its
/// state, its PR mark and the marks it shows whole, after its title, which
/// reaches them. A mark shows only while the title keeps
/// [`design::ROW_TITLE_LEAST`], and the worktree's icon gives way first.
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
        let marks: Vec<_> = ["runtime", "worktree"]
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
        // A chip drawn but given way, with the worktree's icon after it.
        let chip = window.try_find(format!("{id}-runtime")).is_some();
        let worktree_first = mark("worktree").is_none() || mark("runtime").is_some();
        assert!(
            !chip || worktree_first,
            "{id}: the worktree's icon gives way first"
        );
    }
}

/// A session another started that waits for a slot in the agent budget
/// says its place in line in its rows, open here or not, and its card says
/// what it waits for. Its own transcript says its turn waits, until it gets
/// the slot.
#[test]
fn a_queued_session_says_where_it_waits() {
    let mut ui = Harness::start("agents-queued", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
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
    let waits: &'static str = Box::leak(format!("child-{ix}-waits").into_boxed_str());
    let status = format!("{}-status", agent_row(AGENTS_SESSION));
    let status: &'static str = Box::leak(status.into_boxed_str());

    ui.fake().queue_session(AGENTS_SESSION, 2);
    advance_until(&mut ui, Duration::from_secs(1), "the place in line", |ui| {
        ui.label(status).as_deref() == Some("Queued · 1 ahead")
    });
    ui.wait_for_label(waits, "Waiting for a slot (10)");
    ui.shot("queued");

    let open: &'static str = Box::leak(format!("child-{ix}-open").into_boxed_str());
    ui.click(open);
    ui.wait_for_session("the queued session", |session| {
        session.id().as_str() == AGENTS_SESSION
    });
    let header = |window: &Window| {
        let found = window.try_find("worked-0");
        found.and_then(|found| found.label().map(str::to_owned))
    };
    ui.wait_until("its turn waiting", |window, _, _| {
        header(window).is_some_and(|label| label.ends_with("· waiting for a slot"))
    });
    assert_eq!(ui.session().delay(), Some(Delay::Queued));
    // Open here, its row still says its place in line.
    let row = format!("session-local-{AGENTS_SESSION}");
    let queued: &'static str = Box::leak(format!("{row}-queued").into_boxed_str());
    ui.wait_for_label(queued, "Queued · 1 ahead");
    ui.shot("queued-session");

    // Its slot comes: it works, and its row says so.
    ui.fake().admit_session(AGENTS_SESSION);
    ui.wait_until("its turn running", |window, _, _| {
        header(window)
            .is_some_and(|label| label.starts_with("Working for ") && !label.contains('·'))
    });
    assert_eq!(ui.session().delay(), None);
    let working = format!("{row}-busy");
    ui.wait_until("its row working", |window, _, _| {
        is_visible(window, working.clone()) && !is_visible(window, queued)
    });
}
