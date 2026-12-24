//! What the page of the browser test (`tests/browser`) and the desktop app
//! it is compared with both run on.

use std::{path::Path, time::Duration};

use rho_protocol::{
    JobState, ListedTrigger, SessionId, Trigger, TriggerRun, TriggerTarget, TriggerTime,
    WorktreeVerdict,
};

use super::{
    export::Exports, git::git, BotMethods, FakeDaemon, McpConfigSeed, MeshMethods, Script,
    SharedSettings,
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
            bot: BotMethods::Served,
            // Its server "github" needs a sign-in.
            mcp_config: McpConfigSeed::SignIn,
            ..Script::default()
        });
        fake.enable_uploads();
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
        fake.save_session("tally", folder, "Count the words");
        // For Settings → Worktrees to list, and offer to delete.
        fake.add_session_worktree(Some("tally"), "rho/tally", WorktreeVerdict::Dirty);
        fake.put_trigger(tally_trigger());
        fake
    }
}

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
