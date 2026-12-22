//! Settings sync against two scripted fake daemons, a source and a target:
//! what a plan writes over rho-protocol, and in what order.

use rho_ui_core::{
    agent_settings::SettingValue,
    fake_daemon::{FakeDaemon, Script, StoredSecretCopies, KEY_AUTH, LOGIN_AUTH, SAVED_KEY},
    sync::{
        self, Diff, Journal, LeftBecause, Machines, Offer, Pass, RevertReview, RowKey, RowState,
        Side, Snapshot, Written,
    },
    ConfigTable, Daemon, DaemonEvents, McpSecretKind, PluginInstallSource, SyncId,
};
use serde_json::json;
use smol::block_on;
use std::collections::BTreeSet;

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
    let stored = || ["KEY", "TOKEN"].map(|name| target.asked_secret("docs", name));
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
            let landed: Vec<_> = written.whole().map(|item| item.left_secrets()).collect();
            assert_eq!(landed, [Some(&left)], "{name}: {written:?}");
            assert_eq!(target.mcp_server("docs"), Some((ours, Vec::new())));
            let kept = target.asked_secret("docs", "TOKEN");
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
        assert_eq!(target.asked_secret("docs", "TOKEN"), None);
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
    let is_docs = |row: &RowKey| row.id == "docs";
    let token = || target.asked_secret("docs", "TOKEN");
    block_on(async {
        let (from, _from_events) = connect(&laptop).await;
        let (to, _to_events) = connect(&target).await;
        let diff = diffed(&from, &to).await;
        let (servers, others): (BTreeSet<_>, BTreeSet<_>) = diff
            .rows()
            .map(|row| row.key.clone())
            .partition(|key| is_docs(key));
        target.strand_next_mcp_set();
        let plan = diff.plan(&servers);
        let before = Snapshot::before(None, Pass::Sync, &plan, &sync_id(), 0);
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

/// A hooks file that runs a program the target lacks, until
/// [`FakeDaemon::add_hook_programs`].
const MISSING_PROGRAM_HOOKS: &str =
    "version = 1\n\n[[hook]]\nid = \"lint\"\non = \"run_completed\"\n\
                                     command = [\"/nonexistent/lint.sh\"]\ntimeout = \"5s\"\n";
