//! A hook's, a forge's, an MCP server's and a trigger's form after a save whose answer was
//! lost.

use rho_ui_core::{
    fake_daemon::MCP_SIGN_IN_URL, ListedTrigger, Trigger, TriggerTarget, TriggerTime,
};
use serde_json::{json, Value};

use super::*;

const WRITES: Answers = Answers::EntryWrites;

/// A form that saves an entry, by its elements' ids.
#[derive(Clone, Copy)]
struct Form {
    ids: &'static str,
    save: &'static str,
    cancel: &'static str,
    /// Where it says what became of the last save.
    said: &'static str,
}

const HOOK: Form = Form {
    ids: "hooks-form",
    save: "hooks-save",
    cancel: "hooks-cancel",
    said: "hooks-form-refused",
};

const FORGE: Form = Form {
    ids: "forge-form",
    save: "forge-save",
    cancel: "forge-cancel",
    said: "forge-refused",
};

const SERVER: Form = Form {
    ids: "mcp-form",
    save: "mcp-save",
    cancel: "mcp-cancel",
    said: "mcp-refused",
};

const TRIGGER: Form = Form {
    ids: "trigger-form",
    save: "trigger-form-save",
    cancel: "trigger-form-cancel",
    said: "trigger-form-refused",
};

const HOST: &str = "git.example.com";

impl Form {
    /// Saves, and loses the answer as the daemon crashes. `became` is what
    /// the write came to on its disk.
    fn lose(self, ui: &mut Harness, became: impl Fn(&FakeDaemon)) {
        send(ui, self.save, WRITES);
        ui.fake().crash();
        self.says(ui, "This may not have saved");
        became(ui.fake());
        ui.fake().release(WRITES);
    }

    /// Waits for it to say what starts as `start`.
    fn says(self, ui: &mut Harness, start: &'static str) {
        ui.wait_until(start, |window, _, _| {
            label_of(window, self.said).is_some_and(|it| it.starts_with(start))
        });
    }

    /// Waits for it to say nothing, still open.
    fn says_nothing(self, ui: &mut Harness) {
        ui.wait_until("nothing said", |window, _, _| {
            window.try_find(self.ids).is_some() && window.try_find(self.said).is_none()
        });
    }

    fn saves(self, ui: &mut Harness) {
        ui.click(self.save);
        wait_gone(ui, self.ids);
    }
}

/// Opens Edit… or another item of row `menu`, whose form shows `field`.
fn pick(ui: &mut Harness, menu: &'static str, item: &str, field: &'static str) {
    ui.wait_until(menu, |window, _, _| window.try_find(menu).is_some());
    ui.click(menu);
    click_menu_item(ui, item);
    shows(ui, field);
}

fn shows(ui: &mut Harness, field: &'static str) {
    ui.wait_until(field, |window, _, _| is_visible(window, field));
}

/// Asserts that `field` holds `name` and takes nothing typed: that goes on
/// into the field used last.
fn keeps_name(ui: &mut Harness, field: &'static str, name: &str) {
    retype(ui, field, "other");
    ui.act(|window, _| assert_eq!(window.find(field).value(), Some(name)));
}

fn add_hook(ui: &mut Harness, command: &str) {
    ui.wait_until("the hooks", |window, _, _| {
        window
            .try_find("hooks-add")
            .is_some_and(|add| add.disabled() != Some(true))
    });
    reveal(ui, "hooks-add");
    ui.click("hooks-add");
    shows(ui, "hooks-command");
    retype(ui, "hooks-command", command);
}

/// The user's hooks file with a hook `id` that runs `command`.
fn hooks_with(id: &str, command: &str) -> String {
    format!(
        "version = 1\n\n[[hook]]\nid = \"{id}\"\non = \"before_tool_use\"\n\
         command = [\"{command}\"]\ntimeout = \"30s\"\n"
    )
}

/// A new hook that landed closes its form, or is what the next save goes
/// over; one that changed or never landed says so.
#[test]
fn a_lost_save_of_a_hook_is_settled() {
    let mut ui = open_with_s1("saves-lost-hook", Script::default());
    click_label(&mut ui, "Hooks");
    let landed = |command: &'static str| {
        move |fake: &FakeDaemon| fake.edit_hooks_file(Some(&hooks_with(command, command)))
    };
    add_hook(&mut ui, "lint");
    HOOK.lose(&mut ui, landed("lint"));
    shots(&mut ui, "unsure");
    back(&mut ui);
    wait_gone(&mut ui, HOOK.ids);

    // Which hook it is can't change while it may be there already.
    add_hook(&mut ui, "fmt");
    HOOK.lose(&mut ui, landed("fmt"));
    keeps_name(&mut ui, "hooks-name", "fmt");
    retype(&mut ui, "hooks-command", "fmt --all");
    HOOK.says(&mut ui, "This may not have saved");
    back(&mut ui);
    HOOK.says_nothing(&mut ui);
    HOOK.saves(&mut ui);
    let file = ui.fake().hooks_file().expect("the hooks file");
    assert_eq!(file.matches("id = \"fmt\"").count(), 1, "{file}");
    assert!(file.contains("\"--all\""), "{file}");

    // It didn't land: what was typed since is saved as ever, under another
    // name too.
    add_hook(&mut ui, "test");
    HOOK.lose(&mut ui, |_| {});
    // Nothing was asked of a machine that isn't there.
    ui.click(HOOK.save);
    HOOK.says(
        &mut ui,
        "This may not have saved: The machine isn't connected.",
    );
    back(&mut ui);
    HOOK.says(&mut ui, "Not saved");
    shots(&mut ui, "untouched");
    retype(&mut ui, "hooks-name", "check");
    HOOK.saves(&mut ui);
    let file = ui.fake().hooks_file().expect("the hooks file");
    assert!(file.contains("id = \"check\""), "{file}");
    assert!(!file.contains("id = \"test\""), "{file}");

    // Someone else's has its name.
    add_hook(&mut ui, "docs");
    HOOK.lose(&mut ui, |fake| {
        fake.edit_hooks_file(Some(&hooks_with("docs", "theirs")));
    });
    back(&mut ui);
    HOOK.says(&mut ui, "Not saved: docs is in the hooks file already");
}

/// A forge renamed, by a save that landed, is renamed again by the next. One
/// that is gone says so, and one that can't be read leaves it open whether
/// the save landed.
#[test]
fn a_lost_save_of_a_forge_is_settled() {
    let mut ui = open_with_s1("saves-lost-forge", Script::default());
    let entry = |ui: &Harness, host: &str| ui.fake().config_table_entry(ConfigTable::Forges, host);
    let put = |fake: &FakeDaemon, host: &str, value: Option<Value>| {
        fake.edit_config_table(ConfigTable::Forges, host, value);
    };
    put(ui.fake(), HOST, Some(json!({"gh": "gh", "timeout": "30s"})));
    ui.fake()
        .set_forges(vec![gh_forge(HOST, ForgeSource::Config)]);
    open_settings_page(&mut ui, "Git");
    // Waits for the list too: a forge that comes or goes above a row closes
    // the row's open menu.
    let refresh = |ui: &mut Harness| {
        ui.click("source-control-refresh");
        ui.wait_until("the forges listed again", |window, _, _| {
            is_usable(window, "source-control-refresh")
        });
    };
    refresh(&mut ui);
    let menu = "source-control-git.example.com-menu";
    pick(&mut ui, menu, "Edit…", "forge-host");
    retype(&mut ui, "forge-host", "new.example.com");
    FORGE.lose(&mut ui, |fake| {
        put(fake, HOST, None);
        put(
            fake,
            "new.example.com",
            Some(json!({"gh": "gh", "timeout": "30s"})),
        );
    });
    retype(&mut ui, "forge-host", "newer.example.com");
    back(&mut ui);
    FORGE.says_nothing(&mut ui);
    FORGE.saves(&mut ui);
    assert_eq!(entry(&ui, HOST), None);
    assert_eq!(entry(&ui, "new.example.com"), None, "renamed, not added");
    assert_eq!(
        entry(&ui, "newer.example.com"),
        Some(json!({"gh": "gh", "timeout": "30s"}))
    );

    // The new host has it, but the old one does too: another's.
    put(ui.fake(), HOST, Some(json!({"gh": "gh"})));
    refresh(&mut ui);
    pick(&mut ui, menu, "Edit…", "forge-host");
    retype(&mut ui, "forge-host", "copy.example.com");
    FORGE.lose(&mut ui, |fake| {
        put(fake, "copy.example.com", Some(json!({"gh": "gh"})));
    });
    back(&mut ui);
    FORGE.says(
        &mut ui,
        "Not saved: copy.example.com has a forge in config.toml already.",
    );
    ui.click(FORGE.cancel);
    wait_gone(&mut ui, FORGE.ids);

    // It never landed.
    pick(&mut ui, menu, "Edit…", "forge-gh");
    retype(&mut ui, "forge-gh", "/opt/gh");
    FORGE.lose(&mut ui, |_| {});
    back(&mut ui);
    FORGE.says(&mut ui, "Not saved: The connection dropped");
    FORGE.saves(&mut ui);
    assert_eq!(entry(&ui, HOST), Some(json!({"gh": "/opt/gh"})));

    // It lands after all, once the page looked: the next save goes over it.
    ui.click("source-control-add");
    shows(&mut ui, "forge-host");
    retype(&mut ui, "forge-host", "late.example.com");
    FORGE.lose(&mut ui, |fake| {
        fake.set_forges(vec![
            gh_forge(HOST, ForgeSource::Config),
            gh_forge("late.example.com", ForgeSource::Config),
        ]);
    });
    back(&mut ui);
    FORGE.says(&mut ui, "Not saved: The connection dropped");
    put(ui.fake(), "late.example.com", Some(json!({"gh": "gh"})));
    retype(&mut ui, "forge-gh", "/opt/late");
    FORGE.saves(&mut ui);
    assert_eq!(
        entry(&ui, "late.example.com"),
        Some(json!({"gh": "/opt/late"}))
    );

    // Gone.
    pick(&mut ui, menu, "Edit…", "forge-gh");
    retype(&mut ui, "forge-gh", "/usr/bin/gh");
    FORGE.lose(&mut ui, |fake| put(fake, HOST, None));
    back(&mut ui);
    FORGE.says(
        &mut ui,
        "Not saved: git.example.com isn't in config.toml any more.",
    );
    ui.click(FORGE.cancel);
    wait_gone(&mut ui, FORGE.ids);

    ui.click("source-control-add");
    shows(&mut ui, "forge-host");
    retype(&mut ui, "forge-host", "last.example.com");
    FORGE.lose(&mut ui, |fake| fake.break_config_file("line 1: no value"));
    back(&mut ui);
    ui.click(FORGE.save);
    FORGE.says(&mut ui, "This may not have saved: line 1: no value");
}

/// Opens Add server… filled in with `server`, as pasted.
fn paste_server(ui: &mut Harness, name: &str, server: &Value) {
    let paste = "mcp-paste-open";
    ui.wait_until(paste, |window, _, _| is_usable(window, paste));
    ui.click(paste);
    shows(ui, "mcp-paste-text");
    let pasted = json!({"mcpServers": {name: server}}).to_string();
    ui.act(|window, cx| window.input(&pasted, cx));
    ui.wait_until("Continue", |window, _, _| {
        is_usable(window, "mcp-paste-continue")
    });
    ui.click("mcp-paste-continue");
    wait_gone(ui, "mcp-paste");
    shows(ui, "mcp-url");
}

fn url(ui: &Harness, server: &str) -> Value {
    let (value, _) = ui.fake().mcp_server(server).expect("it is there");
    value["url"].clone()
}

/// A server that landed closes its form, unless it has keys: rho has only
/// its entry then, and the next save stores them. One that is someone else's
/// or never landed says so.
#[test]
fn a_lost_save_of_a_server_is_settled() {
    const KEY: &str = "Authorization";
    let mut ui = open_with_s1("saves-lost-server", Script::default());
    let put = |name: &'static str, url: &'static str, keys: &'static [&'static str]| {
        move |fake: &FakeDaemon| {
            let mut entry = json!({"transport": "streamable_http", "url": url});
            if !keys.is_empty() {
                entry["headers_from_secret"] = json!(keys);
            }
            fake.edit_mcp_server(name, Some((entry, &[])));
        }
    };
    let bare = json!({"url": "https://a.test/mcp"});
    let keyed = json!({"url": "https://a.test/mcp", "headers": {KEY: "key one"}});

    paste_server(&mut ui, "bare", &bare);
    SERVER.lose(&mut ui, put("bare", "https://a.test/mcp", &[]));
    back(&mut ui);
    wait_gone(&mut ui, SERVER.ids);

    // With a key, the name stays, and what was typed is what the next save
    // stores.
    paste_server(&mut ui, "keyed", &keyed);
    SERVER.lose(&mut ui, put("keyed", "https://a.test/mcp", &[KEY]));
    keeps_name(&mut ui, "mcp-name", "keyed");
    retype(&mut ui, "mcp-url", "https://a2.test/mcp");
    back(&mut ui);
    SERVER.says(
        &mut ui,
        "Key not stored: The connection dropped before Rho stored Authorization. Save again.",
    );
    shots(&mut ui, "key");
    assert_eq!(ui.fake().stored_secret("keyed", KEY), None);
    SERVER.saves(&mut ui);
    let stored = ui.fake().stored_secret("keyed", KEY);
    assert_eq!(stored.as_deref(), Some("key one"));
    assert_eq!(url(&ui, "keyed"), "https://a2.test/mcp");

    // An edit that moves it without a key, and is edited since.
    pick(&mut ui, "mcp-menu-keyed", "Edit…", "mcp-url");
    retype(&mut ui, "mcp-url", "https://b.test/mcp");
    SERVER.lose(&mut ui, put("keyed", "https://b.test/mcp", &[KEY]));
    retype(&mut ui, "mcp-url", "https://c.test/mcp");
    back(&mut ui);
    SERVER.says_nothing(&mut ui);
    SERVER.saves(&mut ui);
    assert_eq!(url(&ui, "keyed"), "https://c.test/mcp");

    // One that has another key in place of its own: both are left to do.
    pick(&mut ui, "mcp-menu-keyed", "Edit…", "mcp-url");
    ui.click("mcp-value-remove-0");
    ui.click("mcp-value-add");
    retype(&mut ui, "mcp-value-name-1", "X-New");
    retype(&mut ui, "mcp-value-value-1", "key new");
    SERVER.lose(&mut ui, put("keyed", "https://c.test/mcp", &["X-New"]));
    back(&mut ui);
    SERVER.says(
        &mut ui,
        "Key not stored: The connection dropped before Rho stored X-New and deleted Authorization.",
    );
    shots(&mut ui, "both");
    SERVER.saves(&mut ui);
    assert_eq!(ui.fake().stored_secret("keyed", KEY), None);
    let stored = ui.fake().stored_secret("keyed", "X-New");
    assert_eq!(stored.as_deref(), Some("key new"));

    // One that drops its key, whose deletion rho wasn't asked for.
    pick(&mut ui, "mcp-menu-keyed", "Edit…", "mcp-url");
    ui.click("mcp-value-remove-0");
    SERVER.lose(&mut ui, put("keyed", "https://c.test/mcp", &[]));
    back(&mut ui);
    SERVER.says(&mut ui, "Old key not deleted");
    SERVER.saves(&mut ui);
    assert_eq!(ui.fake().stored_secret("keyed", "X-New"), None);

    // It never landed.
    pick(&mut ui, "mcp-menu-keyed", "Edit…", "mcp-url");
    retype(&mut ui, "mcp-url", "https://d.test/mcp");
    SERVER.lose(&mut ui, |_| {});
    back(&mut ui);
    SERVER.says(&mut ui, "Not saved: The connection dropped");
    SERVER.saves(&mut ui);
    assert_eq!(url(&ui, "keyed"), "https://d.test/mcp");

    // It lands after all, once the page looked: the next save doesn't go on
    // without the key that one had.
    click_label(&mut ui, "MCP");
    paste_server(&mut ui, "late", &keyed);
    SERVER.lose(&mut ui, |_| {});
    back(&mut ui);
    SERVER.says(&mut ui, "Not saved: The connection dropped");
    put("late", "https://a.test/mcp", &[KEY])(ui.fake());
    retype(&mut ui, "mcp-value-value-0", "x");
    ui.act(|window, cx| window.press("backspace", cx));
    ui.click(SERVER.save);
    SERVER.says(&mut ui, "Key not stored");
    ui.click(SERVER.cancel);
    wait_gone(&mut ui, SERVER.ids);

    // Someone else's has its name.
    paste_server(&mut ui, "docs-2", &keyed);
    SERVER.lose(&mut ui, put("docs-2", "https://theirs.test/mcp", &[KEY]));
    back(&mut ui);
    SERVER.says(&mut ui, "Not saved: docs-2 is in config.toml already");
    ui.click(SERVER.cancel);
    wait_gone(&mut ui, SERVER.ids);

    // The sign-in that was to follow does, once it is known to be there.
    paste_server(&mut ui, "upsy", &json!({"url": MCP_SIGN_IN_URL}));
    ui.click("mcp-test");
    shows(&mut ui, "mcp-tested");
    SERVER.lose(&mut ui, put("upsy", MCP_SIGN_IN_URL, &[]));
    back(&mut ui);
    wait_gone(&mut ui, SERVER.ids);
    shows(&mut ui, "mcp-login-prompt");
}

/// Another time picked after a save whose answer was lost is saved once that
/// one turns out to have landed.
#[test]
fn a_lost_save_of_a_trigger_keeps_the_time_picked_since() {
    let every = |seconds| {
        let session = SessionId::from("s1").into();
        let mut trigger = Trigger::new("runs", "Look", TriggerTarget::Session { session });
        trigger.when = Some(TriggerTime::Every { seconds });
        trigger
    };
    let listed = |seconds| ListedTrigger::new(every(seconds), None, None, None);
    let mut ui = open_with_s1("saves-lost-trigger", Script::default());
    ui.fake().put_trigger(listed(60 * 60));
    open_settings_page(&mut ui, "Triggers");
    pick(&mut ui, "trigger-menu-runs", "Edit…", "trigger-form-every");
    retype(&mut ui, "trigger-form-every", "2");
    TRIGGER.lose(&mut ui, |fake| fake.put_trigger(listed(2 * 60 * 60)));
    retype(&mut ui, "trigger-form-every", "3");
    back(&mut ui);
    TRIGGER.says_nothing(&mut ui);
    TRIGGER.saves(&mut ui);
    let saved = ui.fake().triggers();
    let saved: Vec<_> = saved.into_iter().map(|listed| listed.trigger).collect();
    assert_eq!(saved, [every(3 * 60 * 60)]);
}

/// After a form closed, its save's notice says what is known: a refusal as
/// rho said it, or that nobody knows.
#[test]
fn a_closed_forms_notice_says_only_what_is_known() {
    let mut ui = open_with_s1("saves-closed", Script::default());
    click_label(&mut ui, "Hooks");
    let told = |ui: &mut Harness, title: &'static str| {
        ui.wait_until(title, |window, _, _| {
            labels(window).iter().any(|label| label == title)
        });
    };
    let leave = |ui: &mut Harness, form: Form| {
        send(ui, form.save, WRITES);
        ui.click(form.cancel);
        ui.click("confirm-ok");
        wait_gone(ui, form.ids);
    };
    add_hook(&mut ui, "lint");
    leave(&mut ui, HOOK);
    ui.fake()
        .edit_hooks_file(Some(&hooks_with("theirs", "theirs")));
    ui.fake().release(WRITES);
    told(&mut ui, "Couldn't save the hook");

    add_hook(&mut ui, "lint");
    leave(&mut ui, HOOK);
    ui.fake().crash();
    told(&mut ui, "The hook may not have been saved");
    shots(&mut ui, "unsure");
    ui.fake().release(WRITES);

    back(&mut ui);
    click_label(&mut ui, "MCP");
    paste_server(&mut ui, "late", &json!({"url": "https://a.test/mcp"}));
    leave(&mut ui, SERVER);
    ui.fake().crash();
    told(&mut ui, "The server may not have been saved");
    ui.fake().release(WRITES);
}
