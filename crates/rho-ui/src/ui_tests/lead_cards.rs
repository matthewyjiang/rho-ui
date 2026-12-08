//! An active lead's card: the requests under it that wait on the person,
//! its workstreams with their rollups, and the line over the finished ones,
//! on a fake daemon tree of leads, orchestrators and workers.

use rho_ui_core::fake_daemon::Pose;
use rho_ui_core::{PullRequestRollup as Ci, PullRequestState as Pr};

use super::*;
use crate::design;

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

/// Three leads over five orchestrators, sixteen workers in mixed states and
/// a worker on its own; then plain sessions, one with sessions it started.
fn busy() -> (Vec<Lead>, Vec<Plain>) {
    use S::{Idle, Working};
    let leads = vec![ui_lead(), rho_lead(), phone_lead()];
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
        state: S::Working,
        streams: vec![solo(
            n("s-fold", "Fix the fold jump on resize", S::Idle).pr(320, Pr::Open, Ci::Pending),
        )],
    }
}

/// The app open on a fake daemon holding `leads` and `plain`, the sidebar
/// `rems` wide, once `ready` says the daemon's reads are in.
struct Tree {
    ui: Harness,
    _home: tempfile::TempDir,
    _projects: tempfile::TempDir,
}

fn open(
    name: &'static str,
    rems: f32,
    (leads, plain): &(Vec<Lead>, Vec<Plain>),
    ready: fn(&mut Harness) -> bool,
) -> Tree {
    let home = tempfile::tempdir().expect("a rho home");
    let projects = tempfile::tempdir().expect("projects");
    let project = |name: &str| {
        let dir = projects.path().join(name);
        std::fs::create_dir_all(&dir).expect("a project");
        platform::canonicalize(&dir).expect("the project")
    };
    let daemon = FakeDaemon::start(Script::default());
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
    advance_until(&mut ui, Duration::from_secs(1), "the tree", ready);
    Tree {
        ui,
        _home: home,
        _projects: projects,
    }
}

/// [`busy`]'s tree is in once each daemon read is: the jobs' questions
/// and the PRs.
fn busy_ready(ui: &mut Harness) -> bool {
    ui.label(rollup("s-fold"))
        .is_some_and(|label| label.starts_with("#320"))
        && ui.label(ask("w-fold", 0)).is_some()
}

fn row(id: &str) -> String {
    format!("session-local-{id}")
}

fn rollup(id: &str) -> String {
    format!("session-local-{id}-rollup")
}

fn ask(id: &str, ix: usize) -> String {
    format!("ask-local-{id}-{ix}")
}

impl Harness {
    fn shown(&mut self, id: &str) -> bool {
        let id = SharedString::from(id.to_owned());
        self.cx
            .update_window(self.window, |_, window, _| is_visible(window, id))
            .expect("window is open")
    }

    fn click_id(&mut self, id: &str) {
        self.click(Box::leak(id.to_owned().into_boxed_str()));
    }
}

/// A lead's card shows what waits on the person under it, the question
/// first, and one row per workstream with its rollup; never a worker. A
/// question a session holds isn't the person's until rho moves it to
/// them. Finished workstreams fold into one line, and a needs-you row
/// opens the asking session. Each row lights as wide as a plain one.
#[test]
fn a_lead_card_shows_what_needs_you_and_its_workstreams() {
    let mut tree = open("lead-cards", WIDE_REMS, &busy(), busy_ready);
    let ui = &mut tree.ui;
    ui.shot("wide");

    // Workers show only in the panel.
    for worker in ["w-cards", "w-group", "w-chain", "w-rig"] {
        assert!(!ui.shown(&row(worker)), "{worker} isn't in the sidebar");
    }
    let rollups = [
        ("o-sidebar", "1 of 4 merged · Needs you"),
        ("o-picker", "2 of 5 merged · Needs you"),
        ("o-agent", "0 of 4 merged · Needs you"),
        ("o-e2e", "1 of 3 merged · Asking"),
        ("s-fold", "#320 · CI running"),
    ];
    for (stream, want) in rollups {
        assert_eq!(ui.label(rollup(stream)).as_deref(), Some(want), "{stream}");
    }
    // The person's requests, each once; held questions aren't.
    let asks = [
        ("o-sidebar", "Merge #328 before the tag?"),
        ("w-fold", "Keep the done line folded by default?"),
        ("w-keys", "Run cargo test -p rho-ui picker?"),
        ("w-depth", "Run git push --force-with-lease?"),
    ];
    for (asker, question) in asks {
        assert_eq!(
            ui.label(ask(asker, 0)).as_deref(),
            Some(question),
            "{asker}"
        );
        assert!(!ui.shown(&ask(asker, 1)));
    }
    for holder_asks in ["w-chain", "o-e2e"] {
        assert!(
            !ui.shown(&ask(holder_asks, 0)),
            "{holder_asks} asks a session"
        );
    }

    // The finished one folds into its line until opened.
    assert!(!ui.shown(&row("o-pwa")));
    assert_eq!(
        ui.label("session-local-lead-ui-done").as_deref(),
        Some("1 done")
    );
    ui.click_id("session-local-lead-ui-done");
    ui.wait_until("the finished workstream", |window, _, _| {
        is_visible(window, SharedString::from(row("o-pwa")))
    });
    assert_eq!(
        ui.label(rollup("o-pwa")).as_deref(),
        Some("2 of 2 merged · Done")
    );
    ui.shot("done-open");
    // Every row of a card, whatever it is, lights as wide as a plain row.
    ui.act(|window, _| {
        let at = |id: String| window.find(id).bounds();
        let plain = at(row("p-scroll"));
        for id in [
            ask("w-fold", 0),
            row("o-pwa"),
            "session-local-lead-ui-done".into(),
        ] {
            let highlight = at(id);
            assert_eq!(
                (highlight.left(), highlight.right()),
                (plain.left(), plain.right()),
                "{highlight:?} as wide as {plain:?}"
            );
        }
    });

    // The lead's turn ends without answering the orchestrator's question:
    // it is the person's now.
    ui.fake().move_question("o-e2e", None);
    ui.wait_until("the question moved to the person", |window, _, _| {
        is_visible(window, SharedString::from(ask("o-e2e", 0)))
    });
    assert_eq!(
        ui.label(rollup("o-e2e")).as_deref(),
        Some("1 of 3 merged · Needs you")
    );

    // A needs-you row opens the asking session, which shows its question.
    ui.click_id(&ask("w-fold", 0));
    ui.wait_for_session("the asking worker", |session| {
        session.id().as_str() == "w-fold" && session.waits_on_person()
    });
}

/// The same card in the narrowest default sidebar, 288 px: each row keeps
/// its title, and what follows it, inside the card. A plain session's
/// started rows keep their PR mark; a runtime gives way first.
#[test]
fn a_lead_card_fits_a_narrow_sidebar() {
    let mut tree = open("lead-cards-narrow", NARROW_REMS, &busy(), busy_ready);
    let ui = &mut tree.ui;
    ui.fake().run_on_claude("c-jank");
    ui.click("session-local-p-scroll-fold");
    ui.wait_until("the started rows", |window, _, _| {
        is_visible(window, "session-local-c-jank-pr")
    });
    ui.shot("narrow");
    let streams = ["o-sidebar", "o-picker", "o-agent", "o-e2e", "s-fold"];
    let asks = ["o-sidebar", "w-fold", "w-keys", "w-depth"];
    ui.act(|window, _| {
        let at = |id: String| window.find(id).bounds();
        let sidebar = at("sidebar".to_owned());
        let lines = streams
            .iter()
            .map(|id| (row(id), format!("{}-title", row(id)), rollup(id)))
            .chain(asks.iter().map(|id| {
                let ask = ask(id, 0);
                (ask.clone(), ask.clone(), format!("{ask}-asker"))
            }));
        for (row, title, under) in lines {
            let (row, title, under) = (at(row), at(title), at(under));
            assert!(row.right() <= sidebar.right(), "{row:?} in {sidebar:?}");
            assert!(title.right() <= row.right(), "{title:?} in {row:?}");
            assert!(under.right() <= row.right(), "{under:?} in {row:?}");
        }
        let child = row("c-jank");
        let title = at(format!("{child}-title"));
        let pr = at(format!("{child}-pr"));
        assert!(title.right() <= pr.left(), "{title:?} before {pr:?}");
        assert!(pr.right() <= at(child.clone()).right(), "the PR mark stays");
        if is_visible(window, format!("{child}-runtime")) {
            let least = design::ROW_TITLE_LEAST.to_pixels(window.rem_size());
            assert!(title.size.width >= least - px(0.5), "{title:?}");
        }
    });
}

/// An orchestrator's Agents tab lists its workers, each with its PR and
/// what it comes to. A lead's lists its whole tree: what waits on the
/// person, then each workstream over its workers; a needs-you row opens
/// the asking session.
#[test]
fn the_panel_lists_an_orchestrators_workers_and_a_leads_tree() {
    let mut tree = open("lead-panel", WIDE_REMS, &busy(), busy_ready);
    let ui = &mut tree.ui;
    ui.click_id(&row("o-picker"));
    ui.wait_for_session("the orchestrator", |session| {
        session.id().as_str() == "o-picker"
    });
    ui.toggle_panel_key();
    if !ui.shown("agents") {
        ui.click("open-surface-agents");
    }
    let workers = [
        ("w-keys", "#307 · Needs you"),
        ("w-docs", "#309 · Working"),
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

    ui.click_id(&row("lead-ui"));
    ui.wait_for_session("the lead", |session| session.id().as_str() == "lead-ui");
    ui.wait_until("the lead's tree", |window, _, _| {
        ["agents-needs-you", "agents-workstreams"]
            .into_iter()
            .chain(["agents-ask-local-w-fold-0", "agents-item-local-o-sidebar"])
            .chain(["agents-item-local-w-cards"])
            .all(|id| is_visible(window, id))
    });
    let rollup = ui.label("agents-item-local-o-sidebar-rollup");
    assert_eq!(rollup.as_deref(), Some("1 of 4 merged · Needs you"));
    ui.act(|window, _| {
        let top = |id: &str| window.find(id.to_owned()).bounds().top();
        let left = |id: &str| window.find(format!("{id}-title")).bounds().left();
        assert!(top("agents-ask-local-w-fold-0") < top("agents-item-local-o-sidebar"));
        assert!(top("agents-item-local-o-sidebar") < top("agents-item-local-w-cards"));
        assert!(left("agents-item-local-w-cards") > left("agents-item-local-o-sidebar"));
    });
    ui.shot("lead");

    // A needs-you row opens the asking worker.
    ui.click("agents-ask-local-w-fold-0");
    ui.wait_for_session("the asking worker", |session| {
        session.id().as_str() == "w-fold" && session.waits_on_person()
    });
}

/// The Leads header folds the cards away, still saying how many leads
/// need the user; a search shows them anyway. The app opens with the
/// leads as the user left them.
#[test]
fn the_leads_fold_and_stay_folded_across_runs() {
    let Tree {
        mut ui,
        _home,
        _projects,
    } = open("leads-fold", WIDE_REMS, &busy(), busy_ready);
    ui.shot("open");

    ui.click("leads-header");
    ui.wait_until("the leads folded", |window, _, _| {
        !is_visible(window, SharedString::from(row("lead-ui")))
            && is_visible(window, SharedString::from(row("p-scroll")))
    });
    assert!(!ui.shown(&ask("w-fold", 0)), "a folded card hides its asks");
    assert_eq!(
        ui.label("leads-header").as_deref(),
        Some("Leads · 2 need you")
    );
    assert_eq!(ui.state.get(Key::LeadsFold).as_deref(), Some("folded"));
    ui.shot("folded");

    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("Ship", cx));
    ui.wait_until("the matching lead", |window, _, _| {
        is_visible(window, SharedString::from(row("lead-ui")))
    });
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
    ui.wait_until("folded again once the search is cleared", |window, _, _| {
        !is_visible(window, SharedString::from(row("lead-ui")))
    });

    let mut ui = ui.reopen("leads-fold-reopened");
    ui.wait_until("the leads, still folded", |window, _, _| {
        is_visible(window, "leads-header")
            && is_visible(window, SharedString::from(row("p-scroll")))
            && !is_visible(window, SharedString::from(row("lead-ui")))
    });
    ui.click("leads-header");
    ui.wait_until("the leads open", |window, _, _| {
        is_visible(window, SharedString::from(row("lead-ui")))
    });
    assert_eq!(ui.state.get(Key::LeadsFold).as_deref(), Some("open"));
}

/// A lead over two orchestrators, beside a plain session. Nothing in the
/// tree works, so the lead offers its actions on hover.
fn two_streams() -> (Vec<Lead>, Vec<Plain>) {
    use S::Idle;
    let lead = Lead {
        id: "lead-two",
        title: "Coordinating the next releases",
        folder: "coordinating-the-next-releases",
        projects: &["rho", "rho-ui"],
        state: Idle,
        streams: vec![
            orchestrator(
                n("o-agents", "Build rho-ui Agents view and releases", Idle),
                vec![n("w-list", "List agents", Idle)],
            ),
            orchestrator(
                n("o-cross", "Cross-machine rho daemon sessions", Idle),
                vec![n("w-peer", "Reach a peer daemon", Idle)],
            ),
        ],
    };
    let plain = Plain {
        session: n("p-plain", "Tighten the transcript scroll", Idle),
        project: "rho-ui",
        children: Vec::new(),
    };
    (vec![lead], vec![plain])
}

fn two_streams_ready(ui: &mut Harness) -> bool {
    ["o-agents", "o-cross"]
        .iter()
        .all(|id| ui.label(rollup(id)).is_some())
}

/// Where a lead card's rows and its neighbours sit, as drawn.
#[derive(Debug, PartialEq)]
struct Rhythm {
    leads_header: Bounds<Pixels>,
    sessions_header: Bounds<Pixels>,
    plain: Bounds<Pixels>,
    lead: Bounds<Pixels>,
    lead_projects: Bounds<Pixels>,
    /// Each workstream's highlight, title and rollup, top to bottom.
    streams: Vec<(Bounds<Pixels>, Bounds<Pixels>, Bounds<Pixels>)>,
}

impl Harness {
    fn rhythm(&mut self, streams: &[&str]) -> Rhythm {
        let mut rhythm = None;
        self.act(|window, _| {
            let at = |id: String| window.find(id).bounds();
            let mut streams: Vec<_> = streams
                .iter()
                .map(|id| {
                    (
                        at(row(id)),
                        at(format!("{}-title", row(id))),
                        at(rollup(id)),
                    )
                })
                .collect();
            streams.sort_by(|a, b| f32::from(a.0.top()).total_cmp(&f32::from(b.0.top())));
            rhythm = Some(Rhythm {
                leads_header: at("leads-header".to_owned()),
                sessions_header: at("sessions-header".to_owned()),
                plain: at(row("p-plain")),
                lead: at(row("lead-two")),
                lead_projects: at(format!("{}-projects", row("lead-two"))),
                streams,
            });
        });
        rhythm.expect("measured")
    }
}

/// A lead card's rows keep one rhythm: their highlights as wide as a plain
/// session's, the same space between each, their text padded alike, and as
/// much space over the lead as under the last row. Hovering or opening a
/// row moves none of them.
#[test]
fn a_lead_cards_rows_keep_one_rhythm() {
    let streams = ["o-agents", "o-cross"];
    let mut tree = open("lead-rhythm", WIDE_REMS, &two_streams(), two_streams_ready);
    let ui = &mut tree.ui;
    ui.shot("rest");
    let rest = ui.rhythm(&streams);
    let Rhythm {
        leads_header,
        sessions_header,
        plain,
        lead,
        lead_projects,
        streams: rows,
    } = &rest;
    let highlights = std::iter::once(lead).chain(rows.iter().map(|(row, ..)| row));
    for highlight in highlights.clone() {
        assert_eq!(
            (highlight.left(), highlight.right()),
            (plain.left(), plain.right()),
            "{highlight:?} as wide as {plain:?}"
        );
    }
    let boxes: Vec<_> = highlights.collect();
    let gaps: Vec<Pixels> = boxes
        .windows(2)
        .map(|w| w[1].top() - w[0].bottom())
        .collect();
    assert!(gaps.windows(2).all(|w| w[0] == w[1]), "gaps {gaps:?}");
    let pad = lead_projects.top() - lead.top();
    for (row, title, rollup) in rows {
        assert_eq!(title.top() - row.top(), pad, "{title:?} in {row:?}");
        assert_eq!(row.bottom() - rollup.bottom(), pad, "{rollup:?} in {row:?}");
    }
    let last = rows.last().expect("two workstreams").0;
    assert_eq!(
        lead.top() - leads_header.bottom(),
        sessions_header.top() - last.bottom(),
        "over the lead as under the last row"
    );

    ui.act(|window, cx| window.hover(row("lead-two"), cx));
    ui.wait_until(
        "the lead's actions in place of its status",
        |window, _, _| is_visible(window, "settle"),
    );
    assert_eq!(ui.rhythm(&streams), rest, "hovering the lead");
    ui.act(|window, cx| window.hover(row("o-cross"), cx));
    ui.wait_until("the lead's status back", |window, _, _| {
        !is_visible(window, "settle")
    });
    ui.shot("hover");
    assert_eq!(ui.rhythm(&streams), rest, "hovering a workstream");
    ui.click_id(&row("o-cross"));
    ui.wait_for_session("the workstream", |session| {
        session.id().as_str() == "o-cross"
    });
    assert_eq!(ui.rhythm(&streams), rest, "a workstream open");
}
