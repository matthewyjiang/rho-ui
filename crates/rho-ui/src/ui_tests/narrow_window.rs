//! A window under 720 px wide, as a phone's: the page has all of it, the
//! sidebar and the right panel lie over the page, and Settings shows its
//! list, then a page.

use gpui_kit::{point, InputEvent as _, MouseButton, Point, TouchEvent, TouchPhase};

use super::*;
use crate::{app::RELIST, keys::AsPage};

pub(super) const PHONE: (f32, f32) = (390., 844.);
const ROW: &str = "session-local-s1";
const BESIDE: &str = "beside-side";
/// How long a finger's tap is.
pub(super) const TAP: Duration = Duration::from_millis(50);

/// A phone's window, with a session listed.
fn start(name: &'static str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    ui.wait_until("saved sessions", |window, _, _| is_visible(window, ROW));
    scale_window(&mut ui, 100, PHONE);
    ui
}

/// Opens the sidebar with the button on the page, which has nothing under
/// it: the page's first control or text starts beside or below it.
fn open_sidebar_from(ui: &mut Harness, first: &'static str) {
    let (button, first) = (ui.bounds_of("toggle-sidebar"), ui.bounds_of(first));
    assert_eq!((button.left(), button.right()), (px(8.), px(52.)));
    assert!(!button.intersects(&first), "{button:?} on {first:?}");
    ui.toggle_pane("toggle-sidebar");
    assert!(shows(ui, "sidebar") && shows(ui, BESIDE));
}

/// A finger on the middle of `id` for `held`: a tap, or from half a second
/// on, a long press.
pub(super) fn finger(ui: &mut Harness, id: &'static str, held: Duration) {
    let position = ui.bounds_of(id).center();
    finger_at(ui, position, held);
}

/// [`finger`], at `position`.
pub(super) fn finger_at(ui: &mut Harness, position: Point<Pixels>, held: Duration) {
    let touch = |ui: &mut Harness, phase| {
        ui.act(|window, cx| {
            let touch = TouchEvent {
                phase,
                position,
                ..TouchEvent::default()
            };
            window.dispatch_event(touch.to_platform_input(), cx);
        });
    };
    touch(ui, TouchPhase::Started);
    ui.cx.advance_clock(held);
    ui.frame();
    touch(ui, TouchPhase::Ended);
    ui.settle();
}

fn shows(ui: &mut Harness, id: &'static str) -> bool {
    let mut shows = false;
    ui.act(|window, _| shows = is_visible(window, id));
    shows
}

/// Presses the window at `x`, halfway down.
fn press_at(ui: &mut Harness, x: f32) {
    let at = point(px(x), px(400.));
    ui.act(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
    ui.settle();
}

/// Whether the page has the keyboard in its composer; else it is in none of
/// its fields, which would raise a phone's own keyboard.
fn composer_has_keyboard(ui: &mut Harness) -> bool {
    let app = ui.app.clone();
    let mut focused = false;
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session");
        let view = view.read(cx);
        focused = view.composer_focus_handle(cx).is_focused(window);
        assert!(focused || view.view_focus_handle().is_focused(window));
    });
    focused
}

/// On a phone, whose keyboard may have no key that sends, a tap on Send
/// sends, steers or queues. A double tap must not stop the turn.
#[test]
fn a_phone_sends_by_tap_whichever_key_sends() {
    let send_with = |ui: &mut Harness, send_key| {
        ui.cx.update(|cx| {
            let mut settings = cx.global::<Settings>().clone();
            settings.send_key = send_key;
            settings.apply(cx);
        });
    };
    let mut ui = start("narrow-send");
    ui.cx.update(|cx| cx.set_global(AsPage));
    send_with(&mut ui, SendKey::ModEnter);
    ui.toggle_pane("toggle-sidebar");
    ui.click(ROW);
    ui.wait_for_session("the session", |session| !session.is_replaying());

    // The turn "flaky" starts runs on until it is stopped.
    ui.type_in("");
    ui.act(|window, cx| {
        window.press("enter", cx);
        window.input("flaky", cx);
    });
    assert_eq!(ui.composer_text(), "\nflaky");
    finger(&mut ui, "composer-send", TAP);
    ui.wait_until("the turn", |window, _, _| {
        is_visible(window, "composer-stop")
    });
    // Stop shows before the daemon has the prompt.
    ui.wait_for_daemon("the prompt", |fake| fake.prompts("s1") == 1);
    assert!(!shows(&mut ui, "composer-send"), "nothing to send");

    // The fake's model never reads the steer "wait", so the turn goes on.
    ui.cx.update(App::remove_global::<AsPage>);
    ui.type_in("wa");
    assert!(shows(&mut ui, "composer-send"));
    assert!(!shows(&mut ui, "composer-queue"), "on a computer");
    ui.cx.update(|cx| cx.set_global(AsPage));
    ui.type_in("it");
    let steer = ui.bounds_of("composer-send");
    shots(&mut ui, "steer");
    finger_at(&mut ui, steer.center(), TAP);
    finger_at(&mut ui, steer.center(), TAP);
    ui.wait_for_daemon("the steer", |fake| fake.steers("s1") == ["wait".into()]);
    assert_eq!(ui.composer_text(), "");
    assert_eq!(ui.bounds_of("composer-stop"), steer);

    send_with(&mut ui, SendKey::Enter);
    ui.type_in("wait");
    assert!(shows(&mut ui, "composer-send"));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("the steer by key", |fake| fake.steers("s1").len() == 2);

    ui.wait_for_answer();
    ui.type_in("later");
    finger(&mut ui, "composer-queue", TAP);
    ui.wait_for_session("queued", |session| {
        session
            .queue()
            .messages
            .iter()
            .any(|m| !m.steer && m.text == "later")
    });
    finger(&mut ui, "composer-stop", TAP);
    ui.wait_for_session("the turn stopped", |session| !session.state().is_busy());
    assert_eq!(ui.fake().steers("s1").len(), 2, "Stop sends nothing");
}

/// The open sidebar lies over the page, which keeps its place, and picking
/// a session shows that on the page.
#[test]
fn the_sidebar_lies_over_a_narrow_page_until_a_session_is_picked() {
    let mut ui = start("narrow-sidebar");
    assert!(!shows(&mut ui, "sidebar"), "the page comes first");
    shots(&mut ui, "start");
    ui.toggle_pane("toggle-sidebar");
    assert_eq!(ui.bounds_of("sidebar").size.width, px(342.));
    shots(&mut ui, "sidebar");

    ui.click(ROW);
    ui.settle();
    assert!(!shows(&mut ui, "sidebar") && !shows(&mut ui, BESIDE));
    assert!(!composer_has_keyboard(&mut ui));
    let page = ui.bounds_of("session-view");
    assert_eq!((page.left(), page.right()), (px(0.), px(390.)));
    shots(&mut ui, "page");
    ui.toggle_pane("toggle-sidebar");
    assert_eq!(ui.bounds_of("session-view"), page, "under the sidebar");
    // The session on screen, picked again, is still somewhere to go.
    ui.click(ROW);
    ui.settle();
    assert!(!shows(&mut ui, BESIDE));
}

/// Every page has the button that opens the sidebar, clear of its own
/// controls, down to the smallest phone's; from Limits and a draft too,
/// where the sidebar is the only way to the sessions.
#[test]
fn every_narrow_page_opens_the_sidebar() {
    let mut ui = start("narrow-pages");
    scale_window(&mut ui, 100, (320., 568.));
    open_sidebar_from(&mut ui, "empty-new-session");
    ui.choose_new("Session");
    ui.settle();
    shots(&mut ui, "draft");
    open_sidebar_from(&mut ui, "title-project");
    for (open, first, name) in [
        ("open-limits", "limits-back", "limits"),
        (ROW, "title-project", "session"),
    ] {
        ui.click(open);
        ui.settle();
        shots(&mut ui, name);
        open_sidebar_from(&mut ui, first);
    }
}

/// The page's button tells what the rail beside a wider one does, as it
/// changes.
#[test]
fn the_narrow_pages_button_tells_what_the_sessions_do() {
    let mut ui = start("narrow-marks");
    ui.wait_for_label("toggle-sidebar", "Expand sidebar");
    ui.fake().pose("s1", Pose::Approval("make deploy"));
    ui.wait_for_label("toggle-sidebar", "Expand sidebar: 1 session needs you");
    shots(&mut ui, "needs-you");
    ui.toggle_pane("toggle-sidebar");
    ui.wait_for_label("toggle-sidebar", "Collapse sidebar");
}

/// A finger held on a row opens its menu, on a shelf's rows too: the
/// card a pointer gets beside the sidebar would lie on them, so the menu
/// starts with it.
#[test]
fn a_held_finger_opens_a_rows_menu_in_a_narrow_window() {
    const HOLD: Duration = Duration::from_millis(700);
    let mut ui = start("narrow-row-menu");
    ui.toggle_pane("toggle-sidebar");
    finger(&mut ui, ROW, HOLD);
    assert!(shows(&mut ui, "session-card"));
    shots(&mut ui, "menu");
    click_menu_item(&mut ui, "Settle");
    ui.wait_until("the row on its shelf", |window, _, _| {
        !is_visible(window, ROW) && is_visible(window, "toggle-settled")
    });

    finger(&mut ui, "toggle-settled", TAP);
    ui.wait_until("the shelf's rows", |window, _, _| is_visible(window, ROW));
    // A pointer rests where the finger was, on a row the shelf put there.
    ui.act(|window, cx| window.hover(ROW, cx));
    ui.settle();
    finger(&mut ui, ROW, HOLD);
    assert!(shows(&mut ui, "session-card"));
    shots(&mut ui, "shelf-menu");
    click_menu_item(&mut ui, "Restore");
    ui.wait_for_daemon("the row back", |fake| {
        matches!(fake.mark("s1"), Some(SessionMark::Kept { .. }))
    });
}

/// One side at a time lies over the page and keeps the keyboard. Its own
/// toggle, a press beside it and Escape each shut it, the keyboard goes
/// back to the page, and none of it is saved. A press where a side is still
/// sliding to doesn't.
#[test]
fn a_side_over_a_narrow_page_shuts_beside_it_and_on_escape() {
    let mut ui = start("narrow-panel");
    ui.click("toggle-sidebar");
    press_at(&mut ui, 200.);
    assert!(shows(&mut ui, BESIDE), "the sidebar stays open");
    ui.click(ROW);
    ui.settle();
    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    press_at(&mut ui, 200.);
    let panel = ui.bounds_of("right-panel");
    assert_eq!((panel.left(), panel.right()), (px(0.), px(390.)));
    shots(&mut ui, "panel");
    ui.toggle_pane("toggle-right-panel");
    assert!(!shows(&mut ui, "right-panel"), "its toggle shuts it");
    ui.toggle_panel_key();
    ui.act(|window, cx| window.press("secondary-b", cx));
    ui.settle();
    assert!(shows(&mut ui, ROW) && !shows(&mut ui, "right-panel"));

    press_at(&mut ui, 370.);
    assert!(!shows(&mut ui, BESIDE), "a press beside it shuts it");
    assert!(!composer_has_keyboard(&mut ui));

    ui.toggle_panel_key();
    // Files has no field, so the keyboard isn't given one under the panel.
    ui.click("open-surface-files");
    ui.settle();
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    assert!(!shows(&mut ui, "right-panel"), "Escape shuts it");
    assert!(composer_has_keyboard(&mut ui));
    for key in [Key::SidebarLayout, Key::RightPanel] {
        assert_eq!(ui.state.get(key), None, "saved for the desktop too");
    }
}

/// Why nothing is there is said on the page, as the sidebar that says it is
/// shut.
#[test]
fn a_narrow_page_says_why_it_has_no_connection() {
    let mut ui = start("narrow-lost");
    ui.fake().crash();
    ui.wait_until("the crash", |window, _, _| {
        is_visible(window, "toggle-sidebar") && is_visible(window, "server-notice-retry")
    });
    shots(&mut ui, "page");
    let notice = ui.bounds_of("server-notice");
    assert!(
        notice.left() >= px(0.) && notice.right() <= px(390.),
        "{notice:?}"
    );
    let hellos = ui.fake().hellos();
    ui.click("server-notice-retry");
    ui.wait_for_daemon("Reconnect to dial", |fake| fake.hellos() > hellos);
}

/// A failure's notice fits the window, and a finger's tap anywhere on it
/// closes it, as its Close shows only under a mouse; a mouse's click on it
/// doesn't.
#[test]
fn a_tap_closes_a_failure_that_fits_a_narrow_window() {
    let mut ui = start("narrow-failure");
    scale_window(&mut ui, 100, (320., 640.));
    let count = |ui: &mut Harness| {
        let mut count = 0;
        ui.act(|window, cx| count = window.notifications(cx).len());
        count
    };
    let edge = px(3.);
    for part in ["title", "icon", "top left", "bottom right"] {
        ui.act(|window, cx| {
            crate::failure::tell("Couldn't open the session", "No answer", window, cx);
        });
        ui.settle();
        ui.shot("notice");
        let notice = ui.bounds_of("notification");
        assert_eq!((notice.left(), notice.right()), (px(16.), px(304.)));
        let at = match part {
            "title" => notice.origin + point(px(60.), px(24.)),
            "icon" => notice.origin + point(px(24.), px(24.)),
            "top left" => notice.origin + point(edge, edge),
            _ => notice.bottom_right() - point(edge, edge),
        };
        ui.act(|window, cx| {
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        });
        ui.settle();
        assert_eq!(count(&mut ui), 1, "a click on its {part} leaves it");
        for phase in [TouchPhase::Started, TouchPhase::Ended] {
            ui.act(|window, cx| {
                let touch = TouchEvent {
                    phase,
                    position: at,
                    ..TouchEvent::default()
                };
                window.dispatch_event(touch.to_platform_input(), cx);
            });
        }
        ui.settle();
        assert_eq!(count(&mut ui), 0, "a tap on its {part} closes it");
    }
}

/// Whether the element is drawn within the dialog's width.
pub(super) fn is_in_settings(window: &Window, id: &'static str) -> bool {
    let dialog = window.find("settings-view").bounds();
    let shown = window.find(id).bounds();
    is_visible(window, id) && shown.left() >= dialog.left() && shown.right() <= dialog.right()
}

/// Settings shows its list of pages, then the page picked, whose controls
/// fit, and the way back; a search keeps to the list until a page is picked.
#[test]
fn settings_shows_the_list_then_the_page_in_a_narrow_window() {
    let mut ui = start("narrow-settings");
    ui.toggle_pane("toggle-sidebar");
    ui.click("open-settings");
    ui.settle();
    let rows = |ui: &mut Harness, page: &str| {
        let mut rows = 0;
        ui.act(|window, _| {
            rows = window
                .find_all_by_label(page)
                .into_iter()
                .filter(|row| row.visible() && row.path().contains(&"sidebar-item".into()))
                .count();
        });
        rows
    };
    assert_eq!(rows(&mut ui, "Appearance"), 1);
    assert!(!shows(&mut ui, "setting-ui-font") && !shows(&mut ui, "settings-back"));
    shots(&mut ui, "list");

    open_settings_page(&mut ui, "Appearance");
    ui.settle();
    assert_eq!(rows(&mut ui, "Appearance"), 0, "the page has the dialog");
    ui.act(|window, _| {
        for id in ["change-dark-theme", "setting-ui-font", "settings-back"] {
            assert!(is_in_settings(window, id), "{id} leaves the dialog");
        }
    });
    shots(&mut ui, "appearance");

    ui.click("settings-back");
    ui.settle();
    open_settings_page(&mut ui, "General");
    ui.settle();
    shots(&mut ui, "notifications");
    ui.click("settings-back");
    ui.settle();
    open_settings_page(&mut ui, "Machines");
    super::machines::show_machine_list(&mut ui);
    ui.settle();
    ui.act(|window, _| {
        for id in ["machines-add", "machines-pair", "machine-row-local"] {
            assert!(is_in_settings(window, id), "{id} leaves the dialog");
        }
    });
    shots(&mut ui, "machines");

    ui.click("settings-back");
    ui.settle();
    open_settings_page(&mut ui, "Tools");
    ui.click("settings-tabs");
    click_menu_item(&mut ui, "Plugins");
    ui.settle();
    ui.act(|window, _| {
        for id in [
            "settings-scope",
            "configured-project",
            "plugins-update-all",
            "plugins-add",
        ] {
            assert!(is_in_settings(window, id), "{id} leaves the dialog");
        }
    });
    shots(&mut ui, "plugins");

    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.settle();
    ui.act(|window, cx| window.input("code font", cx));
    ui.settle();
    assert_eq!(rows(&mut ui, "Plugins"), 0, "the search has the keyboard");
    assert_eq!(rows(&mut ui, "Appearance"), 1, "a search keeps the list");
    open_settings_page(&mut ui, "Appearance");
    ui.settle();
    assert!(shows(&mut ui, "setting-code-font"));
}

/// A page's machine and project keep to their row under its title, the
/// machine's name giving way.
#[test]
fn a_narrow_settings_page_has_room_for_its_machine_and_project() {
    let (local, remote) = (
        FakeDaemon::start(Script::default()),
        FakeDaemon::start(Script::default()),
    );
    let mut ui = super::machine_links::open_machines(
        "narrow-settings-tools",
        &local,
        &[("box", Some(&remote))],
        size(px(1200.), px(800.)),
        StateDb::in_memory(),
    );
    scale_window(&mut ui, 100, (360., 740.));
    // The page picked in the wide window is still open.
    ui.click("settings-back");
    ui.settle();
    open_settings_page(&mut ui, "Agents");
    ui.click("settings-tabs");
    click_menu_item(&mut ui, "Your agents");
    // The page has its project once its machine is connected.
    ui.wait_until("the page's project", |window, _, _| {
        is_visible(window, "configured-project")
    });
    ui.settle();
    ui.act(|window, _| {
        let machine = window.find("machine-picker-machine").bounds();
        let project = window.find("configured-project").bounds();
        assert!(machine.bottom() <= project.top(), "{machine:?} {project:?}");
        assert!(is_in_settings(window, "configured-project"));
    });
    shots(&mut ui, "agents");
}

/// Beside the list of pages, a page's machine, project, Refresh and its own
/// buttons share its title's line, down to the narrowest window with both.
#[test]
fn a_settings_page_keeps_its_tools_on_its_titles_line() {
    let (local, remote) = (
        FakeDaemon::start(Script::default()),
        FakeDaemon::start(Script::default()),
    );
    let mut ui = super::machine_links::open_machines(
        "settings-title-line",
        &local,
        &[("box", Some(&remote))],
        size(px(1200.), px(800.)),
        StateDb::in_memory(),
    );
    open_settings_page(&mut ui, "Tools");
    click_label(&mut ui, "Plugins");
    ui.wait_until("the plugins", |window, _, _| {
        is_visible(window, "plugins-update-all")
    });
    for width in [1200., 864., 760.] {
        scale_window(&mut ui, 100, (width, 800.));
        shots(&mut ui, &format!("plugins-{width}"));
        ui.act(|window, _| {
            let line = [
                "configured-project",
                "configured-refresh",
                "plugins-update-all",
                "plugins-add",
            ];
            let bounds = line.map(|id| window.find(id).bounds());
            for (pair, ids) in bounds.windows(2).zip(line.windows(2)) {
                assert!(
                    pair[0].right() <= pair[1].left(),
                    "{ids:?} at {width}: {pair:?}"
                );
                let apart = (pair[0].center().y - pair[1].center().y).abs();
                assert!(apart < px(4.), "{ids:?} at {width}: {pair:?}");
            }
            assert!(is_in_settings(window, "plugins-add"), "at {width}");
        });
    }
}

/// The field and every button of the find bar and of a request for a secret
/// stay in their row where it is narrow, in a small phone's page and in a
/// side chat at the panel's least: the buttons wrap under the field.
#[test]
fn a_narrow_rows_buttons_wrap_under_their_field() {
    let holds = |ui: &mut Harness, holder: &'static str, parts: &[&'static str]| {
        let holder = ui.bounds_of(holder);
        for &part in parts {
            let at = ui.bounds_of(part);
            assert_eq!(holder.intersect(&at), at, "{part} in {holder:?}");
        }
    };
    let find_holds = |ui: &mut Harness, shot: &str| {
        ui.act(|window, cx| {
            window.press("secondary-f", cx);
            window.input("nowhere", cx);
        });
        ui.wait_for_label("find-count", "No results");
        ui.settle();
        ui.shot(shot);
        let parts = ["find-field", "find-previous", "find-next", "find-close"];
        holds(ui, "find-bar", &parts);
    };

    let mut ui = Harness::start("narrow-rows", Script::default());
    // A session made here: only its opener can have it ask for a secret.
    new_session_with(&mut ui, "secret");
    ui.wait_until("the request", |window, _, _| {
        is_visible(window, "secret-save")
    });
    scale_window(&mut ui, 100, (320., 568.));
    ui.shot("secret");
    let parts = ["secret-value", "secret-save", "approval-decline"];
    holds(&mut ui, "input-card", &parts);
    find_holds(&mut ui, "find");

    let mut ui = Harness::start("narrow-rows-side", Script::default());
    ui.wait_until("saved sessions", |window, _, _| is_visible(window, ROW));
    ui.click(ROW);
    ui.wait_for_session("the session", |session| !session.is_replaying());
    ui.send("/side report");
    ui.wait_for_panel();
    ui.wait_until("the side chat's answer", |_, cx, app| {
        app.side_chat(cx).is_some_and(|view| {
            let view = view.read(cx);
            view.session().state() == &RunState::Idle && !view.awaits_answer()
        })
    });
    ui.act(|window, cx| {
        let panel = window.find("right-panel").bounds();
        let grip = point(panel.left() + px(2.), panel.center().y);
        window.drag(grip, point(panel.right(), grip.y), cx);
        window.within("right-panel").click("composer", cx);
    });
    find_holds(&mut ui, "find");
    let (bar, panel) = (ui.bounds_of("find-bar"), ui.bounds_of("right-panel"));
    assert!(panel.contains(&bar.center()), "the side chat's: {bar:?}");
}

/// The title being typed for a row low in the list is saved whole, though
/// others come above it, and a phone's keyboard then leaves the list too short
/// for where it was, or for any row.
#[test]
fn a_row_being_renamed_stays_in_view() {
    const BOX: &str = "session-local-at-04-rename";
    let daemon = FakeDaemon::start(Script::default());
    let save = |daemon: &FakeDaemon, id: &str| {
        daemon.save_session(id, Path::new("/w/plain"), id);
        keep(daemon, &[id]);
    };
    for n in 0..12 {
        save(&daemon, &format!("at-{n:02}"));
    }
    let mut ui = Harness::open(
        "rename-low",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    let (width, height) = PHONE;
    scale_window(&mut ui, 100, PHONE);
    ui.toggle_pane("toggle-sidebar");
    ui.wait_until("the sessions", |window, _, _| {
        is_visible(window, "session-local-at-04")
    });
    ui.act(|window, cx| window.right_click("session-local-at-04", cx));
    click_label(&mut ui, "Rename…");
    ui.act(|window, cx| window.input("Half ", cx));

    let drawn = |ui: &mut Harness| {
        let mut at = None;
        ui.act(|window, _| at = bounds(window, BOX));
        at
    };
    let in_view = |ui: &mut Harness, height: f32| {
        ui.settle();
        let at = drawn(ui).unwrap_or_else(|| panic!("no box in a window {height} high"));
        assert!(at.bottom() <= px(height), "{at:?} in {height}");
    };
    let before = drawn(&mut ui).expect("a box to type in");
    for n in 0..6 {
        save(ui.fake(), &format!("new-{n}"));
    }
    ui.fake().say_sessions_changed();
    advance_until(&mut ui, RELIST, "its row pushed down", |ui| {
        drawn(ui) != Some(before)
    });
    in_view(&mut ui, height);
    ui.act(|window, cx| window.input("of a ", cx));
    scale_window(&mut ui, 100, (width, height - 336.));
    in_view(&mut ui, height - 336.);
    // As a phone on its side leaves it, with no room for the list.
    scale_window(&mut ui, 100, (width, 100.));
    ui.act(|window, cx| {
        window.input("title", cx);
        window.press("enter", cx);
    });
    ui.wait_for_daemon("the whole title saved", |fake| {
        fake.title("at-04").as_deref() == Some("Half of a title")
    });
}
