//! After a tap in a page no field has the keyboard, which would raise a
//! phone's; a tablet may have one of its own to type on (`view_focus.rs`).

use rho_ui_core::fake_daemon::McpStartup;

use super::{history::tap, panel_focus::composer_focused, *};
use crate::keys::AsPage;

/// Presses each of `text`'s letters, as a browser sends them.
fn write(ui: &mut Harness, text: &str) {
    for letter in text.chars() {
        ui.act(|window, cx| window.press(&format!("{letter}->{letter}"), cx));
    }
}

fn a_field_has_the_keyboard(ui: &mut Harness) -> bool {
    ui.frame();
    ui.cx
        .update_window(ui.window, |_, window, cx| window.has_focused_input(cx))
        .expect("window is open")
}

/// Opens the saved session `old` in a page, with a tap.
fn tap_session(name: &'static str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    ui.cx.update(|cx| cx.set_global(AsPage));
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    tap(&mut ui, &"session-local-old".into());
    ui.wait_until("the session, open to change", |window, _, _| {
        is_usable(window, "config-panel")
    });
    assert!(!a_field_has_the_keyboard(&mut ui), "a tap raises nothing");
    ui
}

/// The first key that writes text starts the message; one that doesn't
/// leaves the keyboard where it was.
#[test]
fn the_first_letter_after_a_tap_starts_the_message() {
    let mut ui = tap_session("first-letter");
    ui.act(|window, cx| window.press("enter->\n", cx));
    assert!(!composer_focused(&mut ui));
    write(&mut ui, "hi");
    assert!(composer_focused(&mut ui));
    // A tap on the page's own ground takes the keyboard away, as a click
    // does, but not for good.
    tap(&mut ui, &"session-view".into());
    assert!(!a_field_has_the_keyboard(&mut ui));
    write(&mut ui, "!");
    assert_eq!(ui.composer_text(), "hi!");
    tap(&mut ui, &"open-limits".into());
    ui.wait_until("Limits", |window, _, _| is_usable(window, "limits-back"));
    tap(&mut ui, &"limits-back".into());
    write(&mut ui, "?");
    assert_eq!(ui.composer_text(), "hi!?");
}

/// The rest of a secret whose request closed elsewhere while the user was
/// in it starts no message, though a tap came last.
#[test]
fn the_rest_of_a_closed_secret_starts_no_message() {
    let mut ui = Harness::start("first-letter-secret", Script::default());
    new_session_with(&mut ui, "secret");
    ui.wait_until("the secret card", |window, _, _| {
        is_visible(window, "secret-value")
    });
    ui.cx.update(|cx| cx.set_global(AsPage));
    tap(&mut ui, &"secret-value".into());
    ui.act(|window, cx| window.input("ghp_", cx));
    let id = ui.session().id().as_str().to_owned();
    ui.fake().decline_elsewhere(&id);
    ui.wait_until("the card gone, saying so", |window, _, _| {
        !is_visible(window, "secret-value") && is_visible(window, "session-error")
    });
    write(&mut ui, "rest");
    assert_eq!(ui.composer_text(), "");
    assert!(!composer_focused(&mut ui));
}

/// Nor does the rest of an MCP server's key, once a tap closed the list it
/// was typed in.
#[test]
fn the_rest_of_an_mcp_key_starts_no_message() {
    let script = Script {
        mcp: McpStartup::NeedsKey,
        ..Script::default()
    };
    let mut ui = Harness::start("first-letter-mcp", script);
    // GPUI tells of a focus that moves only in the active window.
    ui.act(|window, _| window.activate_window());
    ui.cx.update(|cx| cx.set_global(AsPage));
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    tap(&mut ui, &"session-local-s1".into());
    ui.wait_until("the mark", |window, _, _| {
        is_visible(window, "mcp-status-button")
    });
    tap(&mut ui, &"mcp-status-button".into());
    let key = "mcp-key-github-Authorization";
    ui.wait_until("the key field", |window, _, _| is_visible(window, key));
    tap(&mut ui, &key.into());
    ui.act(|window, cx| window.input("ghp_", cx));
    tap(&mut ui, &"session-view".into());
    ui.wait_until("the list closed", |window, _, _| !is_visible(window, key));
    write(&mut ui, "rest");
    assert_eq!(ui.composer_text(), "");
}

/// Settings and the model panel, opened with a tap while the message had
/// the keyboard, take it to no field, nor back to the message's as they
/// close; the message's next letter still goes on in it.
#[test]
fn what_a_tap_opens_raises_no_keyboard() {
    let mut ui = tap_session("first-letter-dialog");
    let mut message = String::new();
    for (opens, shows) in [
        ("open-settings", "settings-view"),
        ("config-panel", "config-panel-content"),
    ] {
        write(&mut ui, "a");
        message.push('a');
        assert!(composer_focused(&mut ui), "before {opens}");
        tap(&mut ui, &opens.into());
        ui.wait_until(shows, |window, _, _| is_visible(window, shows));
        ui.settle();
        assert!(!a_field_has_the_keyboard(&mut ui), "{shows} open");
        ui.act(|window, cx| window.press("escape", cx));
        ui.settle();
        ui.wait_until("it closed", |window, _, _| !is_visible(window, shows));
        ui.settle();
        assert!(!a_field_has_the_keyboard(&mut ui), "{shows} closed");
    }
    write(&mut ui, "b");
    message.push('b');
    assert_eq!(ui.composer_text(), message);
}
