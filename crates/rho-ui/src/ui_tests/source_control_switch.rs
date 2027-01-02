//! Turning the built-in extensions that connect Git hosts off and on, in
//! Settings → Git and from a pull request.

use rho_ui_core::{ExtensionDefinition, ExtensionEntry, ExtensionOrigin, ExtensionStatus};

use super::{configured::wait_gone, *};

/// Settings → Git on this machine, which lists `forges`.
fn open_page(name: &'static str, forges: Vec<ListedForge>) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    daemon.set_forges(forges);
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open(name, daemon.target(), Some(daemon), Projects::default());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Git");
    wait_visible(&mut ui, "source-control-github.com");
    ui
}

fn wait_visible(ui: &mut Harness, id: &'static str) {
    ui.wait_until(id, |window, _, _| is_visible(window, id));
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
    let github = gh_forge("github.com", ForgeSource::BuiltIn);
    let all = [vec![github.clone()], hosts].concat();
    let mut ui = open_page("source-control-built-in", all.clone());
    ui.fake().set_extensions(vec![gitea()]);
    ui.click("source-control-refresh");
    let menu = "source-control-codeberg.org-menu";
    wait_visible(&mut ui, menu);
    ui.click(menu);
    ui.settle();
    shots(&mut ui, "menu");
    ui.fake().set_forges(vec![github]);
    click_menu_item(&mut ui, "Turn off Gitea and Codeberg");
    let on = "source-control-on-built-in/gitea";
    ui.wait_until("off", |window, _, _| is_usable(window, on));
    assert_eq!(ui.fake().extensions()[0].status, ExtensionStatus::Disabled);
    shots(&mut ui, "off");
    ui.fake().set_forges(all);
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

/// A linked PR on a host whose built-in extension is off turns it on.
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
