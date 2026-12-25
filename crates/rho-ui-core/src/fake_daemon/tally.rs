//! What the page of the browser test (`tests/browser`) and the desktop app
//! it is compared with both run on.

use std::path::Path;

use rho_protocol::WorktreeVerdict;

use super::{
    export::Exports, git::git, FakeDaemon, McpConfigSeed, MeshMethods, Script, SharedSettings,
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
            // Its server "github" needs a sign-in.
            mcp_config: McpConfigSeed::SignIn,
            ..Script::default()
        });
        fake.enable_uploads();
        fake.save_session("checks", folder, "Run the checks");
        fake.start_session(
            "checks",
            "counts",
            "Check the counts",
            super::Started::Working,
        );
        fake.save_session("tally", folder, "Count the words");
        // For Settings → Worktrees to list, and offer to delete.
        fake.add_session_worktree(Some("tally"), "rho/tally", WorktreeVerdict::Dirty);
        fake
    }
}
