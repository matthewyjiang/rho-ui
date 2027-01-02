//! Answers a test holds, to control when they go out: [`FakeDaemon::hold`]
//! makes the requests of one kind ([`Answers`]) wait,
//! [`FakeDaemon::release`] sends every answer waiting and lets later ones
//! go at once, and [`FakeDaemon::waiting`] counts the answers waiting.
//!
//! A release frees every answer waiting when it comes, even one a hold
//! right after catches before its call runs again. A restart or stop of
//! the daemon lifts every hold, as a daemon started afresh holds nothing,
//! and ends the answers waiting with `DaemonStopping`, as rho's daemon
//! ends what waits when it stops, so their connections can close.

use std::collections::HashMap;

use rho_protocol::{ErrorCode, RpcError};

use super::FakeDaemon;
use crate::hold::{Hold, Wait, Wake};

/// The answers a test can hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Answers {
    /// `rho/session/steer`, staged immediately but answered once released.
    Steers,
    /// `rho/auth/list`, read as it is asked but answered once released, as
    /// an answer comes late over a stalled link.
    AuthLists,
    /// `rho/auth/key`, checked and saved once released, as by a provider
    /// slow to check it.
    AuthKeys,
    /// `rho/session/attach`, followed once released, as on a slow link:
    /// its replay holds what the session published meanwhile.
    Attaches,
    /// A person's `rho/browser/navigate` and `rho/browser/tab`, acted on
    /// and answered once released, as a page that loads slowly is, or a
    /// daemon slow to get to them.
    BrowserActions,
    /// A person's `rho/browser/tab`, acted on at once and answered once
    /// released, as over a slow link: the session's browser event shows
    /// the tab before the answer comes.
    BrowserTabAnswers,
    /// `rho/browser/control` taking over a browser that isn't running,
    /// answered once released, as a slow start or download is: the browser
    /// shows starting meanwhile.
    BrowserStarts,
    /// `rho/browser/viewport`, applied as it is asked but answered once
    /// released, as over a slow link.
    BrowserViewports,
    /// `rho/session/configure`, applied and answered once released, as by
    /// a daemon slow to get to it.
    Configures,
    /// `rho/device/list`, read as it is asked but answered once released, as
    /// over a slow link. A new pairing's code shows only after one.
    DeviceLists,
    /// `rho/session/history`, read as it is asked but answered once
    /// released, as a page comes late over a slow link.
    HistoryPages,
    /// `rho/mcp/probe`, answered once released, as a slow server's start
    /// is.
    McpProbes,
    /// `rho/mcp/secret/status`, while a credential store takes time to answer.
    McpKeyChecks,
    /// `rho/session/tool_output`, answered once released, as a big item
    /// comes late over a slow link.
    ToolOutputs,
    /// `rho/session/mcp/catalog`, listed once released, as a slow
    /// server's listing is.
    McpCatalog,
    /// `rho/session/mcp/resource`, read once released, as a slow server's
    /// reads are.
    McpReads,
    /// `rho/model/refresh`, answered once released, as slow providers'
    /// fetches are.
    ModelRefreshes,
    /// `rho/plugins/install`, installed once released, as a slow git
    /// fetch is.
    PluginInstalls,
    /// `rho/session/report`, read as it is asked but answered once
    /// released, as a busy daemon's answer comes late: it says what was so
    /// when it was asked.
    Reports,
    /// `rho/session/rename` and `rho/session/mark`, saved and answered once
    /// released, as by a daemon slow to get to them: a list read meanwhile
    /// says what was saved before.
    SessionChanges,
    /// The pages of `rho/session/list` and `rho/session/list_detailed`,
    /// read as they are asked but answered once released, as a busy
    /// daemon's list comes late: it says what was saved when it was asked.
    /// A daemon from before `list_detailed` refuses that at once.
    SessionLists,
    /// `rho/job/list`, answered once released with the jobs of then, as by
    /// a busy daemon. The changes it pushes after go out at once.
    JobLists,
    /// The end of `rho/daemon/update`'s output, which comes once released,
    /// as a long build's does: the update is under way meanwhile.
    Updates,
    /// A streamed `rho/fs/read`'s bytes past its first mebibyte, which come
    /// once released, as a big file's do over a slow link: the read is
    /// partway meanwhile.
    FileStreams,
    /// `rho/fs/read`, read as it is asked but answered once released, as over
    /// a slow link: it says what was so when it was asked.
    FileReads,
    /// `rho/fs/write`, written at once and answered once released, as over
    /// a slow link.
    FileWrites,
    /// `rho/mesh/grant/set` and `/update`, applied and answered once
    /// released, as by a machine slow to answer.
    GrantChanges,
    /// `rho/mesh/list`, read as it is asked but answered once released, as
    /// a slow machine's comes late: it says what was so when it was asked.
    MeshLists,
    /// `rho/session/prompt`, taken once released, as by a daemon slow to
    /// get to it: no turn starts meanwhile.
    Prompts,
    /// `rho/session/prompt`, whose turn shows as running at once but begins,
    /// saving its prompt, once released. A cancel before that ends the turn,
    /// and the prompt is answered `TurnEnded` on release.
    PromptStarts,
    /// `rho/session/prompt`, taken at once and answered once released, as
    /// over a slow link: its turn shows before the answer comes.
    PromptAnswers,
    /// `rho/session/cancel`, carried out once released, as by a daemon slow
    /// to stop a turn's work.
    Cancels,
    /// A whole message read at this queue index, answered once released.
    QueueRead(usize),
    /// A request to remove a waiting message, before the queue changes.
    QueueRemoveRequests,
    /// A successful removal after publishing the changed queue.
    QueueRemovals,
    /// Upload publication, after every chunk but before dispatch.
    Uploads,
    /// `rho/session/tree`, read as it is asked but answered once released,
    /// as over a slow link.
    Trees,
    /// A command refresh before it reads newly installed templates.
    CommandReads,
    /// `rho/triggers/run`, run and answered once released, as after a check
    /// that takes its time.
    TriggerRuns,
    /// A fork waiting to copy its parent.
    Forks,
    /// `rho/session/new`, opened or refused once released, as over a slow
    /// link.
    NewSessions,
    /// `rho/runtime/list`, read as it is asked but answered once released,
    /// as over a slow link: it says what was so when it was asked.
    RuntimeLists,
    /// A receipt lookup overtaken by later turns.
    Receipts,
    /// `rho/git/clone`, cloned once released, as a big repository is:
    /// the clone is under way meanwhile.
    Clones,
    /// `rho/mcp/login`, started as it is asked but answered once
    /// released, as over a slow link, where the login's prompt can reach
    /// the client by its events' path before the answer does.
    McpLogins,
    /// A limits snapshot or explicit refresh.
    Limits,
    /// A snapshot of usage history.
    Usage,
    /// `rho/session/pull_request/show`, read as it is asked but answered
    /// once released, as a slow read from the forge is.
    PullRequestShows,
    /// `rho/config/get`, read and answered once released, as over a slow
    /// link: changes of the settings read before still arrive meanwhile.
    ConfigReads,
    /// `rho/daemon/status`, read as it is asked but answered once released,
    /// as over a slow link: it names the credential store of when it was
    /// asked.
    Statuses,
    /// `rho/runtime/install`, over once released, as npm's is on a slow
    /// link.
    RuntimeInstalls,
    /// `rho/host/guest/install`, over once released, as a download on a
    /// slow link is.
    GuestInstalls,
    /// `rho/forge/list`, read as it is asked but answered once released, as
    /// one that waits on a slow forge is: it says what was so when it was
    /// asked.
    ForgeLists,
    /// `rho/forge/diff`, read as it is asked but answered once released, as a
    /// slow read from the forge is.
    ForgeDiffs,
    /// `rho/forge/artifacts`, read as it is asked but answered once released,
    /// as a slow read from the forge is.
    ForgeArtifacts,
    /// The writes of the global instructions, prompt templates and per-model
    /// prompts, made and answered once released, as over a slow link.
    GlobalFileWrites,
    /// `rho/runtime/sign_in_status`, read as it is asked but answered once
    /// released, as an agent's own check takes a while.
    AgentSignIns,
    /// `rho/runtime/login`, started and answered once released, as an agent
    /// is slow to start.
    AgentLogins,
    /// `rho/runtime/login_code`, taken and answered once released, as an
    /// agent is slow to check a code.
    AgentLoginCodes,
    /// `rho/skills/file/set`, made and answered once released, as over a
    /// slow link.
    SkillWrites,
    /// `rho/extensions/list`, answered once released, as over a slow link.
    ExtensionLists,
    /// The writes of one hook, extension package or setting, trigger, MCP server or
    /// table of `config.toml`, made and answered once released, as over a slow link.
    EntryWrites,
    /// `rho/shared/get`, read and answered once released, as over a slow
    /// link: whether the machine syncs isn't known meanwhile.
    SharedReads,
    /// The answers to `rho/shared/get`, read as it is asked: late, they are
    /// from before what changed meanwhile.
    SharedReadAnswers,
    /// `rho/shared/start`, carried out and answered once released.
    SharedStarts,
    /// `rho/shared/set`, carried out and answered once released, as by a
    /// daemon slow to get to it.
    SharedWrites,
    /// `rho/shared/stop`, carried out once released, as over a slow link.
    SharedStops,
    /// The answers to `rho/skills/delete`, whose skill is already gone.
    SkillDeletes,
    /// `rho/model/list`, read and answered once released, as when a
    /// provider is slow to answer.
    ModelLists,
    /// A `rho/worktree/list` that measures, read as it is asked but answered
    /// once released, as reading every file of big worktrees takes a while.
    WorktreeSizes,
    /// A `rho/worktree/list` that doesn't measure, read as it is asked but
    /// answered once released, as when it waits behind others' measuring.
    WorktreeLists,
    /// `rho/worktree/delete`, carried out and answered once released, as by
    /// a daemon slow to get to it.
    WorktreeDeletes,
    /// Every `rho/bot/*` but `get`, carried out and answered once released,
    /// as when Discord is slow to answer.
    BotCalls,
}

/// One [`Hold`] for each kind of [`Answers`], made as it is first asked for.
#[derive(Debug, Default)]
pub(super) struct Holds(HashMap<Answers, Hold>);

impl Holds {
    pub(super) fn of(&mut self, answers: Answers) -> &Hold {
        self.0.entry(answers).or_default()
    }

    /// Lifts every hold and ends what waits, as the daemon restarts or
    /// stops.
    pub(super) fn end(&self) {
        self.0.values().for_each(Hold::end);
    }
}

/// Ends once the answer may go out, or with `DaemonStopping` if the daemon
/// restarts or stops first.
pub(super) async fn released(wait: Wait) -> Result<(), RpcError> {
    match wait.woken().await {
        Wake::Released => Ok(()),
        Wake::Ended => Err(RpcError::new(
            ErrorCode::DaemonStopping,
            "the daemon stopped before it answered",
        )),
    }
}

impl FakeDaemon {
    /// Makes `answers` wait until [`Self::release`], or until the daemon
    /// restarts or stops.
    pub fn hold(&self, answers: Answers) {
        self.service.lock().answer_holds.of(answers).hold();
    }

    /// Sends the `answers` [`Self::hold`] held, and those after at once.
    pub fn release(&self, answers: Answers) {
        self.service.lock().answer_holds.of(answers).release();
    }

    /// How many `answers` wait for a release, or were released and have
    /// yet to go out.
    pub fn waiting(&self, answers: Answers) -> usize {
        self.service.lock().answer_holds.of(answers).waiting()
    }
}

#[cfg(test)]
mod tests {
    use futures::FutureExt as _;

    use super::*;

    /// A restart or stop ends the answers waiting, and those that arrive
    /// after it go at once, rather than leaving their connection open
    /// until a release.
    #[test]
    fn a_restart_ends_what_waits_and_what_comes_after() {
        let mut holds = Holds::default();
        holds.of(Answers::Reports).hold();
        let waiting = holds.of(Answers::Reports).arrive();
        holds.end();
        let ended = released(waiting).now_or_never();
        let code = ended
            .and_then(Result::err)
            .and_then(|error| error.error_code());
        assert_eq!(code, Some(ErrorCode::DaemonStopping));
        let late = released(holds.of(Answers::Reports).arrive());
        assert_eq!(late.now_or_never(), Some(Ok(())));
    }
}
