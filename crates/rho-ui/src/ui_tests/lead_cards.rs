//! A lead's sidebar row and the tree behind it in Agents, on a fake
//! daemon with leads, orchestrators and workers.

use rho_ui_core::fake_daemon::Pose;
use rho_ui_core::{PullRequestRollup as Ci, PullRequestState as Pr};

use super::*;

/// The user's sidebar width, 400 px, and its narrowest default, 288 px.
const WIDE_REMS: f32 = 25.;
const NARROW_REMS: f32 = 18.;

/// What a session of the tree is doing.
#[derive(Clone, Copy)]
enum S {
    Idle,
    Working,
    Question(&'static str),
    Approval(&'static str),
    AsksStarter(&'static str),
    Queued(u32),
}

/// A session of the tree: its ID, title, what it does, its PR, and
/// whether rho settled it.
struct N {
    id: &'static str,
    title: &'static str,
    state: S,
    pr: Option<(u32, Pr, Ci)>,
    done: bool,
}

const fn n(id: &'static str, title: &'static str, state: S) -> N {
    N {
        id,
        title,
        state,
        pr: None,
        done: false,
    }
}

impl N {
    const fn pr(mut self, number: u32, state: Pr, ci: Ci) -> Self {
        self.pr = Some((number, state, ci));
        self
    }

    const fn done(mut self) -> Self {
        self.done = true;
        self
    }
}

/// A workstream: an orchestrator over its workers, or a worker on its own.
struct Stream {
    head: N,
    workers: Vec<N>,
}

fn orchestrator(head: N, workers: Vec<N>) -> Stream {
    Stream { head, workers }
}

fn solo(head: N) -> Stream {
    Stream {
        head,
        workers: Vec::new(),
    }
}

struct Lead {
    id: &'static str,
    title: &'static str,
    folder: &'static str,
    projects: &'static [&'static str],
    state: S,
    streams: Vec<Stream>,
}

/// A plain session in a project, with the sessions it started.
struct Plain {
    session: N,
    project: &'static str,
    children: Vec<N>,
}

/// Leads waiting on the person, a failing check and a quiet lead beside
/// plain sessions, one with sessions it started.
fn busy() -> (Vec<Lead>, Vec<Plain>) {
    use S::{Idle, Working};
    let idle = Lead {
        id: "lead-next",
        title: "Coordinate the next releases",
        folder: "coordinate-the-next-releases",
        projects: &["rho", "rho-ui"],
        state: Idle,
        streams: Vec::new(),
    };
    let leads = vec![ui_lead(), rho_lead(), phone_lead(), idle];
    let plain = vec![
        Plain {
            session: n("p-scroll", "Tighten the transcript scroll", Working),
            project: "rho-ui",
            children: vec![
                n("c-jank", "Measure the scroll jank", Working).pr(312, Pr::Open, Ci::Pending),
                n("c-bisect", "Bisect the regression", Idle),
            ],
        },
        Plain {
            session: n("p-docs", "Update the docs screenshots", Idle),
            project: "docs",
            children: Vec::new(),
        },
    ];
    (leads, plain)
}

/// Two orchestrators at work, each with something for the person, and one
/// rho settled.
fn ui_lead() -> Lead {
    use S::{Approval, Idle, Question, Queued, Working};
    Lead {
        id: "lead-ui",
        title: "Ship rho-ui 0.10",
        folder: "ship-rho-ui-0-10",
        projects: &["rho-ui"],
        state: Idle,
        streams: vec![
            orchestrator(
                n(
                    "o-sidebar",
                    "Sidebar for leads with orchestrators",
                    Question("Merge #328 before the tag?"),
                ),
                vec![
                    n("w-cards", "Draw the lead cards", Working).pr(331, Pr::Draft, Ci::Pending),
                    n(
                        "w-fold",
                        "Fold finished workstreams into one line",
                        Question("Keep the done line folded by default?"),
                    ),
                    n("w-panel", "Move workers to the right panel", Idle).pr(
                        328,
                        Pr::Merged,
                        Ci::Passing,
                    ),
                    n("w-narrow", "Shoot the narrow width", Queued(2)),
                ],
            ),
            orchestrator(
                n("o-picker", "Model picker groups", Working),
                vec![
                    n("w-group", "Group models by provider", Idle).pr(305, Pr::Merged, Ci::Passing),
                    n("w-search", "Search across groups", Idle).pr(306, Pr::Merged, Ci::Passing),
                    n(
                        "w-keys",
                        "Keyboard navigation between groups",
                        Approval("cargo test -p rho-ui picker"),
                    )
                    .pr(307, Pr::Open, Ci::Passing),
                    n("w-docs", "Document the picker", Working).pr(309, Pr::Open, Ci::Pending),
                    n("w-icons", "Provider icons in the picker", Idle).pr(
                        310,
                        Pr::Open,
                        Ci::Passing,
                    ),
                ],
            ),
            orchestrator(
                n("o-pwa", "Phone PWA spike", Idle).done(),
                vec![
                    n("w-manifest", "Web app manifest", Idle)
                        .pr(290, Pr::Merged, Ci::Passing)
                        .done(),
                    n("w-offline", "Offline shell", Idle)
                        .pr(293, Pr::Merged, Ci::Passing)
                        .done(),
                ],
            ),
        ],
    }
}

/// Orchestrators whose questions go to a session: one a worker asks its
/// orchestrator, one an orchestrator asks the lead.
fn rho_lead() -> Lead {
    use S::{Approval, AsksStarter, Idle, Queued, Working};
    Lead {
        id: "lead-rho",
        title: "rho 3.12: three-layer flow",
        folder: "rho-3-12-three-layer-flow",
        projects: &["rho"],
        state: Working,
        streams: vec![
            orchestrator(
                n("o-agent", "Orchestrator agent", Idle),
                vec![
                    n("w-md", "Write orchestrator.md", Idle).pr(2210, Pr::Open, Ci::Passing),
                    n("w-wake", "Report-to-starter wake", Working).pr(2212, Pr::Draft, Ci::Pending),
                    n(
                        "w-chain",
                        "Two-level question chain",
                        AsksStarter("Should a worker's question skip the orchestrator?"),
                    ),
                    n(
                        "w-depth",
                        "Depth and budget limits",
                        Approval("git push --force-with-lease"),
                    )
                    .pr(2214, Pr::Open, Ci::Failing),
                ],
            ),
            orchestrator(
                n(
                    "o-e2e",
                    "E2E: one lead wake",
                    AsksStarter("Run the E2E on the real daemon?"),
                ),
                vec![
                    n("w-rig", "Scratch daemon rig", Idle).pr(2201, Pr::Merged, Ci::Passing),
                    n("w-assert", "Assert one wake per finish", Working),
                    n("w-flake", "Flake guard with an injected delay", Queued(1)),
                ],
            ),
        ],
    }
}

/// One worker the lead started itself.
fn phone_lead() -> Lead {
    Lead {
        id: "lead-phone",
        title: "Drive agents from a phone",
        folder: "drive-agents-from-a-phone",
        projects: &["rho-ui", "rho"],
        state: S::Idle,
        streams: vec![solo(
            n("s-fold", "Fix the fold jump on resize", S::Idle).pr(320, Pr::Open, Ci::Failing),
        )],
    }
}

/// The app and its fake daemon's folders for the lifetime of the test.
struct Tree {
    ui: Harness,
    _home: tempfile::TempDir,
    _projects: tempfile::TempDir,
}

fn open(name: &'static str, rems: f32) -> Tree {
    open_with(name, rems, Script::default())
}

fn open_with(name: &'static str, rems: f32, script: Script) -> Tree {
    let (leads, plain) = &busy();
    let home = tempfile::tempdir().expect("a rho home");
    let projects = tempfile::tempdir().expect("projects");
    let project = |name: &str| {
        let dir = projects.path().join(name);
        std::fs::create_dir_all(&dir).expect("a project");
        platform::canonicalize(&dir).expect("the project")
    };
    let daemon = FakeDaemon::start(script);
    let fake = &daemon;
    let act = |node: &N| match node.state {
        S::Idle => {}
        S::Working => fake.pose(node.id, Pose::Working),
        S::Question(text) => fake.pose(node.id, Pose::Question(text)),
        S::Approval(text) => fake.pose(node.id, Pose::Approval(text)),
        S::AsksStarter(text) => fake.pose(node.id, Pose::AsksStarter(text)),
        S::Queued(position) => {
            fake.pose(node.id, Pose::Working);
            fake.queue_session(node.id, position);
        }
    };
    let link = |node: &N| {
        if let Some((number, state, ci)) = node.pr {
            let mut link = linked_pr(
                "github.com",
                number,
                node.title,
                PullRequestLinkOrigin::Agent,
            );
            let summary = link.summary.as_mut().expect("a read link");
            (summary.state, summary.rollup) = (state, ci);
            fake.edit_pull_requests(&SessionKey::local(node.id).id, |set| set.linked.push(link));
        }
    };
    let mut every: Vec<&N> = Vec::new();
    for lead in leads {
        let folder = home.path().join("leads").join(lead.folder);
        std::fs::create_dir_all(&folder).expect("the lead's folder");
        let projects: Vec<PathBuf> = lead.projects.iter().map(|name| project(name)).collect();
        fake.save_lead(lead.id, &folder, lead.title, &projects);
        act(&n(lead.id, lead.title, lead.state));
        for stream in &lead.streams {
            fake.start_session(lead.id, stream.head.id, stream.head.title, Started::Idle);
            if !stream.workers.is_empty() {
                fake.set_agent(stream.head.id, "orchestrator");
            }
            every.push(&stream.head);
            for worker in &stream.workers {
                fake.start_session(stream.head.id, worker.id, worker.title, Started::Idle);
                fake.set_agent(worker.id, "pr-worker");
                every.push(worker);
            }
        }
    }
    for session in plain {
        let cwd = project(session.project);
        fake.save_session(session.session.id, &cwd, session.session.title);
        every.push(&session.session);
        for child in &session.children {
            fake.start_session(session.session.id, child.id, child.title, Started::Idle);
            every.push(child);
        }
    }
    for node in &every {
        act(node);
        link(node);
    }
    for node in every.iter().filter(|node| node.done) {
        fake.set_mark(node.id, &NewSessionMark::Done);
    }
    keep(fake, &["s1"]);
    let state = StateDb::in_memory();
    state.set(Key::SidebarWidth, &rems.to_string());
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        window: Some(size(px(1280.), px(1600.))),
        ..Machines::default()
    };
    let mut ui = Harness::open_on(name, daemon.target(), Some(daemon), machines, state);
    // The jobs and PRs come in separately. Wait for both before taking a shot.
    advance_until(&mut ui, Duration::from_secs(1), "the tree", |ui| {
        ui.label("session-local-lead-ui-activity").as_deref() == Some("3 need you · 3 of 7 merged")
            && ui
                .label("session-local-lead-rho-activity")
                .is_some_and(|label| label.starts_with("1 needs you"))
            && ui
                .label("session-local-lead-phone-activity")
                .is_some_and(|label| label.starts_with("1 failing"))
    });
    Tree {
        ui,
        _home: home,
        _projects: projects,
    }
}

/// Links can appear and disappear while the lead stays open. Neither
/// surface should turn a task with no links into merge progress.
#[test]
fn a_leads_progress_follows_links_without_changing_its_work() {
    use crate::session_list::{Progress, Rollup, Says, Status};
    use rho_ui_core::session_list::Check;
    let home = tempfile::tempdir().expect("a rho home");
    let folder = home.path().join("leads/release");
    std::fs::create_dir_all(&folder).expect("the lead's folder");
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_lead("team", &folder, "Coordinate the release", &[]);
    daemon.start_session("team", "orch", "Release", Started::Working);
    daemon.set_agent("orch", "orchestrator");
    daemon.start_session("orch", "audit", "Audit the release", Started::Idle);
    let machines = Machines {
        rho_home: Some(home.path().to_owned()),
        ..Machines::default()
    };
    let mut ui = Harness::open_on(
        "lead-progress",
        daemon.target(),
        Some(daemon),
        machines,
        StateDb::in_memory(),
    );
    let activity = "session-local-team-activity";
    let rollup = "agents-item-local-orch-rollup";
    ui.wait_until("the lead's activity", |window, _, _| {
        is_visible(window, activity)
    });
    ui.click_into_panel(activity);
    ui.wait_for_session("the lead", |s| s.id().as_str() == "team");
    ui.wait_until("the audit worker", |window, _, _| {
        is_visible(window, "agents-item-local-audit")
    });
    let before = ui.label(activity).expect("working lead");
    let working = Status::Working(None).word();
    ui.wait_for_label(rollup, &working);
    let progress = Progress::Merged { merged: 1, of: 2 };
    assert!(!before.contains(&Progress::Merged { merged: 0, of: 1 }.label()));
    let linked = Rollup {
        progress: Some(progress),
        state: None,
        check: Some(Check::Passed),
        says: Some(Says::Status(Status::Working(None))),
        under: None,
    }
    .label();
    ui.shot("audit");

    let worker = SessionId::from("audit");
    let mut first = linked_pr("github.com", 51, "Docs", PullRequestLinkOrigin::Agent);
    first.summary.as_mut().expect("a read link").state = Pr::Merged;
    let second = linked_pr("github.com", 52, "Code", PullRequestLinkOrigin::User);
    ui.fake()
        .edit_pull_requests(&worker, |set| set.linked.extend([first, second]));
    advance_until(&mut ui, Duration::from_secs(60), "both links", |ui| {
        ui.label(activity)
            .is_some_and(|label| label.contains(&progress.label()))
            && ui.label(rollup).as_deref() == Some(linked.as_str())
    });
    ui.shot("linked");
    ui.fake()
        .edit_pull_requests(&worker, |set| set.linked.clear());
    advance_until(
        &mut ui,
        Duration::from_secs(60),
        "both links removed",
        |ui| {
            ui.label(activity).as_ref() == Some(&before)
                && ui.label(rollup).as_deref() == Some(&*working)
        },
    );
    ui.click("agents-item-local-audit");
    ui.wait_for_session("the worker", |s| {
        s.id() == &worker && s.state() == &RunState::Idle
    });
}

/// One request opens the worker directly. Once a question held by a
/// session passes to the person too, the same click opens the lead's Agents.
#[test]
fn a_leads_activity_opens_the_requester_or_the_tree() {
    let mut tree = open("lead-rows", WIDE_REMS);
    let ui = &mut tree.ui;
    shots(ui, "wide");
    ui.act(|window, _| {
        for child in ["o-sidebar", "w-fold", "o-pwa", "s-fold"] {
            assert!(!is_visible(window, format!("session-local-{child}")));
        }
    });

    ui.click("session-local-lead-rho-activity");
    ui.wait_for_session("the worker needing approval", |session| {
        session.id().as_str() == "w-depth" && session.waits_on_person()
    });
    ui.wait_until("its lead highlighted", |window, _, _| {
        window
            .try_find("session-local-lead-rho")
            .is_some_and(|row| row.selected() == Some(true))
    });
    ui.shot("requester");

    ui.search_sidebar("Depth and budget limits");
    ui.wait_until("the worker highlighted in search", |window, _, _| {
        window
            .try_find("session-local-w-depth")
            .is_some_and(|row| row.selected() == Some(true))
            && !is_visible(window, "session-local-lead-rho")
    });
    shoot_settled(ui, "worker-search");
    ui.search_sidebar("");

    ui.fake().move_question("o-e2e", None);
    advance_until(ui, Duration::from_secs(1), "both requests", |ui| {
        ui.label("session-local-lead-rho-activity")
            .is_some_and(|label| label.starts_with("2 need you"))
    });
    ui.click_into_panel("session-local-lead-rho-activity");
    ui.wait_for_session("the lead", |session| session.id().as_str() == "lead-rho");
    ui.wait_until("both requests in Agents", |window, _, _| {
        is_visible(window, "agents-ask-local-w-depth-0")
            && is_visible(window, "agents-ask-local-o-e2e-0")
    });
    ui.shot("requests");
}

/// In the narrowest default sidebar, activity gets its own line. An idle
/// lead keeps its height on hover. Its actions and a plain session's
/// actions line up on their title rows.
#[test]
fn a_lead_row_fits_its_activity_in_a_narrow_sidebar() {
    let mut tree = open("lead-rows-narrow", NARROW_REMS);
    let ui = &mut tree.ui;
    shots(ui, "narrow");
    let idle = "session-local-lead-next";
    let rest = ui.bounds_of(idle);
    ui.act(|window, _| {
        let sidebar = window.find("sidebar").bounds();
        for lead in ["lead-ui", "lead-rho", "lead-phone"] {
            let id = format!("session-local-{lead}");
            let row = window.find(id.clone()).bounds();
            let projects = window.find(format!("{id}-project-names")).bounds();
            let activity = window.find(format!("{id}-activity")).bounds();
            assert!(rest.size.height < row.size.height, "{lead}");
            assert!(row.right() <= sidebar.right(), "{lead}");
            assert!(projects.bottom() <= activity.top(), "{lead}");
            assert!(
                activity.right() <= row.right() && activity.bottom() <= row.bottom(),
                "{lead}"
            );
        }
    });
    ui.act(|window, cx| window.hover(idle, cx));
    ui.wait_until("the lead's actions", |window, _, _| {
        is_visible(window, "settle")
    });
    assert_eq!(ui.bounds_of(idle), rest);
    ui.shot("hover");
    let snooze = ui.bounds_of("snooze").center() - rest.origin;
    let session = "session-local-p-docs";
    ui.act(|window, cx| window.hover(session, cx));
    ui.shot("session-hover");
    let target = ui.bounds_of(session).origin + snooze;
    ui.act(|window, cx| {
        window.pointer_down(target, MouseButton::Left, cx);
        window.pointer_up(target, MouseButton::Left, cx);
    });
    ui.wait_until("snooze durations on the session", |window, _, _| {
        is_visible(window, "snooze-4h")
    });
    ui.click(idle);
    ui.wait_for_session("the idle lead", |session| {
        session.id().as_str() == "lead-next"
    });
    assert_eq!(ui.bounds_of(idle).size, rest.size);
}

/// An orchestrator's Agents tab lists its workers, each with its PR and
/// what it comes to. A lead's lists its whole tree: what waits on the
/// person, then each workstream over its workers; a needs-you row opens
/// the asking session.
#[test]
fn the_panel_lists_an_orchestrators_workers_and_a_leads_tree() {
    let mut tree = open("lead-panel", WIDE_REMS);
    let ui = &mut tree.ui;
    ui.search_sidebar("Model picker groups");
    ui.click("session-local-o-picker");
    ui.wait_for_session("the orchestrator", |session| {
        session.id().as_str() == "o-picker"
    });
    ui.toggle_panel_key();
    let mut agents = false;
    ui.act(|window, _| agents = is_visible(window, "agents"));
    if !agents {
        ui.click("open-surface-agents");
    }
    ui.search_sidebar("");
    let workers = [
        ("w-keys", "#307, checks passing · Needs you"),
        ("w-docs", "#309, checks running · Working"),
        ("w-icons", "#310 · CI passed"),
    ];
    let item = |id: &str| format!("agents-item-local-{id}");
    ui.wait_until("the orchestrator's workers", |window, _, _| {
        workers
            .iter()
            .all(|(id, _)| is_visible(window, SharedString::from(item(id))))
    });
    for (worker, want) in workers {
        let got = ui.label(format!("{}-rollup", item(worker)));
        assert_eq!(got.as_deref(), Some(want), "{worker}");
    }
    ui.shot("orchestrator");

    ui.toggle_panel_key();
    ui.act(|window, cx| window.right_click("session-local-lead-ui", cx));
    click_menu_item(ui, "Open Agents");
    ui.wait_for_panel();
    ui.wait_for_session("the lead", |session| session.id().as_str() == "lead-ui");
    ui.wait_until("the lead's tree", |window, _, _| {
        ["agents-needs-you", "agents-workstreams"]
            .into_iter()
            .chain(["agents-ask-local-w-fold-0", "agents-item-local-o-sidebar"])
            .chain(["agents-item-local-w-cards"])
            .all(|id| is_visible(window, id))
    });
    let rollup = ui.label("agents-item-local-o-sidebar-rollup");
    assert_eq!(
        rollup.as_deref(),
        Some("1 of 2 merged, checks running · Needs you · 4 agents · 1 needs you · 2 working")
    );
    ui.act(|window, _| {
        let top = |id: &str| window.find(id.to_owned()).bounds().top();
        let left = |id: &str| window.find(format!("{id}-title")).bounds().left();
        assert!(top("agents-ask-local-w-fold-0") < top("agents-item-local-o-sidebar"));
        assert!(top("agents-item-local-o-sidebar") < top("agents-item-local-w-cards"));
        assert!(left("agents-item-local-w-cards") > left("agents-item-local-o-sidebar"));
    });
    ui.shot("lead");

    // Marked Done, a workstream with a worker that needs the user stays.
    ui.fake().finish("o-picker");
    ui.fake().set_mark("o-picker", &NewSessionMark::Done);
    ui.wait_for_label(
        "session-local-lead-ui-activity",
        "3 need you · 1 of 2 merged",
    );
    ui.act(|window, _| {
        for id in ["o-picker", "w-keys"] {
            assert!(
                is_visible(window, format!("agents-item-local-{id}")),
                "{id}"
            );
        }
    });

    // A needs-you row opens the asking worker.
    ui.click("agents-ask-local-w-fold-0");
    ui.wait_for_session("the asking worker", |session| {
        session.id().as_str() == "w-fold" && session.waits_on_person()
    });
}

/// Opens lead `id`'s Agents tab from its sidebar row's menu.
fn open_agents(ui: &mut Harness, id: &'static str) {
    let row: &'static str = Box::leak(format!("session-local-{id}").into_boxed_str());
    ui.act(|window, cx| window.right_click(row, cx));
    click_menu_item(ui, "Open Agents");
    ui.wait_for_panel();
    ui.wait_for_session("the lead", |session| session.id().as_str() == id);
}

/// A worker's PR number opens the worker with that PR showing, not just the
/// worker as the rest of its row does, and Back returns to the lead's tree.
/// A workstream of one worker says its number from its links, which opens
/// the same way.
#[test]
fn a_pull_requests_number_opens_it_and_back_returns_to_the_lead() {
    let mut tree = open("lead-pr", WIDE_REMS);
    let ui = &mut tree.ui;
    for (lead, worker, number, title) in [
        (
            "lead-ui",
            "w-icons",
            "agents-item-local-w-icons-pr",
            "Provider icons in the picker",
        ),
        (
            "lead-phone",
            "s-fold",
            "agents-item-local-s-fold-pr",
            "Fix the fold jump on resize",
        ),
    ] {
        open_agents(ui, lead);
        ui.wait_until("the worker's number", |window, _, _| {
            is_visible(window, number)
        });
        ui.act(|window, cx| window.hover(number, cx));
        ui.shot(&format!("{lead}-hover"));
        ui.click(number);
        ui.wait_for_session(worker, |session| session.id().as_str() == worker);
        ui.wait_for_label("pull-request-title", title);
        ui.settle();
        ui.shot(&format!("{lead}-opened"));
        ui.click("title-back");
        ui.wait_for_session("the lead again", |session| session.id().as_str() == lead);
        ui.wait_until("its tree", |window, _, _| is_visible(window, number));
    }
}

/// On the board a waiting session is one card, which holds its question. A
/// session too deep in the tree for a card still lists its question. In
/// either layout a long question wraps, up to three lines.
#[test]
fn a_waiting_session_is_on_the_board_once() {
    let mut tree = open("lead-asks", WIDE_REMS);
    let ui = &mut tree.ui;
    let fake = ui.fake();
    fake.start_session("w-cards", "deep", "Check the contrast", Started::Idle);
    fake.pose(
        "deep",
        Pose::Question(
            "The muted text on the selected card is under 4.5 to 1 in three of the light \
             themes. Should I darken the text everywhere, lighten the selected card in those \
             three themes only, or leave both and list the themes as known exceptions in the \
             guide until the next palette change?",
        ),
    );
    fake.start_session("lead-ui", "s-tag", "Tag the release", Started::Idle);
    fake.pose(
        "s-tag",
        Pose::Approval(
            "git tag -s v0.10.0 -m 'rho-ui 0.10.0' && git push origin v0.10.0 && gh release \
             create v0.10.0 --verify-tag --title 'rho-ui 0.10.0' --notes-file notes.md \
             --latest --discussion-category Announcements && gh run watch --exit-status",
        ),
    );
    open_agents(ui, "lead-ui");
    let deep = "agents-ask-local-deep-0";
    let sessions = ["w-fold", "o-sidebar", "w-keys", "s-tag"];
    advance_until(ui, Duration::from_secs(1), "every question", |ui| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                is_visible(window, deep)
                    && sessions
                        .iter()
                        .all(|id| is_visible(window, format!("agents-ask-local-{id}-0")))
            })
            .expect("window is open")
    });
    let short = ui
        .bounds_of("agents-ask-local-o-sidebar-0-question")
        .size
        .height;
    let long = ui.bounds_of("agents-ask-local-deep-0-question").size.height;
    assert_eq!(long, short * 3., "three lines");
    shots(ui, "list");
    ui.act(|window, cx| window.hover("agents-ask-local-deep-0-question", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("tooltip");

    ui.click("agents-layout");
    ui.settle();
    ui.act(|window, _| {
        for id in sessions {
            assert!(
                !is_visible(window, format!("agents-ask-local-{id}-0")),
                "{id}'s question on its own"
            );
            assert!(
                is_visible(window, format!("agents-item-local-{id}-ask-0")),
                "{id}'s question in its card"
            );
        }
        assert!(is_visible(window, deep), "it has no card");
    });
    shots(ui, "board");
    scale_window(ui, 100, (960., 1000.));
    ui.shot("board-narrow");
    scale_window(ui, 100, (1280., 1600.));
    ui.click("agents-item-local-w-fold-ask-0");
    ui.wait_for_session("the asking worker", |session| {
        session.id().as_str() == "w-fold" && session.waits_on_person()
    });
}

/// Once its open view saw a worker's request answered, its card drops it,
/// though the job list, which this daemon doesn't push, has yet to.
#[test]
fn an_answered_question_leaves_its_card_at_once() {
    let script = Script {
        jobs: JobLists::Polled,
        ..Script::default()
    };
    let mut tree = open_with("lead-answered", WIDE_REMS, script);
    let ui = &mut tree.ui;
    open_agents(ui, "lead-ui");
    ui.click("agents-layout");
    let ask = "agents-item-local-w-keys-ask-0";
    ui.wait_until("the question in its card", |window, _, _| {
        is_visible(window, ask)
    });
    ui.click(ask);
    ui.wait_until("the approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the answer taken", |session| !session.waits_on_person());
    ui.click("title-back");
    ui.wait_for_session("the lead", |session| session.id().as_str() == "lead-ui");
    // Not waited for: the next read of the jobs would drop it too.
    ui.act(|window, _| {
        assert!(is_visible(window, "agents-item-local-w-keys"));
        assert!(!is_visible(window, ask), "answered");
    });
}

/// The Leads and Sessions headers each fold their own rows away, by mouse
/// or keyboard, still saying how many need the user; a search shows them
/// anyway. The app opens with each as the user left it.
#[test]
fn the_leads_and_sessions_fold_apart_and_stay_folded_across_runs() {
    const LEAD: &str = "session-local-lead-ui";
    const SESSION: &str = "session-local-p-scroll";
    let Tree {
        mut ui,
        _home,
        _projects,
    } = open("sections-fold", WIDE_REMS);
    ui.fake()
        .pose("c-bisect", Pose::Question("Bisect further?"));
    ui.wait_until("the question", |window, _, _| {
        label_of(window, "session-local-p-scroll-agents")
            .is_some_and(|label| label.contains("needs you"))
    });
    ui.shot("open");

    ui.click("leads-header");
    ui.wait_until("the leads folded", |window, _, _| {
        !is_visible(window, LEAD) && is_visible(window, SESSION)
    });
    assert_eq!(
        ui.label("leads-header").as_deref(),
        Some("Leads · 2 need you")
    );
    // The list starts at the Leads header, whose folded rows Down skips.
    for key in ["secondary-p", "tab", "down", "enter"] {
        ui.act(|window, cx| window.press(key, cx));
    }
    ui.wait_until("the sessions folded", |window, _, _| {
        !is_visible(window, SESSION) && !is_visible(window, "session-local-p-docs")
    });
    assert_eq!(
        ui.label("sessions-header").as_deref(),
        Some("Sessions · 1 needs you")
    );
    let saved = |ui: &Harness| [Key::LeadsFold, Key::SessionsFold].map(|key| ui.state.get(key));
    let both = |leads: &str, sessions: &str| [leads, sessions].map(|fold| Some(fold.to_owned()));
    assert_eq!(saved(&ui), both("folded", "folded"));
    ui.shot("folded");

    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("rho-ui", cx));
    ui.wait_until("the matches", |window, _, _| {
        is_visible(window, LEAD) && is_visible(window, SESSION)
    });
    // Held open, a header neither folds nor stops the keyboard.
    ui.act(|window, cx| window.press("up", cx));
    let at = sidebar_keys::highlighted(&mut ui).expect("a match");
    assert!(at.starts_with("session-local-lead-"), "{at}");
    ui.click("sessions-header");
    ui.act(|window, _| {
        for header in ["leads-header", "sessions-header"] {
            assert_eq!(window.find(header).expanded(), None, "{header}");
        }
    });
    assert_eq!(saved(&ui), both("folded", "folded"));
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
    ui.wait_until("folded again once the search is cleared", |window, _, _| {
        !is_visible(window, LEAD) && !is_visible(window, SESSION)
    });

    let mut ui = ui.reopen("sections-fold-reopened");
    ui.wait_until("both, still folded", |window, _, _| {
        is_visible(window, "leads-header")
            && is_visible(window, "sessions-header")
            && !is_visible(window, LEAD)
            && !is_visible(window, SESSION)
    });
    ui.click("leads-header");
    ui.wait_until("the leads alone open", |window, _, _| {
        is_visible(window, LEAD) && !is_visible(window, SESSION)
    });
    assert_eq!(saved(&ui), both("open", "folded"));
    ui.click("sessions-header");
    ui.wait_until("the sessions open", |window, _, _| {
        is_visible(window, SESSION)
    });
    assert_eq!(saved(&ui), both("open", "open"));
}
