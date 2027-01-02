//! What the page of the browser test (`tests/browser`) and the desktop app
//! it is compared with both run on.

use std::{path::Path, time::Duration};

use rho_protocol::{
    Bot, BotAccount, BotApprovalSetting, BotChannel, BotConnection, BotDiscord, BotFace, BotLevel,
    BotServer, JobState, LeftOutFile, LeftOutWhy, ListedTrigger, PermissionMode, PullRequestId,
    SessionId, SessionSeen, Trigger, TriggerRun, TriggerTarget, TriggerTime, WorktreeVerdict,
};

use super::{
    export::Exports, git::git, BotMethods, Delivered, FakeChanges, FakeDaemon, McpConfigSeed,
    MeshMethods, Pose, Script, SharedSettings,
};

impl FakeDaemon {
    /// Starts one with a session "tally" in `folder`, which it makes: a git
    /// repository with a file changed since its commit.
    ///
    /// # Panics
    ///
    /// If the folder can't be written, or `git` fails.
    pub fn start_with_tally(folder: &Path) -> Self {
        std::fs::create_dir_all(folder).expect("create the session's folder");
        let file = folder.join("tally.py");
        std::fs::write(&file, "print(len(input().split()))\n").expect("write its file");
        for args in [
            "init -q -b main",
            "add .",
            "-c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -q -m tally",
        ] {
            let args: Vec<&str> = args.split(' ').collect();
            git(folder, &args, &[0]).expect("git makes the repository");
        }
        std::fs::write(&file, "print(len(set(input().split())))\n").expect("change its file");
        let fake = Self::start(Script {
            // So it has an identity, which a reloaded page knows it again by.
            mesh: MeshMethods::Served,
            // `share_settings` starts it.
            shared_settings: SharedSettings::Served,
            // "old" is long enough to scroll.
            replay_turns: 20,
            exports: Exports::Held,
            bot: BotMethods::Multiple,
            // Its server "github" needs a sign-in.
            mcp_config: McpConfigSeed::SignIn,
            ..Script::default()
        });
        fake.sign_in_agents(
            crate::RuntimeSignInState::SignedOut,
            crate::RuntimeSignInState::Unknown,
        );
        fake.claude_account("ada@example.test");
        fake.enable_uploads();
        fake.set_extensions(tally_extensions());
        // Its picture has a menu.
        fake.save_session_with_picture("checks", folder, "Run the checks");
        fake.start_session(
            "checks",
            "counts",
            "Check the counts",
            super::Started::Working,
        );
        // Long enough for its starter's row to be under Working from the start.
        fake.ran_for("counts", Duration::from_secs(60));
        // Its people have no pictures to fetch.
        fake.open_pull_request(&"checks".into(), "");
        fake.set_changes(
            PullRequestId::new("github.com", "acme", "widgets", 12),
            FakeChanges::Patch {
                files: 3,
                patch: WIDGETS_PATCH.to_owned(),
                left_out: vec![LeftOutFile::new(
                    "data/words.json",
                    9000,
                    0,
                    LeftOutWhy::NoText,
                )],
            },
        );
        fake.save_session("tally", folder, "Count the words");
        let counts = ("counts", "Check the counts");
        fake.deliver_messages(
            &"checks".into(),
            &[
                Delivered::Prompt("Have the counts checked."),
                Delivered::Tell("new", counts, "Check the counts.", Ok(())),
                Delivered::Tell("prompt", counts, "Skip the blank lines.", Ok(())),
                Delivered::Tell("prompt", ("tally", "Count the words"), "Wait.", Ok(())),
            ],
            // A clip that isn't there: its viewer then stands still, whatever
            // the browser plays.
            "Both know.\n\n```video\ncounts.mp4\n```",
        );
        // Saved, so not Done: its row stays under Working.
        let mut state = fake.service.lock();
        let checks = state.sessions.get_mut("checks").expect("saved above");
        checks.seen = SessionSeen::default();
        // An existing link lets both clients reach Stop sharing without
        // typing an origin or putting a secret in the view inventory.
        let grant = rho_protocol::GuestGrant::new(
            "shared".into(),
            SessionId::new("checks"),
            "https://guests.example.com".into(),
            rho_protocol::GuestAccess::View,
            u64::MAX,
        );
        state.guest = Some(rho_protocol::GuestStatusResponse::new(Some(grant), None));
        drop(state);
        // For Settings → Worktrees to list, and offer to delete.
        fake.add_session_worktree(Some("tally"), "rho/tally", WorktreeVerdict::Dirty);
        let base = "main".to_owned();
        fake.add_session_worktree(None, "rho/merged", WorktreeVerdict::Merged { base });
        fake.put_trigger(tally_trigger());
        fake
    }

    /// Has the machine of [`Self::start_with_tally`] in `folder` keep a bot,
    /// as another client would: on Discord with one channel, and with a
    /// memory beside `folder`. Its private chat has a message and its answer,
    /// and asks to start work.
    ///
    /// # Panics
    ///
    /// If the machine has one already, or its memory can't be written.
    pub fn keep_bot(&self, folder: &Path) {
        let rho_home = folder.with_file_name("bot-home");
        // `views.json` names the bot's controls by this id too.
        let home = rho_home.join("bots/fake-1");
        std::fs::create_dir_all(&home).expect("create the bot's folder");
        std::fs::write(home.join("MEMORY.md"), "- Short answers.\n").expect("write its memory");
        self.set_rho_home(&rho_home);
        let server = BotServer::new("s-lab", "Lunar Lab");
        let mut channel =
            BotChannel::new("c-agents", "agents", server.clone(), home.join("agents"));
        channel.work_approval = Some(BotApprovalSetting::new(true, "first".into()));
        channel.post_approval = Some(BotApprovalSetting::new(true, "first".into()));
        channel.web_access = Some(false);
        channel.shell_access = Some(false);
        channel.default_mode = Some(PermissionMode::Auto);
        channel.accounts = vec![BotAccount::new("u-john", "john", BotLevel::Ask)];
        let mut discord = BotDiscord::new("app-1", "matt", "https://discord.com/x");
        discord.connection = BotConnection::Connected;
        discord.servers = vec![server];
        discord.channels = vec![channel];
        let bot = Bot::new("helper", BotFace::Cat, None, Some(discord));
        let id = self.add_bot(bot);
        assert_eq!(id.as_str(), "fake-1", "it had a bot");
        let opened = self.service.lock().open_chat(Some(&id));
        let opened = opened.expect("it has a bot");
        let said = [
            Delivered::Prompt("Count the words."),
            Delivered::Post("", "There are **12**.", Ok(())),
        ];
        self.deliver_messages(&opened.session.as_str().into(), &said, "");
        self.pose(
            opened.session.as_str(),
            Pose::Work("Count the letters too."),
        );
    }
}

/// What the pull request of "checks" changes, but for a file left out.
const WIDGETS_PATCH: &str = "\
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,2 +1,2 @@
 mod words;
-fn count() {}
+pub fn count() {}
diff --git a/src/widgets/render.rs b/src/widgets/render.rs
new file mode 100644
--- /dev/null
+++ b/src/widgets/render.rs
@@ -0,0 +1 @@
+pub fn render() {}
";

/// A trigger that runs in "tally", for its title bar and Settings →
/// Triggers. Its last run is at a fixed time, long past, so both apps say
/// the same.
fn tally_trigger() -> ListedTrigger {
    let session = SessionId::new("tally");
    let target = TriggerTarget::Session {
        session: session.clone(),
    };
    let mut trigger = Trigger::new("count-words", "Count the new words", target);
    trigger.when = Some(TriggerTime::Every { seconds: 3_600 });
    let run = TriggerRun::new(1_790_000_000, None, session, JobState::Completed);
    ListedTrigger::new(trigger, None, Some(run), None)
}

fn tally_extensions() -> Vec<rho_protocol::ExtensionEntry> {
    use rho_protocol::{
        ExtensionDefinition, ExtensionEntry, ExtensionOrigin, ExtensionSetting,
        ExtensionSettingValue as Value, ExtensionSettings, ExtensionStatus,
    };

    let mut rtk = ExtensionEntry::new(
        "user/rtk".into(),
        "RTK".into(),
        ExtensionOrigin::User,
        ExtensionStatus::Enabled,
    );
    rtk.path = Some("~/.rho/extensions/rtk.star".into());
    rtk.revision = Some("rtk-entry".into());
    rtk.definition = Some(ExtensionDefinition::new(
        "RTK".into(),
        "Shortens command output before the model reads it".into(),
        "0.1.0".into(),
        "experimental-1".into(),
        vec!["rtk".into()],
        vec!["~/.claude/projects".into()],
    ));
    rtk.settings = Some(ExtensionSettings::new(
        "~/.rho/extension-settings/user/rtk.toml".into(),
        "rtk-settings".into(),
        vec![
            ExtensionSetting::new(
                "show_note".into(),
                "Says how much was saved after each command".into(),
                Value::Bool(true),
                vec![],
            ),
            ExtensionSetting::new(
                "detail".into(),
                "How much of the output to keep".into(),
                Value::String("short".into()),
                vec!["short".into(), "full".into()],
            ),
            ExtensionSetting::new("lines_to_keep".into(), String::new(), Value::Int(5), vec![]),
        ],
    ));
    let mut advisor = ExtensionEntry::new(
        "user/advisor".into(),
        "Advisor".into(),
        ExtensionOrigin::User,
        ExtensionStatus::Disabled,
    );
    advisor.path = Some("~/.rho/extensions/advisor.star".into());
    advisor.revision = Some("advisor-entry".into());
    advisor.definition = Some(ExtensionDefinition::new(
        "Advisor".into(),
        "Asks a second model for advice".into(),
        "0.1.0".into(),
        "experimental-1".into(),
        vec![],
        vec![],
    ));
    vec![rtk, advisor]
}
