//! The session's title bar gives way as the main pane narrows: nothing in
//! it draws over anything else, over its edge, or into the right panel.

use super::*;
use crate::title_bar::Step;

/// The machine the lead runs on, by host, and its long label, which the
/// sidebar shows and the bar doesn't.
const HOST: &str = "workstation";
const MACHINE_LABEL: &str = "mjiang@workstation-lunar.cc.gatech.edu";

/// The bar's parts, by element ID, as a person reads them left to right.
const PARTS: [&str; 5] = [
    "title-projects",
    "title-project-names",
    "title-text",
    "title-pr",
    "session-menu",
];

/// The parts the bar keeps at every width.
const KEPT: [&str; 2] = ["title-pr", "session-menu"];

/// The lead's title, 57 characters.
const TITLE: &str = "Deploy the KUKA policy through the XR trajectory pipeline";

/// The share of [`TITLE`] the bar keeps before it gives up a part: 20 of its
/// 57 characters (`TITLE_LEAST_CHARS` in `title_bar.rs`).
const TITLE_KEEPS: f32 = 20. / 57.;

/// The most of the project names, 50 characters, that is still their least:
/// a stub of 3 (`STUB_CHARS` in `title_bar.rs`) and the ellipsis, as wide as
/// 8 at the most.
const NAMES_KEEP: f32 = 8. / 50.;

/// A window wide enough for the whole bar beside the right panel.
const WIDE: f32 = 1600.;

/// The narrowest window rho-ui allows (`window_min_size` in main.rs). Its
/// pane is 176 px beside the sidebar and panel the user opens again after
/// the window pushed them out ([`crate::window_fit`]).
const NARROWEST: u16 = 720;

/// A lead on a remote machine, in two long-named projects, its PR watched,
/// with the right panel open: at each width, the title bar's parts keep
/// apart, inside the bar, and the bar keeps out of the panel. The project
/// names give way harder than the title, and the PR pill goes compact
/// before the title is cut below 20 characters. At the narrowest, only the
/// PR pill and the ⋯ menu stay; widened again, the bar is whole.
#[test]
fn the_title_bar_gives_way_as_the_pane_narrows() {
    let (mut ui, _remote) = open_the_lead(TITLE);
    // Wide enough for every part whole: their natural widths.
    resize_to(&mut ui, 3600., Step::Whole);
    let width = |ui: &mut Harness, id: &'static str| f32::from(ui.bounds_of(id).size.width);
    let names_whole = width(&mut ui, "title-project-names");
    let title_whole = width(&mut ui, "title-text");
    let pill_whole = width(&mut ui, "title-pr");
    for (name, step) in [
        ("wide", Step::Whole),
        ("narrow", Step::Bare),
        ("medium", Step::Compact),
    ] {
        if step == Step::Whole {
            resize_to(&mut ui, WIDE, step);
        } else if step == Step::Bare {
            resize(&mut ui, f32::from(NARROWEST));
            hold_sides_open(&mut ui);
            settle_at(&mut ui, step);
        } else {
            widen_to(&mut ui, step);
        }
        ui.act(|window, _| assert_parts_apart(window, name, step));
        ui.shot(name);
        if step == Step::Bare {
            continue;
        }
        let (names, title) = (
            width(&mut ui, "title-project-names"),
            width(&mut ui, "title-text"),
        );
        // What each gave up, as a share of its whole width: the names give
        // up at least twice the title's share, until they are down to their
        // least.
        let (names_lost, title_lost) = (1. - names / names_whole, 1. - title / title_whole);
        assert!(
            names_lost >= 2. * title_lost || names <= names_whole * NAMES_KEEP,
            "{name}: the names ({names} of {names_whole}) give way at least twice as hard as the title ({title} of {title_whole})"
        );
        assert!(
            title >= title_whole * TITLE_KEEPS,
            "{name}: the title keeps about 20 characters: {title} of {title_whole}"
        );
        if step == Step::Compact {
            // The pill has its eye.
            assert!(width(&mut ui, "title-pr") < pill_whole);
            assert_eq!(
                ui.label("title-pr").as_deref(),
                Some("#12, checks failing, watched by the agent")
            );
        }
    }
    resize_to(&mut ui, WIDE, Step::Whole);
    ui.act(|window, _| assert_parts_apart(window, "wide again", Step::Whole));
}

/// A short title of wide letters ends before the PR pill as the bar widens:
/// it is whole, or narrower and so cut with an ellipsis, never as wide as
/// ever and clipped.
#[test]
fn a_short_wide_title_is_never_clipped() {
    let (mut ui, _remote) = open_the_lead("WWW MMM WWW MMM");
    let whole = ui.bounds_of("title-text").size.width;
    resize(&mut ui, f32::from(NARROWEST));
    hold_sides_open(&mut ui);
    let mut cut = 0;
    // From a bar with no room for the title to one with room for all of it.
    for width in (NARROWEST..=1100).step_by(10) {
        resize(&mut ui, f32::from(width));
        settle(&mut ui);
        ui.act(|window, _| {
            if !is_visible(window, "title-text") {
                return;
            }
            let title = window.find("title-text").bounds();
            let pill = window.find("title-pr").bounds();
            assert!(
                title.right() + px(8.) <= pill.left(),
                "{width}: the title {title:?} runs past the gap before the pill {pill:?}"
            );
            cut += usize::from(title.size.width < whole);
        });
    }
    assert!(cut > 0, "no width leaves the title short of room");
}

/// Opens the sidebar and the right panel that a narrow window pushed out,
/// which then stay, so the bar gets narrower than the window leaves it.
fn hold_sides_open(ui: &mut Harness) {
    ui.act(|window, cx| {
        window.press("secondary-b", cx);
        window.press("secondary-alt-b", cx);
    });
    ui.settle();
}

/// Makes the window `width` wide, and waits for the title bar to settle at
/// `step` ([`settle_at`]).
fn resize_to(ui: &mut Harness, width: f32, step: Step) {
    resize(ui, width);
    settle_at(ui, step);
}

/// Makes the window `width` wide.
fn resize(ui: &mut Harness, width: f32) {
    ui.act(|window, cx| {
        window.resize(size(px(width), px(800.)));
        window.bounds_changed(cx);
    });
}

/// Widens the window from the narrowest until the title bar settles at
/// `step`: at which width depends on the font.
fn widen_to(ui: &mut Harness, step: Step) {
    for width in (NARROWEST..1600).step_by(10) {
        resize(ui, f32::from(width));
        if settle(ui) == step {
            return;
        }
    }
    panic!("no width leaves the title bar at {step:?}");
}

/// Draws the title bar until it has settled, a step a frame and one to show
/// the last, and returns its step.
fn settle(ui: &mut Harness) -> Step {
    for _ in 0..4 {
        draw(ui);
    }
    draw(ui)
}

/// Waits for the title bar to settle at `step` and be drawn so. It draws as
/// live frames do, 16 ms apart, redrawing only what was notified, so a step
/// that redraws nothing never settles, and a pane that opens or shuts moves.
fn settle_at(ui: &mut Harness, step: Step) {
    let mut drawn_at = None;
    for _ in 0..20 {
        drawn_at = Some(draw(ui));
        if drawn_at == Some(step) {
            // The frame that took the last step measured; the next shows it.
            draw(ui);
            return;
        }
    }
    panic!("the title bar settled at {drawn_at:?}, not {step:?}");
}

/// Draws the next frame, and returns the title bar's step after it.
fn draw(ui: &mut Harness) -> Step {
    let app = ui.app.clone();
    ui.cx.advance_clock(Duration::from_millis(16));
    ui.cx.run_until_parked();
    ui.cx
        .update_window(ui.window, |_, window, cx| {
            window.draw(cx).clear(cx);
            let view = app.read(cx).active_session().expect("the lead is open");
            view.read(cx).title_step(cx)
        })
        .expect("window is open")
}

/// Opens the app on this machine and the workstation, whose lead `title`
/// works in two projects and watches its PR, and shows the lead with the
/// right panel open. Returns the workstation's daemon, which runs while the
/// harness does.
fn open_the_lead(title: &str) -> (Harness, FakeDaemon) {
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
        title,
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
            window: Some(size(px(WIDE), px(800.))),
            ..Machines::default()
        },
    );
    let row = SharedString::from(format!("session-{HOST}-lead"));
    ui.wait_until("the lead's row", |window, _, _| {
        is_visible(window, row.clone())
    });
    ui.act(|window, cx| window.click(row, cx));
    ui.cx.update(PanelLayout::show);
    ui.settle();
    ui.wait_until("the lead's title bar, whole", |window, _, _| {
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
const TABS: [&str; 2] = ["panel-tab-agents", "panel-tab-brief"];

/// The parts `step` shows, every one inside the title bar and no two
/// overlapping, and those it gives up gone; the bar ends where the right
/// panel, and its tabs, begin.
fn assert_parts_apart(window: &Window, width: &str, step: Step) {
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
    let shown = |part: &&str| step != Step::Bare || KEPT.contains(part);
    let (parts, gone): (Vec<&str>, Vec<&str>) = PARTS.into_iter().partition(shown);
    for part in gone {
        assert!(!is_visible(window, part), "{width}: {part} shows");
    }
    let parts: Vec<_> = parts
        .into_iter()
        .map(|part| {
            assert!(is_visible(window, part), "{width}: {part} is gone");
            (part, window.find(part).bounds())
        })
        .collect();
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
