//! Enter in a dialog is the focused control's: it presses the button that
//! has the keyboard, and in a field submits that field (`main.rs` unbinds
//! Kit's dialog-wide Enter; `confirm.rs` is the shared confirmation).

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
    let mut ui = Harness::start("settings-enter", Script::default());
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
