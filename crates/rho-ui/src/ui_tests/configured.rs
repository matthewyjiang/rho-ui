//! Settings → MCP & hooks: what a machine's rho configuration sets up, as
//! `rho/mcp/list` and `rho/hooks/list` list it for one project
//! (`fake_daemon/configured.rs`).

use rho_ui_core::fake_daemon::{
    ConfiguredList, ConfiguredMethods, ConfiguredRead, McpConfigSeed, McpStartup,
    INVALID_HOOKS_WORKSPACE, MCP_GITHUB_SECRET, MCP_NOTES_SECRET,
};

use super::*;

mod hooks;

/// The accessibility label of row `id`, once it shows.
fn row(ui: &mut Harness, id: &str) -> Option<String> {
    ui.label(SharedString::from(id.to_owned()))
}

/// Scrolls the page to its `end`: hooks come after the MCP servers.
pub(super) fn scroll_page(ui: &mut Harness, end: End) {
    let dy = match end {
        End::Top => 5000.,
        End::Bottom => -5000.,
    };
    let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(dy)));
    // One wheel event moves the page only so far; four reach either end.
    for _ in 0..4 {
        ui.act(|window, cx| window.scroll("settings-view", delta, cx));
        // Past the glide.
        ui.cx.advance_clock(Duration::from_secs(2));
        ui.frame();
    }
}

#[derive(Clone, Copy)]
pub(super) enum End {
    Top,
    Bottom,
}

/// How far one step of [`reveal`] scrolls the page.
const STEP: f32 = 40.;

/// How far below the page's Refresh button [`reveal`] stops an element's
/// top: past the header's 16 pixels of padding by more than a [`STEP`],
/// so the element is never under the header.
const BELOW_HEADER: f32 = 70.;

/// Scrolls the Settings page from its top until element `id` is near the
/// top of the page, or the page's end, as a user scrolls to a row: where
/// a row lies depends on how the machine's fonts wrap the text above it.
/// Near the top, a row that grows, as one that says why it failed does,
/// stays on screen.
pub(super) fn reveal(ui: &mut Harness, id: &str) {
    let id = SharedString::from(id.to_owned());
    scroll_page(ui, End::Top);
    let place = |ui: &mut Harness| {
        ui.frame();
        ui.cx
            .update_window(ui.window, |_, window, _| {
                let header = window.find("configured-refresh").bounds().bottom();
                let shown = window
                    .try_find(id.clone())
                    .filter(gpui_kit::test::ElementSnapshot::visible)
                    .map(|element| element.bounds());
                (header, shown)
            })
            .expect("window is open")
    };
    let mut last = None;
    // No page here is taller than 100 steps.
    for _ in 0..100 {
        let (header, shown) = place(ui);
        let near_top = shown.is_some_and(|it| it.top() < header + px(BELOW_HEADER));
        // At the page's end, the scroll moves nothing.
        if near_top || (shown.is_some() && shown == last) {
            return;
        }
        last = shown;
        let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-STEP)));
        ui.act(|window, cx| window.scroll("settings-view", delta, cx));
    }
    panic!("{id} never showed on the page");
}

/// The listings the daemon got, both read at once, in a fixed order.
fn reads(ui: &mut Harness) -> Vec<ConfiguredRead> {
    let mut reads = ui.fake().configured_reads();
    // A read asks for both at once, which may arrive in either order.
    for pair in reads.chunks_mut(2) {
        pair.sort_by_key(|read| read.list == ConfiguredList::Hooks);
    }
    reads
}

/// Both listings, for `workspace`.
fn read_for(workspace: &str) -> [ConfiguredRead; 2] {
    let workspace = Some(PathBuf::from(workspace));
    [ConfiguredList::Mcp, ConfiguredList::Hooks].map(|list| ConfiguredRead {
        list,
        workspace: workspace.clone(),
    })
}

/// Opens MCP & hooks with session s1, of /w/a, on screen, its servers as
/// `script` starts them, and `config.toml` holding the seeded servers.
pub(super) fn open_with_s1(name: &'static str, script: Script) -> Harness {
    let daemon = FakeDaemon::start(Script {
        mcp_config: McpConfigSeed::Listed,
        ..script
    });
    keep(&daemon, &["s1"]);
    let target = daemon.target();
    let mut ui = Harness::open(
        name,
        target,
        Some(daemon),
        Projects::of(["/w/a", INVALID_HOOKS_WORKSPACE]),
    );
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    // s1 works in /w/a.
    ui.click("session-local-s1");
    ui.wait_for_session("s1 open", |session| session.id().as_str() == "s1");
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Tools");
    ui
}

/// The page reads for the project of the session on screen, and says of
/// each MCP server, as that session sees it, and of each hooks file
/// whether a session gets it; picking another project reads for that one,
/// and Refresh reads again, each once.
#[test]
fn settings_list_the_configured_mcp_servers_and_hooks() {
    let mut ui = open_with_s1("configured", Script::default());
    ui.wait_for_label("mcp-config-docs", "docs: Connected · 2 tools");
    assert_eq!(
        reads(&mut ui),
        read_for("/w/a"),
        "one read, for s1's project"
    );
    let servers = ["notes", "broken"].map(|name| row(&mut ui, &format!("mcp-config-{name}")));
    assert_eq!(
        servers,
        ["notes: Disabled", "broken: Invalid"].map(|label| Some(label.to_owned())),
    );
    ui.shot("mcp");
    click_label(&mut ui, "Hooks");
    let hooks =
        ["hooks-file-project", "hook-project:fmt", "hook-user:notify"].map(|id| row(&mut ui, id));
    assert_eq!(
        hooks,
        [
            "/w/a/.rho/hooks.toml: Untrusted",
            "project:fmt: Untrusted",
            "user:notify: Active",
        ]
        .map(|label| Some(label.to_owned())),
    );
    ui.shot("untrusted");

    // The page's title names both, but a search for hooks leaves out the
    // servers.
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("hooks", cx));
    ui.wait_until("the hooks alone", |window, _, _| {
        is_visible(window, "hooks-file-project") && !is_visible(window, "mcp-config-docs")
    });
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });

    // Another project, whose hooks file doesn't parse, which costs only
    // that file's hooks.
    scroll_page(&mut ui, End::Top);
    ui.click("configured-project");
    ui.settle();
    provider_forms::menu(&mut ui, "configured-project");
    shots(&mut ui, "projects");
    ui.act(|window, cx| window.input(INVALID_HOOKS_WORKSPACE, cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the read for it", |window, _, _| {
        is_visible(window, "hooks-file-project")
    });
    let picked = read_for(INVALID_HOOKS_WORKSPACE);
    assert_eq!(
        reads(&mut ui)[2..],
        picked,
        "one read, for the picked project"
    );
    scroll_page(&mut ui, End::Bottom);
    let hooks =
        ["hooks-file-project", "hooks-file-user", "hook-user:notify"].map(|id| row(&mut ui, id));
    assert_eq!(
        hooks[0],
        Some(format!(
            "{INVALID_HOOKS_WORKSPACE}/.rho/hooks.toml: Invalid"
        ))
    );
    // The user's file, as its machine's home names it.
    assert!(
        hooks[1]
            .as_deref()
            .is_some_and(|label| label.ends_with(": Loaded")),
        "the user's file loads, not {:?}",
        hooks[1]
    );
    assert_eq!(hooks[2].as_deref(), Some("user:notify: Active"));
    ui.shot("invalid");

    ui.click("configured-refresh");
    ui.wait_for_daemon("Refresh's read", |fake| fake.configured_reads().len() == 6);
    ui.wait_until("its answer", |window, _, _| {
        window.find("configured-refresh").disabled() != Some(true)
    });
    assert_eq!(
        reads(&mut ui)[4..],
        picked,
        "Refresh reads the same project"
    );
}

/// A rho from before the listings says so in one quiet line, not as a
/// failure.
#[test]
fn an_older_rho_says_it_is_too_old_to_list_them() {
    let script = Script {
        configured: ConfiguredMethods::Unserved,
        ..Script::default()
    };
    let mut ui = Harness::start("configured-old", script);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Tools");
    ui.wait_until("the too-old line", |window, _, _| {
        is_visible(window, "configured-too-old")
    });
    ui.act(|window, _| {
        assert!(
            window.try_find("mcp-config-docs").is_none()
                && window.try_find("configured-failed-MCP servers").is_none(),
            "no servers, and no failure"
        );
        assert!(
            is_visible(window, "copy-rho-update-local"),
            "with no update known, the command to run"
        );
    });
    // No project on screen: it read for none.
    assert_eq!(
        ui.fake().configured_reads().len(),
        2,
        "one read of each, refused"
    );
    assert!(ui
        .fake()
        .configured_reads()
        .iter()
        .all(|read| read.workspace.is_none()));
    ui.shot("too-old");
}

/// A lead's draft is in no project yet: it and the page read for none, not for
/// the leads folder its session opens in.
#[test]
fn a_leads_draft_reads_for_no_project() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        rho_home: Some(rho_home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("configured-lead", daemon.target(), Some(daemon), machines);
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new"));
    ui.choose_new("Lead");
    ui.wait_until("the lead's draft", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).session_key().is_some())
    });
    ui.wait_for_daemon("the draft's hooks", |fake| {
        fake.configured_reads()
            .iter()
            .any(|read| read.list == ConfiguredList::Hooks)
    });
    let before = ui.fake().configured_reads().len();
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Tools");
    ui.wait_until("the MCP servers", |window, _, _| {
        is_visible(window, "mcp-config-review/lint")
    });
    let reads = ui.fake().configured_reads();
    for list in [ConfiguredList::Mcp, ConfiguredList::Hooks] {
        assert!(
            reads[before..].iter().any(|read| read.list == list),
            "{reads:?}"
        );
    }
    assert!(
        reads.iter().all(|read| read.workspace.is_none()),
        "{reads:?}"
    );
}

/// A server's switch turns it off in `config.toml`, and its Remove…
/// takes it out, with the key stored for it, only once the user confirms.
#[test]
fn a_server_row_turns_it_off_and_removes_it() {
    let script = Script {
        mcp: McpStartup::NeedsKey,
        ..Script::default()
    };
    let mut ui = open_with_s1("configured-mcp-change", script);
    ui.wait_for_label("mcp-config-github", "github: Needs a key");
    ui.shot("mcp-live");

    ui.click("mcp-enabled-docs");
    ui.wait_for_label("mcp-config-docs", "docs: Disabled");
    let (docs, _) = ui.fake().mcp_server("docs").expect("docs stays");
    assert_eq!(docs["enabled"], false, "the daemon saved it off");
    ui.wait_until("the notice", |window, _, _| {
        is_visible(window, "mcp-notice")
    });
    ui.shot("mcp-changed");
    // Its Reload reloads the session on screen, and the notice says what
    // that did.
    ui.click("mcp-notice-reload");
    ui.wait_until("the reload's word", |window, _, _| {
        window.try_find("mcp-notice-reload").is_none() && is_visible(window, "mcp-notice")
    });
    ui.shot("mcp-reloaded");

    // Where the row lies depends on how the machine's fonts wrap the
    // text above it: on Windows, below the page's fold.
    reveal(&mut ui, "mcp-menu-notes");
    ui.click("mcp-menu-notes");
    assert!(
        ui.fake().stored_secret("notes", MCP_NOTES_SECRET).is_some(),
        "notes has a key stored"
    );
    click_menu_item(&mut ui, "Remove…");
    shot_dialog(&mut ui, "Remove", "mcp-remove");
    assert!(
        ui.fake().mcp_server("notes").is_some(),
        "nothing is removed before the user confirms"
    );
    click_label(&mut ui, "Remove");
    ui.wait_until("the row gone", |window, _, _| {
        window.try_find("mcp-menu-notes").is_none()
    });
    assert!(
        ui.fake().mcp_server("notes").is_none(),
        "the daemon removed it"
    );
    assert_eq!(
        ui.fake().stored_secret("notes", MCP_NOTES_SECRET),
        None,
        "and its key"
    );
}

/// A server whose command is too long for its row cuts it to one line and
/// offers Show all, whose dialog has the whole command.
#[test]
fn a_long_server_command_shows_all_in_a_dialog() {
    let daemon = FakeDaemon::start(Script {
        mcp_config: McpConfigSeed::Listed,
        ..Script::default()
    });
    let args = [
        "-y",
        "@acme/docs-mcp@2.4.1",
        "--index",
        "/srv/docs/index/acme-platform-reference",
        "--cache-dir",
        "/var/cache/docs-mcp",
        "--max-results",
        "50",
        "--log-level",
        "warn",
    ];
    let stdio = serde_json::json!({"transport": "stdio", "command": "npx", "args": args});
    daemon.edit_mcp_server("docs", Some((stdio, &[])));
    let target = daemon.target();
    let mut ui = Harness::open(
        "configured-mcp-long",
        target,
        Some(daemon),
        Projects::default(),
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Tools");
    let all = "mcp-details-docs-all";
    ui.wait_until("docs' Show all", |window, _, _| {
        window.try_find(all).is_some()
    });
    ui.shot("capped");

    ui.click(all);
    let line = "mcp-details-docs-line-0";
    ui.wait_until("the details dialog", |window, _, _| {
        is_visible(window, line)
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("all");
    assert_eq!(
        ui.label(line),
        Some(format!("stdio · npx {}", args.join(" "))),
        "the dialog has the whole command"
    );
}

/// With a second machine, the page has a Machine row: MCP servers are
/// per machine, and the row picks whose the page lists. Rows count once
/// rendered, scrolled to or not: where they fall depends on the fonts.
#[test]
fn the_machine_row_picks_whose_servers_the_page_lists() {
    let seeded = Script {
        mcp_config: McpConfigSeed::Listed,
        ..Script::default()
    };
    let local = FakeDaemon::start(seeded);
    let remote = FakeDaemon::start(seeded);
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let stdio = serde_json::json!({"transport": "stdio", "command": "gpu-mcp"});
    remote.edit_mcp_server("gpu", Some((stdio, &[])));
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    let mut ui = Harness::open_with(
        "configured-mcp-machine",
        local.target(),
        Some(local),
        Machines {
            projects: Projects::of(["/w/a"]),
            settings,
            remote_sockets: vec![("workstation".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Tools");
    ui.wait_until("this machine's servers", |window, _, _| {
        window.try_find("mcp-config-docs").is_some()
    });
    ui.shot("mcp-this-machine");
    ui.act(|window, _| {
        assert!(
            window.try_find("mcp-config-gpu").is_none(),
            "gpu is workstation's"
        );
    });

    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, "workstation");
    ui.wait_until("workstation's servers", |window, _, _| {
        window.try_find("mcp-config-gpu").is_some()
    });
    assert_eq!(
        ui.label("machine-picker-machine").as_deref(),
        Some("Machine: workstation")
    );
    ui.shot("mcp-workstation");
    drop(remote);
}

fn paste_linear(ui: &mut Harness, value: &str) {
    ui.click("mcp-paste-open");
    ui.wait_until("the Paste dialog", |window, _, _| {
        is_visible(window, "mcp-paste-text")
    });
    let pasted = serde_json::json!({"mcpServers": {"linear": {"url": "https://mcp.linear.app/mcp", "headers": {"Authorization": value}}}}).to_string();
    ui.act(|window, cx| window.input(&pasted, cx));
    ui.wait_until("Review server…", |window, _, _| {
        window.find("mcp-paste-continue").disabled() != Some(true)
    });
    shot_dialog(ui, "Review server…", "mcp-paste");
    ui.click("mcp-paste-continue");
    wait_gone(ui, "mcp-paste");
    ui.wait_until("Add server, filled in", |window, _, _| {
        is_visible(window, "mcp-url")
    });
    shot_dialog(ui, "Add server", "mcp-add-pasted");
}

/// An unlisted key isn't sent to a new server, deleted or replaced without
/// consent. Cancelling keeps the draft, including the typed replacement.
#[test]
fn a_new_mcp_server_cannot_silently_take_another_configs_key() {
    let mut ui = open_with_s1("configured-mcp-stored", Script::default());
    ui.fake()
        .store_secret("linear", "Authorization", Some("previous"));
    paste_linear(&mut ui, "<YOUR_TOKEN>");
    ui.click("mcp-test");
    ui.wait_until("the blank key blocks the test", |window, _, _| {
        is_visible(window, "mcp-value-stored-0")
    });
    assert_eq!(ui.fake().probes(), vec![]);
    retype(&mut ui, "mcp-name", "another");
    retype(&mut ui, "mcp-name", "linear");
    ui.wait_until("the warning clears on edit", |window, _, _| {
        window.try_find("mcp-value-stored-0").is_none()
    });
    ui.click("mcp-save");
    ui.wait_until("the blank key blocks the save", |window, _, _| {
        is_visible(window, "mcp-value-stored-0")
    });
    ui.shot("blank");
    retype(&mut ui, "mcp-value-value-0", "replacement");
    ui.fake().hold(Answers::McpKeyChecks);
    ui.click("mcp-save");
    ui.wait_for_daemon("checking stored keys", |fake| {
        fake.waiting(Answers::McpKeyChecks) == 1
    });
    ui.wait_until("Save holds the fields during the check", |window, _, _| {
        ["mcp-value-add", "mcp-value-remove-0", "mcp-test"]
            .iter()
            .all(|&id| window.find(id).disabled() == Some(true))
    });
    ui.fake().release(Answers::McpKeyChecks);
    shot_dialog(&mut ui, "Replace and save", "after-wide");
    scale_window(&mut ui, 100, (390., 844.));
    ui.shot("after-narrow");
    ui.act(|window, cx| window.press("enter", cx));
    wait_gone(&mut ui, "confirm-ok");
    assert!(ui.fake().mcp_server("linear").is_none());
    assert!(ui
        .fake()
        .stored_secret("linear", "Authorization")
        .is_some_and(|key| key == "previous"));
    ui.click("mcp-save");
    ui.wait_until("confirmation again", |window, _, _| {
        is_visible(window, "confirm-ok")
    });
    ui.click("confirm-ok");
    wait_gone(&mut ui, "mcp-form");
    assert!(ui
        .fake()
        .stored_secret("linear", "Authorization")
        .is_some_and(|key| key == "replacement"));
}

/// Paste config fills Add server… in, and its save names the header in
/// `headers_from_secret` and stores its value, never in the file.
#[test]
fn a_pasted_server_is_saved_with_its_values_in_the_store() {
    let mut ui = open_with_s1("configured-mcp-add", Script::default());
    paste_linear(&mut ui, "Bearer lin_api");
    ui.click("mcp-save");
    wait_gone(&mut ui, "mcp-form");
    ui.wait_until("linear's row", |window, _, _| {
        window.try_find("mcp-config-linear").is_some()
    });
    let (linear, literals) = ui.fake().mcp_server("linear").expect("linear is added");
    assert_eq!(linear["url"], "https://mcp.linear.app/mcp");
    assert_eq!(
        linear["headers_from_secret"],
        serde_json::json!(["Authorization"])
    );
    assert!(literals.is_empty(), "no value in config.toml");
    assert!(ui
        .fake()
        .stored_secret("linear", "Authorization")
        .is_some_and(|key| key == "Bearer lin_api"));
}

/// Add key, on a server a session found waiting for a key, opens Edit…
/// on that key; the value typed is stored for it.
#[test]
fn add_key_stores_the_key_a_server_waits_for() {
    let script = Script {
        mcp: McpStartup::NeedsKey,
        ..Script::default()
    };
    let mut ui = open_with_s1("configured-mcp-key", script);
    ui.wait_for_label("mcp-config-github", "github: Needs a key");
    reveal(&mut ui, "mcp-add-key-github");
    ui.click("mcp-add-key-github");
    ui.wait_until("Edit github", |window, _, _| {
        is_visible(window, "mcp-value-value-0")
    });
    shot_dialog(&mut ui, "Save", "mcp-edit-key");
    // It opens on the missing value. A pasted one can end in a space.
    ui.act(|window, cx| window.input("Bearer gh ", cx));
    ui.act(|window, cx| window.press("enter", cx));
    wait_gone(&mut ui, "mcp-form");
    assert_eq!(
        ui.fake()
            .stored_secret("github", MCP_GITHUB_SECRET)
            .as_deref(),
        Some("Bearer gh")
    );
    let (github, _) = ui.fake().mcp_server("github").expect("github stays");
    assert_eq!(
        github["headers_from_secret"],
        serde_json::json!([MCP_GITHUB_SECRET])
    );
}

/// With no session on screen, a row says how the last session on its
/// machine found the server; one found waiting for a key offers Add key,
/// which opens on the value that session found missing.
#[test]
fn with_no_session_on_screen_rows_say_how_sessions_last_found_them() {
    let script = Script {
        mcp_config: McpConfigSeed::Listed,
        ..Script::default()
    };
    let mut ui = Harness::start("configured-mcp-seen", script);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Tools");
    ui.wait_for_label("mcp-config-docs", "docs: Connected · 6 tools");
    assert_eq!(
        row(&mut ui, "mcp-config-github").as_deref(),
        Some("github: Needs a key")
    );
    ui.shot("mcp");
    reveal(&mut ui, "mcp-config-review/lint");
    ui.shot("footer");
    reveal(&mut ui, "mcp-add-key-github");
    ui.click("mcp-add-key-github");
    ui.wait_until("Edit github", |window, _, _| {
        is_visible(window, "mcp-value-value-0")
    });
    // It opens on the missing value.
    ui.act(|window, cx| window.input("Bearer gh", cx));
    ui.click("mcp-save");
    wait_gone(&mut ui, "mcp-form");
    assert_eq!(
        ui.fake()
            .stored_secret("github", MCP_GITHUB_SECRET)
            .as_deref(),
        Some("Bearer gh")
    );
}

/// Selects all of text box `id` and types `text` over it.
pub(super) fn retype(ui: &mut Harness, id: &'static str, text: &str) {
    ui.click(id);
    ui.act(|window, cx| window.press(key("ctrl-a", "cmd-a"), cx));
    ui.act(|window, cx| window.input(text, cx));
}

/// Waits for the dialog holding element `id` to close, past its fade.
pub(super) fn wait_gone(ui: &mut Harness, id: &'static str) {
    ui.poll(
        WAIT,
        &format!("{id}'s dialog closed"),
        |ui| {
            ui.frame();
            ui.cx.advance_clock(Duration::from_secs(1));
            ui.frame();
            ui.cx
                .update_window(ui.window, |_, window, _| window.try_find(id).is_none())
                .expect("window is open")
        },
        Harness::labels_seen,
    );
}

/// Test connection starts the server as the dialog holds it and says how
/// that went: why one fails to start, then, once its command changes, the
/// old result goes and the new one says what it connected to.
#[test]
fn test_connection_says_how_a_draft_connects_and_why_one_fails() {
    use rho_ui_core::fake_daemon::PROBE_TOOLS;
    let mut ui = open_with_s1("configured-mcp-test", Script::default());
    ui.click("mcp-add");
    ui.wait_until("Add server", |window, _, _| {
        is_visible(window, "mcp-command")
    });
    ui.click("mcp-command");
    ui.act(|window, cx| window.input("/nonexistent/docs-mcp --stdio", cx));
    ui.click("mcp-test");
    ui.wait_until("the failure", |window, _, _| {
        is_visible(window, "mcp-tested")
    });
    assert!(
        ui.label("mcp-tested")
            .is_some_and(|it| it.starts_with("Couldn't start it:")),
        "{:?}",
        ui.label("mcp-tested")
    );
    shot_dialog(&mut ui, "Add server", "mcp-test-failed");

    ui.click("mcp-command");
    ui.act(|window, cx| window.press(key("ctrl-a", "cmd-a"), cx));
    ui.act(|window, cx| window.input("docs-mcp --stdio", cx));
    ui.wait_until("the old result gone", |window, _, _| {
        window.try_find("mcp-tested").is_none()
    });
    ui.click("mcp-test");
    let connected = format!(
        "Connected: in 1.2 s · Fake MCP 1.0 · 2 tools: {}",
        PROBE_TOOLS.join(", ")
    );
    ui.wait_until("the connection", |window, _, _| {
        is_visible(window, "mcp-tested")
    });
    assert_eq!(ui.label("mcp-tested"), Some(connected));
    shot_dialog(&mut ui, "Add server", "mcp-test-connected");
    assert_eq!(ui.fake().probes().len(), 2, "one probe a test");
}

/// A saved server's menu tests it as saved, with its stored secrets: a
/// notification says it is testing, and the server tests once at a time.
#[test]
fn a_server_menu_tests_it_as_saved() {
    use rho_ui_core::fake_daemon::Probed;
    let mut ui = open_with_s1("configured-mcp-test-saved", Script::default());
    ui.wait_for_label("mcp-config-docs", "docs: Connected · 2 tools");
    let notifications = |ui: &mut Harness| {
        ui.frame();
        ui.cx
            .update_window(ui.window, |_, window, cx| window.notifications(cx).len())
            .expect("window is open")
    };
    let before = notifications(&mut ui);
    reveal(&mut ui, "mcp-menu-docs");
    ui.click("mcp-menu-docs");
    click_menu_item(&mut ui, "Edit…");
    ui.wait_until("the saved command", |window, _, _| {
        is_visible(window, "mcp-command")
    });
    ui.click("mcp-cancel");
    wait_gone(&mut ui, "mcp-form");
    let test_docs = |ui: &mut Harness| {
        reveal(ui, "mcp-menu-docs");
        ui.click("mcp-menu-docs");
        click_menu_item(ui, "Test connection");
    };
    ui.fake().hold(Answers::McpProbes);
    test_docs(&mut ui);
    ui.poll(
        WAIT,
        "the test sent",
        |ui| ui.fake().waiting(Answers::McpProbes) == 1,
        Harness::labels_seen,
    );
    assert_eq!(notifications(&mut ui), before + 1, "it says it is testing");
    test_docs(&mut ui);
    ui.shot("mcp-testing");
    ui.fake().release(Answers::McpProbes);
    ui.poll(
        WAIT,
        "the result",
        |ui| ui.fake().probes().len() == 1,
        Harness::labels_seen,
    );
    assert_eq!(
        ui.fake().probes(),
        [Probed {
            identity: Some("docs".to_owned()),
            typed: Vec::new(),
        }],
        "a second click while it tested started nothing"
    );
}
