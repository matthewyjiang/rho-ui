//! `rho/session/background/ended`, as a rho daemon from 3.14 serves it
//! (`ended_background`): each session's ended background work, oldest end
//! first. The fake records each piece as the session's `background` event
//! first lists it ended, and keeps it while the fake runs, followed or not.
//! [`FakeDaemon::ended_while_away`] adds work that started and ended while
//! no client followed the session. After
//! [`FakeDaemon::without_ended_background`], the daemon is an earlier one:
//! its hello leaves the feature out, and the method answers
//! `MethodNotFound`.

use rho_protocol::{
    BackgroundItem, BackgroundStatus, BackgroundWork, EndedBackgroundWork, ErrorCode, RpcError,
    SessionBackgroundEndedParams, SessionBackgroundEndedResponse,
};

use super::{FakeDaemon, State};
use crate::SessionId as UiSessionId;

/// How many ended pieces rho's daemon keeps per session: `limit` in its
/// answer (rho's docs/protocol.md, "Session background work"). The fake
/// only says it: it drops nothing, and its `dropped` is the one
/// [`FakeDaemon::ended_while_away`] sets.
const LIMIT: u32 = 1_000;

/// When the fake's ended work started and ended, in unix seconds: rho-ui
/// shows neither.
const STARTED_AT: u64 = 1_767_225_600;
const ENDED_AT: u64 = STARTED_AT + 60;

/// The process [`FakeDaemon::ended_while_away`] has exit 0.
pub const AWAY_PROCESS: &str = "cargo test";

/// The process [`FakeDaemon::ended_while_away`] has run when the daemon
/// stopped, so how it ended is unknown (`lost`).
pub const LOST_PROCESS: &str = "npm run build";

/// Whether the daemon keeps ended background work, as rho does from 3.14.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EndedWork {
    Kept,
    /// As an earlier daemon: [`FakeDaemon::without_ended_background`].
    Unkept,
}

/// One session's ended background work.
#[derive(Debug, Default)]
pub(super) struct FakeEnded {
    work: Vec<EndedBackgroundWork>,
    /// How many older pieces it no longer keeps.
    dropped: u64,
}

impl FakeEnded {
    /// Records the pieces of `listed`, the session's work as its
    /// `background` event lists it, that ended and aren't recorded yet.
    pub(super) fn record(&mut self, listed: &[BackgroundWork]) {
        for work in listed.iter().filter(|work| !work.status.is_running()) {
            let known = self
                .work
                .iter()
                .any(|kept| same_work(&kept.work.item, &work.item));
            if !known {
                self.keep(work.clone());
            }
        }
    }

    fn keep(&mut self, work: BackgroundWork) {
        let ended_at = (work.status != BackgroundStatus::Lost).then_some(ENDED_AT);
        self.work
            .push(EndedBackgroundWork::new(work, STARTED_AT, ended_at));
    }
}

/// Whether `a` and `b` name the same work, by kind and ID as rho's record
/// does: a subagent gains its session partway through its run.
fn same_work(a: &BackgroundItem, b: &BackgroundItem) -> bool {
    match (a, b) {
        (BackgroundItem::Subagent { run: a, .. }, BackgroundItem::Subagent { run: b, .. }) => {
            a == b
        }
        _ => a == b,
    }
}

impl State {
    /// Answers `rho/session/background/ended`. A session the daemon does
    /// not know lists none, as rho's does.
    pub(super) fn ended_background(
        &self,
        params: &SessionBackgroundEndedParams,
    ) -> Result<SessionBackgroundEndedResponse, RpcError> {
        if self.ended_work == EndedWork::Unkept {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "this rho daemon does not serve rho/session/background/ended",
            ));
        }
        let (work, dropped) = self
            .sessions
            .get(params.session.as_str())
            .map_or_default(|session| (session.ended.work.clone(), session.ended.dropped));
        Ok(SessionBackgroundEndedResponse::new(work, dropped, LIMIT))
    }
}

impl FakeDaemon {
    /// Has the daemon keep, as `session`'s ended background work, two
    /// processes that started and ended while no client followed it:
    /// [`AWAY_PROCESS`], which exited 0, then [`LOST_PROCESS`], which ran
    /// as the daemon stopped (`lost`). Before them, `dropped` older pieces
    /// it no longer keeps.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`: the test has a bug.
    pub fn ended_while_away(&self, session: &UiSessionId, dropped: u64) {
        let mut state = self.service.lock();
        let ended = &mut state.session_mut(session).ended;
        let process = |id: &str, title: &str, status, exit_code| BackgroundWork {
            item: BackgroundItem::Process { id: id.to_owned() },
            title: title.to_owned(),
            status,
            exit_code,
        };
        ended.keep(process(
            "away-1",
            AWAY_PROCESS,
            BackgroundStatus::Completed,
            Some(0),
        ));
        ended.keep(process(
            "away-2",
            LOST_PROCESS,
            BackgroundStatus::Lost,
            None,
        ));
        ended.dropped = dropped;
    }

    /// Has the daemon's next hellos leave out `ended_background`, as a rho
    /// before 3.14 does, and answer `rho/session/background/ended` with
    /// `MethodNotFound`.
    pub fn without_ended_background(&self) {
        self.service.lock().ended_work = EndedWork::Unkept;
    }
}
