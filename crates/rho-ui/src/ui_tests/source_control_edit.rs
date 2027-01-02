//! Settings → Source control's changes to a machine's forges: Add forge…,
//! Edit… and Remove…, down to what its `config.toml` then holds.
//! `forge_draft_tests.rs` in rho-ui-core tests what each field takes.

use rho_ui_core::{
    ConfigTable, ExtensionDefinition, ExtensionEntry, ExtensionOrigin, ExtensionStatus,
};
use serde_json::{json, Value};

use super::{
    configured::{retype, wait_gone},
    *,
};

const HOST: &str = "git.example.com";

/// A phone's window, where Settings shows its list of pages, or the page.
const PHONE: (f32, f32) = (360., 740.);

/// Settings → Source control on this machine, which finds `gh`, lists
/// `forges` beside github.com's and has `entries` in its `config.toml`.
fn open_page(name: &'static str, forges: Vec<ListedForge>, entries: &[(&str, Value)]) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    let octocat = GhAccount::new("github.com", "octocat", true, GhAuth::SignedIn);
    let github = gh_forge("github.com", ForgeSource::BuiltIn).with_accounts(vec![octocat]);
    daemon.set_forges([vec![github], forges].concat());
    for (host, entry) in entries {
        daemon.edit_config_table(ConfigTable::Forges, host, Some(entry.clone()));
    }
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open(name, daemon.target(), Some(daemon), Projects::default());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Git");
    ui.wait_until("the forges", |window, _, _| {
        window.try_find("source-control-github.com").is_some()
    });
    ui
}

/// The entry of `host` in the machine's `config.toml`.
fn entry(ui: &Harness, host: &str) -> Option<Value> {
    ui.fake().config_table_entry(ConfigTable::Forges, host)
}

/// Waits for the row of `host` to say `status`.
fn wait_status(ui: &mut Harness, host: &str, status: &str) {
    let row = SharedString::from(format!("source-control-{host}"));
    ui.wait_until(&format!("{host}: {status}"), |window, _, _| {
        window
            .try_find(row.clone())
            .is_some_and(|row| row.label() == Some(status))
    });
}

/// Picks `item` of the menu `menu`, and waits for the dialog it opens.
fn pick(ui: &mut Harness, menu: &'static str, item: &str, dialog: &'static str) {
    ui.click(menu);
    click_menu_item(ui, item);
    wait_dialog(ui, dialog);
}

/// Waits for the dialog with element `id`, past its fade.
fn wait_dialog(ui: &mut Harness, id: &'static str) {
    ui.wait_until("the dialog", |window, _, _| is_visible(window, id));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
}

fn wait_visible(ui: &mut Harness, id: &'static str) {
    ui.wait_until(id, |window, _, _| is_visible(window, id));
}

/// What field `id` holds.
fn typed(ui: &mut Harness, id: &'static str) -> String {
    ui.cx
        .update_window(ui.window, |_, window, _| {
            window.find(id).value().unwrap_or_default().to_owned()
        })
        .expect("window is open")
}

/// An adapter is written only by a click on the dialog's button, since the
/// machine then runs it: a save that lacks something writes nothing, nor
/// does Enter in a field. The page says it's being checked until the
/// machine has.
#[test]
fn adding_an_adapter_writes_it_on_a_click_alone() {
    let mut ui = open_page("source-control-add", Vec::new(), &[]);
    // GPUI says a field lost the focus only in an active window.
    ui.act(|window, _| window.activate_window());
    ui.click("source-control-add");
    wait_dialog(&mut ui, "forge-form");
    shots(&mut ui, "gh");
    click_label(&mut ui, "Adapter");
    ui.click("forge-save");
    wait_visible(&mut ui, "forge-host-line");
    wait_visible(&mut ui, "forge-command-line");
    // The tab slides over.
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "lacks");

    retype(
        &mut ui,
        "forge-host",
        "https://git.example.com/acme/widgets",
    );
    let command = "/opt/bin/rho-forge-gitea --url 'https://git.example.com/a b'";
    retype(&mut ui, "forge-command", command);
    ui.wait_until("the host alone", |window, _, _| {
        window.find("forge-host").value() == Some(HOST)
    });
    ui.click("forge-variable-add");
    retype(&mut ui, "forge-variable-name-0", "GITEA_TOKEN");
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    assert_eq!(ui.fake().config_table_writes(), 0, "Enter saves nothing");
    shots(&mut ui, "adapter");
    scale_window(&mut ui, 100, PHONE);
    for id in ["forge-command", "forge-variable-remove-0", "forge-save"] {
        let bounds = ui.bounds_of(id);
        assert!(
            bounds.left() >= px(0.) && bounds.right() <= px(PHONE.0),
            "{id} leaves the window: {bounds:?}"
        );
    }
    shots(&mut ui, "adapter-narrow");
    scale_window(&mut ui, 100, (1024., 768.));

    ui.fake().hold(Answers::ForgeLists);
    ui.click("forge-save");
    wait_gone(&mut ui, "forge-form");
    assert_eq!(
        entry(&ui, HOST),
        Some(json!({
            "command": ["/opt/bin/rho-forge-gitea", "--url", "https://git.example.com/a b"],
            "env_from_env": {"GITEA_TOKEN": "GITEA_TOKEN"},
        }))
    );
    wait_status(&mut ui, HOST, "Checking…");
    shots(&mut ui, "checking");
    ui.fake().release(Answers::ForgeLists);
    wait_status(&mut ui, HOST, "rho-forge-gitea 2.99.0");
}

/// An edit that changes the host moves the entry in one write, so the
/// machine is never without it, and keeps a field the form doesn't show.
/// It takes no host that has an entry.
#[test]
fn editing_a_forge_moves_it_whole() {
    let adapter = json!({"command": ["rho-forge-gitea"], "timeout": "30s"});
    let entries = [(HOST, adapter), ("ghe.example.com", json!({"gh": "gh"}))];
    let mut ui = open_page("source-control-edit", Vec::new(), &entries);
    let menu = "source-control-git.example.com-menu";
    pick(&mut ui, menu, "Edit…", "forge-form");
    retype(&mut ui, "forge-host", "ghe.example.com");
    wait_visible(&mut ui, "forge-host-line");
    ui.click("forge-save");
    ui.settle();
    assert_eq!(ui.fake().config_table_writes(), 0, "the host is taken");
    shots(&mut ui, "taken");

    retype(&mut ui, "forge-host", "code.example.com");
    ui.click("forge-save");
    wait_gone(&mut ui, "forge-form");
    assert_eq!(ui.fake().config_table_writes(), 1);
    assert_eq!(entry(&ui, HOST), None);
    assert_eq!(
        entry(&ui, "code.example.com"),
        Some(json!({"command": ["rho-forge-gitea"], "timeout": "30s"}))
    );
    wait_status(&mut ui, "code.example.com", "rho-forge-gitea 2.99.0");

    // Room for its row.
    scale_window(&mut ui, 100, (1024., 1500.));
    // Saved as it was, as after installing its program, it is checked again.
    ui.fake().hold(Answers::ForgeLists);
    let menu = "source-control-code.example.com-menu";
    pick(&mut ui, menu, "Edit…", "forge-form");
    ui.click("forge-save");
    wait_status(&mut ui, "code.example.com", "Checking…");
    ui.fake().release(Answers::ForgeLists);
    wait_status(&mut ui, "code.example.com", "rho-forge-gitea 2.99.0");
}

/// A hand edit tells nobody, so Settings reads `config.toml` again each time
/// it opens, and says why when it can't: nothing on the page would then
/// change a forge.
#[test]
fn opening_settings_reads_a_hand_edit() {
    let entries = [(HOST, json!({"gh": "gh"}))];
    let signed_in = gh_forge("ghe.example.com", ForgeSource::SignedIn);
    let mut ui = open_page("source-control-by-hand", vec![signed_in], &entries);
    // Tall enough to draw every forge.
    scale_window(&mut ui, 100, (1024., 1500.));
    let reopen = |ui: &mut Harness| {
        ui.act(|window, cx| window.press("escape", cx));
        wait_gone(ui, "settings-view");
        open_settings(ui);
        open_settings_page(ui, "Git");
    };
    // Its row says it is being checked, and one more hand edit is noticed
    // while that takes a while.
    ui.fake()
        .edit_config_table(ConfigTable::Forges, HOST, Some(json!({"gh": "/opt/gh"})));
    ui.fake().hold(Answers::ForgeLists);
    reopen(&mut ui);
    wait_status(&mut ui, HOST, "Checking…");
    ui.fake().edit_config_table(ConfigTable::Forges, HOST, None);
    reopen(&mut ui);
    ui.fake().release(Answers::ForgeLists);
    ui.wait_until("the entry gone", |window, _, _| {
        window.try_find("source-control-github.com").is_some()
            && window.try_find("source-control-git.example.com").is_none()
    });

    // While the file doesn't load, rho goes on with the forges it had, and
    // the page says so; once rho tells that it loads, the page follows.
    let odd = json!({"gh": "gh", "command": ["other"]});
    ui.fake()
        .edit_config_table(ConfigTable::Forges, "ghe.example.com", Some(odd));
    ui.fake().set_config_error(Some((
        "forges",
        "a forge has either `gh` or `command`, and not both",
    )));
    wait_status(&mut ui, "ghe.example.com", "Not in use");
    wait_visible(&mut ui, "source-control-config");
    shots(&mut ui, "unloaded");
    ui.fake()
        .set_forges(vec![gh_forge("ghe.example.com", ForgeSource::Config)]);
    ui.fake().set_config_error(None);
    wait_status(&mut ui, "ghe.example.com", "gh 2.99.0");
    wait_gone(&mut ui, "source-control-config");

    ui.fake().break_config_file(
        "TOML parse error at line 12, column 9\n   |\n12 | token = \"abc\n   |         ^\ninvalid basic string",
    );
    reopen(&mut ui);
    wait_visible(&mut ui, "source-control-config");
    shots(&mut ui, "unreadable");
}

/// A save that doesn't land says why and keeps what was typed: one rho
/// refuses, then one of an entry a hand edit changed meanwhile, which it
/// doesn't write over.
#[test]
fn a_refused_save_keeps_what_was_typed() {
    let entries = [(HOST, json!({"command": ["rho-forge-gitea"]}))];
    let mut ui = open_page("source-control-refused", Vec::new(), &entries);
    let menu = "source-control-git.example.com-menu";
    pick(&mut ui, menu, "Edit…", "forge-form");
    let windows = r"'C:\Tools\forge.exe' --fast";
    retype(&mut ui, "forge-command", windows);
    ui.click("forge-save");
    wait_visible(&mut ui, "forge-refused");
    assert_eq!(typed(&mut ui, "forge-command"), windows);
    shots(&mut ui, "refused");

    let by_hand = json!({"command": ["/opt/by-hand"]});
    ui.fake()
        .edit_config_table(ConfigTable::Forges, HOST, Some(by_hand.clone()));
    retype(&mut ui, "forge-command", "rho-forge-gitea --fast");
    ui.act(|window, _| assert!(window.try_find("forge-refused").is_none()));
    ui.click("forge-save");
    wait_visible(&mut ui, "forge-refused");
    assert_eq!(typed(&mut ui, "forge-command"), "rho-forge-gitea --fast");
    assert_eq!(entry(&ui, HOST), Some(by_hand));
    shots(&mut ui, "changed");

    // Nor does a removal take out an entry the page never showed.
    ui.click("forge-cancel");
    wait_gone(&mut ui, "forge-form");
    pick(&mut ui, menu, "Remove…", "confirm-ok");
    let again = json!({"command": ["/opt/by-hand", "--again"]});
    ui.fake()
        .edit_config_table(ConfigTable::Forges, HOST, Some(again.clone()));
    ui.click("confirm-ok");
    wait_gone(&mut ui, "confirm-ok");
    ui.wait_until("why it stays", |window, _, _| {
        window.try_find("notification").is_some()
    });
    assert_eq!(entry(&ui, HOST), Some(again));
}

/// github.com takes a `gh` of the person's own and no adapter, and removing
/// that asks first, then goes back to the one rho finds.
#[test]
fn github_takes_only_another_gh() {
    let mut ui = open_page("source-control-own-gh", Vec::new(), &[]);
    let menu = "source-control-github.com-menu";
    pick(&mut ui, menu, "Use another gh…", "forge-form");
    ui.act(|window, _| assert!(window.try_find("forge-server").is_none()));
    shots(&mut ui, "form");
    retype(&mut ui, "forge-gh", "/opt/gh/bin/gh");
    ui.click("forge-save");
    wait_gone(&mut ui, "forge-form");
    assert_eq!(
        entry(&ui, "github.com"),
        Some(json!({"gh": "/opt/gh/bin/gh"}))
    );

    ui.wait_until("the list after it", |_, cx, app| {
        !app.forges().read(cx).is_listing(&MachineId::local())
    });
    pick(&mut ui, menu, "Remove…", "confirm-ok");
    assert!(entry(&ui, "github.com").is_some(), "it asks first");
    shots(&mut ui, "remove");
    ui.click("confirm-ok");
    ui.wait_for_daemon("the entry gone", |fake| {
        fake.config_table_entry(ConfigTable::Forges, "github.com")
            .is_none()
    });
}

/// Each row offers what its forge can take: one `gh` is only signed in to
/// is added with its host filled in, and an entry the form can't show,
/// which a save would lose, can only be removed.
#[test]
fn a_row_offers_what_its_forge_takes() {
    let why = "It did not answer within 60 s.".to_owned();
    let broken = ListedForge::new(
        "gitlab.com",
        "GitLab",
        ForgeKind::Adapter {
            program: HostPath::new("/home/me/bin/rho-forge-gitlab"),
        },
        ForgeSource::Config,
        ForgeState::Broken { why },
    );
    let account = GhAccount::new("ghe.example.com", "octocat", true, GhAuth::SignedIn);
    let signed_in = gh_forge("ghe.example.com", ForgeSource::SignedIn).with_accounts(vec![account]);
    let entries = [
        (
            "gitlab.com",
            json!({"command": ["/home/me/bin/rho-forge-gitlab"]}),
        ),
        (HOST, json!({"command": ["/nonexistent/rho-forge-gitea"]})),
        ("odd.example.com", json!({"gh": "gh", "command": ["other"]})),
    ];
    let codeberg = ListedForge::new(
        "codeberg.org",
        "Forgejo",
        ForgeKind::Adapter {
            program: HostPath::new("tea"),
        },
        ForgeSource::BuiltIn,
        ForgeState::Missing,
    );
    let rows = vec![signed_in, broken, codeberg];
    let mut ui = open_page("source-control-rows", rows, &entries);
    // Tall enough to draw every forge.
    scale_window(&mut ui, 100, (1024., 1500.));
    wait_status(&mut ui, "codeberg.org", "tea");
    ui.act(|window, _| {
        assert!(window
            .try_find("source-control-codeberg.org-menu")
            .is_none());
    });
    wait_status(&mut ui, "gitlab.com", "Not working");
    wait_status(&mut ui, HOST, "Not found");
    wait_status(&mut ui, "odd.example.com", "Not in use");
    shots(&mut ui, "page");
    scale_window(&mut ui, 100, (PHONE.0, 1500.));
    ui.act(|window, _| {
        for id in [
            "source-control-add",
            "source-control-ghe.example.com-add",
            "source-control-gitlab.com-menu",
        ] {
            assert!(
                narrow_window::is_in_settings(window, id),
                "{id} leaves the dialog"
            );
        }
    });
    shots(&mut ui, "page-narrow");
    scale_window(&mut ui, 100, (1024., 1500.));

    ui.click("source-control-odd.example.com-menu");
    ui.wait_until("its menu", |window, _, _| {
        window.try_find_by_label("Remove…").is_some()
    });
    ui.act(|window, _| assert!(window.try_find_by_label("Edit…").is_none()));
    ui.act(|window, cx| window.press("escape", cx));

    ui.click("source-control-ghe.example.com-add");
    wait_dialog(&mut ui, "forge-form");
    assert_eq!(typed(&mut ui, "forge-host"), "ghe.example.com");
    ui.click("forge-save");
    wait_gone(&mut ui, "forge-form");
    assert_eq!(entry(&ui, "ghe.example.com"), Some(json!({"gh": "gh"})));
}

/// A linked PR on a host nothing serves opens Add forge… with that host.
/// The host is the link's, so it saves nothing by itself. In a narrow
/// window too it opens over the page, not over the list of pages.
#[test]
fn a_pr_no_forge_serves_opens_add_forge_on_its_host() {
    let host = "ghe.example.com";
    let (mut ui, key) = open_pr_surface("source-control-from-pr", None);
    ui.fake().edit_pull_requests(&key.id, |set| {
        let mut link = linked_pr(host, 7, "Tools", PullRequestLinkOrigin::User);
        link.summary = None;
        link.trouble = Some(PullRequestTrouble::NoForge {
            host: host.to_owned(),
        });
        set.linked.push(link);
    });
    ui.click("pr-back");
    ui.click("pr-ghe.example.com/acme/widgets#7");
    wait_visible(&mut ui, "pull-request-add-forge");
    shots(&mut ui, "pr");
    ui.click("pull-request-add-forge");
    wait_dialog(&mut ui, "forge-form");
    assert_eq!(typed(&mut ui, "forge-host"), host);
    assert!(
        ui.label("forge-warning").is_some(),
        "gh would send its token"
    );
    shots(&mut ui, "dialog");
    assert_eq!(ui.fake().config_table_writes(), 0);
    ui.click("forge-cancel");
    wait_gone(&mut ui, "forge-form");
    wait_visible(&mut ui, "source-control-add");

    ui.act(|window, cx| window.press("escape", cx));
    wait_gone(&mut ui, "settings-view");
    scale_window(&mut ui, 100, PHONE);
    ui.toggle_panel_key();
    ui.click("pull-request-add-forge");
    wait_dialog(&mut ui, "forge-form");
    shots(&mut ui, "dialog-narrow");
    ui.click("forge-cancel");
    wait_gone(&mut ui, "forge-form");
    wait_visible(&mut ui, "source-control-add");
}

/// The built-in extension for Codeberg and Gitea, as rho lists it.
fn gitea() -> ExtensionEntry {
    let mut gitea = ExtensionEntry::new(
        "built-in/gitea".into(),
        "Gitea and Codeberg".into(),
        ExtensionOrigin::BuiltIn,
        ExtensionStatus::Enabled,
    );
    gitea.revision = Some("shipped".into());
    let mut definition = ExtensionDefinition::new(
        "Gitea and Codeberg".into(),
        "Show pull requests from codeberg.org and gitea.com".into(),
        "0.1.0".into(),
        "experimental-1".into(),
        vec!["tea".into()],
        vec![],
    );
    definition.git_hosts = vec!["codeberg.org".into(), "gitea.com".into()];
    gitea.definition = Some(definition);
    gitea
}

/// A built-in extension is turned off where its hosts are listed, keeps a row
/// that turns it on again, and doesn't show among the person's own.
#[test]
fn a_built_in_host_is_turned_off_and_on_in_its_row() {
    let tea = |host: &str, label: &str| {
        let program = ForgeKind::Adapter {
            program: HostPath::new("/usr/bin/tea"),
        };
        let ready = ForgeState::Ready {
            version: Some("0.14.1".to_owned()),
        };
        ListedForge::new(host, label, program, ForgeSource::BuiltIn, ready)
    };
    let hosts = vec![tea("codeberg.org", "Codeberg"), tea("gitea.com", "Gitea")];
    let mut ui = open_page("source-control-built-in", hosts.clone(), &[]);
    ui.fake().set_extensions(vec![gitea()]);
    ui.click("source-control-refresh");
    let menu = "source-control-codeberg.org-menu";
    wait_visible(&mut ui, menu);
    ui.click(menu);
    ui.settle();
    shots(&mut ui, "menu");
    let github = gh_forge("github.com", ForgeSource::BuiltIn);
    ui.fake().set_forges(vec![github.clone()]);
    click_menu_item(&mut ui, "Turn off Gitea and Codeberg");
    let on = "source-control-on-built-in/gitea";
    ui.wait_until("off", |window, _, _| is_usable(window, on));
    assert_eq!(ui.fake().extensions()[0].status, ExtensionStatus::Disabled);
    shots(&mut ui, "off");
    ui.fake().set_forges([vec![github], hosts].concat());
    ui.click(on);
    wait_visible(&mut ui, menu);
    wait_gone(&mut ui, on);
    assert_eq!(ui.fake().extensions()[0].status, ExtensionStatus::Enabled);

    open_settings_page(&mut ui, "Extensions");
    wait_visible(&mut ui, "extension-add");
    ui.act(|window, _| {
        assert!(window.try_find("extension-toggle-built-in/gitea").is_none());
    });
}

/// A linked PR on a host whose built-in extension is off turns it on, rather
/// than asking for a forge of one's own.
#[test]
fn a_pr_on_a_turned_off_host_turns_it_on() {
    let host = "codeberg.org";
    let (mut ui, key) = open_pr_surface("source-control-off-from-pr", None);
    let mut off = gitea();
    off.status = ExtensionStatus::Disabled;
    ui.fake().set_extensions(vec![off]);
    ui.fake().edit_pull_requests(&key.id, |set| {
        let mut link = linked_pr(host, 7, "Tools", PullRequestLinkOrigin::User);
        link.summary = None;
        link.trouble = Some(PullRequestTrouble::NoForge {
            host: host.to_owned(),
        });
        set.linked.push(link);
    });
    ui.cx.update(|cx| {
        let forges = ui.app.read(cx).pull_requests().read(cx).forges().clone();
        forges.update(cx, |forges, cx| forges.list_again(&key.machine, cx));
    });
    ui.click("pr-back");
    ui.click("pr-codeberg.org/acme/widgets#7");
    wait_visible(&mut ui, "pull-request-turn-on");
    shots(&mut ui, "pr");
    ui.click("pull-request-turn-on");
    ui.wait_for_daemon("the extension on", |fake| {
        fake.extensions()[0].status == ExtensionStatus::Enabled
    });
}
