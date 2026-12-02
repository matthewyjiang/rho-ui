//! Where the keyboard goes when what had it leaves the screen (`app.rs`,
//! `RhoApp::new`'s focus-lost listener).

use super::*;

/// Whether the active session's composer has the keyboard.
fn composer_focused(ui: &mut Harness) -> bool {
    let app = ui.app.clone();
    ui.frame();
    ui.cx
        .update_window(ui.window, |_, window, cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            view.read(cx).composer_focus_handle(cx).is_focused(window)
        })
        .expect("window is open")
}

/// Whether the terminal on screen has the keyboard.
fn terminal_focused(ui: &mut Harness) -> bool {
    let app = ui.app.clone();
    ui.frame();
    ui.cx
        .update_window(ui.window, |_, window, cx| {
            let terminal = app.read(cx).terminal(cx).expect("a terminal shows");
            gpui_kit::Focusable::focus_handle(terminal.read(cx), cx).is_focused(window)
        })
        .expect("window is open")
}

/// Puts the keyboard in the PR's comment box, at the page's end.
fn into_comment_box(ui: &mut Harness) {
    ui.act(|window, cx| {
        let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.)));
        window.scroll("pull-request-body", down, cx);
    });
    ui.click("pull-request-comment-box");
    assert!(!composer_focused(ui), "the comment box has the keyboard");
}

/// With the keyboard in a panel surface, switching to another tab (from +
/// or by its tab), closing the surface's tab or hiding the panel gives the
/// keyboard to the session's composer, so typing and the app's shortcuts
/// reach it, unless the tab shown has a field of its own: a terminal's tab
/// gives the terminal the keyboard, as Ctrl+Tab does, so a command typed
/// next can't reach the agent. A click that leaves the surface on screen,
/// on its own tab or closing another, leaves the keyboard where it is.
#[test]
fn the_keyboard_leaves_a_panel_surface_for_the_composer() {
    let (mut ui, _) = open_pr_surface("panel-focus", Settings::default());
    let mut typed = String::new();
    // Text typed now lands in the composer.
    let mut types_in_composer = |ui: &mut Harness, what: &str| {
        assert!(
            composer_focused(ui),
            "{what}: the composer has the keyboard"
        );
        ui.act(|window, cx| window.input(what, cx));
        typed.push_str(what);
        assert_eq!(ui.composer_text(), typed, "{what}: typed in the composer");
    };

    // The test shell is POSIX sh: no terminal test runs on Windows.
    if cfg!(not(windows)) {
        ui.click("panel-surfaces");
        click_label(&mut ui, "Terminal");
        ui.wait_for_terminal("the shell's prompt", |lines| {
            lines.iter().any(|line| line.starts_with('$'))
        });
        assert!(terminal_focused(&mut ui), "the terminal picked from +");
        // The PR's page has no field of its own until a click.
        ui.click("panel-tab-pull-request");
        types_in_composer(&mut ui, "from a terminal, ");
        // From the composer, a terminal's tab takes the keyboard.
        ui.click("panel-tab-terminal");
        assert!(
            terminal_focused(&mut ui),
            "the terminal's tab has the keyboard"
        );
        let composer = ui.composer_text();
        ui.act(|window, cx| window.input("ls", cx));
        assert_eq!(
            ui.composer_text(),
            composer,
            "the command stays out of the composer"
        );
        ui.wait_for_terminal("the command typed", |lines| {
            lines.iter().any(|line| line.ends_with("$ ls"))
        });
        // Closed with the keyboard, it shows the PR, which has no field
        // of its own until a click.
        ui.act(|window, cx| window.hover("panel-tab-terminal", cx));
        ui.click("close-panel-tab-terminal");
        ui.act(|window, _| assert!(is_visible(window, "pull-request-body")));
        types_in_composer(&mut ui, "after a terminal, ");
    }

    into_comment_box(&mut ui);
    ui.click("panel-surfaces");
    click_label(&mut ui, "Diff");
    ui.act(|window, _| assert!(is_visible(window, "panel-tab-diff")));
    types_in_composer(&mut ui, "after switching");

    ui.click("panel-tab-pull-request");
    into_comment_box(&mut ui);
    ui.click("panel-tab-diff");
    ui.act(|window, _| assert!(!is_visible(window, "pull-request-body")));
    types_in_composer(&mut ui, ", after a tab");

    ui.click("panel-tab-pull-request");
    into_comment_box(&mut ui);
    ui.click("panel-tab-pull-request");
    assert!(
        !composer_focused(&mut ui),
        "its own tab leaves it the keyboard"
    );
    ui.act(|window, cx| window.hover("panel-tab-diff", cx));
    ui.click("close-panel-tab-diff");
    ui.act(|window, _| assert!(!is_visible(window, "panel-tab-diff")));
    assert!(
        !composer_focused(&mut ui),
        "the comment box keeps the keyboard"
    );

    ui.click("toggle-right-panel");
    ui.act(|window, _| assert!(!is_visible(window, "pull-request-body")));
    types_in_composer(&mut ui, ", after hiding");
    // The app's shortcut reaches it: the panel shows again.
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    ui.wait_until("the panel again", |window, _, _| {
        is_visible(window, "pull-request-body")
    });

    into_comment_box(&mut ui);
    ui.act(|window, cx| window.hover("panel-tab-pull-request", cx));
    ui.click("close-panel-tab-pull-request");
    ui.act(|window, _| assert!(!is_visible(window, "panel-tab-pull-request")));
    types_in_composer(&mut ui, ", after closing");
}

/// A field that goes by itself, as the PR's comment box when the daemon
/// finds the branch has no PR any more, leaves the keyboard on the pane but
/// out of the composer: what the user goes on typing reaches nothing,
/// where Enter would send it, and the app's shortcuts still work.
#[test]
fn the_keyboard_left_by_a_vanished_field_reaches_no_composer() {
    let (mut ui, key) = open_pr_surface("panel-focus-vanished", Settings::default());
    into_comment_box(&mut ui);
    ui.act(|window, cx| window.input("Half a comm", cx));

    ui.fake().edit_pull_requests(&key.id, |set| {
        let branch = set.branch.as_mut().expect("the branch");
        branch.lookup = BranchLookup::None;
    });
    ui.wait_until("the comment box gone", |window, _, _| {
        !is_visible(window, "pull-request-comment-box")
    });
    ui.act(|window, cx| window.input("ent", cx));
    assert!(!composer_focused(&mut ui), "the composer waits for a click");
    assert_eq!(ui.composer_text(), "", "nothing typed reached the composer");
    // The app's shortcut still reaches the app: the panel hides.
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    ui.act(|window, _| assert!(!is_visible(window, "right-panel")));
}
