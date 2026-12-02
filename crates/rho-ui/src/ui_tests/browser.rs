//! The right panel's Browser surface (`right_panel/browser.rs`): the
//! session's browser as its daemon reports and streams it.

use gpui_kit::{point, DevicePixels, MouseMoveEvent};
use rho_ui_core::{
    fake_daemon::{SeenWatch, BROWSE_TITLE, BROWSE_URL},
    BrowserDriver, BrowserState, BrowserTab, SessionBrowser,
};

use super::*;

/// The session's browser, running `tabs` with the agent on `current`.
fn running(tabs: &[&str], current: &str) -> SessionBrowser {
    let tabs = tabs
        .iter()
        .map(|tab| {
            BrowserTab::new(
                *tab,
                format!("Page {tab}"),
                format!("https://{tab}.test/"),
                false,
            )
        })
        .collect();
    SessionBrowser::new(
        BrowserState::Running,
        tabs,
        Some(current.to_owned()),
        BrowserDriver::Agent,
    )
}

/// The browser in `state`, with no tabs.
fn stopped(state: BrowserState) -> SessionBrowser {
    SessionBrowser::new(state, Vec::new(), None, BrowserDriver::Agent)
}

/// The watches running now.
fn open_watches(fake: &FakeDaemon) -> Vec<SeenWatch> {
    fake.browser_watches()
        .into_iter()
        .filter(|watch| watch.open)
        .collect()
}

/// Clicks the chip of the `ix`th of `tabs` tabs, once they all show.
fn click_chip(ui: &mut Harness, ix: usize, tabs: usize) {
    let shows = |ui: &mut Harness| {
        ui.frame();
        ui.cx
            .update_window(ui.window, |_, window, _| {
                window.within("browser-tabs").try_find(tabs - 1).is_some()
            })
            .expect("window is open")
    };
    ui.poll(WAIT, "the tab chips", shows, |_| format!("{tabs} chips"));
    ui.act(|window, cx| window.within("browser-tabs").click(ix, cx));
}

/// Waits for the one watch running to be of `tab`.
fn wait_for_watch(ui: &mut Harness, tab: &str) -> SeenWatch {
    ui.wait_for_daemon(
        &format!("a watch of {tab} alone"),
        |fake| matches!(open_watches(fake).as_slice(), [watch] if watch.tab == tab),
    );
    open_watches(ui.fake()).remove(0)
}

/// Moves the pointer off the window, so no hover shows in a screenshot.
fn park_pointer(ui: &mut Harness) {
    ui.act(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(-50.), px(-50.)),
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            cx,
        );
    });
}

/// Starts a session whose agent opens a page, with the panel shown, and
/// waits for the page's first frame.
fn browse(name: &'static str) -> (Harness, SessionKey) {
    let mut ui = Harness::start(name, Script::default());
    new_session_with(&mut ui, "list files");
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    // No browser call came: no Browser to open.
    ui.wait_until("the surface list", |window, _, _| {
        is_visible(window, "open-surface-files")
    });
    ui.act(|window, _| assert!(!is_visible(window, "open-surface-browser")));
    ui.click("approval-allow-once");
    ui.wait_for_session("the turn to end", |session| {
        session.state() == &RunState::Idle
    });
    ui.send("browse");
    ui.wait_until("the tab's first frame", |window, cx, app| {
        is_visible(window, "browser-frame") && app.browser_frame(cx).is_some()
    });
    let key = active_key(&mut ui);
    (ui, key)
}

/// The agent's first page opens Browser by itself, which streams the tab
/// at the size the panel draws it. Each frame is acked once drawn, so the
/// stream runs on past the daemon's two frames ahead. A wider panel
/// watches again for larger frames once the drag stops; a hidden panel
/// watches nothing. Closed, Browser stays closed.
#[test]
fn the_agents_page_streams_into_the_panel_paced_by_acks() {
    let (mut ui, key) = browse("browser-stream");
    let session = ui.session();
    let browser = session.browser().expect("the session's browser");
    assert_eq!(
        (
            browser.state,
            browser.tabs[0].title.as_str(),
            browser.tabs[0].url.as_str()
        ),
        (BrowserState::Running, BROWSE_TITLE, BROWSE_URL)
    );
    let app = ui.app.clone();
    assert_eq!(
        ui.cx.update(|cx| app.read(cx).panel_tabs(cx)),
        vec![Surface::Browser]
    );
    let watch = wait_for_watch(&mut ui, "tab-1");
    let area = ui.bounds_of("browser-area");
    let frame = ui.bounds_of("browser-frame");
    assert_eq!(
        (frame.origin.y, frame.center().x),
        (area.origin.y, area.center().x),
        "the frame at the top, centered across"
    );
    let scale = ui
        .cx
        .update_window(ui.window, |_, window, _| window.scale_factor())
        .expect("window is open");
    let device = area.size.to_device_pixels(scale);
    let side = |side: DevicePixels| u32::try_from(side.0).expect("a size");
    assert_eq!(
        (watch.max_width, watch.max_height),
        (side(device.width), side(device.height)),
        "frames to fit the panel, in device pixels"
    );
    park_pointer(&mut ui);
    ui.shot("streaming");

    let frame = |ui: &mut Harness| ui.cx.update(|cx| app.read(cx).browser_frame(cx));
    for _ in 0..6 {
        ui.wait_for_daemon("the frame on screen acked", |fake| {
            open_watches(fake)
                .first()
                .is_some_and(|watch| watch.acked == watch.sent)
        });
        assert_eq!(
            ui.fake().draw_browser(&key.id, "tab-1"),
            1,
            "the acks leave room"
        );
        let last = frame(&mut ui);
        ui.wait_until("the next frame", |_, cx, app| app.browser_frame(cx) != last);
    }

    // Dragging the panel wider asks for larger frames once it stops.
    ui.click("toggle-sidebar");
    let edge = ui.bounds_of("right-panel");
    let from = point(edge.left() + px(2.), edge.center().y);
    ui.act(|window, cx| window.drag(from, point(px(0.), from.y), cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_for_daemon("a watch for larger frames", |fake| {
        matches!(open_watches(fake).as_slice(), [wider] if wider.max_width > watch.max_width)
    });

    // Hidden, the panel watches nothing; shown again, it watches anew.
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    ui.wait_for_daemon("no watch", |fake| open_watches(fake).is_empty());
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    wait_for_watch(&mut ui, "tab-1");

    // Closed, it doesn't open again for the same browser.
    ui.wait_until("the panel's tabs", |window, _, _| {
        is_visible(window, "panel-tab-browser")
    });
    ui.act(|window, cx| window.hover("panel-tab-browser", cx));
    ui.click("close-panel-tab-browser");
    ui.wait_for_daemon("no watch", |fake| open_watches(fake).is_empty());
    ui.fake()
        .set_browser(&key.id, running(&["tab-1", "tab-2"], "tab-2"));
    ui.wait_for_session("the new tab", |session| {
        session
            .browser()
            .is_some_and(|browser| browser.tabs.len() == 2)
    });
    assert!(ui.cx.update(|cx| app.read(cx).panel_tabs(cx)).is_empty());
}

/// The panel shows the agent's tab, and follows it to another. While the
/// agent drives, a chip shows its tab but takes no click: taking the
/// browser over is an explicit act. A tab that closes falls back to the
/// agent's.
#[test]
fn the_panel_follows_the_agents_tab() {
    let (mut ui, key) = browse("browser-tabs");
    let fake = |ui: &Harness, browser| ui.fake().set_browser(&key.id, browser);
    fake(&ui, running(&["tab-1", "tab-2", "tab-3"], "tab-1"));
    wait_for_watch(&mut ui, "tab-1");

    click_chip(&mut ui, 1, 3);
    ui.frame();
    let chip = |ui: &mut Harness, ix: usize| {
        let chip = ui
            .cx
            .update_window(ui.window, |_, window, _| {
                window.within("browser-tabs").find(ix)
            })
            .expect("window is open");
        (chip.disabled(), chip.selected())
    };
    assert_eq!(
        chip(&mut ui, 1),
        (Some(true), Some(false)),
        "a chip takes no click"
    );
    assert_eq!(
        chip(&mut ui, 0),
        (Some(true), Some(true)),
        "the agent's tab shows"
    );
    fake(&ui, running(&["tab-1", "tab-2", "tab-3"], "tab-3"));
    wait_for_watch(&mut ui, "tab-3");
    ui.wait_until("the address of the agent's tab", |window, _, _| {
        window.find("browser-url").label() == Some("tab-3.test/")
    });

    // The agent's tab closing leaves the first.
    fake(&ui, running(&["tab-1", "tab-2"], "tab-3"));
    wait_for_watch(&mut ui, "tab-1");
    ui.wait_until("the frame of the first tab", |window, _, _| {
        is_visible(window, "browser-frame")
    });
}

/// Each state of the browser without a tab to show says so, and takes its
/// frame off screen. A tab loading shows a bar and its chip spins. Each is
/// shot beside its mockup.
#[test]
fn the_browsers_states_without_a_tab_say_why() {
    let (mut ui, key) = browse("browser-states");
    let mut loading = running(&["tab-1", "tab-2"], "tab-1");
    loading.tabs[0].loading = true;
    ui.fake().set_browser(&key.id, loading);
    ui.wait_until("the loading bar", |window, _, _| {
        is_visible(window, "browser-loading")
    });
    park_pointer(&mut ui);
    ui.shot("loading");

    let states = [
        (
            stopped(BrowserState::Starting),
            "browser-starting",
            "starting",
        ),
        (stopped(BrowserState::Running), "browser-no-tabs", "no-tabs"),
        (
            stopped(BrowserState::Unloaded),
            "browser-unloaded",
            "unloaded",
        ),
        (stopped(BrowserState::Crashed), "browser-crashed", "crashed"),
    ];
    for (browser, id, shot) in states {
        ui.fake().set_browser(&key.id, browser);
        ui.wait_until(id, |window, _, _| is_visible(window, id));
        let app = ui.app.clone();
        assert!(
            ui.cx.update(|cx| app.read(cx).browser_frame(cx)).is_none(),
            "{shot} drops the frame"
        );
        park_pointer(&mut ui);
        ui.shot(shot);
    }

    // The next call starts it again: the new tab streams.
    ui.fake().set_browser(&key.id, running(&["tab-4"], "tab-4"));
    wait_for_watch(&mut ui, "tab-4");
    ui.wait_until("the new tab's frame", |window, _, _| {
        is_visible(window, "browser-frame")
    });
}
