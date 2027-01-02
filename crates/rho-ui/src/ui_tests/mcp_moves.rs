//! An MCP server moved with a new key in one save that is cut short: the
//! old key never goes to the new address, the form keeps the new one until
//! it is stored, and the page says that the server lacks it.

use super::configured::{open_with_s1, retype, reveal, wait_gone};
use super::*;
use crate::machines::DaemonAction;
use rho_ui_core::fake_daemon::McpFault;

const KEY: &str = "Authorization";
const REFUSED: &str = "mcp-refused";
const ROW: &str = "mcp-config-linear";

/// Connects to the daemon again.
fn back(ui: &mut Harness) {
    let hellos = ui.fake().hellos();
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let machines = app.read(cx).machine_list().clone();
        crate::machines::ask(&machines, DaemonAction::Connect(MachineId::local()), cx);
    });
    ui.wait_for_daemon("the app back", |fake| fake.hellos() > hellos);
    connected(ui, &MachineId::local());
}

fn says(ui: &mut Harness, start: &str) {
    ui.wait_until(start, |window, _, _| {
        label_of(window, REFUSED).is_some_and(|it| it.starts_with(start))
    });
}

/// Opens Edit… of the server.
fn pick(ui: &mut Harness) {
    ui.wait_until("the row", |window, _, _| {
        window.try_find("mcp-menu-linear").is_some()
    });
    reveal(ui, "mcp-menu-linear");
    ui.click("mcp-menu-linear");
    click_menu_item(ui, "Edit…");
    ui.wait_until("the form", |window, _, _| is_visible(window, "mcp-url"));
}

/// Opens Edit…, and types another address and key.
fn edit(ui: &mut Harness, host: &str, key: &str) {
    pick(ui);
    retype(ui, "mcp-url", &format!("https://{host}/mcp"));
    retype(ui, "mcp-value-value-0", key);
}

fn there(ui: &Harness) -> (String, Option<String>) {
    let (value, _) = ui.fake().mcp_server("linear").expect("linear stays");
    let url = value["url"].as_str().expect("a URL").to_owned();
    (url, ui.fake().stored_secret("linear", KEY))
}

fn at(host: &str, key: Option<&str>) -> (String, Option<String>) {
    (format!("https://{host}/mcp"), key.map(str::to_owned))
}

#[test]
fn a_move_cut_short_says_which_key_is_gone() {
    let mut ui = open_with_s1("mcp-moves", Script::default());
    let entry = serde_json::json!({"transport": "streamable_http",
        "url": "https://old.test/mcp", "headers_from_secret": [KEY]});
    ui.fake().edit_mcp_server("linear", Some((entry, &[])));
    ui.click("configured-refresh");

    // Refused by the store: the form keeps the key, and Save stores it.
    edit(&mut ui, "one.test", "key one");
    ui.fake().fail_mcp_write(2, McpFault::Refused);
    ui.click("mcp-save");
    says(
        &mut ui,
        "Key not stored: Authorization: the credential store is locked",
    );
    shots(&mut ui, "refused");
    assert_eq!(there(&ui), at("one.test", None));
    // The page behind it read the server again, so another change can go.
    ui.wait_for_label(ROW, "linear: Needs a key");
    ui.click("mcp-save");
    wait_gone(&mut ui, "mcp-form");
    assert_eq!(there(&ui), at("one.test", Some("key one")));

    // Lost once the entry was written, then left: the row says so, after the
    // machine is back too, until a key is stored.
    edit(&mut ui, "two.test", "key two");
    ui.fake().fail_mcp_write(1, McpFault::Lost);
    ui.click("mcp-save");
    says(&mut ui, "This may not have saved");
    shots(&mut ui, "gone");
    ui.click("mcp-cancel");
    wait_gone(&mut ui, "mcp-form");
    assert_eq!(there(&ui), at("two.test", None));
    back(&mut ui);
    ui.wait_for_label(ROW, "linear: Needs a key");
    shots(&mut ui, "row");
    reveal(&mut ui, "mcp-add-key-linear");
    ui.click("mcp-add-key-linear");
    ui.wait_until("the key's field", |window, _, _| {
        is_visible(window, "mcp-value-value-0")
    });
    ui.act(|window, cx| window.input("key two", cx));
    ui.click("mcp-save");
    wait_gone(&mut ui, "mcp-form");
    ui.wait_for_label(ROW, "linear: Enabled");
    assert_eq!(there(&ui), at("two.test", Some("key two")));

    // Lost as the key was stored: nobody knows.
    edit(&mut ui, "three.test", "key three");
    ui.fake().fail_mcp_write(2, McpFault::Lost);
    ui.click("mcp-save");
    says(&mut ui, "The key may not be stored");
    shots(&mut ui, "unsure");
    back(&mut ui);
    ui.click("mcp-cancel");
    wait_gone(&mut ui, "mcp-form");
    ui.wait_for_label(ROW, "linear: May need a key");

    // Lost as one in its place was stored: the old one is still there too.
    pick(&mut ui);
    ui.click("mcp-value-remove-0");
    ui.click("mcp-value-add");
    retype(&mut ui, "mcp-value-name-1", "X-New");
    retype(&mut ui, "mcp-value-value-1", "key new");
    ui.fake().fail_mcp_write(2, McpFault::Lost);
    ui.click("mcp-save");
    says(
        &mut ui,
        "The key may not be stored: The connection dropped first.\nThe old key may not be deleted.",
    );
    shots(&mut ui, "both");
    back(&mut ui);
    ui.wait_for_label(ROW, "linear: May need a key");
    ui.click("mcp-save");
    wait_gone(&mut ui, "mcp-form");
    ui.wait_for_label(ROW, "linear: Enabled");

    // Lost as a key it no longer names was deleted: the form stays, and the
    // next save goes on.
    pick(&mut ui);
    ui.click("mcp-value-remove-0");
    ui.fake().fail_mcp_write(1, McpFault::Lost);
    ui.click("mcp-save");
    says(&mut ui, "The old key may not be deleted");
    back(&mut ui);
    ui.wait_for_label(ROW, "linear: Enabled");
    ui.click("mcp-save");
    wait_gone(&mut ui, "mcp-form");

    // Another without it says nothing of a key any more.
    ui.fake().edit_mcp_server("linear", None);
    ui.click("configured-refresh");
    wait_gone(&mut ui, ROW);
}
