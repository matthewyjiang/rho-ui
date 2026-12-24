//! How `confirm.rs` opens dialogs. Enter in one is the focused control's: it
//! presses the button that has the keyboard, and in a field submits that
//! field. A dialog opened over another dims it.

use super::*;

fn press(ui: &mut Harness, key: &str) {
    ui.act(|window, cx| window.press(key, cx));
}

/// Opens Delete… on session s1 with the mouse, past the dialog's fade.
fn ask_to_delete(ui: &mut Harness) {
    ui.act(|window, cx| window.right_click("session-local-s1", cx));
    click_label(ui, "Delete…");
    ui.wait_until("the confirmation", |window, _, _| {
        window.try_find_by_label("Cancel").is_some()
    });
    ui.settle();
}

/// A confirmation opens on Cancel, so Enter straight away loses nothing;
/// Tab reaches the confirm button, and Enter there confirms.
#[test]
fn enter_in_a_confirmation_presses_the_focused_button() {
    let mut ui = Harness::start("confirm-enter", Script::default());
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ask_to_delete(&mut ui);
    shots(&mut ui, "cancel");
    press(&mut ui, "enter");
    ui.settle();
    ui.wait_until("the confirmation gone", |window, _, _| {
        window.try_find_by_label("Cancel").is_none()
    });
    assert!(ui.fake().has_session("s1"), "Enter on Cancel cancels");

    ask_to_delete(&mut ui);
    press(&mut ui, "tab");
    shots(&mut ui, "delete");
    press(&mut ui, "enter");
    ui.wait_for_daemon("the session deleted", |fake| !fake.has_session("s1"));
}

/// Enter in a Settings field submits it and Settings stays to say what is
/// wrong with it; on a focused button it presses that button. Escape still
/// closes Settings.
#[test]
fn enter_in_settings_submits_the_field_and_settings_stays() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(socket) = remote.target() else {
        panic!("fake socket")
    };
    let mut ui = Harness::open_with(
        "settings-enter",
        local.target(),
        Some(local),
        Machines {
            remote_sockets: vec![("box".to_owned(), socket)],
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    machines::open_add_machine(&mut ui);
    ui.click("new-machine-host");
    ui.act(|window, cx| window.input("my box", cx));
    press(&mut ui, "enter");
    ui.settle();
    ui.wait_until("why the host was refused", |window, _, _| {
        is_visible(window, "new-machine-note")
    });
    ui.shot("refused");

    press(&mut ui, "secondary-a");
    ui.act(|window, cx| window.input("box", cx));
    press(&mut ui, "tab");
    press(&mut ui, "enter");
    ui.wait_until("box added, Settings still open", |window, cx, _| {
        cx.global::<Settings>().machine("box").is_some() && is_visible(window, "settings-view")
    });

    press(&mut ui, "escape");
    configured::wait_gone(&mut ui, "settings-view");
}

/// A question over another dialog dims that one with the page. GPUI Kit
/// 1.1.0 dims only the page, so `confirm::dims_below` makes up for it.
#[test]
fn a_question_dims_the_dialog_below_it() {
    let mut ui = Harness::start("question-dims", Script::default());
    open_settings(&mut ui);
    ui.settle();
    let settings = ui.bounds_of("settings-view");
    let low = gpui_kit::point(settings.center().x, settings.bottom() - px(20.));
    let live = brightness(&mut ui, low);
    ui.act(|window, cx| {
        crate::confirm::Confirmation {
            icon: gpui_kit::assets::IconName::Trash,
            stakes: crate::confirm::Stakes::Loss,
            title: "Delete it?".into(),
            consequence: "This can't be undone.".into(),
            confirm: "Delete".into(),
        }
        .ask(window, cx, |_, _| {});
    });
    ui.settle();
    let dimmed = brightness(&mut ui, low);
    assert!(dimmed < live, "Settings goes from {live} to {dimmed}");
}

/// How bright the window is at `at`: its pixel's channels, added up.
fn brightness(ui: &mut Harness, at: gpui_kit::Point<Pixels>) -> u32 {
    ui.frame();
    let shot = ui.cx.capture_screenshot(ui.window);
    let shot = shot.expect("the window renders offscreen");
    let scale = ui
        .cx
        .update_window(ui.window, |_, window, _| window.scale_factor())
        .expect("window is open");
    let device = |logical: Pixels| {
        u32::try_from((logical * scale).round().to_i32()).expect("a place inside the window")
    };
    let pixel = shot.get_pixel(device(at.x), device(at.y));
    pixel.0[..3].iter().map(|&channel| u32::from(channel)).sum()
}
