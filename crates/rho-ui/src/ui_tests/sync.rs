//! Settings → Machines → Copy settings: copying rho's settings, tables, sign-ins,
//! MCP servers, hooks file, prompts and plugins from this machine to another, and
//! reverting it (`settings_sync.rs`).

use rho_ui_core::fake_daemon::{
    Answers, MeshMethods, OtherWriter, StoredSecretCopies, KEY_AUTH, LOGIN_AUTH, SAVED_KEY,
};
use rho_ui_core::{agent_settings::SettingValue, ConfigTable, McpSecretKind, PluginInstallSource};
use serde_json::json;

use super::configured::{scroll_page, End};
use super::machines::{inspect_machine, open_sync};
use super::narrow_window::is_in_settings;
use super::remote_machines::{socket, type_host};
use super::*;

/// How far one step of [`shown`] scrolls the page.
const STEP: f32 = 80.;

/// The most steps [`shown`] takes: twice the 22 the deepest element here,
/// the Sync button under every group, measured at.
const STEPS: usize = 44;

/// Room under the dialog's top for the page title.
const TITLE_ROOM: f32 = 60.;

/// Scrolls the Settings page from its top until element `id` is wholly
/// inside the dialog, as a user scrolls to it; whether it got there. Kit
/// draws only what is on screen, so an element far down isn't there to
/// find until the page scrolls to it.
fn shown(ui: &mut Harness, id: &SharedString) -> bool {
    scroll_page(ui, End::Top);
    for _ in 0..STEPS {
        ui.frame();
        let inside = ui
            .cx
            .update_window(ui.window, |_, window, _| {
                let dialog = window.find("settings-view").bounds();
                window
                    .try_find(id.clone())
                    .filter(gpui_kit::test::ElementSnapshot::visible)
                    .is_some_and(|element| {
                        let at = element.bounds();
                        at.top() > dialog.top() + px(TITLE_ROOM) && at.bottom() < dialog.bottom()
                    })
            })
            .expect("window is open");
        if inside {
            return true;
        }
        let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-STEP)));
        ui.act(|window, cx| window.scroll("settings-view", delta, cx));
    }
    false
}

/// Waits until element `id` shows, scrolled to.
fn reveal(ui: &mut Harness, id: &str) {
    let id = SharedString::from(id.to_owned());
    ui.poll(
        WAIT,
        &format!("{id} on the page"),
        |ui| shown(ui, &id),
        Harness::labels_seen,
    );
}

/// Reveals element `id`, then clicks it.
pub(super) fn click_revealed(ui: &mut Harness, id: &'static str) {
    reveal(ui, id);
    ui.click(id);
}

/// Whether checkbox `id` is checked, once revealed.
fn checked(ui: &mut Harness, id: &str) -> Option<bool> {
    reveal(ui, id);
    let id = SharedString::from(id.to_owned());
    ui.cx
        .update_window(ui.window, |_, window, _| {
            window.try_find(id).and_then(|element| element.checked())
        })
        .expect("window is open")
}

/// Whether the checkbox `id` shows the mixed state, revealed first; `None`
/// if there is none.
fn mixed(ui: &mut Harness, id: &str) -> Option<bool> {
    reveal(ui, id);
    let id = SharedString::from(id.to_owned());
    ui.cx
        .update_window(ui.window, |_, window, _| {
            window
                .try_find(id)
                .and_then(|element| element.indeterminate())
        })
        .expect("window is open")
}

/// Waits until a run is done: Revert is disabled while anything writes.
fn wait_written(ui: &mut Harness) {
    ui.wait_until("the run done", |window, _, _| {
        window
            .try_find("sync-revert")
            .is_some_and(|revert| revert.disabled() != Some(true))
    });
}

fn text(value: &str) -> SettingValue {
    SettingValue::Text(value.to_owned())
}

/// Whether `fake` has the user's plugin `name`.
fn has_plugin(fake: &FakeDaemon, name: &str) -> bool {
    fake.plugins(None).iter().any(|plugin| plugin.name == name)
}

/// The app on `local`, with the machine `box` on a fresh fake daemon,
/// which it gives too. `box` lacks `local`'s plugins `deploy` and
/// `review`; `deploy`'s host is out of reach, so it can't install there.
fn open_with_remote(local: FakeDaemon) -> (Harness, FakeDaemon) {
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    remote.remove_plugin("deploy");
    remote.remove_plugin("review");
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    settings.smooth_scroll = SmoothScroll::Off;
    let ui = Harness::open_with(
        "sync",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("box".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    (ui, remote)
}

/// This machine, with settings, models, a provider profile, an API key,
/// an MCP server, a hooks file, instructions, prompt templates and a plugin
/// from a folder to copy.
fn local_to_copy() -> FakeDaemon {
    let local = FakeDaemon::start(Script::default());
    local.set_api_key(KEY_AUTH, Some("laptop-key"));
    let docs = json!({"transport": "stdio", "command": "docs-mcp"});
    local.edit_mcp_server("docs", Some((docs, &[(McpSecretKind::Env, "TOKEN", "t1")])));
    local.edit_agent_setting("behavior.permission_mode", text("plan"));
    local.edit_agent_setting("tools.shell", text("zsh"));
    let profile = json!({"base_url": "https://acme.test/v1", "api": "responses"});
    local.edit_config_table(ConfigTable::Providers, "acme", Some(profile));
    local.edit_config_table(ConfigTable::ModelAliases, "fast", Some(json!("acme/big")));
    local.edit_config_table(ConfigTable::FavoriteModels, "acme/big", Some(json!(null)));
    let hooks = "[[hook]]\nevent = \"session_end\"\nprogram = \"notify-send\"\n";
    local.edit_hooks_file(Some(hooks));
    let instructions = "Keep explanations concise.\nSay what changed, and why it had to.\n\
                        Run the tests before you finish.\n";
    local.edit_instructions_file(Some(instructions.as_bytes()));
    local.edit_prompt_file(
        "lint.md",
        Some(b"Fix what the linter reports in $ARGUMENTS.\n"),
    );
    local.edit_prompt_file("compare.md", None);
    local.install_plugin(PluginInstallSource::Path {
        path: PathBuf::from("/home/me/kit"),
    });
    local
}

/// Syncs the hooks file alone, which box refuses, and retries it: while the
/// retry reads box, what is saved for Revert is still the sync before, in
/// case the app quits, not a row whose old value box may have changed.
fn a_retry_under_way_keeps_the_last_sync(ui: &mut Harness, remote: &FakeDaemon) {
    let saved = |ui: &Harness| -> Vec<String> {
        let sql = "SELECT snapshot FROM sync_snapshots";
        ui.state.query(sql, [], |row| row.get(0))
    };
    let last = saved(ui);
    assert_eq!(last.len(), 1, "the sync before is saved");
    click_revealed(ui, "sync-row-hooks-file");
    click_revealed(ui, "sync-submit");
    wait_written(ui);
    reveal(ui, "sync-retry-hooks-file");
    remote.hold(Answers::AuthLists);
    ui.click("sync-retry-hooks-file");
    ui.wait_until("the retry to read box", |_, _, _| {
        remote.waiting(Answers::AuthLists) > 0
    });
    assert_eq!(saved(ui), last);
    remote.release(Answers::AuthLists);
    wait_written(ui);
}

/// Checks that the prompts of a comparison fit a window as narrow as a
/// phone's.
fn prompts_fit_a_phone(ui: &mut Harness) {
    scale_window(ui, 100, (360., 740.));
    for id in [
        "sync-row-prompts-template:compare",
        "sync-row-prompts-instructions",
    ] {
        reveal(ui, id);
        ui.act(|window, _| assert!(is_in_settings(window, id), "{id} leaves the dialog"));
    }
    ui.shot("review-prompts-phone");
    scale_window(ui, 100, (1200., 800.));
}

/// A sync writes the checked rows to the other machine: a setting that
/// belongs to one machine starts unchecked, so its group's header shows as
/// mixed, as do instructions that would replace box's, a plugin from a
/// folder can't be copied, a target changed since the read stops it part
/// way with the user's checks kept, and the next sync joins it even after a
/// Refresh, and a revision moved with no value since doesn't stop it; an
/// install that fails keeps Retry, and a setting that applies on restart
/// offers one. Revert then holds back the row the target changed since,
/// and puts back the rest, both passes' rows.
#[test]
fn a_sync_copies_to_another_machine_and_reverts() {
    let (mut ui, remote) = open_with_remote(local_to_copy());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    open_sync(&mut ui);
    // The shell belongs to one machine; the folder plugin has no checkbox;
    // box has instructions of its own, and a template only it has.
    let rows = [
        ("sync-row-settings-behavior.permission_mode", Some(true)),
        ("sync-row-settings-tools.shell", Some(false)),
        ("sync-row-plugins-deploy", Some(true)),
        ("sync-row-plugins-review", Some(true)),
        ("sync-row-plugins-kit", None),
        ("sync-row-models-alias:fast", Some(true)),
        ("sync-row-models-favorite:acme/big", Some(true)),
        ("sync-row-providers-acme", Some(true)),
        ("sync-row-sign-ins-fake-api-key", Some(true)),
        ("sync-row-mcp-docs", Some(true)),
        ("sync-row-hooks-file", Some(true)),
        ("sync-row-prompts-instructions", Some(false)),
        ("sync-row-prompts-template:lint", Some(true)),
        ("sync-row-prompts-template:compare", Some(false)),
    ];
    for (id, starts) in rows {
        assert_eq!(checked(&mut ui, id), starts, "{id}");
    }
    // A group checked in part shows it, and checking the rest checks all.
    assert_eq!(mixed(&mut ui, "sync-group-settings"), Some(true));
    ui.shot("review-mixed");
    reveal(&mut ui, "sync-row-prompts-template:compare");
    ui.shot("review-prompts");
    prompts_fit_a_phone(&mut ui);
    click_revealed(&mut ui, "sync-row-settings-tools.shell");
    assert_eq!(mixed(&mut ui, "sync-group-settings"), Some(false));
    assert_eq!(checked(&mut ui, "sync-group-settings"), Some(true));
    reveal(&mut ui, "sync-submit");
    ui.shot("review");

    // The target's settings change after the read: the tables land, and
    // the sync stops at the settings.
    remote.edit_agent_setting("general.auto_compact", SettingValue::Bool(false));
    click_revealed(&mut ui, "sync-submit");
    wait_written(&mut ui);
    assert_eq!(
        checked(&mut ui, "sync-row-settings-tools.shell"),
        Some(true),
        "the user's checks stay"
    );
    assert!(remote
        .config_table_entry(ConfigTable::Providers, "acme")
        .is_some());
    assert_eq!(remote.agent_setting("tools.shell"), Some(text("bash")));
    reveal(&mut ui, "sync-group-settings");
    ui.shot("stopped");

    click_revealed(&mut ui, "sync-reread");
    assert_eq!(
        checked(&mut ui, "sync-row-settings-tools.shell"),
        Some(false)
    );
    click_revealed(&mut ui, "sync-row-settings-tools.shell");
    // A change box's values don't carry, such as a model's auth profile,
    // moves its revision: the page reads again, so the sync isn't stale.
    let reads = remote.agent_settings_reads();
    remote.move_agent_settings_revision();
    ui.wait_until("box read again", |_, _, _| {
        remote.agent_settings_reads() > reads
    });
    click_revealed(&mut ui, "sync-submit");
    reveal(&mut ui, "sync-retry-plugins-deploy");
    assert_eq!(remote.agent_setting("tools.shell"), Some(text("zsh")));
    assert!(has_plugin(&remote, "review") && !has_plugin(&remote, "deploy"));
    assert!(remote.prompt_files().contains_key("lint.md"));
    reveal(&mut ui, "sync-restart");
    ui.shot("synced");

    // Retry runs alone, and fails the same row again.
    click_revealed(&mut ui, "sync-retry-plugins-deploy");
    wait_written(&mut ui);
    reveal(&mut ui, "sync-retry-plugins-deploy");
    assert!(!has_plugin(&remote, "deploy"));
    a_retry_under_way_keeps_the_last_sync(&mut ui, &remote);

    // The target changes the mode again since the sync.
    remote.edit_agent_setting("behavior.permission_mode", text("supervised"));
    click_revealed(&mut ui, "sync-revert");
    let changed = "sync-revert-row-settings-behavior.permission_mode";
    assert_eq!(checked(&mut ui, changed), Some(false));
    reveal(&mut ui, "sync-revert-submit");
    ui.shot("revert");

    click_revealed(&mut ui, "sync-revert-submit");
    ui.wait_until("the rest put back", |_, _, _| {
        remote.agent_setting("tools.shell") == Some(text("bash")) && !has_plugin(&remote, "review")
    });
    assert_eq!(
        remote.config_table_entry(ConfigTable::Providers, "acme"),
        None,
        "the stopped pass's rows revert too"
    );
    assert_eq!(
        remote.agent_setting("behavior.permission_mode"),
        Some(text("supervised")),
        "the newer change stays"
    );
    ui.wait_until("the template it added gone", |_, _, _| {
        !remote.prompt_files().contains_key("lint.md")
    });
    // What the sync replaced of the secrets comes back from box's journal.
    assert_eq!(remote.api_key(KEY_AUTH).as_deref(), Some(SAVED_KEY));
    assert_eq!(remote.mcp_server("docs"), None);
}

/// A sync is of the computer it wrote to, not of the machine's entry: once
/// the entry's host is another computer, Revert isn't offered there and a
/// sync there, with its Retry, doesn't join the one that stopped part way,
/// which waits for its own computer. That is known by its daemon's ID at any
/// host, or by its host with a rho that names none. A revert under review goes too, and
/// a comparison from the machine is read again.
#[test]
fn a_sync_stays_with_its_computer_when_the_host_changes() {
    for (mesh, back) in [
        (MeshMethods::Served, "box.lan"),
        (MeshMethods::Missing, "box"),
    ] {
        let start = || {
            FakeDaemon::start(Script {
                mesh,
                ..Script::default()
            })
        };
        let (first, second) = (start(), start());
        let local = local_to_copy();
        let mut settings = Settings::default();
        let mut machine = RemoteMachine::new("box");
        // Else its host names it, and its fields.
        machine.label = "box".to_owned();
        settings.machines = vec![machine];
        settings.smooth_scroll = SmoothScroll::Off;
        let at = |host: &str, daemon| (host.to_owned(), socket(daemon));
        let mut ui = Harness::open_with(
            "sync-host",
            local.target(),
            Some(local),
            Machines {
                settings,
                remote_sockets: vec![
                    at("box", &first),
                    at("box.lan", &first),
                    at("other", &second),
                ],
                ..Machines::default()
            },
        );
        let move_to = |ui: &mut Harness, host| {
            scroll_page(ui, End::Top);
            inspect_machine(ui, "box");
            type_host(ui, host);
            scroll_page(ui, End::Top);
            open_sync(ui);
        };
        let acme = |fake: &FakeDaemon| fake.config_table_entry(ConfigTable::Providers, "acme");
        open_settings(&mut ui);
        open_settings_page(&mut ui, "Machines");
        if mesh == MeshMethods::Served {
            // The graph shows once box connects, as its rho links machines.
            let list = "machines-view-list";
            ui.wait_until("the views", |window, _, _| is_visible(window, list));
            ui.click(list);
        }
        open_sync(&mut ui);
        reveal(&mut ui, "sync-submit");
        // It changes after the read, so the sync stops part way.
        first.edit_agent_setting("general.auto_compact", SettingValue::Bool(false));
        click_revealed(&mut ui, "sync-submit");
        wait_written(&mut ui);
        assert!(acme(&first).is_some());
        // Changed since, so the revert waits for a review.
        let small = Some(json!("acme/small"));
        first.edit_config_table(ConfigTable::ModelAliases, "fast", small);
        click_revealed(&mut ui, "sync-revert");
        reveal(&mut ui, "sync-revert-submit");

        move_to(&mut ui, "other");
        // Only the other computer still lacks it.
        reveal(&mut ui, "sync-row-providers-acme");
        reveal(&mut ui, "sync-reread");
        ui.shot("moved");
        ui.act(|window, _| assert!(window.try_find("sync-revert").is_none()));
        // All of it lands but for a template, which Retry writes.
        let lint = |fake: &FakeDaemon| fake.prompt_files().contains_key("lint.md");
        second.set_other_writer(OtherWriter::Editing);
        click_revealed(&mut ui, "sync-submit");
        reveal(&mut ui, "sync-retry-prompts-template:lint");
        assert!(acme(&second).is_some() && !lint(&second));
        second.set_other_writer(OtherWriter::None);
        click_revealed(&mut ui, "sync-retry-prompts-template:lint");
        ui.wait_until("the template written", |_, _, _| lint(&second));
        wait_written(&mut ui);

        move_to(&mut ui, back);
        click_revealed(&mut ui, "sync-revert");
        click_revealed(&mut ui, "sync-revert-submit");
        ui.wait_until("the first computer put back", |_, _, _| {
            acme(&first).is_none() && first.api_key(KEY_AUTH).as_deref() == Some(SAVED_KEY)
        });
        assert!(
            acme(&second).is_some() && lint(&second),
            "the other keeps its own sync"
        );

        // From box now, whose host changes under the comparison.
        let slow = Some(json!("acme/slow"));
        second.edit_config_table(ConfigTable::ModelAliases, "slow", slow);
        wait_written(&mut ui);
        click_revealed(&mut ui, "sync-swap");
        reveal(&mut ui, "sync-row-providers-acme");
        move_to(&mut ui, "other");
        reveal(&mut ui, "sync-row-models-alias:slow");
    }
}

/// A login isn't copied: its row signs the target in, inline, and says so
/// once the provider approves it.
#[test]
fn a_login_row_signs_the_target_in() {
    let local = FakeDaemon::start(Script::default());
    local.sign_in_login();
    let (mut ui, remote) = open_with_remote(local);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    open_sync(&mut ui);
    click_revealed(&mut ui, "sync-sign-in-sign-ins-fake-login-login");
    reveal(&mut ui, "sync-sign-in-sign-ins-fake-login-cancel");
    ui.shot("sign-in");

    remote.approve_login();
    reveal(&mut ui, "sync-sign-in-sign-ins-fake-login");
    assert!(remote.signed_in(LOGIN_AUTH));
}

/// An MCP server syncs with the stored secrets the source has. One that
/// lacks a secret loses its check once box's server of that name runs
/// something else, as box's own value would go elsewhere; synced all the
/// same, a warning says the secret is missing.
#[test]
fn a_server_synced_without_a_stored_secret_warns() {
    let local = FakeDaemon::start(Script::default());
    let reads = |command: &str| {
        let secrets = ["KEY", "TOKEN"];
        json!({"transport": "stdio", "command": command, "env_from_secret": secrets})
    };
    let mut docs = reads("docs-mcp");
    docs["log_level"] = json!("debug");
    local.edit_mcp_server("docs", Some((docs, &[])));
    local.store_secret("docs", "KEY", Some("laptop-key"));
    local.edit_mcp_server("search", Some((reads("search-mcp"), &[])));
    local.store_secret("search", "KEY", Some("search-key"));
    local.store_secret("search", "TOKEN", Some("search-token"));
    let (mut ui, remote) = open_with_remote(local);
    remote.edit_mcp_server("docs", Some((reads("docs-mcp"), &[])));
    remote.store_secret("docs", "KEY", Some("laptop-key"));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    open_sync(&mut ui);
    assert_eq!(checked(&mut ui, "sync-row-mcp-search"), Some(true));
    assert_eq!(checked(&mut ui, "sync-row-mcp-docs"), Some(true));
    remote.edit_mcp_server("docs", Some((reads("old-docs"), &[])));
    remote.store_secret("docs", "KEY", Some("old-key"));
    click_revealed(&mut ui, "sync-submit");
    ui.poll(
        WAIT,
        "docs without its check",
        |ui| checked(ui, "sync-row-mcp-docs") == Some(false),
        Harness::labels_seen,
    );
    assert_eq!(checked(&mut ui, "sync-row-mcp-search"), Some(true));
    ui.shot("secret-left-review");
    click_revealed(&mut ui, "sync-row-mcp-docs");
    click_revealed(&mut ui, "sync-submit");
    reveal(&mut ui, "sync-left-docs");
    ui.shot("secret-left");
    ui.act(|window, _| {
        assert!(
            window.try_find("sync-left-search").is_none(),
            "search has all"
        );
    });
    let key = |server| remote.stored_secret(server, "KEY");
    assert_eq!(key("docs").as_deref(), Some("laptop-key"));
    assert_eq!(key("search").as_deref(), Some("search-key"));
    assert_eq!(remote.stored_secret("docs", "TOKEN"), None);
}

/// A server synced without its stored secret because one machine's Rho is
/// too old to copy it offers to update Rho on that machine alone.
#[test]
fn a_secret_left_by_an_older_rho_offers_its_update() {
    let local = FakeDaemon::start(Script {
        stored_secret_copies: StoredSecretCopies::Refused,
        ..Script::default()
    });
    let docs = json!({"transport": "stdio", "command": "docs-mcp", "env_from_secret": ["KEY"]});
    local.edit_mcp_server("docs", Some((docs, &[])));
    local.store_secret("docs", "KEY", Some("laptop-key"));
    let (mut ui, _remote) = open_with_remote(local);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    open_sync(&mut ui);
    assert_eq!(checked(&mut ui, "sync-row-mcp-docs"), Some(true));
    click_revealed(&mut ui, "sync-submit");
    reveal(&mut ui, "sync-left-docs-local-update");
    ui.shot("secret-too-old");
    ui.act(|window, _| {
        assert!(
            window.try_find("sync-left-docs-box-update").is_none(),
            "box's Rho copies them"
        );
    });
}
