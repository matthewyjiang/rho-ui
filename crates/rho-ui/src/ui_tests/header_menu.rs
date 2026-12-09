//! The title bar's ⋯ menu opens the surfaces the right panel doesn't
//! list while the session has something in them, and the session's
//! projects or added directories; the panel lists the work surfaces, under
//! a lead's own.

use super::*;
use crate::right_panel::Surface;

/// The surfaces the panel lists for a plain session, top to bottom.
const WORK: [&str; 5] = [
    "open-surface-files",
    "open-surface-browser",
    "open-surface-diff",
    "open-surface-terminal",
    "open-surface-side-chat",
];

/// Those the ⋯ menu or the composer's context ring opens instead, as the
/// panel never lists them.
const UNLISTED: [&str; 6] = [
    "open-surface-agents",
    "open-surface-pull-request",
    "open-surface-background",
    "open-surface-context",
    "open-surface-history",
    "open-surface-hooks",
];

/// Opens the app on a plain session and a lead, both with a PR.
fn open_both(name: &'static str) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    let projects = ["rho", "rho-ui"].map(|name| PathBuf::from("/srv").join(name));
    daemon.save_lead(
        "lead",
        Path::new("/home/me/.rho/leads/release"),
        "Ship the release",
        &projects,
    );
    daemon.save_session("plain", Path::new("/srv/rho-ui"), "Fix the parser");
    keep(&daemon, &["lead", "plain"]);
    for id in ["lead", "plain"] {
        daemon.open_pull_request(&SessionId::from(id), &serve_pictures());
    }
    Harness::open(name, daemon.target(), Some(daemon), Projects::default())
}

/// Shows session `id`, its PR found, with the right panel open.
fn show(ui: &mut Harness, id: &str) {
    let row = SharedString::from(format!("session-local-{id}"));
    ui.wait_until("its row", |window, _, _| is_visible(window, row.clone()));
    ui.act(|window, cx| window.click(row, cx));
    ui.cx.update(PanelLayout::show);
    ui.wait_until("its PR pill", |window, _, _| is_visible(window, "title-pr"));
    ui.settle();
}

/// The tops of the panel's rows `ids`, which must all show.
fn row_tops(window: &Window, ids: &[&'static str]) -> Vec<Pixels> {
    ids.iter()
        .map(|&id| {
            assert!(is_visible(window, id), "{id} is listed");
            window.find(id).bounds().top()
        })
        .collect()
}

/// A plain session's panel lists the work surfaces alone. Idle and without
/// agents, its ⋯ menu lists Pull request, History and Hooks, which open in
/// the panel by click or by keyboard, and its directories, which open
/// under the button.
#[test]
fn the_header_menu_opens_what_the_panel_does_not_list() {
    let mut ui = open_both("header-menu");
    show(&mut ui, "plain");
    ui.act(|window, _| {
        let tops = row_tops(window, &WORK);
        assert!(
            tops.is_sorted(),
            "Files, Browser, Changes, Terminal, Side chat"
        );
        for moved in UNLISTED.into_iter().chain(["open-surface-brief"]) {
            assert!(!is_visible(window, moved), "{moved} isn't listed");
        }
    });
    assert_eq!(ui.label("open-surface-diff").as_deref(), Some("Changes"));
    ui.shot("rest");

    ui.click("session-menu");
    ui.wait_until("the menu", |window, _, _| !menu_labels(window).is_empty());
    ui.act(|window, _| {
        assert_eq!(
            menu_labels(window),
            ["Pull request", "History", "Hooks", "Add directories"]
        );
    });
    ui.shot("menu");
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the menu to close", |window, _, _| {
        menu_labels(window).is_empty()
    });

    // Down to the second item, History, and Enter opens it.
    ui.click("session-menu");
    ui.wait_until("the menu", |window, _, _| !menu_labels(window).is_empty());
    ui.act(|window, cx| {
        for _ in 0..2 {
            window.press("down", cx);
        }
        window.press("enter", cx);
    });
    ui.wait_until("History's tab", |window, cx, app| {
        is_visible(window, "panel-tab-history") && app.panel_tabs(cx) == [Surface::History]
    });

    // A click opens Hooks beside it, with the panel hidden first.
    ui.toggle_panel_key();
    open_from_menu(&mut ui, "Hooks");
    ui.wait_for_panel();
    ui.wait_until("Hooks' tab", |window, cx, app| {
        is_visible(window, "panel-tab-hooks")
            && app.panel_tabs(cx) == [Surface::History, Surface::Hooks]
    });

    open_from_menu(&mut ui, "Add directories");
    ui.wait_until("the directories' list", |window, _, _| {
        is_visible(window, "added-dirs-input")
    });
    let (menu, input) = (
        ui.bounds_of("session-menu"),
        ui.bounds_of("added-dirs-input"),
    );
    assert!(input.top() > menu.bottom(), "it opens under ⋯");
    ui.shot("dirs");
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the list to close", |window, _, _| {
        !is_visible(window, "added-dirs-input")
    });

    // Left open as a new session's draft takes the pane, it comes back
    // closed.
    open_from_menu(&mut ui, "Add directories");
    ui.wait_until("the directories' list", |window, _, _| {
        is_visible(window, "added-dirs-input")
    });
    ui.act(|window, cx| window.press("secondary-n", cx));
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    show(&mut ui, "plain");
    ui.act(|window, _| assert!(!is_visible(window, "added-dirs-input")));
}

/// A lead's panel lists its own Agents and Brief above the work surfaces,
/// and its ⋯ menu leaves Agents out and names its projects.
#[test]
fn a_leads_panel_lists_its_own_surfaces_first() {
    let mut ui = open_both("header-menu-lead");
    show(&mut ui, "lead");
    ui.wait_until("its own tabs", |_, cx, app| {
        app.panel_tabs(cx) == [Surface::Agents, Surface::Brief]
    });
    for tab in ["agents", "brief"] {
        let (id, close) = (
            SharedString::from(format!("panel-tab-{tab}")),
            SharedString::from(format!("close-panel-tab-{tab}")),
        );
        ui.act(|window, cx| window.hover(id, cx));
        ui.settle();
        ui.act(|window, cx| window.click(close, cx));
        ui.settle();
    }
    ui.act(|window, _| {
        let ids = [&["open-surface-agents", "open-surface-brief"][..], &WORK].concat();
        assert!(row_tops(window, &ids).is_sorted(), "the lead's own first");
    });
    ui.shot("list");

    ui.click("session-menu");
    ui.wait_until("the menu", |window, _, _| !menu_labels(window).is_empty());
    ui.act(|window, _| {
        assert_eq!(
            menu_labels(window),
            ["Pull request", "History", "Hooks", "2 projects"]
        );
    });
    ui.shot("menu");
}

/// While a session's process runs, its ⋯ menu offers Background work and
/// says how many run; the item opens the process in the panel.
#[test]
fn the_header_menu_offers_background_work_while_it_runs() {
    let mut ui = Harness::start("header-menu-work", Script::default());
    new_session_with(&mut ui, "background");
    ui.wait_for_session("the turn to end with its process running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    ui.click("session-menu");
    ui.wait_until("the menu", |window, _, _| !menu_labels(window).is_empty());
    ui.shot("menu");
    ui.act(|window, _| {
        assert_eq!(
            menu_labels(window),
            [
                "Pull request",
                "Background work · 1 running",
                "History",
                "Hooks",
                "Add directories"
            ]
        );
    });
    click_menu_item(&mut ui, "Background work · 1 running");
    ui.wait_for_panel();
    ui.wait_until("the process in the panel", |window, cx, app| {
        is_visible(window, "panel-background-0") && app.panel_tabs(cx) == [Surface::Background]
    });
}
