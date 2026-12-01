//! The rows of a lead's Work surface (`right_panel/lead_work.rs`).

use super::*;
use crate::design;

/// A session's title wider than the panel.
const LONG_TITLE: &str =
    "Test the parser against every grammar in the corpus and report each failure";

/// Rows of the Work surface by element ID: started sessions by their ID,
/// PRs by their number.
fn rows(sessions: &[&str], prs: &[u32]) -> Vec<String> {
    let sessions = sessions
        .iter()
        .map(|id| format!("lead-work-item-local-{id}"));
    let prs = prs
        .iter()
        .map(|number| format!("lead-work-item-acme/widgets#{number}"));
    sessions.chain(prs).collect()
}

/// Waits for `rows` to show, then checks each is one line of
/// [`design::LIST_ROW`], its title starting at the same edge as the others'.
fn assert_one_height(ui: &mut Harness, rows: &[String]) {
    advance_until(ui, Duration::from_secs(1), "the rows", |ui| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                rows.iter().all(|id| is_visible(window, id.clone()))
            })
            .expect("window is open")
    });
    ui.act(|window, _| {
        let height = design::LIST_ROW.to_pixels(window.rem_size());
        let title_left = |id: &String| window.find(format!("{id}-title")).bounds().left();
        let left = title_left(&rows[0]);
        for id in rows {
            let row = window.find(id.clone()).bounds();
            assert_eq!(row.size.height, height, "{id} is one row tall");
            assert_eq!(title_left(id), left, "{id}'s title starts at the edge");
        }
    });
}

/// Every row of a lead's Work surface is as tall as the others, with a PR
/// or without one: its title at the left, its state at the right. A PR the
/// agent watches shows an eye; its pill doesn't say so, so it is as wide as
/// the others.
#[test]
fn a_leads_work_rows_share_one_height() {
    use PullRequestRollup::{Failing, Passing, Pending};
    use PullRequestState::{Draft, Open};
    let (mut ui, _rho_home) = start_lead("lead-work-rows");
    let lead = SessionKey::local("new-2");
    let fake = ui.fake();
    fake.start_session("new-2", "w1", "Write the parser", Started::Working);
    fake.start_session("new-2", "w2", LONG_TITLE, Started::Working);
    fake.start_session("new-2", "w3", "Read the lexer's issues", Started::Idle);
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the lead's turn to end", |session| {
        session.state() == &RunState::Idle
    });
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    assert_one_height(&mut ui, &rows(&["w1", "w2", "w3"], &[]));
    ui.wait_for_label("lead-work-item-local-w1-status", "Working");
    // A title wider than the row is cut, and its state stays in the row.
    ui.act(|window, _| {
        let row = window.find("lead-work-item-local-w2").bounds();
        let title = window.find("lead-work-item-local-w2-title").bounds();
        let state = window.find("lead-work-item-local-w2-status").bounds();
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
    let (w4, w5) = (SessionKey::local("w4"), SessionKey::local("w5"));
    ui.fake()
        .edit_pull_requests(&w4.id, |set| set.linked.push(own));
    ui.fake()
        .edit_pull_requests(&w5.id, |set| set.linked.push(watched_own));
    ui.fake()
        .edit_pull_requests(&lead.id, |set| set.linked.extend(links));
    // The daemon's jobs, polled each second, list w5.
    let marked = [
        "lead-work-pr-acme/widgets#14",
        "lead-work-item-local-w4-status",
        "lead-work-item-local-w5-watched",
    ];
    advance_until(&mut ui, Duration::from_secs(1), "the sessions' PRs", |ui| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                marked.iter().all(|id| is_visible(window, *id))
            })
            .expect("window is open")
    });
    let all = rows(&["w1", "w2", "w3", "w4", "w5"], &[15, 16, 17]);
    assert_one_height(&mut ui, &all);

    // An eye marks each watched PR alone, and no pill says "watched". w5,
    // at rest watching its PR, shows the eye without its status's own eye.
    let watched_rows = ["lead-work-item-local-w5", "lead-work-item-acme/widgets#17"];
    ui.act(|window, _| {
        for id in &all {
            let eye = is_visible(window, format!("{id}-watched"));
            assert_eq!(eye, watched_rows.contains(&id.as_str()), "{id}'s eye");
        }
        assert!(!is_visible(window, "lead-work-item-local-w5-status"));
    });
    assert_eq!(
        ui.label("lead-work-item-acme/widgets#17-watched")
            .as_deref(),
        Some("Watched by the agent")
    );
    let pill = ui.label("lead-work-pr-acme/widgets#17");
    assert_eq!(pill.as_deref(), Some("#17, checks passing"));
    let app = ui.app.clone();
    ui.act(|_, cx| {
        let prs = app.read(cx).pull_requests().read(cx);
        let set = prs.of(&lead).expect("the lead's PRs");
        let link = set.link(&PullRequestId::new("github.com", "acme", "widgets", 17));
        assert!(
            link.is_some_and(|link| link.watched),
            "the agent watches #17"
        );
    });

    for (shot, appearance) in [("dark", Appearance::Dark), ("light", Appearance::Light)] {
        ui.cx.update(|cx| {
            let mut settings = cx.global::<Settings>().clone();
            settings.appearance = appearance;
            settings.apply(cx);
        });
        ui.shot(shot);
    }
}
