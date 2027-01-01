//! The right panel's Browser surface (`right_panel/browser.rs`): the
//! session's browser as its daemon reports and streams it.

use gpui_kit::{
    point, rems, Bounds, CursorStyle, DevicePixels, MouseMoveEvent, Pixels, Point, ScrollDelta,
};
use rho_ui_core::{
    fake_daemon::{BrowserCall, SeenWatch, BROWSE_TITLE, BROWSE_URL, PAGE_HEADER},
    BrowserControlDriver, BrowserDestination, BrowserDriver, BrowserElement, BrowserInput,
    BrowserKeyAction, BrowserMouseAction, BrowserRect, BrowserState, BrowserTab, BrowserTabAction,
    BrowserViewport, SessionBrowser,
};

use super::*;
use crate::{machines::Hold, right_panel::BrowserSurface};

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

/// The session's browser at rho's limit of ten tabs, `tab-1` to `tab-10`,
/// the agent on `current`: more than the row fits.
fn full(current: &str) -> SessionBrowser {
    let tabs: Vec<String> = (1..=10).map(|n| format!("tab-{n}")).collect();
    let tabs: Vec<&str> = tabs.iter().map(String::as_str).collect();
    running(&tabs, current)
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
                is_visible(window, "browser-tab-row")
                    && window.within("browser-tabs").try_find(tabs - 1).is_some()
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

/// Moves the pointer across the middle of the frame, drawn at `frame`,
/// as a mouse reports moves: faster than the page takes them. Answers the
/// moves that should reach the page, in window pixels right of the
/// frame's middle: per display frame the last, and no sooner than the
/// interval after the one before.
fn wiggle(ui: &mut Harness, frame: Bounds<Pixels>) -> Vec<f64> {
    let over =
        |dx: f32| point(frame.size.width / 2. + px(dx), frame.size.height / 2.) + frame.origin;
    let moves = |ui: &mut Harness, offsets: &[f32]| {
        ui.act(|window, cx| {
            for &dx in offsets {
                move_pointer(window, over(dx), cx);
            }
            window.simulate_next_frame(cx);
        });
    };
    moves(ui, &[-30., -20., -10.]);
    // The next frame comes too soon after: its move waits, and the next
    // one replaces it.
    moves(ui, &[0.]);
    ui.cx.advance_clock(Duration::from_millis(17));
    moves(ui, &[10.]);
    vec![-10., 10.]
}

/// Checks the moves the fake got before the first press, as window pixels
/// right of the page's middle `x`, drawn at `scale` window pixels per CSS
/// pixel: `moved`, then the click's own move `right` of the middle.
fn check_moves(fake: &FakeDaemon, (x, scale): (f64, f64), moved: &[f64], right: Pixels) {
    let sent: Vec<f64> = fake
        .browser_calls()
        .into_iter()
        .filter_map(|call| match call {
            BrowserCall::Input(_, BrowserInput::Mouse { action, x: at, .. }) => Some((action, at)),
            _ => None,
        })
        .take_while(|(action, _)| *action == BrowserMouseAction::Moved)
        .map(|(_, at)| ((at - x) * scale).round())
        .collect();
    let expected: Vec<f64> = moved
        .iter()
        .copied()
        .chain([f64::from(right.as_f32())])
        .collect();
    assert_eq!(sent, expected);
}

/// Moves the pointer to `position` in the window.
fn move_pointer(window: &mut Window, position: Point<Pixels>, cx: &mut App) {
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }),
        cx,
    );
}

/// Presses the left mouse button on the middle of the frame, to be let go
/// later.
fn press_frame(ui: &mut Harness) {
    let position = ui.bounds_of("browser-frame").center();
    ui.act(|window, cx| window.pointer_down(position, MouseButton::Left, cx));
}

/// Moves the pointer off the window, so no hover shows in a screenshot.
fn park_pointer(ui: &mut Harness) {
    ui.act(|window, cx| move_pointer(window, point(px(-50.), px(-50.)), cx));
}

/// Starts a session whose agent opens a page, with the panel shown, and
/// waits for the page's first frame and the turn's end.
fn browse(name: &'static str) -> (Harness, SessionKey) {
    let mut ui = Harness::start(name, Script::default());
    new_session_with(&mut ui, "list files");
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.toggle_panel_key();
    ui.wait_until("the surface list", |window, _, _| {
        is_visible(window, "open-surface-files")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the turn to end", |session| {
        session.state() == &RunState::Idle
    });
    ui.send("browse");
    ui.wait_until("the tab's first frame", |window, cx, app| {
        is_visible(window, "browser-frame") && app.browser_frame(cx).is_some()
    });
    ui.wait_for_session("its turn to end", |session| {
        session.state() == &RunState::Idle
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
    ui.toggle_pane("toggle-sidebar");
    let edge = ui.bounds_of("right-panel");
    let from = point(edge.left() + px(2.), edge.center().y);
    ui.act(|window, cx| window.drag(from, point(px(0.), from.y), cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_for_daemon("a watch for larger frames", |fake| {
        matches!(open_watches(fake).as_slice(), [wider] if wider.max_width > watch.max_width)
    });

    // Hidden, the panel watches nothing; shown again, it watches anew.
    ui.toggle_panel_key();
    ui.wait_for_daemon("no watch", |fake| open_watches(fake).is_empty());
    ui.toggle_panel_key();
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
    assert_eq!(
        ui.cx.update(|cx| app.read(cx).panel_tabs(cx)),
        Vec::<Surface>::new()
    );
}

/// The panel shows the agent's tab, and follows it to another. One tab has
/// no row of tabs. While the agent drives, a click on a tab looks at it and
/// leaves the agent on its own, which a click there goes back to. A tab
/// that closes falls back to the agent's. Among more tabs than fit, the row
/// scrolls to the one shown.
#[test]
fn the_panel_follows_the_agents_tab() {
    let (mut ui, key) = browse("browser-tabs");
    let fake = |ui: &Harness, browser| ui.fake().set_browser(&key.id, browser);
    ui.act(|window, _| assert!(!is_visible(window, "browser-tab-row"), "one tab"));
    fake(&ui, running(&["tab-1", "tab-2", "tab-3"], "tab-1"));
    wait_for_watch(&mut ui, "tab-1");

    click_chip(&mut ui, 1, 3);
    wait_for_watch(&mut ui, "tab-2");
    ui.wait_until("the mark on the agent's tab", |window, _, _| {
        is_visible(window, "browser-agent-tab")
    });
    assert_eq!(ui.fake().browser_calls(), [], "the agent stays on its tab");
    click_chip(&mut ui, 0, 3);
    wait_for_watch(&mut ui, "tab-1");

    fake(&ui, running(&["tab-1", "tab-2", "tab-3"], "tab-3"));
    wait_for_watch(&mut ui, "tab-3");
    ui.wait_until("the address of the agent's tab", |window, _, _| {
        window.find("browser-url").label() == Some("Address: tab-3.test")
    });

    // The agent's tab closing leaves the first.
    fake(&ui, running(&["tab-1", "tab-2"], "tab-3"));
    wait_for_watch(&mut ui, "tab-1");
    ui.wait_until("the frame of the first tab", |window, _, _| {
        is_visible(window, "browser-frame")
    });

    for (on, ix) in [("tab-10", 9_usize), ("tab-1", 0)] {
        fake(&ui, full(on));
        let in_row = |ui: &mut Harness| {
            ui.frame();
            ui.cx
                .update_window(ui.window, |_, window, _| {
                    let row = window.find("browser").bounds();
                    let chip = window.within("browser-tabs").try_find(ix);
                    chip.is_some_and(|chip| {
                        let chip = chip.bounds();
                        chip.left() >= row.left() && chip.right() <= row.right()
                    })
                })
                .expect("window is open")
        };
        ui.poll(WAIT, "the agent's chip in the row", in_row, |_| {
            on.to_owned()
        });
    }
}

/// Each state of the browser without a tab to show says so, and takes its
/// frame off screen; one with no browser running takes an address. A tab
/// loading shows a bar and its chip spins. Each is shot beside its mockup.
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

    // An unloaded or crashed browser takes an address, which starts it
    // again; one the agent starts, or drives, doesn't.
    let states = [
        (
            stopped(BrowserState::Starting),
            "browser-starting",
            "starting",
            false,
        ),
        (
            stopped(BrowserState::Running),
            "browser-no-tabs",
            "no-tabs",
            false,
        ),
        (
            stopped(BrowserState::NotStarted),
            "browser-not-started",
            "not-started",
            true,
        ),
        (
            stopped(BrowserState::Unloaded),
            "browser-unloaded",
            "unloaded",
            true,
        ),
        (
            stopped(BrowserState::Crashed),
            "browser-crashed",
            "crashed",
            true,
        ),
    ];
    for (browser, id, shot, takes_address) in states {
        ui.fake().set_browser(&key.id, browser);
        ui.wait_until(id, |window, _, _| {
            is_visible(window, id) && is_visible(window, "browser-url-field") == takes_address
        });
        let app = ui.app.clone();
        assert!(
            ui.cx.update(|cx| app.read(cx).browser_frame(cx)).is_none(),
            "{shot} drops the frame"
        );
        park_pointer(&mut ui);
        ui.shot(shot);
        if matches!(shot, "crashed" | "unloaded") {
            for width in [1200., 390.] {
                scale_window(&mut ui, 100, (width, 844.));
                let mut open = false;
                ui.act(|window, _| open = is_visible(window, id));
                if !open {
                    ui.toggle_panel_key();
                    ui.settle();
                }
                shots(&mut ui, &format!("{id}-{width}"));
            }
            scale_window(&mut ui, 100, (1200., 844.));
        }
    }

    restart_stopped(&mut ui, &key);

    // The agent's next tab streams.
    ui.fake().set_browser(&key.id, running(&["tab-4"], "tab-4"));
    wait_for_watch(&mut ui, "tab-4");
    ui.wait_until("the new tab's frame", |window, _, _| {
        is_visible(window, "browser-frame")
    });
}

fn restart_stopped(ui: &mut Harness, key: &SessionKey) {
    // Restarting must not leave an agent waiting for a person to hand back.
    for (state, driver, id) in [
        (
            BrowserState::Crashed,
            BrowserDriver::Agent,
            "browser-crashed",
        ),
        (
            BrowserState::Unloaded,
            BrowserDriver::User,
            "browser-unloaded",
        ),
    ] {
        let mut browser = stopped(state);
        browser.driver = driver;
        ui.fake().set_browser(&key.id, browser);
        ui.wait_until(id, |window, _, _| is_visible(window, id));
        ui.click("browser-restart");
        if driver == BrowserDriver::Agent {
            ui.wait_for_daemon("the agent has control again", |fake| {
                actions(fake).ends_with(&[
                    BrowserCall::Control(BrowserControlDriver::User, None),
                    BrowserCall::Control(BrowserControlDriver::Agent, None),
                ])
            });
        }
        ui.wait_for_session("restarted without changing driver", |session| {
            session.browser().is_some_and(|browser| {
                browser.state == BrowserState::Running && browser.driver == driver
            })
        });
        ui.wait_until("ready for a tab", |window, _, _| {
            is_visible(window, "browser-no-tabs")
                && is_visible(window, "browser-hand-back") == (driver == BrowserDriver::User)
        });
    }
}

/// The page's box, which the person's tabs are sized to, keeps its place
/// and size in every state, whoever drives. Only the row of tabs, from two
/// up, takes room from it.
#[test]
fn the_page_keeps_its_size_in_every_state() {
    let (mut ui, key) = browse("browser-box");
    let set = |ui: &Harness, browser| ui.fake().set_browser(&key.id, browser);
    let driven = |mut browser: SessionBrowser| {
        browser.driver = BrowserDriver::User;
        browser
    };
    let (one, _) = frame_box(&mut ui);
    let check = |ui: &mut Harness, want: Bounds<Pixels>, id: &'static str| {
        ui.wait_until(id, |window, _, _| is_visible(window, id));
        assert_eq!(frame_box(ui).0, want, "{id}");
    };

    for (state, id) in [
        (BrowserState::NotStarted, "browser-not-started"),
        (BrowserState::Starting, "browser-starting"),
        (BrowserState::Running, "browser-no-tabs"),
        (BrowserState::Crashed, "browser-crashed"),
    ] {
        set(&ui, stopped(state));
        check(&mut ui, one, id);
    }
    let mut loading = running(&["tab-1"], "tab-1");
    loading.tabs[0].loading = true;
    set(&ui, loading);
    check(&mut ui, one, "browser-loading");
    set(&ui, driven(running(&["tab-1"], "tab-1")));
    check(&mut ui, one, "browser-ring");
    ui.click("browser-url");
    ui.act(|window, cx| window.input("refused.test", cx));
    ui.act(|window, cx| window.press("enter", cx));
    check(&mut ui, one, "browser-url-refused");

    set(&ui, driven(running(&["tab-1", "tab-2"], "tab-1")));
    ui.wait_until("+ after the tabs", |window, _, _| {
        is_visible(window, "browser-new-tab")
    });
    let (two, _) = frame_box(&mut ui);
    assert!(
        two.top() > one.top() && two.bottom() == one.bottom(),
        "the tabs take their row: {two:?}, {one:?}"
    );
    ui.fake().hold(Answers::BrowserActions);
    ui.click("browser-new-tab");
    check(&mut ui, two, "browser-blank");
    ui.fake().release(Answers::BrowserActions);
    ui.wait_for_session("the new tab", |session| {
        session
            .browser()
            .is_some_and(|browser| browser.tabs.len() == 3)
    });
    set(&ui, driven(full("tab-1")));
    click_chip(&mut ui, 0, 10);
    ui.click("browser-new-tab");
    check(&mut ui, two, "browser-action-refused");
}

/// A page whose watch the daemon refuses says so until Retry, which asks
/// again.
#[test]
fn a_page_that_cannot_show_offers_retry() {
    let (mut ui, key) = browse("browser-retry");
    ui.fake().refuse_browser_watches(Some("no picture"));
    ui.fake().set_browser(&key.id, running(&["tab-2"], "tab-2"));
    ui.wait_until("Retry", |window, _, _| is_visible(window, "browser-retry"));
    ui.click("browser-retry");
    ui.wait_until("Retry, refused again", |window, _, _| {
        is_visible(window, "browser-retry")
    });
    ui.fake().refuse_browser_watches(None);
    ui.click("browser-retry");
    wait_for_watch(&mut ui, "tab-2");
    ui.wait_until("the page", |window, _, _| {
        is_visible(window, "browser-frame") && !is_visible(window, "browser-refused")
    });
}

/// A page drawn earlier stays when the daemon refuses its next watch, as
/// for a resized panel, and says it stopped until Retry. It takes no input
/// meanwhile, as the person can't see what it does, but the release of what
/// was pressed before, or the page would think it held.
#[test]
fn a_page_that_stops_updating_stays_and_offers_retry() {
    let (mut ui, key) = browse("browser-stopped");
    ui.fake().refuse_browser_watches(Some("no picture"));
    // The wider panel asks for larger frames once it keeps its size, which
    // is as the clock moves: another client's person drives by then.
    ui.toggle_pane("toggle-sidebar");
    let panel = ui.bounds_of("right-panel");
    let edge = point(panel.left() + px(2.), panel.center().y);
    ui.act(|window, cx| window.drag(edge, point(edge.x - px(156.), edge.y), cx));
    let mut driven = running(&["tab-1"], "tab-1");
    driven.driver = BrowserDriver::User;
    ui.fake().set_browser(&key.id, driven);
    ui.wait_until("Hand back", |window, _, _| {
        is_usable(window, "browser-hand-back")
    });
    press_frame(&mut ui);
    ui.wait_for_daemon("the press", |fake| inputs(fake).len() == 1);
    ui.settle();
    ui.wait_until("the page stopped", |window, _, _| {
        is_visible(window, "browser-stopped") && is_visible(window, "browser-frame")
    });
    ui.shot("stopped");
    // The first click's release is the press's, and its own press is none.
    ui.act(|window, cx| window.click("browser-frame", cx));
    ui.act(|window, cx| window.click("browser-frame", cx));
    ui.act(|window, cx| window.press("a", cx));
    ui.fake().refuse_browser_watches(None);
    ui.click("browser-stopped-retry");
    wait_for_watch(&mut ui, "tab-1");
    ui.wait_until("the page going on", |window, _, _| {
        is_visible(window, "browser-frame") && !is_visible(window, "browser-stopped")
    });
    ui.click("browser-frame");
    ui.act(|window, cx| window.press("z", cx));
    ui.wait_for_daemon("the key", |fake| {
        keys(&inputs(fake)).last().map(String::as_str) == Some("up z")
    });
    let sent = inputs(ui.fake());
    assert_eq!(
        sent.len(),
        6,
        "the held button's release, the last click and z alone: {sent:?}"
    );
}

/// While the connection waits, the person's page stays under a notice and
/// takes no input, nor do the address, the tabs and the toolbar: all of it
/// would act on the page once the connection moves again, unseen.
#[test]
fn a_page_whose_connection_waits_takes_no_input() {
    let (mut ui, key) = browse("browser-waits");
    let mut two = running(&["tab-1", "tab-2"], "tab-1");
    two.driver = BrowserDriver::User;
    ui.fake().set_browser(&key.id, two);
    ui.wait_until("the person's tabs", |window, _, _| {
        is_usable(window, "browser-new-tab") && is_visible(window, "browser-frame")
    });
    ui.click("browser-frame");
    press_frame(&mut ui);
    ui.wait_for_daemon("a click and a press", |fake| inputs(fake).len() == 3);
    assert!(page_focused(&mut ui));
    let controls = [
        "browser-reload",
        "browser-hand-back",
        "browser-more",
        "browser-new-tab",
    ];

    let app = ui.app.clone();
    let view = ui
        .cx
        .update(|cx| app.read(cx).active_session())
        .expect("a session is open");
    let stall = |ui: &mut Harness| {
        ui.act(|window, cx| {
            view.update(cx, |view, cx| view.stalled(Hold::Followed, window, cx));
        });
    };
    let resume = |ui: &mut Harness| {
        ui.act(|window, cx| view.update(cx, |view, cx| view.flowing(window, cx)));
    };
    stall(&mut ui);
    ui.wait_until("the page covered", |window, _, _| {
        is_visible(window, "browser-down") && is_visible(window, "browser-frame")
    });
    ui.act(|window, _| {
        for id in controls {
            assert!(!is_usable(window, id), "{id}");
        }
        let tab = window.within("browser-tabs").find(1_usize);
        assert_eq!(tab.disabled(), Some(true), "the other tab");
    });
    ui.shot("covered");
    // Nor does the app take the keys meant for the page.
    ui.act(|window, cx| window.press("a", cx));
    ui.act(|window, cx| window.press("tab", cx));
    assert!(page_focused(&mut ui), "Tab stays with the page");
    ui.act(|window, cx| window.press("escape", cx));
    assert!(!page_focused(&mut ui), "Esc gives the keyboard back");
    ui.act(|window, cx| window.click("browser-frame", cx));
    ui.act(|window, cx| window.click("browser-url", cx));
    ui.act(|window, cx| window.press("enter", cx));

    resume(&mut ui);
    ui.wait_until("the page back", |window, _, _| {
        !is_visible(window, "browser-down") && controls.into_iter().all(|id| is_usable(window, id))
    });
    // A URL being typed as it stalls doesn't load either.
    ui.click("browser-url");
    ui.act(|window, cx| window.input("late.test", cx));
    stall(&mut ui);
    ui.act(|window, cx| window.press("enter", cx));
    resume(&mut ui);
    ui.click("browser-frame");
    ui.act(|window, cx| window.press("z", cx));
    ui.wait_for_daemon("the next key", |fake| {
        keys(&inputs(fake)).last().map(String::as_str) == Some("up z")
    });
    let sent = inputs(ui.fake());
    assert_eq!(
        sent.len(),
        8,
        "a click, the press and its release, a click and z alone: {sent:?}"
    );
    assert_eq!(actions(ui.fake()), []);
}

/// An action, a URL or a resize waiting for its answer as the connection
/// ends wasn't refused: the panel says the connection is down, and nothing
/// beside it.
#[test]
fn an_action_the_connection_ends_under_is_not_refused() {
    let actions = Answers::BrowserActions;
    let reload = |ui: &mut Harness| ui.click("browser-reload");
    let load = |ui: &mut Harness| {
        ui.click("browser-url");
        ui.act(|window, cx| window.input("held.test", cx));
        ui.act(|window, cx| window.press("enter", cx));
    };
    ends_under("browser-crash-reload", actions, reload, FakeDaemon::crash);
    ends_under("browser-crash-url", actions, load, FakeDaemon::crash);
    ends_under("browser-stop-reload", actions, reload, FakeDaemon::stop);
    let resizes = Answers::BrowserViewports;
    ends_under(
        "browser-crash-resize",
        resizes,
        drag_panel_wide,
        FakeDaemon::crash,
    );
}

/// Has a person `act` on the page, and the connection `end` before the
/// daemon gives the answer `held`.
fn ends_under(
    name: &'static str,
    held: Answers,
    act: impl Fn(&mut Harness),
    end: impl Fn(&FakeDaemon),
) {
    let (mut ui, _) = browse(name);
    take_over(&mut ui);
    ui.fake().hold(held);
    act(&mut ui);
    ui.wait_for_daemon("the action held", |fake| fake.waiting(held) == 1);
    end(ui.fake());
    ui.wait_until("the connection down", |window, _, _| {
        is_visible(window, "browser-down")
    });
    ui.act(|window, _| {
        for notice in ["browser-action-refused", "browser-url-refused"] {
            assert!(!is_visible(window, notice), "{name}: {notice}");
        }
    });
}

/// The person's inputs the fake daemon got, in order: mouse presses and
/// releases, wheels, keys and text, leaving out the pointer's moves.
fn inputs(fake: &FakeDaemon) -> Vec<BrowserInput> {
    fake.browser_calls()
        .into_iter()
        .filter_map(|call| match call {
            BrowserCall::Input(
                _,
                BrowserInput::Mouse {
                    action: BrowserMouseAction::Moved,
                    ..
                },
            ) => None,
            BrowserCall::Input(_, input) => Some(input),
            _ => None,
        })
        .collect()
}

/// The fake's browser calls other than input and resizes ([`sizes`]), in
/// order.
fn actions(fake: &FakeDaemon) -> Vec<BrowserCall> {
    fake.browser_calls()
        .into_iter()
        .filter(|call| !matches!(call, BrowserCall::Input(..) | BrowserCall::Viewport(_)))
        .collect()
}

/// The sizes the person's view asked the tabs for with
/// `rho/browser/viewport`, in order.
fn sizes(fake: &FakeDaemon) -> Vec<BrowserViewport> {
    fake.browser_calls()
        .into_iter()
        .filter_map(|call| match call {
            BrowserCall::Viewport(viewport) => Some(viewport),
            _ => None,
        })
        .collect()
}

/// The frame's box, as the surface measures it in every state, and its
/// size as a viewport: whole CSS pixels, rounded up.
fn frame_box(ui: &mut Harness) -> (Bounds<Pixels>, BrowserViewport) {
    let bounds = ui.bounds_of("browser-box");
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::as_conversions,
        reason = "a side of the panel, far inside u32"
    )]
    let whole = |side: Pixels| side.as_f32().ceil() as u32;
    let viewport = BrowserViewport::new(whole(bounds.size.width), whole(bounds.size.height));
    (bounds, viewport)
}

/// Waits for a frame of the page at `viewport`: the fake draws each at
/// its viewport's size.
fn wait_for_page_at(ui: &mut Harness, viewport: BrowserViewport) {
    let want = (viewport.width, viewport.height);
    ui.wait_until(&format!("a frame at {want:?}"), |window, cx, app| {
        let size = app.browser_frame(cx).map(|frame| frame.size(0));
        let whole = |side: DevicePixels| u32::try_from(side.0).unwrap_or(0);
        is_visible(window, "browser-frame")
            && size.is_some_and(|size| (whole(size.width), whole(size.height)) == want)
    });
}

/// Checks the frame covers its box from the top left corner, at its own
/// size.
fn check_fills(ui: &mut Harness) {
    let (bounds, _) = frame_box(ui);
    let frame = ui.bounds_of("browser-frame");
    assert!(
        near(frame.origin, bounds.origin)
            && (px(0.)..px(1.)).contains(&(frame.size.width - bounds.size.width))
            && (px(0.)..px(1.)).contains(&(frame.size.height - bounds.size.height)),
        "the page covers its box: {frame:?} in {bounds:?}"
    );
}

/// Hides the sidebar and drags the panel's edge to the window's middle,
/// as wide as the mockups draw it.
fn drag_panel_wide(ui: &mut Harness) {
    ui.toggle_pane("toggle-sidebar");
    let panel = ui.bounds_of("right-panel");
    let window = ui.bounds_of("browser").right();
    drag_panel_to(ui, panel.right() - window * 0.45);
}

/// As [`drag_panel_wide`], then waits for the tab's frame at that size.
fn widen_panel(ui: &mut Harness) {
    drag_panel_wide(ui);
    ui.wait_for_daemon(
        "a watch of the wider panel",
        |fake| matches!(open_watches(fake).as_slice(), [watch] if watch.max_width > 1000),
    );
    ui.wait_until("the wider frame", |window, _, _| {
        is_visible(window, "browser-frame")
    });
}

/// Has an input method compose `composing` on the frame, then commit
/// `committed`.
fn compose_then_commit(ui: &mut Harness, composing: &str, committed: &str) {
    let app = ui.app.clone();
    let surface = ui
        .cx
        .update(|cx| app.read(cx).browser(cx))
        .expect("the Browser surface");
    ui.act(|window, cx| {
        let bounds = window.find("browser-frame").bounds();
        let handler = ElementInputHandler::new(bounds, surface);
        let mut input = TestInput::new(handler, window);
        input.compose_text(None, composing, None, cx);
        input.commit_text(committed, cx);
    });
}

/// The middle of a page at `viewport`, in its CSS pixels.
fn middle(viewport: BrowserViewport) -> (f64, f64) {
    (
        f64::from(viewport.width) / 2.,
        f64::from(viewport.height) / 2.,
    )
}

/// Checks `sent` starts with a click at `(x, y)` on the page.
fn check_click(sent: &[BrowserInput], (x, y): (f64, f64)) {
    let pressed = |input: &BrowserInput, want: BrowserMouseAction| match input {
        BrowserInput::Mouse {
            action,
            x: at_x,
            y: at_y,
            clicks: 1,
            ..
        } => *action == want && (at_x - x).abs() < 0.5 && (at_y - y).abs() < 0.5,
        _ => false,
    };
    assert!(
        pressed(&sent[0], BrowserMouseAction::Pressed),
        "{:?}",
        sent[0]
    );
    assert!(
        pressed(&sent[1], BrowserMouseAction::Released),
        "{:?}",
        sent[1]
    );
}

/// The keys and text among `sent`, in words: "down a a" is A's key-down
/// typing "a", "text 日本" text an input method or paste typed.
fn keys(sent: &[BrowserInput]) -> Vec<String> {
    sent.iter()
        .filter_map(|input| match input {
            BrowserInput::Key {
                action, key, text, ..
            } => {
                let action = if *action == BrowserKeyAction::Down {
                    "down"
                } else {
                    "up"
                };
                Some(match text {
                    Some(text) => format!("{action} {key} {}", text.escape_default()),
                    None => format!("{action} {key}"),
                })
            }
            BrowserInput::Text { text } => Some(format!("text {text}")),
            _ => None,
        })
        .collect()
}

/// Takes the browser over with Take over, waits for the session to say
/// the person drives, and for the page at the size of the frame's box,
/// which it returns.
fn take_over(ui: &mut Harness) -> BrowserViewport {
    ui.click("browser-take-over");
    ui.wait_for_session("the person to drive", |session| {
        session
            .browser()
            .is_some_and(|browser| browser.driver == BrowserDriver::User)
    });
    ui.wait_until("Hand back", |window, _, _| {
        is_visible(window, "browser-hand-back")
    });
    let (_, viewport) = frame_box(ui);
    wait_for_page_at(ui, viewport);
    viewport
}

/// Moves the pointer to `(x, y)` on the page, in its CSS pixels, with
/// the frame showing a page at `page`.
fn hover_page(ui: &mut Harness, page: BrowserViewport, (x, y): (f64, f64)) {
    let frame = ui.bounds_of("browser-frame");
    let scale = f64::from(frame.size.width.as_f32()) / f64::from(page.width);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::as_conversions,
        reason = "a point on the panel, far inside f32"
    )]
    let at = |css: f64| px((css * scale) as f32);
    ui.act(|window, cx| {
        move_pointer(window, frame.origin + point(at(x), at(y)), cx);
        // A move goes on the next display frame, and the next move no
        // sooner than the page takes it.
        window.simulate_next_frame(cx);
    });
    ui.cx.advance_clock(Duration::from_millis(17));
}

/// Waits for the cursor over the frame to be `want`.
fn wait_for_cursor(ui: &mut Harness, want: Option<CursorStyle>) {
    ui.wait_until(&format!("the cursor {want:?}"), |_, cx, app| {
        app.browser(cx)
            .and_then(|surface| surface.read(cx).page_cursor())
            == want
    });
}

/// While the person drives, the cursor over the frame is the page's under
/// their pointer: a hand over a link, an I-beam over text. Handed back,
/// it is the app's again.
#[test]
fn the_page_shows_its_cursor_under_the_persons_pointer() {
    let (mut ui, _key) = browse("browser-cursor");
    let page = take_over(&mut ui);
    hover_page(&mut ui, page, (10., PAGE_HEADER / 2.));
    wait_for_cursor(&mut ui, Some(CursorStyle::PointingHand));
    hover_page(&mut ui, page, middle(page));
    wait_for_cursor(&mut ui, Some(CursorStyle::IBeam));

    ui.click("browser-hand-back");
    wait_for_cursor(&mut ui, None);
}

/// Firefox reports a wheel in lines, which the agent's browser takes as
/// farther than the app's own lists do: in a page, a notch's glide still goes
/// as far as the notch.
#[test]
fn a_wheel_in_lines_glides_its_distance_in_a_page() {
    let (mut ui, _key) = browse("browser-lines");
    ui.cx.update(|cx| cx.set_global(crate::keys::AsPage));
    widen_panel(&mut ui);
    take_over(&mut ui);
    ui.act(|window, cx| {
        window.scroll("browser-frame", ScrollDelta::Lines(point(0., -3.)), cx);
    });
    let steps = |ui: &Harness| -> Vec<f64> {
        let wheel = |input| match input {
            BrowserInput::Wheel { dy, .. } => Some(dy),
            _ => None,
        };
        inputs(ui.fake()).into_iter().filter_map(wheel).collect()
    };
    ui.poll(
        WAIT,
        "the whole notch",
        |ui| {
            // 40 px a line, as Chromium has it.
            if (steps(ui).iter().sum::<f64>() - 120.).abs() < 0.01 {
                return true;
            }
            ui.cx
                .update_window(ui.window, |_, window, cx| {
                    window.simulate_next_frame(cx);
                    window.draw(cx).clear(cx);
                })
                .expect("window is open");
            false
        },
        |ui| format!("{:?}", steps(ui)),
    );
    assert!(steps(&ui).len() > 1, "it glides");
}

/// While the agent drives, a click on the page sends nothing. Take over
/// hands the page to the person: the pointer's moves go no faster than the
/// page takes them, the latest only, and before any other input; their
/// clicks land on the point of the page under the pointer, a touchpad scrolls it as far as the person saw
/// it move, keys (Tab and Enter too), an input method's text and the
/// user's clipboard type into it, and Esc gives the keyboard back. The agent's browser call meanwhile says it waits for
/// them, through an unload too. Hand back returns the browser to the
/// agent.
#[test]
fn taking_the_browser_over_sends_the_persons_input_to_the_page() {
    let (mut ui, key) = browse("browser-drive");
    widen_panel(&mut ui);
    ui.click("browser-frame");
    ui.frame();
    assert!(
        ui.fake().browser_calls().is_empty(),
        "the agent drives: a click is no input"
    );

    let page = take_over(&mut ui);
    assert_eq!(
        actions(ui.fake()),
        vec![BrowserCall::Control(BrowserControlDriver::User, Some(page))]
    );
    let frame = ui.bounds_of("browser-frame");
    let scale = f64::from(frame.size.width.as_f32()) / f64::from(page.width);
    let (x, y) = middle(page);
    let right = px(40.);
    let moved = wiggle(&mut ui, frame);
    ui.act(|window, cx| {
        window.click_at(
            "browser-frame",
            point(frame.size.width / 2. + right, frame.size.height / 2.),
            cx,
        );
    });
    ui.act(|window, cx| {
        window.scroll(
            "browser-frame",
            ScrollDelta::Pixels(point(px(0.), px(-30.))),
            cx,
        );
    });
    ui.act(|window, cx| window.press("a", cx));
    ui.act(|window, cx| window.press("tab", cx));
    ui.act(|window, cx| window.press("enter", cx));
    compose_then_commit(&mut ui, "に", "日本");
    ui.cx
        .update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("hunter2".into())));
    ui.act(|window, cx| window.press("secondary-v", cx));
    ui.act(|window, cx| window.press("escape", cx));
    ui.act(|window, cx| window.press("b", cx));
    // Focused again, the frame takes keys again.
    ui.click("browser-frame");
    ui.act(|window, cx| window.press("c", cx));
    ui.wait_for_daemon("the key after Esc", |fake| {
        keys(&inputs(fake)).last().map(String::as_str) == Some("up c")
    });

    // The touchpad's scroll comes first, then its fling as it decays
    // (`kinetic.rs`), between the other inputs.
    let (wheels, sent): (Vec<_>, Vec<_>) = inputs(ui.fake())
        .into_iter()
        .partition(|input| matches!(input, BrowserInput::Wheel { .. }));
    assert!(
        matches!(wheels.first(), Some(BrowserInput::Wheel { x: at_x, y: at_y, dx, dy, .. })
            if *dx == 0. && (dy - 30. / scale).abs() < 0.01 && (at_x - x).abs() < 0.5 && (at_y - y).abs() < 0.5),
        "30 px down, in the page's pixels: {wheels:?}"
    );
    check_click(&sent, (x + f64::from(right.as_f32()) / scale, y));
    check_moves(ui.fake(), (x, scale), &moved, right);
    assert_eq!(
        keys(&sent),
        [
            "down a a",
            "up a",
            "down Tab",
            "up Tab",
            r"down Enter \r",
            "up Enter",
            "text 日本",
            "text hunter2",
            "down c c",
            "up c",
        ],
        "Tab, Enter and paste reach the page; after Esc, b stays in rho-ui"
    );
    ui.wait_until("the ring and the address field", |window, _, _| {
        is_visible(window, "browser-url-field")
    });
    let middle = serde_json::json!({"target": {"type": "coordinate", "x": 640, "y": 400}});
    ui.fake()
        .call_browser(&key.id, "click-1", "left_click", &middle, None);
    ui.wait_until("the agent's call waiting", |window, _, _| {
        is_visible(window, "browser-call-waiting")
    });
    park_pointer(&mut ui);
    ui.shot("driving");

    // rho keeps the person driving a browser that unloads: Hand back stays,
    // for the agent's call to go on.
    let mut unloaded = stopped(BrowserState::Unloaded);
    unloaded.driver = BrowserDriver::User;
    ui.fake().set_browser(&key.id, unloaded);
    ui.wait_until("the unloaded browser, still driven", |window, _, _| {
        is_visible(window, "browser-unloaded") && is_visible(window, "browser-call-waiting")
    });
    ui.click("browser-hand-back");
    ui.wait_for_session("the agent to drive", |session| {
        session
            .browser()
            .is_some_and(|browser| browser.driver == BrowserDriver::Agent)
    });
    // The unloaded browser can't be taken over until it runs again.
    ui.wait_until("no switch, and the call going on", |window, _, _| {
        !is_visible(window, "browser-hand-back")
            && !is_visible(window, "browser-take-over")
            && !is_visible(window, "browser-call-waiting")
    });
}

/// Whether the tab's page has the keyboard.
fn page_focused(ui: &mut Harness) -> bool {
    ui.cx
        .update_window(ui.window, |_, window, _| {
            window.find("browser-view").focused() == Some(true)
        })
        .expect("window is open")
}

/// The person's page is a Tab stop after the toolbar, and keeps Tab for
/// itself until Esc, from where Shift+Tab goes back to the toolbar. Handed
/// back with the keyboard in it, the agent's page keeps no key: Tab leaves
/// it.
#[test]
fn tab_reaches_the_persons_page_and_leaves_the_agents() {
    let (mut ui, key) = browse("browser-keyboard");
    take_over(&mut ui);
    let press = |ui: &mut Harness, key: &'static str| {
        ui.act(|window, cx| window.press(key, cx));
        page_focused(ui)
    };
    ui.click("browser-frame");
    assert!(press(&mut ui, "tab"), "Tab is the page's");
    assert!(!press(&mut ui, "escape"), "Esc gives the keyboard back");
    assert!(
        !press(&mut ui, "shift-tab"),
        "to the toolbar, past the page"
    );
    assert!(press(&mut ui, "tab"), "from the toolbar into the page");

    ui.fake().set_browser(&key.id, running(&["tab-1"], "tab-1"));
    ui.wait_until("the agent to drive", |window, _, _| {
        is_visible(window, "browser-take-over")
    });
    assert!(page_focused(&mut ui), "the page still has the keyboard");
    assert!(!press(&mut ui, "tab"), "Tab leaves the agent's page");
}

/// While the person drives, the tabs render at the size of the frame's
/// box, and the page fills it at its own size: Take over names the size,
/// and dragging the panel's edge sends the new one, one request at a time
/// and the latest size only. A frame drawn before the tabs resized still
/// takes clicks on the point under the pointer, and so does the next.
/// Hand back puts the tabs back at the agent's size, scaled to fit.
#[test]
fn a_persons_tabs_take_the_panels_size() {
    let (mut ui, _) = browse("browser-sized");
    let page = take_over(&mut ui);
    assert_eq!(
        ui.fake().browser_calls(),
        [BrowserCall::Control(BrowserControlDriver::User, Some(page))]
    );
    assert!(page.height > page.width, "a tall, narrow panel: {page:?}");
    check_fills(&mut ui);
    park_pointer(&mut ui);
    ui.shot("tall");

    // While a size is on its way, a second drag sends nothing; once it is
    // answered, the box's latest size goes.
    ui.fake().hold(Answers::BrowserViewports);
    drag_panel_wide(&mut ui);
    let (_, wide) = frame_box(&mut ui);
    ui.wait_for_daemon("the wide size", |fake| sizes(fake) == [wide]);
    wait_for_page_at(&mut ui, wide);
    let edge = ui.bounds_of("right-panel");
    let from = point(edge.left() + px(2.), edge.center().y);
    ui.act(|window, cx| window.drag(from, point(from.x + px(200.), from.y), cx));
    let (_, narrower) = frame_box(&mut ui);
    assert!(narrower.width < wide.width, "{narrower:?} from {wide:?}");
    ui.frame();
    assert_eq!(sizes(ui.fake()), [wide], "one size on its way at a time");
    // A click on the wide page, scaled down into the narrower box. rho
    // runs it after the size on its way, as the connection sent them.
    ui.click("browser-frame");
    ui.fake().release(Answers::BrowserViewports);
    ui.wait_for_daemon("the latest size", |fake| sizes(fake) == [wide, narrower]);
    ui.wait_for_daemon("the click on the wide page", |fake| inputs(fake).len() == 2);
    check_click(&inputs(ui.fake()), middle(wide));
    wait_for_page_at(&mut ui, narrower);
    check_fills(&mut ui);
    ui.act(|window, cx| window.click_at("browser-frame", point(px(100.), px(50.)), cx));
    ui.wait_for_daemon("the click on the resized page", |fake| {
        inputs(fake).len() == 4
    });
    check_click(&inputs(ui.fake())[2..], (100., 50.));
    park_pointer(&mut ui);
    ui.shot("resized");

    ui.click("browser-hand-back");
    wait_for_page_at(&mut ui, BrowserViewport::new(1280, 800));
    assert_eq!(
        ui.fake().browser_calls().last(),
        Some(&BrowserCall::Control(BrowserControlDriver::Agent, None))
    );
    let (bounds, _) = frame_box(&mut ui);
    let frame = ui.bounds_of("browser-frame");
    assert!(
        near(frame.origin, bounds.origin)
            && (frame.size.width - bounds.size.width).abs() < px(1.)
            && (frame.size.height - frame.size.width * (800. / 1280.)).abs() < px(1.),
        "the agent's page scaled to fit across: {frame:?} in {bounds:?}"
    );
    park_pointer(&mut ui);
    ui.shot("handed-back");
}

/// What the address field says.
fn address(ui: &mut Harness) -> Option<String> {
    ui.cx
        .update_window(ui.window, |_, window, _| {
            let field = window.find("browser-url-field");
            field.value().map(str::to_owned)
        })
        .expect("window is open")
}

/// Enter in the address gives the page the keyboard, a refused URL staying
/// to correct; Esc does too, and puts the page's own address back.
#[test]
fn the_address_gives_the_page_the_keyboard() {
    let (mut ui, _key) = browse("browser-address-keys");
    take_over(&mut ui);
    ui.click("browser-url");
    ui.act(|window, cx| window.input("refused.test", cx));
    ui.act(|window, cx| window.press("enter", cx));
    assert!(page_focused(&mut ui), "after Enter");
    ui.wait_until("why the URL was refused", |window, _, _| {
        is_visible(window, "browser-url-refused")
    });
    assert_eq!(address(&mut ui).as_deref(), Some("refused.test"));

    ui.click("browser-url");
    ui.act(|window, cx| window.input("half typ", cx));
    ui.act(|window, cx| window.press("escape", cx));
    assert!(page_focused(&mut ui), "after Esc");
    assert_eq!(address(&mut ui).as_deref(), Some(BROWSE_URL));

    // Typed before the browser lists the tab it is for.
    ui.fake().hold(Answers::BrowserActions);
    ui.click("browser-more");
    click_menu_item(&mut ui, "New tab");
    ui.act(|window, cx| window.input("refused.test", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.fake().release(Answers::BrowserActions);
    ui.wait_until("why the new tab's was refused", |window, _, _| {
        is_visible(window, "browser-url-refused")
    });
    assert_eq!(address(&mut ui).as_deref(), Some("refused.test"));
    assert!(page_focused(&mut ui), "once the tab shows");
    ui.click("browser-url-refused-close");
    assert_eq!(address(&mut ui).as_deref(), Some(""), "the page's own");
}

/// While the person drives, a click on the address selects it all, for a
/// URL typed over it (one the daemon refuses says why over the page, until
/// the tab shows another), back goes back, the tabs switch and close,
/// New tab opens one, in the menu while there is one and at the row's end
/// from two (a refusal shows over the page's foot), and Close browser closes every tab, leaving New tab to open another.
#[test]
fn a_person_drives_the_address_and_the_tabs() {
    let (mut ui, key) = browse("browser-drive-tabs");
    widen_panel(&mut ui);
    let page = take_over(&mut ui);
    ui.click("browser-url");
    ui.act(|window, cx| window.input("example.test", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_session("the typed page", |session| {
        session
            .browser()
            .is_some_and(|browser| browser.tabs[0].url == "https://example.test")
    });
    ui.click("browser-url");
    ui.act(|window, cx| window.input("refused.test", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("why the URL was refused", |window, _, _| {
        is_visible(window, "browser-url-refused")
    });
    park_pointer(&mut ui);
    ui.shot("url-refused");
    let mut moved = running(&["tab-1"], "tab-1");
    moved.driver = BrowserDriver::User;
    ui.fake().set_browser(&key.id, moved);
    ui.wait_until("no reason under another page's address", |window, _, _| {
        !is_visible(window, "browser-url-refused")
    });
    ui.click("browser-back");

    ui.click("browser-more");
    click_menu_item(&mut ui, "New tab");
    ui.wait_for_session("the new tab", |session| {
        session
            .browser()
            .is_some_and(|browser| browser.current.as_deref() == Some("tab-2"))
    });
    click_chip(&mut ui, 0, 2);
    ui.wait_for_session("the first tab again", |session| {
        session
            .browser()
            .is_some_and(|browser| browser.current.as_deref() == Some("tab-1"))
    });
    ui.wait_until("tab-2's close button", |window, _, _| {
        is_visible(window, ("browser-close-tab", 1_usize))
    });
    ui.act(|window, cx| window.click(("browser-close-tab", 1_usize), cx));
    ui.wait_for_session("tab-2 closed", |session| {
        session
            .browser()
            .is_some_and(|browser| browser.tabs.len() == 1)
    });
    let tab = |tab: &str| tab.to_owned();
    assert_eq!(
        actions(ui.fake()),
        vec![
            BrowserCall::Control(BrowserControlDriver::User, Some(page)),
            BrowserCall::Navigate(
                tab("tab-1"),
                BrowserDestination::Url {
                    url: "example.test".into()
                }
            ),
            BrowserCall::Navigate(
                tab("tab-1"),
                BrowserDestination::Url {
                    url: "refused.test".into()
                }
            ),
            BrowserCall::Navigate(tab("tab-1"), BrowserDestination::Back),
            BrowserCall::Tab(BrowserTabAction::New),
            BrowserCall::Tab(BrowserTabAction::Activate { tab: tab("tab-1") }),
            BrowserCall::Tab(BrowserTabAction::Close { tab: tab("tab-2") }),
        ]
    );

    // At rho's limit of ten tabs, + is refused, and says why.
    let mut full = full("tab-1");
    full.driver = BrowserDriver::User;
    ui.fake().set_browser(&key.id, full);
    click_chip(&mut ui, 0, 10);
    ui.click("browser-new-tab");
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "browser-action-refused")
    });
    // The new tab that showed at once goes with the refusal.
    ui.act(|window, _| {
        assert!(!is_visible(window, "browser-blank"));
        let chips = window.within("browser-tabs");
        assert!(chips.try_find(9_usize).is_some(), "the ten tabs");
        assert!(chips.try_find(10_usize).is_none(), "and no new one");
    });

    ui.click("browser-more");
    click_menu_item(&mut ui, "Close browser");
    ui.wait_until("no tabs, and New tab", |window, _, _| {
        is_visible(window, "browser-no-tabs") && is_visible(window, "browser-open-tab")
    });
    assert_eq!(actions(ui.fake()).last(), Some(&BrowserCall::Close));
    park_pointer(&mut ui);
    ui.shot("no-tabs-driving");
    ui.click("browser-open-tab");
    ui.wait_until("the new tab's frame", |window, _, _| {
        is_visible(window, "browser-frame")
    });
}

/// A person's page covers its box at a display scale that ends the box
/// within a CSS pixel too, and a click on the box's last device pixel lands
/// on the page's point under it.
#[test]
fn a_persons_page_covers_its_box_at_fractional_display_scales() {
    let (mut ui, _) = browse("browser-scaled");
    take_over(&mut ui);
    for (clicked, scale) in [1.25, 1.5].into_iter().enumerate() {
        ui.cx.simulate_window_scale_factor_change(ui.window, scale);
        ui.frame();
        let (bounds, viewport) = frame_box(&mut ui);
        assert!(
            bounds.size.width.as_f32().fract() > 0. && bounds.size.height.as_f32().fract() > 0.,
            "the box ends within a pixel at {scale}: {bounds:?}"
        );
        wait_for_page_at(&mut ui, viewport);
        check_fills(&mut ui);
        let last = bounds.size - size(px(0.5 / scale), px(0.5 / scale));
        ui.act(|window, cx| window.click_at("browser-box", point(last.width, last.height), cx));
        ui.wait_for_daemon("the click", |fake| inputs(fake).len() == 2 * (clicked + 1));
        let at = (last.width.as_f32().into(), last.height.as_f32().into());
        check_click(&inputs(ui.fake())[2 * clicked..], at);
    }
}

/// Whether `a` and `b` are within a pixel of each other.
fn near(a: Point<Pixels>, b: Point<Pixels>) -> bool {
    (a.x - b.x).abs() < px(1.) && (a.y - b.y).abs() < px(1.)
}

/// The newest browser call marks where it acted: a click by coordinate
/// pings its point on the page as soon as it runs, a finished click by
/// ref outlines the element in the box rho measured, its ref on one line
/// inside the page however small and near a corner the element is, and the
/// next browser call clears the mark.
#[test]
fn the_agents_newest_browser_call_marks_where_it_acted() {
    let (mut ui, key) = browse("browser-marks");
    widen_panel(&mut ui);
    let middle = serde_json::json!({"target": {"type": "coordinate", "x": 640, "y": 400}});
    ui.fake()
        .call_browser(&key.id, "click-1", "left_click", &middle, None);
    ui.wait_until("the click's ping", |window, _, _| {
        is_visible(window, "browser-ping")
    });
    let frame = ui.bounds_of("browser-frame");
    let ping = ui.bounds_of("browser-ping");
    assert!(
        near(ping.center(), frame.center()),
        "the ping on the page's middle: {ping:?} in {frame:?}"
    );
    park_pointer(&mut ui);
    ui.shot("ping");

    // Get started, where the fake's page draws it.
    let rect = BrowserRect::new(308, 236, 132, 38);
    let element = BrowserElement::new("tab-1", "ref_12", rect, BrowserViewport::new(1280, 800));
    let input = serde_json::json!({"target": {"type": "ref", "ref": "ref_12"}});
    let finished = Some(("tab-1", Some(element)));
    ui.fake()
        .call_browser(&key.id, "click-2", "left_click", &input, finished);
    ui.wait_until("the element's outline alone", |window, _, _| {
        is_visible(window, "browser-outline") && !is_visible(window, "browser-ping")
    });
    let scale = (frame.size.width / px(1280.)).min(frame.size.height / px(800.));
    let page = frame.center() - point(px(640.), px(400.)) * scale;
    let outline = ui.bounds_of("browser-outline");
    assert!(
        near(outline.origin, page + point(px(308.), px(236.)) * scale)
            && near(
                point(outline.size.width, outline.size.height),
                point(px(132.), px(38.)) * scale
            ),
        "the outline on the element's box: {outline:?}"
    );
    park_pointer(&mut ui);
    ui.shot("outline");

    let rect = BrowserRect::new(1270, 0, 8, 8);
    let element = BrowserElement::new("tab-1", "ref_12", rect, BrowserViewport::new(1280, 800));
    let finished = Some(("tab-1", Some(element)));
    ui.fake()
        .call_browser(&key.id, "click-3", "left_click", &input, finished);
    ui.wait_until("the outline in the corner", |window, _, _| {
        is_visible(window, "browser-outline")
            && window.find("browser-outline").bounds().size.width < outline.size.width
    });
    let label = ui.bounds_of("browser-outline-label");
    assert!(
        label.size.height < label.size.width
            && label.top() >= frame.top()
            && label.right() <= frame.right() + px(0.5),
        "the ref on one line of the page: {label:?} in {frame:?}"
    );

    let input = serde_json::json!({ "filter": "interactive" });
    ui.fake()
        .call_browser(&key.id, "read-4", "read_page", &input, None);
    ui.wait_until("no mark", |window, _, _| {
        !is_visible(window, "browser-outline") && !is_visible(window, "browser-ping")
    });
    assert!(ui.session().browser_mark().is_none());
}

/// Show on a finished browser call's line shows the tab the call acted
/// in while the agent works in another, whose tab is marked; the panel
/// follows the agent again once it moves. Once the tab closes, Show is greyed out.
#[test]
fn show_views_the_tab_a_browser_call_acted_in() {
    let (mut ui, key) = browse("browser-show");
    widen_panel(&mut ui);
    let fake = |ui: &Harness, browser| ui.fake().set_browser(&key.id, browser);
    fake(&ui, running(&["tab-1", "tab-2"], "tab-1"));
    let input = serde_json::json!({"target": {"type": "coordinate", "x": 640, "y": 400}});
    let finished = Some(("tab-2", None));
    ui.fake()
        .call_browser(&key.id, "click-1", "left_click", &input, finished);
    let show = |ui: &mut Harness| {
        ui.wait_until("Show", |window, _, _| is_visible(window, "browser-show"));
        ui.click("browser-show");
        wait_for_watch(ui, "tab-2");
        ui.wait_until("the mark on the agent's tab", |window, _, _| {
            is_visible(window, "browser-agent-tab") && is_visible(window, "browser-frame")
        });
    };
    show(&mut ui);
    park_pointer(&mut ui);
    ui.shot("show");

    // The agent moves: the panel follows it.
    fake(&ui, running(&["tab-1", "tab-2", "tab-3"], "tab-3"));
    wait_for_watch(&mut ui, "tab-3");
    ui.wait_until("the agent's tab", |window, _, _| {
        !is_visible(window, "browser-agent-tab")
    });

    fake(&ui, running(&["tab-1", "tab-3"], "tab-3"));
    ui.wait_until("Show greyed out", |window, _, _| {
        window.find("browser-show").disabled() == Some(true)
    });
}

/// With no browser, or one that crashed, the address takes a URL: Enter
/// takes the browser over, which starts it, and once rho hands it over,
/// opens the URL in a new tab, at the size the take-over named.
#[test]
fn a_person_opens_a_page_to_start_the_browser() {
    opens_a_page("browser-open", None);
    opens_a_page("browser-open-crashed", Some(BrowserState::Crashed));
}

/// Opens a page by its address with no browser yet, or one in `state`.
fn opens_a_page(name: &'static str, state: Option<BrowserState>) {
    let mut ui = Harness::start(name, Script::default());
    new_session_with(&mut ui, "hello");
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the turn to end", |session| {
        session.state() == &RunState::Idle
    });
    ui.toggle_panel_key();
    ui.click("open-surface-browser");
    ui.wait_until("an address to type", |window, _, _| {
        is_visible(window, "browser-not-started") && is_visible(window, "browser-url-field")
    });
    if let Some(state) = state {
        let key = active_key(&mut ui);
        ui.fake().set_browser(&key.id, stopped(state));
        ui.wait_until("the state", |window, _, _| {
            !is_visible(window, "browser-not-started") && is_visible(window, "browser-url-field")
        });
    }
    drag_panel_wide(&mut ui);
    park_pointer(&mut ui);
    ui.shot("before");

    let (_, asked) = frame_box(&mut ui);
    ui.fake().hold(Answers::BrowserStarts);
    ui.click("browser-url-field");
    ui.act(|window, cx| window.input("widgets.acme.test/docs", cx));
    ui.act(|window, cx| window.press("enter", cx));
    // rho starts it before it hands it over, and answers then: the
    // address keeps what was typed, and no tab opens yet.
    ui.wait_until("the browser starting", |window, _, _| {
        is_visible(window, "browser-starting") && is_visible(window, "browser-url-field")
    });
    assert_eq!(actions(ui.fake()), [], "nothing opens before it runs");
    park_pointer(&mut ui);
    ui.shot("starting");

    ui.fake().release(Answers::BrowserStarts);
    let url = BrowserDestination::Url {
        url: "widgets.acme.test/docs".into(),
    };
    ui.wait_for_daemon("the page in a new tab", |fake| {
        actions(fake)
            == [
                BrowserCall::Control(BrowserControlDriver::User, Some(asked)),
                BrowserCall::Tab(BrowserTabAction::New),
                BrowserCall::Navigate("tab-1".into(), url.clone()),
            ]
    });
    ui.wait_for_session("the person's page", |session| {
        session.browser().is_some_and(|browser| {
            browser.driver == BrowserDriver::User
                && browser.tabs.iter().any(|tab| tab.url == BROWSE_URL)
        })
    });
    // One tab takes no room from the page, so it never resizes.
    wait_for_page_at(&mut ui, asked);
    assert_eq!(sizes(ui.fake()), []);
    park_pointer(&mut ui);
    ui.shot("opened");
}

/// A daemon whose hello names no browser, a rho before 3.10 or one built
/// without it, gets Browser greyed in +, saying why, and no Browser tab.
#[test]
fn a_rho_without_a_browser_greys_browser_out() {
    let fake = FakeDaemon::start(Script::default());
    fake.without_browser();
    keep(&fake, &["s1", "old"]);
    let mut ui = Harness::open(
        "browser-none",
        fake.target(),
        Some(fake),
        Projects::default(),
    );
    new_session_with(&mut ui, "hello");
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.toggle_panel_key();
    ui.wait_until("the surface list", |window, _, _| {
        is_visible(window, "open-surface-browser")
    });
    let has_browser = ui.cx.update(|cx| {
        let view = ui.app.read(cx).active_session().expect("a session is open");
        view.read(cx).daemon().info().has_browser()
    });
    assert!(!has_browser, "the daemon named no browser");
    ui.act(|window, cx| window.hover("open-surface-browser", cx));
    // Past the tooltip's delay, so the shot shows why.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("greyed");
    // A list row says nothing of being disabled: a click opens nothing.
    ui.act(|window, cx| window.click("open-surface-browser", cx));
    ui.act(|window, _| {
        assert!(!is_visible(window, "panel-tab-browser"));
        assert!(is_visible(window, "panel-surface-list"));
        assert!(window.try_find("notification").is_none(), "a mouse hovers");
    });
    // A finger has no tooltip: its tap says why.
    history::tap(&mut ui, &"open-surface-browser".into());
    ui.wait_until("why", |window, _, _| {
        window.try_find("notification").is_some()
    });
    // Past the notice's fade.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("greyed-tapped");
}

/// Drags the right panel's edge so the panel is `width` wide.
fn drag_panel_to(ui: &mut Harness, width: Pixels) {
    let edge = ui.bounds_of("right-panel");
    let from = point(edge.left() + px(2.), edge.center().y);
    let to = point(edge.right() - width, from.y);
    ui.act(|w, cx| w.drag(from, to, cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
}

/// The toolbar's controls in order, by their element ids, with where each
/// is drawn: back and forward only while they fit.
fn toolbar_parts(ui: &mut Harness) -> Vec<(&'static str, Bounds<Pixels>)> {
    let ids = [
        "browser-back",
        "browser-forward",
        "browser-reload",
        "browser-url-field",
        "browser-url",
        "browser-hand-back",
        "browser-take-over",
        "browser-more",
    ];
    ui.cx
        .update_window(ui.window, |_, window, _| {
            ids.into_iter()
                .filter(|id| is_visible(window, *id))
                .map(|id| (id, window.find(id).bounds()))
                .collect()
        })
        .expect("window is open")
}

/// Whether the toolbar's `parts` sit side by side inside `panel`, none
/// cut off or over another.
fn fit_side_by_side(parts: &[(&str, Bounds<Pixels>)], panel: Bounds<Pixels>) -> bool {
    parts
        .windows(2)
        .all(|pair| pair[0].1.right() <= pair[1].1.left())
        && parts
            .iter()
            .all(|(_, bounds)| bounds.left() >= panel.left() && bounds.right() <= panel.right())
}

/// What the toolbar keeps at a width.
#[derive(Clone, Copy, Debug)]
struct Toolbar {
    /// Take over or Hand back shows its label.
    labelled: bool,
    /// Back and forward show.
    steps: bool,
    /// The address's width.
    address: Pixels,
}

/// At every width of the panel, down to its narrowest, Take over or Hand
/// back and the overflow menu stay in it, nothing cut off or overlapping.
/// Take over keeps its label. While the person drives, first Hand back
/// drops its own, then back and forward go into the menu, where Back still
/// goes back. Each gives way only once the address is within a rem of its
/// least, so the toolbar keeps all that fits.
#[test]
fn the_toolbar_keeps_its_switch_and_menu_at_every_width() {
    let (mut ui, _key) = browse("browser-toolbar");
    let rem = ui
        .cx
        .update_window(ui.window, |_, window, _| window.rem_size())
        .expect("window is open");
    let address_most = (BrowserSurface::ADDRESS_MIN + rems(1.)).to_pixels(rem);
    for driver in ["browser-take-over", "browser-hand-back"] {
        if driver == "browser-hand-back" {
            drag_panel_to(&mut ui, px(384.));
            take_over(&mut ui);
        }
        // Widest first.
        let mut toolbars = Vec::new();
        for width in (256_u16..=384).rev().step_by(8) {
            let width = px(f32::from(width));
            drag_panel_to(&mut ui, width);
            let mut parts = toolbar_parts(&mut ui);
            // While the person drives, the address at rest lies over its field.
            if driver == "browser-hand-back" {
                parts.retain(|(part, _)| *part != "browser-url");
            }
            let panel = ui.bounds_of("right-panel");
            assert!(
                fit_side_by_side(&parts, panel),
                "{driver} at {width:?}: {parts:?} in {panel:?}"
            );
            let part = |ids: &[&str]| {
                parts
                    .iter()
                    .find(|(part, _)| ids.contains(part))
                    .map(|(_, bounds)| bounds.size)
            };
            let switch = part(&[driver]).expect("the switch shows");
            assert!(part(&["browser-more"]).is_some(), "the menu shows");
            // The field while the person drives, its read-only form else.
            let address = part(&["browser-url-field", "browser-url"])
                .expect("the address shows")
                .width;
            toolbars.push(Toolbar {
                labelled: switch.width > switch.height,
                steps: part(&["browser-back"]).is_some(),
                address,
            });
        }
        if driver == "browser-take-over" {
            assert!(
                toolbars.iter().all(|toolbar| toolbar.labelled),
                "{toolbars:?}"
            );
            park_pointer(&mut ui);
            ui.shot("narrowest");
            continue;
        }
        // Each part gives way in turn, for good, and only once the
        // address is within a rem of its least.
        let gives_way = toolbars.windows(2).all(|pair| {
            let (wider, next) = (pair[0], pair[1]);
            (wider.labelled || !next.labelled)
                && (wider.steps || !next.steps)
                && (wider.steps || !wider.labelled)
        });
        assert!(gives_way, "{driver}: {toolbars:?}");
        let kept_by: [fn(&Toolbar) -> bool; 2] =
            [|toolbar| toolbar.labelled, |toolbar| toolbar.steps];
        for keeps in kept_by {
            let gave_way = toolbars.iter().any(|toolbar| !keeps(toolbar));
            let last = toolbars.iter().rfind(|toolbar| keeps(toolbar));
            assert!(
                gave_way && last.is_some_and(|toolbar| toolbar.address <= address_most),
                "{driver}: {toolbars:?}"
            );
        }
        park_pointer(&mut ui);
        ui.shot("narrowest-driving");
    }

    ui.click("browser-more");
    click_menu_item(&mut ui, "Back");
    ui.wait_for_daemon("Back from the menu", |fake| {
        actions(fake).last()
            == Some(&BrowserCall::Navigate(
                "tab-1".into(),
                BrowserDestination::Back,
            ))
    });
}

/// New tab shows the tab at once, before the daemon answers: its tab, an
/// empty page, and the address, which takes the keyboard. A URL typed meanwhile loads in the tab once the browser lists it, before or
/// after the daemon answers, and + opens no second tab meanwhile. Reload,
/// as back and forward, shows the tab loading from the click until the
/// daemon answers.
#[test]
fn tab_actions_show_at_once() {
    let (mut ui, _key) = browse("browser-at-once");
    widen_panel(&mut ui);
    take_over(&mut ui);
    ui.fake().hold(Answers::BrowserActions);
    ui.click("browser-more");
    click_menu_item(&mut ui, "New tab");
    ui.frame();
    ui.act(|window, _| {
        assert!(is_visible(window, "browser-blank"), "the empty page");
        let chips = window.within("browser-tabs");
        assert!(chips.try_find(1_usize).is_some(), "the new tab's chip");
    });
    park_pointer(&mut ui);
    ui.shot("new-tab");
    // One new tab at a time.
    ui.act(|window, cx| {
        assert!(!is_usable(window, "browser-new-tab"));
        window.click("browser-new-tab", cx);
    });
    ui.act(|window, cx| window.input("example.test", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("New tab held", |fake| {
        fake.waiting(Answers::BrowserActions) == 1
    });
    assert!(
        !actions(ui.fake())
            .iter()
            .any(|call| matches!(call, BrowserCall::Tab(_) | BrowserCall::Navigate(..))),
        "nothing acted yet"
    );
    ui.fake().release(Answers::BrowserActions);
    ui.wait_for_session("the typed page in the new tab", |session| {
        session.browser().is_some_and(|browser| {
            browser.tabs.len() == 2 && browser.tabs[1].url == "https://example.test"
        })
    });
    let tab = |tab: &str| tab.to_owned();
    // After the take-over.
    assert_eq!(
        actions(ui.fake())[1..],
        [
            BrowserCall::Tab(BrowserTabAction::New),
            BrowserCall::Navigate(
                tab("tab-2"),
                BrowserDestination::Url {
                    url: "example.test".into()
                }
            ),
        ]
    );

    ui.wait_until("the new tab on screen", |window, _, _| {
        !is_visible(window, "browser-blank") && !is_visible(window, "browser-loading")
    });
    ui.fake().hold(Answers::BrowserActions);
    ui.click("browser-reload");
    ui.frame();
    assert!(
        ui.cx
            .update_window(ui.window, |_, window, _| is_visible(
                window,
                "browser-loading"
            ))
            .expect("window is open"),
        "the tab loads from the click"
    );
    ui.fake().release(Answers::BrowserActions);
    ui.wait_until("the reload answered", |window, _, _| {
        !is_visible(window, "browser-loading")
    });

    // The browser lists a new tab before its answer comes: its chip shows
    // once, and the URL typed meanwhile loads in it.
    ui.fake().hold(Answers::BrowserTabAnswers);
    ui.click("browser-new-tab");
    ui.act(|window, cx| window.input("third.test", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_session("the browser listing the third tab", |session| {
        session
            .browser()
            .is_some_and(|browser| browser.tabs.len() == 3)
    });
    ui.frame();
    ui.act(|window, _| {
        assert!(is_visible(window, "browser-blank"));
        let chips = window.within("browser-tabs");
        assert!(chips.try_find(2_usize).is_some(), "the new tab's chip");
        assert!(chips.try_find(3_usize).is_none(), "and no second one");
    });
    ui.fake().release(Answers::BrowserTabAnswers);
    ui.wait_for_session("the typed page in the third tab", |session| {
        session
            .browser()
            .is_some_and(|browser| browser.tabs[2].url == "https://third.test")
    });
}

/// A new tab on its way lets go when it can't show. Closed before the
/// daemon's answer came, it leaves the tab on screen showing again. After
/// the person picks another tab and opens one more, the first's late
/// answer never takes the second's place: a URL typed into the second
/// loads there.
#[test]
fn a_new_tab_on_its_way_lets_go_when_it_cannot_show() {
    let (mut ui, key) = browse("browser-new-tab-lets-go");
    widen_panel(&mut ui);
    take_over(&mut ui);
    let tabs = |count: usize| {
        move |session: &rho_ui_core::Session| {
            session
                .browser()
                .is_some_and(|browser| browser.tabs.len() == count)
        }
    };

    ui.fake().hold(Answers::BrowserTabAnswers);
    ui.click("browser-more");
    click_menu_item(&mut ui, "New tab");
    ui.wait_for_session("the browser listing the new tab", tabs(2));
    let mut closed = running(&["tab-1"], "tab-1");
    closed.driver = BrowserDriver::User;
    ui.fake().set_browser(&key.id, closed);
    ui.wait_for_session("the new tab closed", tabs(1));
    ui.fake().release(Answers::BrowserTabAnswers);
    ui.wait_until("the tab on screen again", |window, _, _| {
        !is_visible(window, "browser-blank") && is_visible(window, "browser-frame")
    });

    ui.fake().hold(Answers::BrowserTabAnswers);
    ui.click("browser-more");
    click_menu_item(&mut ui, "New tab");
    ui.wait_for_session("the browser listing the first new tab", tabs(2));
    click_chip(&mut ui, 0, 2);
    ui.click("browser-new-tab");
    ui.act(|window, cx| window.input("typed.test", cx));
    ui.act(|window, cx| window.press("enter", cx));
    // The connection sends the pick and the second New after the first
    // New's answer, as rho answers them in turn.
    ui.fake().release(Answers::BrowserTabAnswers);
    ui.wait_for_session("the typed page in the second new tab", |session| {
        session.browser().is_some_and(|browser| {
            browser
                .tabs
                .get(2)
                .is_some_and(|tab| tab.url == "https://typed.test")
        })
    });
    let urls: Vec<String> = ui
        .session()
        .browser()
        .map_or_default(|browser| browser.tabs.iter().map(|tab| tab.url.clone()).collect());
    assert!(
        !urls[1].contains("typed.test"),
        "the first new tab keeps its page: {urls:?}"
    );
}
