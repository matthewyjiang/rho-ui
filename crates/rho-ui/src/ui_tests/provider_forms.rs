//! The provider form (`provider_form.rs`) in Settings, and in the first
//! setup, against the forms the fake rho describes
//! (`fake_daemon/provider_setup.rs`).

use rho_ui_core::fake_daemon::{BARE_ADDRESS, SERVER_ADDRESS};
use rho_ui_core::ConfigTable;
use serde_json::{json, Value};

use super::onboarding::{next, unset};
use super::*;

/// The profile of `my-server`'s key.
const SERVER_KEY: &str = "my-server-api-key";

fn server(at: &str) -> Value {
    json!({ "base_url": at, "api": "chat-completions" })
}

fn saved(ui: &Harness) -> Option<Value> {
    ui.fake()
        .config_table_entry(ConfigTable::Providers, "my-server")
}

fn open(name: &'static str, daemon: FakeDaemon) -> Harness {
    let mut ui = Harness::open(name, daemon.target(), Some(daemon), Projects::default());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Models");
    ui.wait_until("the providers", |window, _, _| {
        is_usable(window, "providers-add")
    });
    ui
}

/// A daemon with `my-server` and its key in its config.
fn with_server() -> FakeDaemon {
    let daemon = FakeDaemon::start(Script::default());
    daemon.edit_config_table(
        ConfigTable::Providers,
        "my-server",
        Some(server(SERVER_ADDRESS)),
    );
    daemon.set_api_key(SERVER_KEY, Some("sk-saved"));
    daemon
}

/// Picks what `query` finds in Add provider.
fn add(ui: &mut Harness, query: &str) {
    ui.click("providers-add");
    ui.act(|window, cx| window.input(query, cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the form", |window, _, _| {
        is_visible(window, "provider-form")
    });
}

/// The names the open menu of field `id` shows, each as far in from one side
/// of the field as from the other.
pub(super) fn menu(ui: &mut Harness, id: &'static str) -> Vec<String> {
    let mut names = Vec::new();
    ui.act(|window, _| {
        let field = window.find(id).bounds();
        let rows = window
            .find_all_by_role(gpui_kit::Role::ListItem)
            .into_iter();
        names = rows
            .filter(|row| row.visible() && row.bounds().left() >= field.left())
            .map(|row| {
                let name = row.label().unwrap_or_default().to_owned();
                let inset = row.bounds().left() - field.left();
                let beside = field.right() - row.bounds().right();
                assert!(
                    (beside - inset).abs() <= px(1.),
                    "{name}: {inset}, {beside}"
                );
                name
            })
            .collect();
    });
    assert!(!names.is_empty(), "{id} has no open menu");
    names
}

/// Types `text` in field `id`, in place of what it has.
fn fill(ui: &mut Harness, id: &'static str, text: &str) {
    ui.click(id);
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input(text, cx);
    });
}

/// Saves `step` at both text sizes and at a phone's width, light and dark.
fn gallery(ui: &mut Harness, step: &str) {
    for (size, percent, window) in [
        ("100", 100, (1200., 800.)),
        ("150", 150, (1200., 800.)),
        ("390", 100, (390., 844.)),
    ] {
        scale_window(ui, percent, window);
        for (appearance, name) in [(Appearance::Light, "light"), (Appearance::Dark, "dark")] {
            ui.cx.update(|cx| {
                let mut settings = cx.global::<Settings>().clone();
                settings.appearance = appearance;
                settings.apply(cx);
            });
            // The boxes fade to the new theme's colors.
            ui.frame();
            ui.cx.advance_clock(Duration::from_secs(1));
            ui.frame();
            ui.shot(&format!("{step}-{size}-{name}"));
        }
    }
    scale_window(ui, 100, (1200., 800.));
}

/// Waits for the form's dialog to close, and to have faded out.
pub(super) fn wait_closed(ui: &mut Harness) {
    ui.poll(
        WAIT,
        "the form closed",
        |ui| {
            ui.cx.advance_clock(Duration::from_millis(50));
            ui.frame();
            ui.cx
                .update_window(ui.window, |_, window, _| {
                    window.try_find("provider-form-cancel").is_none()
                })
                .expect("window is open")
        },
        Harness::labels_seen,
    );
}

/// A new server needs its name and address. An address rho refuses, or
/// where nothing answers, is blamed under its box with all typed kept; one
/// that lists no models asks for one; and nothing is saved until all is
/// right. It is then connected, and takes its name's form as Edit.
#[test]
fn a_custom_server_is_added_once_it_answers() {
    let mut ui = open("form-add", FakeDaemon::start(Script::default()));
    // A menu closes as its window changes size, so each opens anew.
    for (size, window) in [("390", (390., 844.)), ("100", (1200., 800.))] {
        scale_window(&mut ui, 100, window);
        ui.click("providers-add");
        ui.settle();
        shots(&mut ui, &format!("list-{size}"));
        let shown = menu(&mut ui, "providers-add");
        assert!(
            shown.is_sorted_by_key(|name| name.to_lowercase()),
            "{shown:?}"
        );
        ui.act(|window, cx| window.press("escape", cx));
    }
    ui.click("providers-add");
    // Up from the top goes round to the end.
    ui.act(|window, cx| window.press("up", cx));
    ui.settle();
    shots(&mut ui, "list-end-100");
    assert_eq!(
        menu(&mut ui, "providers-add").last().map(String::as_str),
        Some("Custom server")
    );
    ui.act(|window, cx| window.press("escape", cx));
    add(&mut ui, "custom server");
    gallery(&mut ui, "add");
    ui.act(|window, _| assert!(!is_usable(window, "provider-form-save")));
    ui.act(|window, cx| window.input("my-server", cx));
    for (at, step) in [
        ("127.0.0.1:8000/v1", "invalid"),
        ("http://127.0.0.1:9/v1", "unreachable"),
    ] {
        fill(&mut ui, "provider-form-address", at);
        ui.act(|window, cx| window.press("enter", cx));
        ui.wait_until("the address blamed", |window, _, _| {
            is_usable(window, "provider-form-save")
                && window
                    .try_find("provider-form-address-line")
                    .is_some_and(|line| !line.label().unwrap_or_default().contains("Include"))
        });
        gallery(&mut ui, step);
    }
    fill(&mut ui, "provider-form-address", BARE_ADDRESS);
    gallery(&mut ui, "filled");
    ui.click("provider-form-save");
    ui.wait_until("the model asked", |window, _, _| {
        is_visible(window, "provider-form-model")
    });
    assert_eq!(
        saved(&ui),
        None,
        "nothing is saved before the model is named"
    );
    gallery(&mut ui, "model");
    ui.act(|window, cx| window.input("my-model", cx));
    ui.click("provider-form-save");
    wait_closed(&mut ui);
    assert_eq!(saved(&ui), Some(server(BARE_ADDRESS)));
    ui.wait_until("it is connected", |window, _, _| {
        is_usable(window, "providers-my-server:my-server-api-key-edit")
    });
    gallery(&mut ui, "connected");

    add(&mut ui, "custom server");
    ui.act(|window, cx| window.input("my-server", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("its own form", |window, _, _| {
        is_visible(window, "provider-form-address") && !is_visible(window, "provider-form-name")
    });
}

/// A saved key stays while its server does, and goes only as the user says:
/// by Clear key, or with an address on another port and no new key.
#[test]
fn a_saved_key_goes_only_when_asked() {
    let mut ui = open("form-edit", with_server());
    let edit = "providers-my-server:my-server-api-key-edit";
    ui.click(edit);
    ui.wait_until("the form", |window, _, _| {
        is_usable(window, "provider-form-clear")
    });
    gallery(&mut ui, "edit");
    ui.click("provider-form-save");
    wait_closed(&mut ui);
    assert!(ui.fake().signed_in(SERVER_KEY), "Save alone keeps the key");

    ui.click(edit);
    ui.click("provider-form-clear");
    ui.wait_until("the key to go", |window, _, _| {
        !is_visible(window, "provider-form-clear")
    });
    gallery(&mut ui, "clear");
    ui.click("provider-form-cancel");
    wait_closed(&mut ui);
    assert!(ui.fake().signed_in(SERVER_KEY), "Cancel keeps it");

    ui.click(edit);
    fill(&mut ui, "provider-form-address", BARE_ADDRESS);
    ui.wait_until("the key to go", |window, _, _| {
        !is_visible(window, "provider-form-clear")
    });
    gallery(&mut ui, "port");
    ui.click("provider-form-save");
    ui.wait_until("the model asked", |window, _, _| {
        is_visible(window, "provider-form-model")
    });
    ui.act(|window, cx| window.input("my-model", cx));
    ui.click("provider-form-save");
    wait_closed(&mut ui);
    assert!(
        !ui.fake().signed_in(SERVER_KEY),
        "the key isn't kept for another server"
    );
}

/// While nobody has chosen where keys are kept, a form that writes one asks
/// it, with rho's default picked, and one that writes none doesn't. Save
/// makes what is picked the choice.
#[test]
fn a_key_asks_where_it_is_kept() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.use_default_store();
    let mut ui = open("form-store", daemon);
    add(&mut ui, "mistral");
    ui.act(|window, _| assert!(!is_visible(window, "provider-form-store")));
    ui.act(|window, cx| window.input("sk-fake", cx));
    ui.wait_until("the default store picked", |window, _, _| {
        is_visible(window, "provider-form-store") && is_usable(window, "provider-form-save")
    });
    gallery(&mut ui, "store");
    ui.click("provider-form-save");
    wait_closed(&mut ui);
    assert!(ui.fake().signed_in(OTHER_KEY_AUTH));
    assert!(ui.fake().os_store_chosen());
}

/// A default store rho can't reach isn't picked: a Save there would fail.
#[test]
fn a_store_out_of_reach_is_not_picked() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.miss_os_store();
    let mut ui = open("form-no-store", daemon);
    add(&mut ui, "mistral");
    ui.act(|window, cx| window.input("sk-fake", cx));
    ui.wait_until("the store asked", |window, _, _| {
        is_visible(window, "provider-form-store") && !is_usable(window, "provider-form-save")
    });
    gallery(&mut ui, "store");
    ui.click("provider-form-store");
    ui.act(|window, cx| {
        window.press("down", cx);
        window.press("down", cx);
        window.press("enter", cx);
    });
    ui.click("provider-form-save");
    wait_closed(&mut ui);
    assert!(ui.fake().signed_in(OTHER_KEY_AUTH));
    assert!(!ui.fake().os_store_chosen(), "the file was picked");
}

/// The first setup shows the same forms as a page, and goes on to the
/// models of the server it added.
#[test]
fn the_first_setup_adds_a_custom_server() {
    let mut ui = Harness::start("form-first", unset());
    next(&mut ui);
    ui.click("onboarding-more");
    let app = ui.app.clone();
    let last = ui.cx.update(|cx| {
        let setup = app.read(cx).onboarding().read(cx);
        match setup.providers(&MachineId::local(), cx) {
            crate::onboarding::Listing::Ready(listed) => listed.len() - 1,
            _ => panic!("the providers are read"),
        }
    });
    let row = SharedString::from(format!("onboarding-provider-{last}"));
    let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-5000.)));
    ui.act(|window, cx| window.scroll("onboarding-provider-0", down, cx));
    ui.act(|window, cx| window.click(row.clone(), cx));
    next(&mut ui);
    ui.wait_until("the form", |window, _, _| {
        is_visible(window, "provider-form-name")
    });
    gallery(&mut ui, "page");
    ui.act(|window, cx| window.input("my-server", cx));
    ui.click("provider-form-save");
    super::onboarding::wait_for_models(&mut ui);
    gallery(&mut ui, "page-models");
    assert_eq!(saved(&ui), Some(server(SERVER_ADDRESS)));
}
