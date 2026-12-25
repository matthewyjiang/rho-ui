//! A phone held on its side: wide enough for the desktop's layout, and so
//! short that its keyboard leaves a strip. It keeps the phone's layout.

use super::{history::tap, *};
use crate::{keys::AsPage, window_fit::on_phone::OnPhone};

const UPRIGHT: (f32, f32) = (402., 731.);
const SIDEWAYS: (f32, f32) = (750., 320.);
/// The same with the keyboard up.
const UPRIGHT_TYPING: (f32, f32) = (402., 432.);
const SIDEWAYS_TYPING: (f32, f32) = (750., 149.);

fn turn(ui: &mut Harness, page: (f32, f32)) {
    scale_window(ui, 100, page);
}

/// Has `ui` run on a phone, and opens the session `old`, in the middle of
/// its transcript.
fn start(name: &'static str) -> (Harness, OnPhone) {
    let phone = OnPhone::new();
    let script = Script {
        replay_turns: 8,
        ..Script::default()
    };
    let mut ui = Harness::start(name, script);
    ui.cx.update(|cx| cx.set_global(AsPage));
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "toggle-sidebar")
    });
    ui.toggle_pane("toggle-sidebar");
    ui.click("session-local-old");
    ui.wait_until("the session, open to change", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.settle();
    (ui, phone)
}

/// Turning the phone, or raising its keyboard, keeps the phone's layout, the
/// draft and the place in the transcript, and saves no layout.
#[test]
fn turning_a_phone_keeps_its_page() {
    let (mut ui, _phone) = start("phone-turned");
    turn(&mut ui, UPRIGHT);
    let view = ui
        .cx
        .update(|cx| ui.app.read(cx).active_session().expect("a session is open"));
    ui.cx.update(|cx| {
        view.update(cx, |view, cx| view.transcript().scroll_to_entry(6, cx));
    });
    tap(&mut ui, &"input-state".into());
    ui.act(|window, cx| window.input("half a thought", cx));
    let place = |ui: &mut Harness| ui.cx.update(|cx| view.read(cx).scroll_top(cx).0);
    let before = place(&mut ui);
    for (page, name) in [
        (SIDEWAYS, "sideways"),
        (SIDEWAYS_TYPING, "sideways-typing"),
        (UPRIGHT_TYPING, "upright-typing"),
        (UPRIGHT, "upright"),
    ] {
        turn(&mut ui, page);
        shots(&mut ui, name);
        ui.act(|window, _| {
            assert!(!is_visible(window, "session-local-old"), "{name}");
            assert!(!is_visible(window, "sidebar-rail"), "{name}");
            assert!(!is_visible(window, "right-panel"), "{name}");
        });
        assert_eq!(ui.composer_text(), "half a thought", "{name}");
        assert_eq!(place(&mut ui), before, "{name}");
    }
    for key in [Key::SidebarLayout, Key::RightPanel] {
        assert_eq!(ui.state.get(key), None, "saved for the desktop too");
    }
}

/// A new session's question isn't cut off by the title bar, and its composer
/// is whole above the keyboard.
#[test]
fn a_new_session_fits_a_phone_on_its_side() {
    let (mut ui, _phone) = start("phone-draft");
    ui.act(|window, cx| window.dispatch_action(Box::new(crate::NewSession), cx));
    ui.wait_until("the draft, open to change", |window, _, _| {
        is_usable(window, "config-panel")
    });
    for (page, name) in [
        (SIDEWAYS, "sideways"),
        (SIDEWAYS_TYPING, "sideways-typing"),
        (UPRIGHT_TYPING, "upright-typing"),
    ] {
        turn(&mut ui, page);
        shots(&mut ui, name);
        assert!(is_whole(&mut ui, "composer"), "{name}");
        let bar = ui.bounds_of("title-bar").bottom();
        ui.act(|window, _| {
            if let Some(question) = window.try_find("draft-headline") {
                assert!(question.bounds().top() >= bar, "{name}");
            }
            assert!(window.find("composer").bounds().top() >= bar, "{name}");
        });
    }
}
