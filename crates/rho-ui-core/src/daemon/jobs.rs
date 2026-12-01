//! The daemon's jobs, read once ([`Daemon::jobs`]) or followed
//! ([`Daemon::follow_jobs`]): a daemon that names `job_changes` pushes
//! what changes in its list (`rho/job/changed`), and an earlier one is
//! polled.
//!
//! Neither kind pushes the sessions' background work
//! (`rho/session/background/list`), which says what a session whose turn
//! ended still waits on. A followed list reads it again when a job's state
//! changes, as when a turn ends and when one starts to give the model a
//! result, and whenever the app says its timer ran out while a session
//! waits on such work.

use std::sync::{Arc, Mutex, PoisonError};

use futures::{channel::mpsc, StreamExt};
use rho_protocol::{
    methods, ErrorCode, FinishedJobs, JobChangedParams, JobListParams, JobListQuery,
    JobListResponse, ListedSessionBackground, SessionBackgroundListParams,
};

use super::{Daemon, DaemonError};
use crate::jobs::{awaiting, Jobs};

impl Daemon {
    /// Lists the daemon's jobs once: the sessions with work under way,
    /// whichever client started them (a turn running or queued, a request
    /// waiting for a person, or background work still under way after the
    /// turn that started it), and the runs each session started. To keep
    /// them current, use [`Self::follow_jobs`].
    ///
    /// The job list says nothing of the processes a session's turn left
    /// running, so this reads every session's background work too, and
    /// counts what the session waits on (`awaited`), not a server it keeps
    /// running. A daemon from before that list (`MethodNotFound`), or one
    /// that doesn't say what is awaited, shows only the subagent and
    /// workflow runs.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects either request or the connection is gone.
    pub async fn jobs(&self) -> Result<Jobs, DaemonError> {
        let (list, background) = futures::future::join(
            self.client.request::<methods::JobList>(&JobListParams {}),
            self.background(),
        )
        .await;
        Ok(Jobs::from_list(list?.jobs, &background?))
    }

    /// Follows the daemon's jobs on this connection, finished ones
    /// included: the sidebar finds a job's starter among them, and the
    /// background panel a run's end. Follow once per connection: the
    /// changes of an earlier follow on it could land in a later one.
    ///
    /// The feed holds nothing until its first [`JobFeed::refresh`]. A
    /// daemon without `job_changes` pushes nothing: then each refresh lists
    /// its jobs again.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone;
    /// then it follows nothing.
    pub async fn follow_jobs(&self) -> Result<JobFeed, DaemonError> {
        let mut feed = JobFeed {
            daemon: self.clone(),
            list: JobListResponse { jobs: Vec::new() },
            background: Vec::new(),
            changes: None,
            stale: true,
        };
        if self.info.pushes_jobs {
            // Routed before asking, so no change sent after the answer is
            // lost.
            let changes = self.jobs_route.follow();
            let query = JobListQuery::following(FinishedJobs::Include);
            feed.list = self
                .client
                .request::<methods::JobListQueried>(&query)
                .await?;
            feed.changes = Some(changes);
        }
        Ok(feed)
    }

    /// Every loaded session's background work; none from a daemon that
    /// predates the list.
    async fn background(&self) -> Result<Vec<ListedSessionBackground>, DaemonError> {
        let params = SessionBackgroundListParams {};
        match self
            .client
            .request::<methods::SessionBackgroundListAnswered>(&params)
            .await
        {
            Ok(background) => Ok(background.sessions),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(Vec::new()),
            Err(error) => Err(error.into()),
        }
    }
}

/// The daemon's jobs, kept current: by the changes the daemon pushes, or
/// by listing them again from one that pushes none. A caller loops:
/// [`Self::refresh`], show [`Self::jobs`], then wait for [`Self::changed`]
/// or its own timer, calling [`Self::elapsed`] when the timer wins.
pub struct JobFeed {
    daemon: Daemon,
    /// The jobs, as the last listing and the changes since left them.
    list: JobListResponse,
    /// Each loaded session's background work, as last read.
    background: Vec<ListedSessionBackground>,
    /// The changes the daemon pushes; `None` from one that pushes none.
    changes: Option<mpsc::UnboundedReceiver<JobChangedParams>>,
    /// Whether the next [`Self::refresh`] has something to read: the
    /// whole list from a daemon that pushes none, else the background work.
    stale: bool,
}

impl std::fmt::Debug for JobFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobFeed")
            .field("jobs", &self.list.jobs.len())
            .field("pushed", &self.is_pushed())
            .field("stale", &self.stale)
            .finish_non_exhaustive()
    }
}

impl JobFeed {
    /// The jobs as they are now.
    pub fn jobs(&self) -> Jobs {
        Jobs::from_list(self.list.jobs.clone(), &self.background)
    }

    /// Whether the daemon pushes what changes. Without it, a caller lists
    /// again on a timer: [`Self::elapsed`], then [`Self::refresh`].
    pub fn is_pushed(&self) -> bool {
        self.changes.is_some()
    }

    /// Waits for the daemon's next change and applies it, with every one
    /// already queued behind it. A change to a job's state, which a turn's
    /// start or end is, leaves the background work to read again at the
    /// next [`Self::refresh`]. Never resolves for a daemon that pushes
    /// none. Cancelling it loses no change.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Closed`] once the connection has ended.
    pub async fn changed(&mut self) -> Result<(), DaemonError> {
        let Some(changes) = self.changes.as_mut() else {
            return futures::future::pending().await;
        };
        let first = changes.next().await.ok_or(DaemonError::Closed)?;
        // A connection that ended after these says so at the next wait.
        let queued = std::iter::from_fn(|| changes.try_recv().ok());
        for changed in std::iter::once(first).chain(queued) {
            self.stale |= moves_states(&self.list, &changed);
            self.list.apply(changed);
        }
        Ok(())
    }

    /// The caller's timer ran out with no change: from a daemon that
    /// pushes none, the list is due again; else the background work is,
    /// while a session waits on some that only it shows, such as a task
    /// process, in case that work ended with no turn to say so.
    pub fn elapsed(&mut self) {
        self.stale |= !self.is_pushed() || !awaiting(&self.background).is_empty();
    }

    /// Reads again what is due ([`Self::changed`], [`Self::elapsed`]); a
    /// new feed reads everything. Nothing is due otherwise.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects a request or the connection is gone; what
    /// was due stays due.
    pub async fn refresh(&mut self) -> Result<(), DaemonError> {
        if !self.stale {
            return Ok(());
        }
        if self.is_pushed() {
            self.background = self.daemon.background().await?;
        } else {
            let (list, background) = futures::future::join(
                self.daemon
                    .client
                    .request::<methods::JobList>(&JobListParams {}),
                self.daemon.background(),
            )
            .await;
            (self.list, self.background) = (list?, background?);
        }
        self.stale = false;
        Ok(())
    }
}

/// Whether `changed` adds or removes a job of `list`, or moves one to
/// another state.
fn moves_states(list: &JobListResponse, changed: &JobChangedParams) -> bool {
    !changed.removed.is_empty()
        || changed.jobs.iter().any(|job| {
            list.jobs
                .iter()
                .find(|listed| listed.id == job.id)
                .is_none_or(|listed| listed.state != job.state)
        })
}

/// Where this connection's `rho/job/changed` goes: to the feed that
/// follows the job list, once one does. Shared by the [`Daemon`] that
/// follows and the [`super::DaemonEvents`] that receives them.
#[derive(Clone, Debug, Default)]
pub(crate) struct JobsRoute(Arc<Mutex<Option<mpsc::UnboundedSender<JobChangedParams>>>>);

impl JobsRoute {
    /// Sends the changes to the receiver this returns from now on, in
    /// place of any earlier one.
    fn follow(&self) -> mpsc::UnboundedReceiver<JobChangedParams> {
        let (sender, receiver) = mpsc::unbounded();
        *self.lock() = Some(sender);
        receiver
    }

    /// Hands `changed` to the feed, if one follows the jobs.
    pub(crate) fn send(&self, changed: JobChangedParams) {
        let mut route = self.lock();
        if route
            .as_ref()
            .is_some_and(|sender| sender.unbounded_send(changed).is_err())
        {
            // The feed is gone.
            *route = None;
        }
    }

    /// The connection ended: the feed's wait says so.
    pub(crate) fn close(&self) {
        *self.lock() = None;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<mpsc::UnboundedSender<JobChangedParams>>> {
        // Each use replaces or reads the sender whole, so a panic can't
        // leave it half-written.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
