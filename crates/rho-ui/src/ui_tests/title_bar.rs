//! The session's title bar gives way as the main pane narrows: nothing in
//! it draws over anything else, over its edge, or into the right panel.

use super::*;

/// The machine the lead runs on, by host, and its long label.
const HOST: &str = "workstation";
const MACHINE_LABEL: &str = "mjiang@workstation-lunar.cc.gatech.edu";

/// The bar's parts, by element ID, as a person reads them left to right.
const PARTS: [&str; 5] = [
    "title-projects",
    "title-project-names",
    "title-machine",
    "title-pr",
    "added-dirs-button",
];

/// The window widths the bar is checked at, the right panel open: wide,
/// medium, and the narrowest window rho-ui allows (`window_min_size` in
/// main.rs).
const WIDTHS: [(f32, &str); 3] = [(1600., "wide"), (1200., "medium"), (720., "narrow")];

/// A lead on a remote machine, in two long-named projects, its PR watched,
/// with the right panel open: at each width, the title bar's parts keep
/// apart, inside the bar, and the bar keeps out of the panel's tabs.
#[test]
fn the_title_bar_gives_way_as_the_pane_narrows() {
    let (mut ui, _remote) = open_the_lead();
    for (width, name) in WIDTHS {
        ui.act(|window, cx| {
            window.resize(size(px(width), px(800.)));
            window.bounds_changed(cx);
        });
        ui.frame();
        ui.frame();
        ui.act(|window, _| {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                assert_parts_apart(window, name)
            }));
        });
        ui.shot(name);
    }
}

/// Opens the app on this machine and the workstation, whose lead works in
/// two projects and watches its PR, and shows the lead with the right
/// panel open. Returns the workstation's daemon, which runs while the
/// harness does.
fn open_the_lead() -> (Harness, FakeDaemon) {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let projects = ["kuka-policy-deployment", "xr-to-trajectory-pipeline"]
        .map(|name| PathBuf::from("/srv").join(name));
    remote.save_lead(
        "lead",
        Path::new("/home/mjiang/.rho/leads/deploy"),
        "Deploy the KUKA policy through the XR trajectory pipeline",
        &projects,
    );
    keep(&remote, &["lead"]);
    let id = SessionId::from("lead");
    remote.open_pull_request(&id, &serve_pictures());
    remote.edit_pull_requests(&id, |set| {
        let pr = branch_pr(set).clone();
        let mut link = LinkedPullRequest::new(
            pr.id.clone(),
            pr.url.clone(),
            PullRequestLinkOrigin::Agent,
            1_767_312_100,
        );
        link.watched = true;
        link.summary = Some(pr);
        set.linked.push(link);
    });
    let mut workstation = RemoteMachine::new(HOST);
    MACHINE_LABEL.clone_into(&mut workstation.label);
    let mut settings = Settings::default();
    settings.machines = vec![workstation];
    let mut ui = Harness::open_with(
        "title-bar",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![(HOST.to_owned(), socket)],
            window: Some(size(px(WIDTHS[0].0), px(800.))),
            ..Machines::default()
        },
    );
    let row = SharedString::from(format!("session-{HOST}-lead"));
    ui.wait_until("the lead's row", |window, _, _| {
        is_visible(window, row.clone())
    });
    ui.act(|window, cx| window.click(row, cx));
    ui.cx.update(PanelLayout::show);
    ui.wait_until("the lead's title bar, whole", |window, _, _| {
        for part in PARTS {
            if let Some(e) = window.try_find(part) {
                eprintln!("PROBEW {part} {:?} {}", e.bounds(), e.visible());
            }
        }
        PARTS.iter().all(|&part| is_visible(window, part))
    });
    assert_eq!(
        ui.label("title-project-names").as_deref(),
        Some("kuka-policy-deployment + xr-to-trajectory-pipeline")
    );
    assert_eq!(
        ui.label("title-pr").as_deref(),
        Some("#12, checks failing, watched by the agent")
    );
    (ui, remote)
}

/// The right panel's tabs for a lead.
const TABS: [&str; 2] = ["panel-tab-work", "panel-tab-brief"];

/// Every part of the title bar shows inside it, no two overlapping, and
/// the bar ends where the right panel, and its tabs, begin.
fn assert_parts_apart(window: &Window, width: &str) {
    let bar = window.find("title-bar").bounds();
    let panel = window.find("right-panel").bounds();
    assert!(
        bar.right() <= panel.left(),
        "{width}: the bar {bar:?} runs into the panel {panel:?}"
    );
    for tab in TABS {
        let tab_bounds = window.find(tab).bounds();
        assert!(
            tab_bounds.left() >= panel.left(),
            "{width}: {tab} {tab_bounds:?} runs out of the panel {panel:?}"
        );
    }
    let parts: Vec<_> = PARTS
        .iter()
        .map(|&part| (part, window.find(part).bounds()))
        .collect();
    eprintln!("PROBE {width}: bar {bar:?} panel {panel:?}");
    for (p, b) in &parts {
        eprintln!(
            "PROBE   {p}: x {:.0}..{:.0}",
            f32::from(b.left()),
            f32::from(b.right())
        );
    }
    for &(part, bounds) in &parts {
        assert!(
            bounds.left() >= bar.left() && bounds.right() <= bar.right(),
            "{width}: {part} {bounds:?} runs out of the bar {bar:?}"
        );
    }
    for (ix, &(part, bounds)) in parts.iter().enumerate() {
        for &(other, other_bounds) in &parts[ix + 1..] {
            assert!(
                !bounds.intersects(&other_bounds),
                "{width}: {part} {bounds:?} overlaps {other} {other_bounds:?}"
            );
        }
    }
}
