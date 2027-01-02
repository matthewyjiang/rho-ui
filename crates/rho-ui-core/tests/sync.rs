//! Settings sync against two scripted fake daemons, a source and a target:
//! what a plan writes over rho-protocol, and in what order.

use rho_ui_core::{
    agent_settings::{no_cap, SettingKey, SettingValue},
    fake_daemon::{
        AgentCap, Answers, Compaction, FakeDaemon, GlobalFiles, OtherWriter, Script,
        StoredSecretCopies, KEY_AUTH, LOGIN_AUTH, SAVED_KEY,
    },
    sync::{
        self, Action, Diff, GroupKind, Journal, LeftBecause, Machines, Offer, Pass, RevertReview,
        RowKey, RowState, Side, Snapshot, Written,
    },
    ConfigTable, Daemon, DaemonEvents, McpSecretKind, PluginInstallSource, SyncId,
};
use serde_json::json;
use smol::block_on;
use std::{collections::BTreeSet, future::Future};
use support::{poll_until, within, WAIT};

mod support;

async fn connect(fake: &FakeDaemon) -> (Daemon, DaemonEvents) {
    Daemon::connect(fake.target())
        .await
        .expect("the fake daemon answers the handshake")
}

async fn read(label: &str, daemon: &Daemon) -> Side {
    sync::read(label.to_owned(), daemon)
        .await
        .expect("the fake reads")
}

/// What syncing `source` to `target` would change, their secrets compared.
async fn diffed(source: &Daemon, target: &Daemon) -> Diff {
    sync::differences(("laptop", source), ("box", target))
        .await
        .expect("both fakes read")
}

/// A sync from `source` to `target`, the machine "box".
fn machines<'a>(source: &'a Daemon, target: &'a Daemon) -> Machines<'a> {
    Machines {
        source: Some(source),
        target,
        label: "box",
    }
}

/// A revert on `target`, the machine "box", which needs no source.
fn reverting(target: &Daemon) -> Machines<'_> {
    Machines {
        source: None,
        target,
        label: "box",
    }
}

fn sync_id() -> SyncId {
    SyncId::new("sync-1")
}

fn text(value: &str) -> SettingValue {
    SettingValue::Text(value.to_owned())
}

/// A store changed since the read stops the sync there: the stores before
/// it stay written, and nothing after it is, plugins included. Once read
/// again, a store the target refuses for what it holds fails its own rows,
/// and the later stores and the plugins still land.
#[test]
fn a_stale_store_stops_the_sync_and_a_refused_one_fails_alone() {
    let laptop = FakeDaemon::start(Script::default());
    let target = FakeDaemon::start(Script::default());
    let target_hooks = target.hooks_file();
    let profile = json!({"base_url": "https://acme.test/v1"});
    laptop.edit_config_table(ConfigTable::Providers, "acme", Some(profile.clone()));
    laptop.edit_agent_setting("behavior.permission_mode", text("plan"));
    laptop.edit_hooks_file(Some(MISSING_PROGRAM_HOOKS));
    laptop.install_plugin(PluginInstallSource::Git {
        url: "https://github.com/acme/kit/tree/release%2F2/plugins/lint".to_owned(),
    });
    let has_lint = || {
        target
            .plugins(None)
            .iter()
            .any(|plugin| plugin.name == "lint")
    };
    let ids = |items: Vec<&sync::Planned>| -> Vec<String> {
        items
            .into_iter()
            .map(|item| item.key().id.clone())
            .collect()
    };
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;

        // A hand edit of the target's settings after the read.
        let diff = diffed(&from, &to).await;
        target.edit_agent_setting("general.auto_compact", SettingValue::Bool(false));
        let plan = diff.plan(&diff.initially_checked());
        let written = sync::apply(machines(&from, &to), plan, &sync_id()).await;
        assert!(written.stale);
        assert_eq!(ids(written.landed.iter().collect()), ["acme"]);
        assert_eq!(
            target.config_table_entry(ConfigTable::Providers, "acme"),
            Some(profile)
        );
        assert_eq!(
            target.agent_setting("behavior.permission_mode"),
            Some(text("auto"))
        );
        assert!(!has_lint(), "nothing past a stale store is written");
        target.edit_agent_setting("general.auto_compact", SettingValue::Bool(true));

        let diff = diffed(&from, &to).await;
        let plan = diff.plan(&diff.initially_checked());
        let written = sync::apply(machines(&from, &to), plan, &sync_id()).await;
        assert!(!written.stale);
        assert_eq!(
            ids(written.whole().collect()),
            ["behavior.permission_mode", "lint"]
        );
        let failed: Vec<&RowKey> = written.failed.iter().map(|f| f.item.key()).collect();
        assert_eq!(
            failed.iter().map(|key| key.id.as_str()).collect::<Vec<_>>(),
            ["file"]
        );
        assert_eq!(
            target.hooks_file(),
            target_hooks,
            "the refused file isn't written"
        );
        assert_eq!(
            target.agent_setting("behavior.permission_mode"),
            Some(text("plan"))
        );
        assert!(has_lint());
    });
}

/// A cap turned off isn't copied to an older rho, which would then open no
/// session; a rho that says it takes no cap gets it.
#[test]
fn a_cap_syncs_only_to_a_rho_that_takes_it() {
    const CAP: &str = "behavior.agent_concurrency";
    let cases = [
        (AgentCap::Unlimited, true, no_cap()),
        (AgentCap::Numbers, false, SettingValue::Integer(10)),
    ];
    for (agent_cap, copies, kept) in cases {
        let laptop = FakeDaemon::start(Script::default());
        let target = FakeDaemon::start(Script {
            agent_cap,
            ..Script::default()
        });
        laptop.edit_agent_setting(CAP, no_cap());
        block_on(async {
            let (from, _from_events) = connect(&laptop).await;
            let (to, _to_events) = connect(&target).await;
            let diff = diffed(&from, &to).await;
            let row = diff.rows().next().expect("the cap differs");
            assert_eq!(row.is_copyable(), copies, "{agent_cap:?}");
            sync_all(&from, &to, &sync_id()).await;
        });
        assert_eq!(target.agent_setting(CAP), Some(kept), "{agent_cap:?}");
    }
}

const THRESHOLD: &str = "compaction.compact_threshold_percent";
const TARGET: &str = "compaction.compact_target_percent";

/// A rho that chooses the compaction percentages no one sets.
fn automatic_compaction() -> FakeDaemon {
    FakeDaemon::start(Script {
        compaction: Compaction::Automatic,
        ..Script::default()
    })
}

/// A number Rho worked out from another setting isn't copied: the target's
/// file would then hold one that nobody chose.
#[test]
fn a_number_rho_worked_out_stays_out_of_the_targets_file() {
    let (laptop, target) = (automatic_compaction(), automatic_compaction());
    laptop.edit_agent_setting(THRESHOLD, SettingValue::Integer(40));
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let diff = diffed(&from, &to).await;
        let rows: Vec<&str> = diff.rows().map(|row| row.key.id.as_str()).collect();
        assert_eq!(rows, [THRESHOLD]);
        sync_all(&from, &to, &sync_id()).await;
        let settings = to.agent_settings().await.expect("the fake reads");
        let is_set = [THRESHOLD, TARGET].map(|key| settings.is_set(&SettingKey::new(key)));
        assert_eq!(is_set, [true, false]);
    });
}

/// One percentage copied alone has Rho work out a number for it, which isn't
/// an edit that holds Revert back.
#[test]
fn revert_takes_a_number_rho_worked_out_for_no_edit() {
    let (laptop, target) = (automatic_compaction(), automatic_compaction());
    target.edit_agent_setting(THRESHOLD, SettingValue::Integer(40));
    target.edit_agent_setting(TARGET, SettingValue::Integer(6));
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let diff = diffed(&from, &to).await;
        let mut rows = diff.initially_checked();
        rows.retain(|key| key.id == THRESHOLD);
        let written = sync::apply(machines(&from, &to), diff.plan(&rows), &sync_id()).await;
        assert_eq!(
            target.agent_setting(THRESHOLD),
            Some(SettingValue::Integer(85))
        );

        let snapshot =
            Snapshot::after(None, Pass::Sync, &written, &sync_id(), 0).expect("the sync landed");
        let review = sync::review_revert(&snapshot, &read("box", &to).await, &Journal::none());
        sync::apply(reverting(&to), review.plan(&BTreeSet::new()), &sync_id()).await;
        assert_eq!(
            target.agent_setting(THRESHOLD),
            Some(SettingValue::Integer(40))
        );
    });
}

/// A retried row overwrites what the target holds when it is retried, not
/// what it held at the sync, so Revert puts back the target's own edit made
/// in between.
#[test]
fn revert_after_a_retry_restores_what_the_retry_overwrote() {
    let laptop = FakeDaemon::start(Script::default());
    let target = FakeDaemon::start(Script::default());
    let synced = MISSING_PROGRAM_HOOKS;
    laptop.edit_hooks_file(Some(synced));
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let diff = diffed(&from, &to).await;
        let plan = diff.plan(&diff.initially_checked());
        let written = sync::apply(machines(&from, &to), plan, &sync_id()).await;
        let [failure] = written.failed.as_slice() else {
            panic!("the hooks file fails: its program is missing on box");
        };
        // It landed nothing, so the retry is a sync of its own.
        assert!(!written.wrote());

        target.edit_hooks_file(Some("version = 1\n# mine\n"));
        target.add_hook_programs();
        let retried = sync::retry(machines(&from, &to), failure, &sync_id()).await;
        assert_eq!(retried.failed, Vec::<sync::Failure>::new());
        assert_eq!(target.hooks_file().as_deref(), Some(synced));

        let snapshot =
            Snapshot::after(None, Pass::Sync, &retried, &sync_id(), 0).expect("the retry landed");
        let review = sync::review_revert(&snapshot, &read("box", &to).await, &Journal::none());
        let plan = review.plan(&BTreeSet::new());
        let reverted = sync::apply(reverting(&to), plan, &sync_id()).await;
        assert!(reverted.failed.is_empty() && !reverted.stale);
        assert_eq!(
            target.hooks_file().as_deref(),
            Some("version = 1\n# mine\n")
        );
    });
}

/// An API key and an MCP server's secrets cross sealed: a secret the target
/// already holds the same is kept, the rest come from the source. Revert
/// puts back, through the target's journal, what the sync replaced, and
/// holds back a key the target changed since.
#[test]
fn secrets_sync_sealed_and_revert_through_the_journal() {
    let laptop = FakeDaemon::start(Script::default());
    let target = FakeDaemon::start(Script::default());
    laptop.set_api_key(KEY_AUTH, Some("laptop-key"));
    let docs = json!({"transport": "stdio", "command": "docs-mcp"});
    let env = |key| {
        [
            (McpSecretKind::Env, "TOKEN", "same"),
            (McpSecretKind::Env, "KEY", key),
        ]
    };
    laptop.edit_mcp_server("docs", Some((docs.clone(), &env("laptop"))));
    target.edit_mcp_server("docs", Some((docs, &env("box"))));
    let secrets = |fake: &FakeDaemon| {
        let (_, secrets) = fake.mcp_server("docs").expect("docs is configured");
        secrets
            .into_iter()
            .map(|(_, name, value)| (name, value))
            .collect::<Vec<_>>()
    };
    let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let diff = diffed(&from, &to).await;
        let plan = diff.plan(&diff.initially_checked());
        let written = sync::apply(machines(&from, &to), plan, &sync_id()).await;
        assert!(written.failed.is_empty() && !written.stale, "{written:?}");
        assert_eq!(target.api_key(KEY_AUTH).as_deref(), Some("laptop-key"));
        assert_eq!(
            secrets(&target),
            [pair("TOKEN", "same"), pair("KEY", "laptop")]
        );

        // The target saves its own key again since.
        target.set_api_key(KEY_AUTH, Some("box-again"));
        let snapshot =
            Snapshot::after(None, Pass::Sync, &written, &sync_id(), 0).expect("it wrote");
        let journal = sync::journal(&to, "box", &snapshot).await;
        let review = sync::review_revert(&snapshot, &read("box", &to).await, &journal);
        let changed: Vec<&str> = review.changed().map(|row| row.key.id.as_str()).collect();
        assert_eq!(changed, [KEY_AUTH]);
        let plan = review.plan(&BTreeSet::new());
        let reverted = sync::apply(reverting(&to), plan, &sync_id()).await;
        assert!(
            reverted.failed.is_empty() && !reverted.stale,
            "{reverted:?}"
        );
        assert_eq!(
            secrets(&target),
            [pair("TOKEN", "same"), pair("KEY", "box")]
        );
        assert_eq!(target.api_key(KEY_AUTH).as_deref(), Some("box-again"));
    });
}

/// An MCP server `docs` that runs `command` and reads `names` from its
/// daemon's credential store.
fn docs(command: &str, names: &[&str]) -> serde_json::Value {
    json!({"transport": "stdio", "command": command, "env_from_secret": names})
}

/// Syncs every row that differs, those that start unchecked too.
async fn sync_all(source: &Daemon, target: &Daemon, sync: &SyncId) -> Written {
    let diff = diffed(source, target).await;
    let all: BTreeSet<RowKey> = diff.rows().map(|row| row.key.clone()).collect();
    sync::apply(machines(source, target), diff.plan(&all), sync).await
}

/// What reverting `snapshot` on `target` finds.
async fn reviewed(snapshot: &Snapshot, target: &Daemon) -> RevertReview {
    let journal = sync::journal(target, "box", snapshot).await;
    sync::review_revert(snapshot, &read("box", target).await, &journal)
}

/// The secrets an MCP server reads from the credential store come with it,
/// though the source's servers change as they are read, and a value
/// alone that differs syncs too. Revert puts the server and its secrets
/// back as one, and holds both back once one of the secrets changed.
#[test]
fn stored_secrets_come_and_go_with_their_server() {
    let laptop = FakeDaemon::start(Script::default());
    let target = FakeDaemon::start(Script::default());
    laptop.edit_mcp_server("docs", Some((docs("new-docs", &["KEY", "TOKEN"]), &[])));
    laptop.store_secret("docs", "KEY", Some("laptop-key"));
    laptop.store_secret("docs", "TOKEN", Some("laptop-token"));
    let old = docs("old-docs", &["TOKEN"]);
    target.edit_mcp_server("docs", Some((old.clone(), &[])));
    target.store_secret("docs", "TOKEN", Some("box-token"));
    let stored = || ["KEY", "TOKEN"].map(|name| target.stored_secret("docs", name));
    let pair = |key: &str, token: &str| [Some(key.to_owned()), Some(token.to_owned())];
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        laptop.stale_next_stored_export();
        let diff = diffed(&from, &to).await;
        let plan = diff.plan(&diff.initially_checked());
        let written = sync::apply(machines(&from, &to), plan, &sync_id()).await;
        assert!(written.failed.is_empty(), "{written:?}");
        assert_eq!(stored(), pair("laptop-key", "laptop-token"));
        assert!(diffed(&from, &to).await.is_empty(), "they hold the same");
        let snapshot = Snapshot::after(None, Pass::Sync, &written, &sync_id(), 0);

        // The same entry, another value: more of the sync.
        laptop.store_secret("docs", "TOKEN", Some("rotated"));
        let written = sync_all(&from, &to, &sync_id()).await;
        assert_eq!(stored(), pair("laptop-key", "rotated"));
        let snapshot =
            Snapshot::after(snapshot, Pass::More, &written, &sync_id(), 1).expect("it wrote");

        target.store_secret("docs", "KEY", Some("box-key"));
        let review = reviewed(&snapshot, &to).await;
        assert_eq!(review.changed().count(), 1, "one secret changed since");
        assert!(review.plan(&BTreeSet::new()).is_empty());
        target.store_secret("docs", "KEY", Some("laptop-key"));

        let review = reviewed(&snapshot, &to).await;
        let plan = review.plan(&BTreeSet::new());
        let reverted = sync::apply(reverting(&to), plan, &sync_id()).await;
        assert!(reverted.failed.is_empty(), "{reverted:?}");
        assert_eq!(target.mcp_server("docs"), Some((old, Vec::new())));
        assert_eq!(stored(), [None, Some("box-token".to_owned())]);
    });
}

/// A server whose stored secret can't come says whose fault it is, and
/// where a value the target has already goes from then on. Syncing it takes
/// the user's own check when that is somewhere else than before, and leaves
/// the target's value alone.
#[test]
fn a_server_copied_without_its_secret_says_so() {
    struct Case {
        name: &'static str,
        source: StoredSecretCopies,
        target: StoredSecretCopies,
        value: Option<&'static str>,
        /// The command the target's docs runs, if it has one.
        there: Option<&'static str>,
        because: LeftBecause,
        goes_to: Option<&'static str>,
        state: RowState,
    }
    use StoredSecretCopies::{Refused, Served};
    let laptop_old = || LeftBecause::TooOld(vec!["laptop".to_owned()]);
    let box_old = || LeftBecause::TooOld(vec!["box".to_owned()]);
    let cases = [
        Case {
            name: "the source is too old",
            source: Refused,
            target: Served,
            value: Some("laptop-token"),
            there: None,
            because: laptop_old(),
            goes_to: Some("docs-mcp"),
            state: RowState::Checked,
        },
        Case {
            name: "the target is too old, and its docs ran something else",
            source: Served,
            target: Refused,
            value: Some("laptop-token"),
            there: Some("old-docs"),
            because: box_old(),
            goes_to: Some("docs-mcp"),
            state: RowState::Unchecked,
        },
        Case {
            name: "the source has no value, and docs ran something else",
            source: Served,
            target: Served,
            value: None,
            there: Some("old-docs"),
            because: LeftBecause::NoValue("laptop".to_owned()),
            goes_to: Some("docs-mcp"),
            state: RowState::Unchecked,
        },
        Case {
            name: "the source has no value, and docs runs the same",
            source: Served,
            target: Served,
            value: None,
            there: Some("docs-mcp"),
            because: LeftBecause::NoValue("laptop".to_owned()),
            goes_to: None,
            state: RowState::Checked,
        },
    ];
    for case in cases {
        let name = case.name;
        let start = |copies| {
            FakeDaemon::start(Script {
                stored_secret_copies: copies,
                ..Script::default()
            })
        };
        let (laptop, target) = (start(case.source), start(case.target));
        let mut ours = docs("docs-mcp", &["TOKEN"]);
        ours["log_level"] = json!("debug");
        laptop.edit_mcp_server("docs", Some((ours.clone(), &[])));
        laptop.store_secret("docs", "TOKEN", case.value);
        if let Some(command) = case.there {
            target.edit_mcp_server("docs", Some((docs(command, &["TOKEN"]), &[])));
        }
        target.store_secret("docs", "TOKEN", Some("box-token"));
        block_on(async {
            let (from, _from_events) = connect(&laptop).await;
            let (to, _to_events) = connect(&target).await;
            let diff = diffed(&from, &to).await;
            let row = diff.rows().next().expect("docs differs");
            let left = row.left_secrets().expect("TOKEN doesn't come");
            assert_eq!(left.names, ["TOKEN"], "{name}");
            assert_eq!(left.because, case.because, "{name}");
            assert_eq!(left.goes_to.as_deref(), case.goes_to, "{name}");
            assert_eq!(row.state(), case.state, "{name}");
            let left = left.clone();

            let written = sync_all(&from, &to, &sync_id()).await;
            let landed: Vec<_> = written.whole().map(sync::Planned::left_secrets).collect();
            assert_eq!(landed, [Some(&left)], "{name}: {written:?}");
            assert_eq!(target.mcp_server("docs"), Some((ours, Vec::new())));
            let kept = target.stored_secret("docs", "TOKEN");
            assert_eq!(kept.as_deref(), Some("box-token"), "{name}");
        });
    }
}

/// A server that changed on the source since it was read isn't copied, even
/// where only an inline value did, which its entry doesn't show: its stored
/// secret may be meant for elsewhere by now.
#[test]
fn a_secret_never_leaves_for_a_server_that_changed_since() {
    let laptop = FakeDaemon::start(Script::default());
    let target = FakeDaemon::start(Script::default());
    let env = |url| [(McpSecretKind::Env, "DOCS_URL", url)];
    let entry = docs("docs-mcp", &["TOKEN"]);
    laptop.edit_mcp_server("docs", Some((entry.clone(), &env("a"))));
    laptop.store_secret("docs", "TOKEN", Some("token-for-a"));
    target.edit_mcp_server("docs", Some((entry.clone(), &env("a"))));
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let diff = diffed(&from, &to).await;
        laptop.edit_mcp_server("docs", Some((entry, &env("b"))));
        laptop.store_secret("docs", "TOKEN", Some("token-for-b"));
        let plan = diff.plan(&diff.initially_checked());
        let written = sync::apply(machines(&from, &to), plan, &sync_id()).await;
        assert_eq!(written.failed.len(), 1);
        assert!(!written.wrote() && !written.stale, "{written:?}");
        assert_eq!(target.stored_secret("docs", "TOKEN"), None);
    });
}

/// A write that failed and couldn't put back the secret it replaced leaves
/// the only copy in the target's journal. Until the server lands or is
/// reverted, a sync of other rows and a revert that leaves it out are of
/// that sync still, so Revert finds the secret.
#[test]
fn a_secret_only_the_journal_holds_outlives_later_syncs() {
    let laptop = FakeDaemon::start(Script::default());
    let target = FakeDaemon::start(Script::default());
    laptop.edit_mcp_server("docs", Some((docs("new-docs", &["TOKEN"]), &[])));
    laptop.store_secret("docs", "TOKEN", Some("laptop-token"));
    laptop.edit_agent_setting("behavior.permission_mode", text("plan"));
    let old = docs("old-docs", &["TOKEN"]);
    target.edit_mcp_server("docs", Some((old.clone(), &[])));
    target.store_secret("docs", "TOKEN", Some("box-token"));
    let token = || target.stored_secret("docs", "TOKEN");
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let diff = diffed(&from, &to).await;
        let (servers, others): (BTreeSet<_>, BTreeSet<_>) = diff
            .rows()
            .map(|row| row.key.clone())
            .partition(|key: &RowKey| key.id == "docs");
        target.strand_next_mcp_set();
        let plan = diff.plan(&servers);
        let before = Snapshot::before(None, Pass::Sync, plan.items(), &sync_id(), 0);
        assert!(
            before.is_some_and(|it| it.is_unfinished()),
            "if rho-ui stops as it writes"
        );
        let stranded = sync::apply(machines(&from, &to), plan, &sync_id()).await;
        assert_eq!(token(), None);
        let snapshot =
            Snapshot::after(None, Pass::Sync, &stranded, &sync_id(), 0).expect("half written");
        assert!(snapshot.is_unfinished());

        let plan = diffed(&from, &to).await.plan(&others);
        let written = sync::apply(machines(&from, &to), plan, &sync_id()).await;
        let snapshot =
            Snapshot::after(Some(snapshot), Pass::More, &written, &sync_id(), 1).expect("both");
        assert!(snapshot.is_unfinished(), "docs is half written still");

        let review = reviewed(&snapshot, &to).await;
        let plan = review.plan(&BTreeSet::new());
        let reverted = sync::apply(reverting(&to), plan, &sync_id()).await;
        let snapshot = Snapshot::after(Some(snapshot), Pass::Revert, &reverted, &sync_id(), 2)
            .expect("docs is left");
        assert!(snapshot.is_unfinished(), "docs was left out");

        let retried = sync::retry(machines(&from, &to), &stranded.failed[0], &sync_id()).await;
        assert!(retried.failed.is_empty(), "{retried:?}");
        assert_eq!(token().as_deref(), Some("laptop-token"));
        let snapshot =
            Snapshot::after(Some(snapshot), Pass::Retry, &retried, &sync_id(), 3).expect("landed");
        assert!(!snapshot.is_unfinished());

        let plan = reviewed(&snapshot, &to).await.plan(&BTreeSet::new());
        let reverted = sync::apply(reverting(&to), plan, &sync_id()).await;
        assert!(reverted.failed.is_empty(), "{reverted:?}");
        assert_eq!(target.mcp_server("docs"), Some((old, Vec::new())));
        assert_eq!(token().as_deref(), Some("box-token"));
    });
}

/// A sign-in the sync can't copy says so: a key an environment variable
/// holds has no saved value to send, and a login offers to sign the target
/// in instead.
#[test]
fn sign_ins_the_sync_cant_copy_say_why() {
    let laptop = FakeDaemon::start(Script::default());
    let target = FakeDaemon::start(Script::default());
    laptop.key_from_env(KEY_AUTH);
    laptop.sign_in_login();
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let diff = diffed(&from, &to).await;
        let rows: Vec<(&str, bool, Option<&Offer>)> = diff
            .rows()
            .map(|row| {
                let cant = matches!(row.state(), RowState::CantCopy(_));
                (row.key.id.as_str(), cant, row.offer.as_ref())
            })
            .collect();
        let sign_in = Offer::SignIn {
            auth: LOGIN_AUTH.to_owned(),
        };
        assert_eq!(
            rows,
            [(KEY_AUTH, true, None), (LOGIN_AUTH, true, Some(&sign_in))]
        );
        assert_eq!(target.api_key(KEY_AUTH).as_deref(), Some(SAVED_KEY));
    });
}

/// A machine with the global files `files`, by name: `AGENTS.md` for its
/// instructions, and the rest templates.
fn with_prompts(files: &[(&str, &[u8])]) -> FakeDaemon {
    let fake = FakeDaemon::start(Script {
        global_files: GlobalFiles::Empty,
        ..Script::default()
    });
    for (file, bytes) in files {
        edit(&fake, file, Some(bytes));
    }
    fake
}

/// Writes `fake`'s global file `file` by hand, or deletes it.
fn edit(fake: &FakeDaemon, file: &str, bytes: Option<&[u8]>) {
    if file == "AGENTS.md" {
        fake.edit_instructions_file(bytes);
    } else {
        fake.edit_prompt_file(file, bytes);
    }
}

/// `fake`'s global files, by name, as [`with_prompts`] takes them.
fn prompts(fake: &FakeDaemon) -> Vec<(String, String)> {
    let mut files: Vec<(String, Vec<u8>)> = fake.prompt_files().into_iter().collect();
    files.extend(
        fake.instructions_file()
            .map(|bytes| ("AGENTS.md".to_owned(), bytes)),
    );
    files.sort();
    files
        .into_iter()
        .map(|(file, bytes)| (file, String::from_utf8_lossy(&bytes).into_owned()))
        .collect()
}

/// `files` as [`prompts`] gives them.
fn held(files: &[(&str, &str)]) -> Vec<(String, String)> {
    files
        .iter()
        .map(|(file, text)| ((*file).to_owned(), (*text).to_owned()))
        .collect()
}

/// The row of the prompts group with id `id`.
fn prompt_key(id: &str) -> RowKey {
    RowKey {
        kind: GroupKind::Prompts,
        id: id.to_owned(),
    }
}

/// The prompts rows of `diff`: each one's id, what syncing it does, and
/// whether it starts checked; `None` for one that can't be copied.
fn prompt_rows(diff: &Diff) -> Vec<(&str, Action, Option<bool>)> {
    diff.rows()
        .filter(|row| row.key.kind == GroupKind::Prompts)
        .map(|row| {
            let starts = match row.state() {
                RowState::Checked => Some(true),
                RowState::Unchecked => Some(false),
                RowState::CantCopy(_) => None,
            };
            (row.key.id.as_str(), row.action, starts)
        })
        .collect()
}

/// Checks every row of `diff` that can be copied, and syncs them.
async fn sync_diff(diff: &Diff, source: &Daemon, target: &Daemon) -> Written {
    let every = diff.rows().map(|row| row.key.clone()).collect();
    sync::apply(machines(source, target), diff.plan(&every), &sync_id()).await
}

/// What reverting `written` finds on `target`, the snapshot of it saved and
/// loaded again, as over a restart of the app.
async fn review(written: &Written, target: &Daemon) -> RevertReview {
    let kept = Snapshot::after(None, Pass::Sync, written, &sync_id(), 0).expect("it wrote");
    let saved = serde_json::to_string(&kept).expect("a snapshot saves");
    let kept = serde_json::from_str(&saved).expect("a snapshot loads");
    sync::review_revert(&kept, &read("box", target).await, &Journal::none())
}

fn failed_ids(written: &Written) -> Vec<&str> {
    let ids = written.failed.iter().map(|f| f.item.key().id.as_str());
    ids.collect()
}

/// Only a prompt the target has nothing for starts checked. Templates match
/// by name, ignoring case, by the file each machine's rho uses, and what
/// Revert couldn't put back can't be written over or removed.
#[test]
fn a_prompt_that_would_replace_or_remove_one_starts_unchecked() {
    type Files<'a> = &'a [(&'a str, &'a [u8])];
    type Rows<'a> = &'a [(&'a str, Action, Option<bool>)];
    let (add, change, remove) = (Action::Add, Action::Change, Action::Remove);
    let review = "template:review";
    let cases: [(&str, Files<'_>, Files<'_>, Rows<'_>); 14] = [
        (
            "instructions only here",
            &[("AGENTS.md", b"a")],
            &[],
            &[("instructions", add, Some(true))],
        ),
        (
            "instructions differ",
            &[("AGENTS.md", b"a")],
            &[("AGENTS.md", b"b")],
            &[("instructions", change, Some(false))],
        ),
        (
            "instructions only there",
            &[],
            &[("AGENTS.md", b"b")],
            &[("instructions", remove, Some(false))],
        ),
        (
            "instructions there aren't text",
            &[("AGENTS.md", b"a")],
            &[("AGENTS.md", b"\xff")],
            &[("instructions", add, None)],
        ),
        (
            "a template only here",
            &[("review.md", b"a")],
            &[],
            &[(review, add, Some(true))],
        ),
        (
            "templates differ",
            &[("review.md", b"a")],
            &[("Review.txt", b"b")],
            &[(review, change, Some(false))],
        ),
        (
            "the same but for the file's name",
            &[("review.md", b"a")],
            &[("Review.txt", b"a")],
            &[],
        ),
        (
            "a template only there",
            &[],
            &[("review.md", b"b")],
            &[(review, remove, Some(false))],
        ),
        (
            "files rho skips here",
            &[("review.md", b"  "), ("my notes.md", b"a")],
            &[],
            &[],
        ),
        (
            "a file rho skips here, but uses there",
            &[("review.md", b"  ")],
            &[("review.md", b"b")],
            &[],
        ),
        (
            "two of a name here, the one rho uses alike",
            &[("review.md", b"a"), ("review.txt", b"b")],
            &[("review.md", b"b")],
            &[],
        ),
        (
            "two of a name there, the one rho uses changed",
            &[("review.md", b"a")],
            &[("review.md", b"a"), ("review.txt", b"b")],
            &[(review, change, Some(false))],
        ),
        (
            "two of a name only there",
            &[],
            &[("review.md", b"a"), ("review.txt", b"b")],
            &[(review, remove, None)],
        ),
        (
            "a file rho skips there",
            &[("review.md", b"a")],
            &[("review.md", b"")],
            &[(review, change, None)],
        ),
    ];
    block_on(async {
        for (case, here, there, expected) in cases {
            let (laptop, target) = (with_prompts(here), with_prompts(there));
            let (from, _from_events) = connect(&laptop).await;
            let (to, _to_events) = connect(&target).await;
            assert_eq!(prompt_rows(&diffed(&from, &to).await), expected, "{case}");
        }
    });
}

/// Prompts can't go to a rho too old to take them, which says so, and one
/// too old to read them offers none.
#[test]
fn prompts_need_a_rho_that_has_them_on_both_sides() {
    block_on(async {
        let old = FakeDaemon::start(Script {
            global_files: GlobalFiles::Unserved,
            ..Script::default()
        });
        let laptop = with_prompts(&[("AGENTS.md", b"a"), ("review.md", b"a")]);
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&old).await;
        assert_eq!(
            prompt_rows(&diffed(&from, &to).await),
            [
                ("instructions", Action::Add, None),
                ("template:review", Action::Add, None)
            ],
            "an older rho there"
        );
        assert_eq!(prompt_rows(&diffed(&to, &from).await), [], "and here");
    });
}

/// Each prompt is written on its own: one the target changed since the read
/// fails alone and is left as it is, by Retry too, and the rest land. Revert
/// then puts back what was replaced or removed, and deletes what was added,
/// but leaves a file changed since the sync until the user checks it.
#[test]
fn prompts_sync_one_by_one_and_revert() {
    let laptop = with_prompts(&[
        ("AGENTS.md", b"laptop"),
        ("added.md", b"laptop"),
        ("changed.md", b"laptop"),
        ("replaced.md", b"laptop"),
    ]);
    let target = with_prompts(&[
        ("AGENTS.md", b"box"),
        ("changed.md", b"box"),
        ("gone.md", b"box"),
        ("moved.md", b"box"),
        ("removed.md", b"box"),
        ("replaced.txt", b"box"),
    ]);
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let diff = diffed(&from, &to).await;
        edit(&target, "changed.md", Some(b"by hand"));
        edit(&target, "gone.md", Some(b"by hand"));
        edit(&target, "moved.md", None);
        edit(&target, "moved.txt", Some(b"box"));
        let written = sync_diff(&diff, &from, &to).await;
        assert!(!written.stale);
        assert_eq!(
            failed_ids(&written),
            ["template:changed", "template:gone", "template:moved"]
        );
        for failure in &written.failed {
            let again = sync::retry(machines(&from, &to), failure, &sync_id()).await;
            assert_eq!(again.failed.len(), 1);
            assert!(!again.wrote());
        }
        let synced = [
            ("AGENTS.md", "laptop"),
            ("added.md", "laptop"),
            ("changed.md", "by hand"),
            ("gone.md", "by hand"),
            ("moved.txt", "box"),
            ("replaced.txt", "laptop"),
        ];
        assert_eq!(prompts(&target), held(&synced));

        edit(&target, "AGENTS.md", Some(b"since"));
        let found = review(&written, &to).await;
        let changed: Vec<&str> = found.changed().map(|row| row.key.id.as_str()).collect();
        assert_eq!(changed, ["instructions"]);
        for row in found.changed() {
            assert_ne!(row.now, row.synced);
            assert_ne!(row.now, row.before);
        }
        // Changed again between the review and the revert.
        edit(&target, "added.md", Some(b"since"));
        let plan = found.plan(&BTreeSet::new());
        let reverted = sync::apply(reverting(&to), plan, &sync_id()).await;
        assert_eq!(failed_ids(&reverted), ["template:added"]);
        let left = [
            ("AGENTS.md", "since"),
            ("added.md", "since"),
            ("changed.md", "by hand"),
            ("gone.md", "by hand"),
            ("moved.txt", "box"),
            ("removed.md", "box"),
            ("replaced.txt", "box"),
        ];
        assert_eq!(prompts(&target), held(&left));

        let anyway = BTreeSet::from([prompt_key("instructions"), prompt_key("template:added")]);
        let plan = review(&written, &to).await.plan(&anyway);
        let reverted = sync::apply(reverting(&to), plan, &sync_id()).await;
        assert_eq!(failed_ids(&reverted), Vec::<&str>::new());
        let before = [
            ("AGENTS.md", "box"),
            ("changed.md", "by hand"),
            ("gone.md", "by hand"),
            ("moved.txt", "box"),
            ("removed.md", "box"),
            ("replaced.txt", "box"),
        ];
        assert_eq!(prompts(&target), held(&before));
    });
}

/// Revert acts on the file the sync wrote. One the target put beside it
/// since, which its rho uses instead, stays as it is, and one that took its
/// place is the user's to check, even with the same text.
#[test]
fn a_revert_finds_the_file_the_sync_wrote() {
    let laptop = with_prompts(&[("review.md", b"laptop"), ("moved.md", b"laptop")]);
    let target = with_prompts(&[("review.md", b"box")]);
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let written = sync_all(&from, &to, &sync_id()).await;
        edit(&target, "review.txt", Some(b"since"));
        edit(&target, "moved.md", None);
        edit(&target, "moved.txt", Some(b"laptop"));
        let found = review(&written, &to).await;
        let changed: Vec<&str> = found.changed().map(|row| row.key.id.as_str()).collect();
        assert_eq!(changed, ["template:moved"]);
        let plan = found.plan(&BTreeSet::new());
        sync::apply(reverting(&to), plan, &sync_id()).await;
        let left = [
            ("moved.txt", "laptop"),
            ("review.md", "box"),
            ("review.txt", "since"),
        ];
        assert_eq!(prompts(&target), held(&left));
    });
}

/// Runs `write`, one of `target`'s instructions. The daemon makes it, leaving
/// `lands`, but stops before it answers.
async fn unanswered(
    target: &FakeDaemon,
    write: impl Future<Output = Written>,
    lands: &str,
) -> Written {
    target.hold(Answers::GlobalFileWrites);
    let stopped = async {
        poll_until(WAIT, "the write", || {
            target.waiting(Answers::GlobalFileWrites) == 1
        })
        .await;
        edit(target, "AGENTS.md", Some(lands.as_bytes()));
        target.stop();
    };
    let (written, ()) = futures::join!(write, stopped);
    assert_eq!(failed_ids(&written), ["instructions"], "it got no answer");
    written
}

/// A write that landed though its answer was lost can still be reverted,
/// and a revert whose answer was lost can be run again.
#[test]
fn a_prompt_whose_write_got_no_answer_can_be_reverted() {
    let laptop = with_prompts(&[("AGENTS.md", b"laptop")]);
    let target = with_prompts(&[("AGENTS.md", b"box")]);
    let id = sync_id();
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let diff = diffed(&from, &to).await;
        let written = unanswered(&target, sync_diff(&diff, &from, &to), "laptop").await;
        let kept = Snapshot::after(None, Pass::Sync, &written, &id, 0);

        let (to, _to_events) = connect(&target).await;
        // Retry finds it landed, and Revert still has what it overwrote.
        let retried = sync::retry(machines(&from, &to), &written.failed[0], &id).await;
        assert!(retried.failed.is_empty(), "{retried:?}");
        let again = Snapshot::after(kept.clone(), Pass::Retry, &retried, &id, 0);
        assert_eq!(again, kept);

        let plan = review(&written, &to).await.plan(&BTreeSet::new());
        let revert = sync::apply(reverting(&to), plan, &id);
        let reverted = unanswered(&target, revert, "box").await;
        let after = Snapshot::after(kept.clone(), Pass::Revert, &reverted, &id, 1);
        assert!(after.is_some());
        assert_eq!(after, kept);
    });
}

/// A prompt refused while another rho held its lock is written by Retry,
/// and Revert puts back what that overwrote.
#[test]
fn a_retry_writes_a_prompt_another_rho_was_editing() {
    let laptop = with_prompts(&[("AGENTS.md", b"laptop"), ("new.md", b"laptop")]);
    let target = with_prompts(&[("AGENTS.md", b"box")]);
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        target.set_other_writer(OtherWriter::Editing);
        let written = sync_all(&from, &to, &sync_id()).await;
        assert_eq!(failed_ids(&written), ["instructions", "template:new"]);
        target.set_other_writer(OtherWriter::None);
        let mut kept = None;
        for failure in &written.failed {
            let retried = sync::retry(machines(&from, &to), failure, &sync_id()).await;
            assert!(retried.failed.is_empty(), "{retried:?}");
            kept = Snapshot::after(kept.take(), Pass::More, &retried, &sync_id(), 0);
        }
        assert_eq!(prompts(&target), prompts(&laptop));
        let kept = kept.expect("both landed");
        let now = read("box", &to).await;
        let plan = sync::review_revert(&kept, &now, &Journal::none()).plan(&BTreeSet::new());
        sync::apply(reverting(&to), plan, &sync_id()).await;
        assert_eq!(prompts(&target), held(&[("AGENTS.md", "box")]));
    });
}

/// A sync over a connection already gone wrote nothing, so the last sync
/// stays the one to revert.
#[test]
fn a_sync_over_a_dead_connection_keeps_the_last_one() {
    let laptop = with_prompts(&[("AGENTS.md", b"laptop"), ("new.md", b"laptop")]);
    let target = with_prompts(&[("AGENTS.md", b"box")]);
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, mut to_events) = connect(&target).await;
        let diff = diffed(&from, &to).await;
        target.stop();
        within(WAIT, "the close", async {
            while to_events.recv().await.is_some() {}
        })
        .await;
        let written = sync_diff(&diff, &from, &to).await;
        assert_eq!(failed_ids(&written), ["instructions", "template:new"]);
        assert!(!written.wrote());
    });
}

/// A row of a revert tells what the sync wrote, what the target has now and
/// what it had before apart, wherever each differs from the others.
#[test]
fn a_revert_row_tells_three_versions_apart() {
    let before = "Be brief.\nUse tabs.\nTest.\n";
    let after = "Be brief.\nUse spaces.\nTest.\n";
    for since in [
        "Be nice.\nUse spaces.\nTest.\n",
        "Be brief.\nUse both.\nTest.\n",
        "Be brief.\nUse spaces.\nTest it.\n",
        "Be brief.\nUse tabs.\nTest it.\n",
        "Be brief.\n",
    ] {
        let laptop = with_prompts(&[("AGENTS.md", after.as_bytes())]);
        let target = with_prompts(&[("AGENTS.md", before.as_bytes())]);
        block_on(async {
            let (from, _from_events) = connect(&laptop).await;
            let (to, _to_events) = connect(&target).await;
            let written = sync_all(&from, &to, &sync_id()).await;
            edit(&target, "AGENTS.md", Some(since.as_bytes()));
            let found = review(&written, &to).await;
            let row = found.changed().next().expect("it changed since");
            let shown = BTreeSet::from([&row.synced, &row.now, &row.before]);
            assert_eq!(shown.len(), 3, "{since:?}: {shown:?}");
        });
    }
}

/// A file or value edited by hand after the app quit during a sync, which
/// the next one continues, is what Revert puts back, not the older text the
/// first pass saved.
#[test]
fn a_revert_keeps_a_hand_edit_made_between_two_passes() {
    const ALIASES: ConfigTable = ConfigTable::ModelAliases;
    for file in ["AGENTS.md", "review.md", "hooks.toml", "alias"] {
        let write = |fake: &FakeDaemon, text: &str| match file {
            "alias" => fake.edit_config_table(ALIASES, "fast", Some(json!(text))),
            "hooks.toml" => fake.edit_hooks_file(Some(text)),
            _ => edit(fake, file, Some(text.as_bytes())),
        };
        let text = |fake: &FakeDaemon| match file {
            "AGENTS.md" => fake.instructions_file(),
            "hooks.toml" => fake.hooks_file().map(String::into_bytes),
            "alias" => fake
                .config_table_entry(ALIASES, "fast")
                .and_then(|alias| Some(alias.as_str()?.as_bytes().to_vec())),
            _ => fake.prompt_files().remove(file),
        };
        let (laptop, target) = (with_prompts(&[]), with_prompts(&[]));
        write(&laptop, "version = 1\n# first\n");
        write(&target, "version = 1\n# old\n");
        block_on(async {
            let (from, _from_events) = connect(&laptop).await;
            let (to, _to_events) = connect(&target).await;
            let diff = diffed(&from, &to).await;
            let every = diff.rows().map(|row| row.key.clone()).collect();
            let plan = diff.plan(&every);
            // The app quit before it wrote.
            let kept = Snapshot::before(None, Pass::Sync, plan.items(), &sync_id(), 0);
            assert!(kept.as_ref().is_some_and(Snapshot::is_unfinished));

            write(&target, "version = 1\n# by hand\n");
            write(&laptop, "version = 1\n# second\n");
            let written = sync_all(&from, &to, &sync_id()).await;
            assert_eq!(failed_ids(&written), Vec::<&str>::new());
            assert_eq!(text(&target), text(&laptop));
            let kept =
                Snapshot::after(kept, Pass::More, &written, &sync_id(), 1).expect("it wrote");
            let now = read("box", &to).await;
            let plan = sync::review_revert(&kept, &now, &Journal::none()).plan(&BTreeSet::new());
            sync::apply(reverting(&to), plan, &sync_id()).await;
            let left = text(&target);
            assert_eq!(
                left.as_deref(),
                Some(&b"version = 1\n# by hand\n"[..]),
                "{file}"
            );
        });
    }
}

/// The machines read again, as after a sync that stopped part way, keep the
/// user's checks, but one given to a prompt lapses once the row would
/// replace something else than it showed.
#[test]
fn a_check_to_replace_a_prompt_holds_for_what_it_showed() {
    let laptop = with_prompts(&[
        ("AGENTS.md", b"laptop"),
        ("new.md", b"laptop"),
        ("review.md", b"laptop"),
    ]);
    let target = with_prompts(&[("AGENTS.md", b"box"), ("review.md", b"box")]);
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let was = diffed(&from, &to).await;
        let checked: BTreeSet<RowKey> = was.rows().map(|row| row.key.clone()).collect();
        assert_eq!(checked.len(), 3);
        edit(&target, "new.md", Some(b"since"));
        edit(&target, "review.md", Some(b"since"));
        let now = diffed(&from, &to).await;
        assert_eq!(
            now.still_checked(&was, &checked),
            BTreeSet::from([prompt_key("instructions")])
        );
    });
}

/// A hooks file that runs a program the target lacks, until
/// [`FakeDaemon::add_hook_programs`].
const MISSING_PROGRAM_HOOKS: &str =
    "version = 1\n\n[[hook]]\nid = \"lint\"\non = \"run_completed\"\n\
                                     command = [\"/nonexistent/lint.sh\"]\ntimeout = \"5s\"\n";
