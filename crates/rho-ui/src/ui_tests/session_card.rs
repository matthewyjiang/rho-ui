//! The card beside a sidebar row: what it says, and what opens it.

use rho_ui_core::fake_daemon::{Pose, StreamPart};
use rho_ui_core::{DaemonId, MachineStarter, PromptedBy};

use super::sidebar_keys::press;
use super::*;

/// What the card beside `row` says under its title, a line each, once the
/// pointer has rested on the row.
pub(super) fn facts(ui: &mut Harness, row: &str) -> Vec<String> {
    let row = SharedString::from(row.to_owned());
    ui.act(|window, cx| window.hover(row, cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
    let mut facts = Vec::new();
    ui.act(|window, _| {
        let lines =
            (0..).map(|ix| label_of(window, SharedString::from(format!("session-card-{ix}"))));
        facts = lines.map_while(|line| line).collect();
    });
    facts
}

/// The sidebar of [`every_state_is_on_its_row_or_in_its_card`], once it
/// read them all.
fn every_state(home: &Path) -> Harness {
    let daemon = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    let fake = &daemon;
    let plain = [
        ("rest", "At rest"),
        ("works", "Working"),
        ("asks", "Asking the user"),
        ("queued", "Queued"),
        ("watches", "Watching"),
        ("failed", "Failed"),
        ("done", "Done"),
        ("pinned", "Pinned"),
        ("snoozed", "Snoozed"),
        ("claude", "On Claude"),
        ("linked", "With a failing pull request"),
        ("starter", "With agents"),
    ];
    for (id, title) in plain {
        fake.save_session(id, Path::new("/w/atlas"), title);
        fake.set_prompted_by(id, PromptedBy::Person);
    }
    fake.start_session("starter", "agent", "Its agent", Started::Idle);
    fake.pose("agent", Pose::AsksStarter("Which grammar?"));
    // No fake daemon's: those count up from 1.
    let node0 = DaemonId::new("10000000-0000-4000-8000-000000000000").expect("a UUID");
    let grok = MachineStarter::new(node0, Some("grok".to_owned()));
    fake.start_for(grok, "mcp", "Started over MCP", Started::Idle);
    for id in ["works", "failed", "done", "queued"] {
        fake.pose(id, Pose::Working);
    }
    fake.queue_session("queued", 2);
    fake.pose("asks", Pose::Question("Group by provider?"));
    fake.finish("done");
    fake.stream(&SessionId::from("failed"), StreamPart::Failed);
    fake.run_on_claude("claude");
    let link = |id: &str, number, checks, watched| {
        let mut link = linked_pr("github.com", number, "Fix", PullRequestLinkOrigin::Agent);
        link.summary.as_mut().expect("a read link").rollup = checks;
        link.watched = watched;
        fake.edit_pull_requests(&SessionId::from(id), |set| set.linked.push(link));
    };
    link("linked", 7, PullRequestRollup::Failing, false);
    link("watches", 8, PullRequestRollup::Pending, true);

    let lead = |id: &str, title: &str| {
        let folder = home.join("leads").join(id);
        std::fs::create_dir_all(&folder).expect("the lead's folder");
        fake.save_lead(id, &folder, title, &[PathBuf::from("/w/atlas")]);
        fake.set_prompted_by(id, PromptedBy::Agent);
    };
    lead("lead", "Lead");
    for (id, by) in [
        ("l-asks", PromptedBy::Agent),
        ("l-works", PromptedBy::Agent),
        ("l-failed", PromptedBy::Agent),
        ("l-yours", PromptedBy::Person),
        ("l-links", PromptedBy::Agent),
    ] {
        fake.start_session("lead", id, id, Started::Idle);
        fake.set_agent(id, "pr-worker");
        fake.set_prompted_by(id, by);
    }
    fake.pose("l-asks", Pose::Approval("cargo publish"));
    for id in ["l-works", "l-failed", "l-yours"] {
        fake.pose(id, Pose::Working);
    }
    for id in ["l-failed", "l-yours"] {
        fake.stream(&SessionId::from(id), StreamPart::Failed);
    }
    link("l-links", 9, PullRequestRollup::Failing, false);

    let ids = plain.map(|(id, _)| id);
    keep(fake, &ids);
    keep(fake, &["mcp", "s1"]);
    // Far enough from the next hour for however long the test takes.
    let ago = Duration::from_mins(150);
    let under = [
        "agent", "l-asks", "l-works", "l-failed", "l-yours", "l-links",
    ];
    for id in ids.into_iter().chain(under).chain(["mcp", "lead"]) {
        fake.active_ago(id, ago);
    }
    fake.ran_for("works", Duration::from_mins(5));
    fake.set_mark("pinned", &NewSessionMark::Pinned);
    let until = u64::try_from(crate::time::now_unix()).expect("after 1970") + 3 * 86400 + 3600;
    fake.set_mark("snoozed", &NewSessionMark::Snoozed { until });
    let machines = Machines {
        rho_home: Some(home.to_owned()),
        window: Some(size(px(1280.), px(1600.))),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("session-card", daemon.target(), Some(daemon), machines);
    ui.send_from_elsewhere(TUI_SESSION, "background", Send::Steer);
    ui.open_working();
    ui.wait_for_label("session-local-tui-1-status", "Waiting");
    advance_until(&mut ui, Duration::from_secs(1), "every state", |ui| {
        ui.label("session-local-watches-status").as_deref() == Some("Watching")
            && ui.label("session-local-linked-pr").is_some()
            && ui.label("session-local-lead-status").as_deref() == Some("1 needs you")
    });
    ui.click("toggle-snoozed");
    ui
}

/// `text` without how long a turn has run, which goes on during the test.
fn without_clock(text: String) -> String {
    match text.rsplit_once("Working ") {
        Some((before, ran)) if ran.ends_with('m') => format!("{before}Working a while"),
        _ => text,
    }
}

/// Whatever is known of a session's state, place and origin is on its row
/// or in its card, and none of it is on neither: what the row leaves out,
/// the card says.
#[test]
fn every_state_is_on_its_row_or_in_its_card() {
    let home = tempfile::tempdir().expect("a rho home");
    let mut ui = every_state(home.path());
    ui.shot("all");
    // A row, what it says, and what its card does.
    let table: [(&str, &str, &[&str]); 15] = [
        (
            "rest",
            "At rest, atlas, 2h",
            &["Active 2 hours ago", "atlas"],
        ),
        (
            "works",
            "Working, atlas, Working a while",
            &["Working a while", "atlas"],
        ),
        (
            "asks",
            "Asking the user, atlas, Needs you",
            &["Needs you", "Group by provider?", "atlas"],
        ),
        (
            "queued",
            "Queued, atlas, Queued · 1 ahead",
            &["Queued · 1 ahead", "atlas"],
        ),
        (
            "watches",
            "Watching, atlas, Watching",
            &["Watching a pull request", "atlas", "#8 · Open · CI running"],
        ),
        (
            "failed",
            "Failed, atlas, Failed",
            &["Failed 2 hours ago", "atlas"],
        ),
        ("done", "Done, atlas, Done", &["Done 2 hours ago", "atlas"]),
        (
            "pinned",
            "Pinned, atlas, 2h, pinned",
            &["Active 2 hours ago", "Pinned", "atlas"],
        ),
        (
            "snoozed",
            "Snoozed, atlas, wakes in 3d",
            &["Active 2 hours ago", "Wakes in 3d", "atlas"],
        ),
        (
            "claude",
            "On Claude, atlas, 2h",
            &["Active 2 hours ago", "atlas", "Claude Code"],
        ),
        (
            "linked",
            "With a failing pull request, atlas, 2h, #7, checks failing",
            &["Active 2 hours ago", "atlas", "#7 · Open · CI failing"],
        ),
        (
            "starter",
            "With agents, atlas, Working",
            &["Active 2 hours ago", "1 agent · 1 in progress", "atlas"],
        ),
        (
            "mcp",
            "Started over MCP, a, 2h",
            &[
                "Active 2 hours ago",
                "a",
                "Started from another machine · grok",
            ],
        ),
        (
            "tui-1",
            "from the tui, a, Waiting",
            &["Waiting on background work", "a"],
        ),
        (
            "lead",
            "Lead, atlas, 1 needs you",
            &[
                "Active 2 hours ago",
                "Run cargo publish?",
                "1 working",
                "1 failed",
                "1 failed on your prompt",
                "0 of 1 merged, 1 failing",
                "atlas",
            ],
        ),
    ];
    let mut wrong = Vec::new();
    for (id, says, card) in table {
        let row = format!("session-local-{id}");
        let label = ui.label(SharedString::from(row.clone()));
        let label = without_clock(label.unwrap_or_default());
        let facts = Vec::from_iter(facts(&mut ui, &row).into_iter().map(without_clock));
        if label != says || facts != card {
            wrong.push((id, label, facts));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    only_at_times(&mut ui);
}

/// The rows a list has only in a search, or once the user began a message.
fn only_at_times(ui: &mut Harness) {
    // A search lists a lead's session without its lead.
    ui.search_sidebar("l-yours");
    let row = "session-local-l-yours";
    ui.wait_for_label(row, "l-yours, lead, Failed, from Lead");
    let card = facts(ui, row);
    assert_eq!(card, ["Failed 2 hours ago", "lead", "From Lead"]);
    ui.search_sidebar("");
    let (draft, _) = leave_a_draft(ui, "Sort the layers");
    assert_eq!(facts(ui, &draft)[0], "Draft");
}

/// The pointer's card goes once a click opens its row, which it would lie
/// on, and shows again when the pointer comes back.
#[test]
fn a_click_puts_the_card_away() {
    let mut ui = Harness::start("card-click", Script::default());
    let row = "session-local-old";
    ui.wait_until("the sessions", |window, _, _| is_visible(window, row));
    assert!(!facts(&mut ui, row).is_empty(), "it shows");
    ui.click(row);
    ui.wait_for_session("the session", |session| !session.is_replaying());
    assert!(facts(&mut ui, row).is_empty(), "it stays away");
    assert!(!facts(&mut ui, "session-local-s1").is_empty(), "another's");
    assert!(!facts(&mut ui, row).is_empty(), "the pointer came back");
}

/// The arrows show the card of the row they stop at, not of those they
/// pass, and it goes as the keyboard moves on or leaves.
#[test]
fn the_arrows_show_the_card_of_the_row_they_stop_at() {
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1", "old"]);
    let mut ui = Harness::open(
        "card-keys",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.wait_until("the sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    let shows = |ui: &mut Harness| {
        let mut shows = false;
        ui.act(|window, _| shows = is_visible(window, "session-card"));
        shows
    };
    press(&mut ui, "secondary-p");
    for _ in 0..3 {
        press(&mut ui, "down");
        ui.cx.advance_clock(Duration::from_millis(300));
        ui.frame();
        assert!(!shows(&mut ui), "passed");
    }
    ui.cx.advance_clock(Duration::from_millis(300));
    ui.frame();
    assert!(shows(&mut ui), "stopped at");
    press(&mut ui, "up");
    assert!(!shows(&mut ui), "moved on");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
    assert!(shows(&mut ui), "stopped at the other");
    ui.shot("shown");
    ui.act(|window, cx| window.input("s", cx));
    assert!(!shows(&mut ui), "a search's first match is no stop");
    press(&mut ui, "escape");
    press(&mut ui, "secondary-p");
    press(&mut ui, "down");
    press(&mut ui, "escape");
    assert!(!shows(&mut ui), "left");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
    assert!(!shows(&mut ui), "nothing brings it back");
}
