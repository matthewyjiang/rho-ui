//! The right panel's tabs when more are open than fit.

use gpui_kit::test::{TestEventExt as _, TestQueryExt as _};
use gpui_kit::{point, px, InputEvent as _, MouseButton, ScrollDelta, ScrollEvent};
use rho_ui_core::{
    fake_daemon::{FakeDaemon, Script},
    platform, Entry, RunState,
};

use super::{click_label, is_visible, keep, open_from_menu, shots, Harness, LaunchDir, Machines};
use crate::right_panel::PanelLayout;

/// Whether the tab `id` shows whole, between the panel's edge and +.
fn shows_whole(ui: &mut Harness, id: &'static str) -> bool {
    let tab = ui.bounds_of(id);
    let (panel, plus) = (ui.bounds_of("right-panel"), ui.bounds_of("panel-surfaces"));
    tab.left() >= panel.left() && tab.right() <= plus.left()
}

/// Clicks the reply's link to a file, which shows it in Files.
fn click_link(ui: &mut Harness) {
    ui.act(|window, cx| {
        let link = window.find_all_by_label("docs/report.pdf");
        let at = link.first().expect("the link").bounds().center();
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
}

/// The selected tab comes into view however it is selected: opened at the
/// end, or by a link to a file, whose tab had scrolled away; and stays as
/// the panel narrows.
#[test]
fn the_selected_tab_stays_in_view() {
    let dir = tempfile::tempdir().unwrap();
    let repo = platform::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(repo.join("docs")).unwrap();
    std::fs::write(repo.join("docs/report.pdf"), "text\n").unwrap();
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        "tab-row",
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(repo)),
            ..Machines::default()
        },
    );
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("links: where did the fold fix land?");
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    ui.toggle_panel_key();
    ui.click("open-surface-files");
    ui.click("panel-surfaces");
    click_label(&mut ui, "Changes");
    open_from_menu(&mut ui, "History");
    ui.click("panel-surfaces");
    click_label(&mut ui, "Shared");
    ui.click("composer-usage");
    ui.settle();
    assert!(shows_whole(&mut ui, "panel-tab-context"));
    assert!(
        !shows_whole(&mut ui, "panel-tab-files"),
        "they don't all fit"
    );
    shots(&mut ui, "end");

    click_link(&mut ui);
    ui.settle();
    assert!(shows_whole(&mut ui, "panel-tab-files"));
    shots(&mut ui, "start");
    // Scrolled away by hand, the tab the link shows is selected already.
    let row = ui.bounds_of("panel-tab-files").center();
    ui.act(|window, cx| {
        let turn = ScrollEvent {
            position: row,
            delta: ScrollDelta::Pixels(point(px(-400.), px(0.))),
            ..ScrollEvent::default()
        };
        window.dispatch_event(turn.to_platform_input(), cx);
    });
    ui.settle();
    assert!(!shows_whole(&mut ui, "panel-tab-files"), "scrolled away");
    click_link(&mut ui);
    ui.settle();
    assert!(shows_whole(&mut ui, "panel-tab-files"));

    ui.click("panel-tab-history");
    ui.settle();
    assert!(shows_whole(&mut ui, "panel-tab-history"));
    shots(&mut ui, "middle");
    ui.cx
        .update(|cx| PanelLayout::resize(256., 1200., 256., cx));
    ui.settle();
    assert!(shows_whole(&mut ui, "panel-tab-history"));
    shots(&mut ui, "narrow");
}
