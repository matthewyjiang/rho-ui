//! The right panel lists the session's surfaces in groups, a lead's own
//! first, and the title bar's ⋯ menu opens none of them: it has what to do
//! with the session.

use gpui_kit::Focusable as _;

use super::*;
use crate::right_panel::Surface;

/// The surfaces the panel lists for a plain session, a line for each group,
/// top to bottom.
const GROUPS: [&[&str]; 3] = [
    &[
        "open-surface-files",
        "open-surface-diff",
        "open-surface-pull-request",
    ],
    &["open-surface-terminal", "open-surface-browser"],
    &[
        "open-surface-side-chat",
        "open-surface-shared",
        "open-surface-history",
    ],
];

/// Opens the app on a plain session and a lead.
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
    Harness::open(name, daemon.target(), Some(daemon), Projects::default())
}

/// Shows session `id`, with the right panel open.
fn show(ui: &mut Harness, id: &str) {
    let row = SharedString::from(format!("session-local-{id}"));
    ui.wait_until("its row", |window, _, _| is_visible(window, row.clone()));
    ui.act(|window, cx| window.click(row, cx));
    ui.cx.update(PanelLayout::show);
    ui.wait_for_session(id, |session| session.id().as_str() == id);
    ui.wait_for_panel();
}

/// Checks that the panel lists `groups`, top to bottom.
fn assert_listed(window: &Window, groups: &[&[&'static str]]) {
    let tops: Vec<_> = groups
        .concat()
        .into_iter()
        .map(|id| {
            assert!(is_visible(window, id), "{id} is listed");
            window.find(id).bounds().top()
        })
        .collect();
    assert!(tops.is_sorted(), "{tops:?}");
}

/// A plain session's panel lists its surfaces in groups, Agents and
/// Background work not while it has none, and + those without a tab. Its ⋯
/// menu opens its directories under the button, by click or by keyboard.
#[test]
fn a_plain_sessions_panel_lists_its_surfaces_in_groups() {
    let mut ui = open_both("header-menu");
    show(&mut ui, "plain");
    ui.act(|window, _| {
        assert_listed(window, &GROUPS);
        for id in ["agents", "background", "context", "brief"] {
            let id = SharedString::from(format!("open-surface-{id}"));
            assert!(!is_visible(window, id.clone()), "{id} isn't listed");
        }
    });
    assert_eq!(ui.label("open-surface-diff").as_deref(), Some("Changes"));
    shots(&mut ui, "rest");
    // A phone shows the panel over the chat.
    scale_window(&mut ui, 100, (390., 844.));
    ui.cx.update(PanelLayout::show);
    ui.settle();
    ui.act(|window, _| assert_listed(window, &GROUPS));
    ui.shot("phone");
    scale_window(&mut ui, 100, (667., 320.));
    ui.cx.update(PanelLayout::show);
    ui.settle();
    ui.shot("phone-side");
    scale_window(&mut ui, 100, (1200., 800.));
    ui.cx.update(PanelLayout::show);
    ui.settle();

    ui.click("session-menu");
    ui.wait_until("the menu", |window, _, _| !menu_labels(window).is_empty());
    ui.act(|window, _| {
        assert_eq!(
            menu_labels(window),
            ["Add directories", "Export conversation…", "Share session…"]
        );
    });
    ui.shot("menu");
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the menu to close", |window, _, _| {
        menu_labels(window).is_empty()
    });

    open_surface(&mut ui, "History");
    ui.click("panel-surfaces");
    ui.wait_until("the + menu", |window, _, _| !menu_labels(window).is_empty());
    ui.act(|window, _| {
        let without_a_tab = [
            "Files",
            "Changes",
            "Pull requests",
            "Terminal",
            "Browser",
            "Side chat",
            "Shared",
        ];
        assert_eq!(menu_labels(window), without_a_tab);
    });
    shots(&mut ui, "plus");
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the + menu to close", |window, _, _| {
        menu_labels(window).is_empty()
    });

    // Down to the first item, and Enter opens it.
    ui.click("session-menu");
    ui.wait_until("the menu", |window, _, _| !menu_labels(window).is_empty());
    ui.act(|window, cx| {
        window.press("down", cx);
        window.press("enter", cx);
    });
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

/// A lead's panel lists its own Agents and Brief first, and its ⋯ menu
/// names its projects.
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
        let own: &[&str] = &["open-surface-agents", "open-surface-brief"];
        assert_listed(window, &[&[own], &GROUPS[..]].concat());
    });
    ui.shot("list");

    ui.click("session-menu");
    ui.wait_until("the menu", |window, _, _| !menu_labels(window).is_empty());
    ui.act(|window, _| {
        assert_eq!(
            menu_labels(window),
            ["2 projects", "Export conversation…", "Share session…"]
        );
    });
    ui.shot("menu");
}

/// Every tool an empty panel lists opens from the command palette, with
/// the panel hidden, and one that has a tab already shows that tab. A
/// terminal opened so has the keyboard.
#[test]
fn the_command_palette_opens_the_panels_tools() {
    // A folder that is there, for the shell to start in.
    let folder = tempfile::tempdir().expect("a folder");
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_session("plain", folder.path(), "Fix the parser");
    keep(&daemon, &["plain"]);
    let target = daemon.target();
    let mut ui = Harness::open("palette-tools", target, Some(daemon), Projects::default());
    show(&mut ui, "plain");
    let listed: Vec<String> = GROUPS
        .concat()
        .into_iter()
        .map(|id| ui.label(id).expect("the tool is listed"))
        .collect();
    ui.toggle_panel_key();
    for label in &listed {
        run_command(&mut ui, label);
        ui.wait_for_panel();
    }
    ui.wait_until("each tool's tab", |_, cx, app| {
        app.panel_tabs(cx).len() == listed.len()
    });
    run_command(&mut ui, "Files");
    ui.settle();
    let app = ui.app.clone();
    let tabs = ui.cx.update(|cx| app.read(cx).panel_tabs(cx).len());
    assert_eq!(tabs, listed.len(), "Files shows the tab it has");

    run_command(&mut ui, "Terminal");
    ui.wait_for_shell();
    ui.wait_until("the terminal's keyboard", |window, cx, app| {
        app.terminal(cx)
            .is_some_and(|terminal| terminal.read(cx).focus_handle(cx).is_focused(window))
    });
}
