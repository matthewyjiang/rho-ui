//! The daemon's jobs, read once ([`Daemon::jobs`]) or followed
//! ([`Daemon::follow_jobs`]): a daemon that names `job_changes` pushes
//! what changes in its list (`rho/job/changed`), and an earlier one is
//! polled.
//!
//! What a session waits on once its turn ended is in the sessions'
//! background work (`rho/session/background/list`), which neither kind
//! pushes. A job may say its session is settled, and so waits on nothing:
//! then a followed list reads that work only as a session comes to rest
//! unsettled. From a daemon whose jobs don't say, it reads it again when any
//! job's state changes. Either way it does whenever the app says its timer
//! ran out while a session waits on such work.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use futures::{channel::mpsc, StreamExt};
use rho_protocol::{
    methods, ErrorCode, FinishedJobs, JobChangedParams, JobListParams, JobListQuery,
    JobListResponse, JobSummary, ListedSessionBackground, SessionBackgroundListParams,
};

use web_time::Instant;

use super::{Daemon, DaemonError};
use crate::jobs::{activity, awaiting, Jobs};

/// The changes to the job list a connection receives, which
/// [`super::DaemonEvents`] sends on as they arrive: kept for the
/// connection's one [`Daemon::follow_jobs`], which takes them.
pub(crate) type JobChanges = Arc<Mutex<Option<mpsc::UnboundedReceiver<JobChangedParams>>>>;

impl Daemon {
    /// Lists the daemon's jobs once: the sessions with work under way,
    /// whichever client started them (a turn running or queued, a request
    /// waiting for a person, or background work still under way after the
    /// turn that started it), and the runs each session started. To keep
    /// them current, use [`Self::follow_jobs`], which also shows a
    /// session that waits on a process its turn left running.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn jobs(&self) -> Result<Jobs, DaemonError> {
        let list = self.client.request::<methods::JobList>(&JobListParams {});
        Ok(Jobs::from_list(list.await?.jobs, &[]))
    }

    /// Follows the daemon's jobs on this connection, finished ones
    /// included: the sidebar finds a job's starter among them, and the
    /// background panel a run's end. The feed holds nothing until its first
    /// [`JobFeed::refresh`]. A daemon without `job_changes` pushes nothing:
    /// then each refresh lists its jobs again.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone,
    /// and then it follows nothing; [`DaemonError::Refused`] once this
    /// connection's jobs are followed already, since the changes of two
    /// follows on one connection can't be told apart.
    pub async fn follow_jobs(&self) -> Result<JobFeed, DaemonError> {
        let source = if self.info.pushes_jobs() {
            let kept = || {
                self.job_changes
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
            };
            let Some(changes) = kept().take() else {
                return Err(DaemonError::Refused(
                    "this connection follows Rho's jobs already".to_owned(),
                ));
            };
            // The session list counts running turns' time on by itself.
            // The changes arrive only after the answer, and wait for the
            // feed in `changes` meanwhile.
            let query = JobListQuery::following(FinishedJobs::Include).counting_turn_time();
            match self.client.request::<methods::JobListQueried>(&query).await {
                Ok(list) => Source::Pushed { list, changes },
                // Refused, it follows nothing, so the next follow may.
                Err(error) => {
                    *kept() = Some(changes);
                    return Err(error.into());
                }
            }
        } else {
            Source::Polled {
                list: JobListResponse { jobs: Vec::new() },
            }
        };
        Ok(JobFeed {
            daemon: self.clone(),
            source,
            background: Vec::new(),
            stale: true,
            awaited: AwaitedRead::default(),
        })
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
/// [`Self::refresh`], show [`Self::jobs`], then wait as [`Self::next_wait`]
/// says, calling [`Self::elapsed`] when its timer wins. It stops at
/// [`DaemonError::Closed`], from either: the connection has ended.
pub struct JobFeed {
    daemon: Daemon,
    source: Source,
    /// Each loaded session's background work, as last read; none while the
    /// jobs say that no session at rest waits.
    background: Vec<ListedSessionBackground>,
    /// Whether the next [`Self::refresh`] has something to read: the
    /// background work, and from a daemon that pushes nothing the list too.
    stale: bool,
    awaited: AwaitedRead,
}

/// When the background work a session waits on is read again. The jobs'
/// changes don't put it off: on a busy machine they come more often than it
/// is due.
#[derive(Debug, Default)]
struct AwaitedRead {
    due: Option<Instant>,
}

impl AwaitedRead {
    /// How long after `now` it is due, `wait` after it was first asked for;
    /// never while there is no `wait`.
    fn due_in(&mut self, wait: Option<Duration>, now: Instant) -> Option<Duration> {
        self.due = wait.map(|wait| self.due.unwrap_or(now + wait));
        self.due.map(|due| due.saturating_duration_since(now))
    }
}

/// How a [`JobFeed`] keeps its list current.
enum Source {
    /// By the changes the daemon pushes, applied to the list its follow
    /// answered.
    Pushed {
        list: JobListResponse,
        changes: mpsc::UnboundedReceiver<JobChangedParams>,
    },
    /// By listing again, from a daemon that pushes nothing.
    Polled { list: JobListResponse },
}

impl std::fmt::Debug for JobFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobFeed")
            .field("jobs", &self.list().jobs.len())
            .field("pushed", &self.is_pushed())
            .field("stale", &self.stale)
            .finish_non_exhaustive()
    }
}

/// What a [`JobFeed`]'s caller waits on before its next
/// [`JobFeed::refresh`], as [`JobFeed::next_wait`] says. Either way, a
/// timer that runs out is followed by [`JobFeed::elapsed`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedWait {
    /// Its timer alone, for this long: after a read that failed, which a
    /// pushed change shouldn't hurry, or from a daemon that pushes nothing.
    Timer(Duration),
    /// [`JobFeed::changed`], or its timer, when this sets one, if that runs
    /// out first. Changes don't start that timer again.
    Changed(Option<Duration>),
}

impl JobFeed {
    /// How often a daemon that pushes nothing (before rho 3.10) is listed
    /// again, as rho's terminal UI polled at 500 ms before `job_changes`;
    /// and how soon a read that failed is tried again. Against a daemon
    /// built from rho's `daemon-v3` (bf3af5b) holding one job, a
    /// `rho/job/list` round trip took 0.18 ms at the median and 0.22 ms at
    /// the 99th percentile (n = 200), so once a second is under a
    /// thousandth of the connection's time, and a turn another client
    /// starts shows within a second. The list holds every job the daemon
    /// has a record of, so the cost grows with a rho home's history:
    /// measure again before polling faster.
    pub const POLL: Duration = Duration::from_secs(1);

    /// How often a daemon that pushes its job list is asked again for the
    /// sessions' background work while one waits on some
    /// ([`Self::awaits_background`]), such as a task process: work that
    /// ends starts a turn, a pushed change that reads it again, but work
    /// whose results are held ends with none. One read of it was 83 bytes
    /// asked and 888 answered on a daemon with two sessions' work listed,
    /// so asking every 10 s is about 0.8 kbit/s while work runs, under the
    /// 1 kbit/s an idle connection may take, and nothing at all once it
    /// ends.
    pub const AWAITED_POLL: Duration = Duration::from_secs(10);

    /// What to wait on before the next [`Self::refresh`], after `read`:
    /// the feed's refresh, with whatever the caller reads alongside, such
    /// as the saved sessions it lists again when the jobs change. A failed
    /// refresh counts as a failed read whatever `read` says.
    /// [`Self::POLL`] alone after a failed read or from a daemon that
    /// pushes nothing; else the next change, or what is left of
    /// [`Self::AWAITED_POLL`] first while a session
    /// [`Self::awaits_background`]. `now` is the caller's clock.
    pub fn next_wait<T, E>(&mut self, read: &Result<T, E>, now: Instant) -> FeedWait {
        if self.stale || read.is_err() || !self.is_pushed() {
            FeedWait::Timer(Self::POLL)
        } else {
            let wait = self.awaits_background().then_some(Self::AWAITED_POLL);
            FeedWait::Changed(self.awaited.due_in(wait, now))
        }
    }

    /// The jobs as they are now.
    pub fn jobs(&self) -> Jobs {
        Jobs::from_list(self.list().jobs.clone(), &self.background)
    }

    /// Whether the daemon pushes what changes. Without it, a caller lists
    /// again on a timer: [`Self::elapsed`], then [`Self::refresh`].
    pub fn is_pushed(&self) -> bool {
        matches!(self.source, Source::Pushed { .. })
    }

    /// Whether a session waits on running background work that only a
    /// read shows ends, such as a task process; [`Self::elapsed`] reads it
    /// again then.
    pub fn awaits_background(&self) -> bool {
        !awaiting(&self.list().jobs, &self.background).is_empty()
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
        let Source::Pushed { list, changes } = &mut self.source else {
            return futures::future::pending().await;
        };
        let first = changes.next().await.ok_or(DaemonError::Closed)?;
        // A connection that ended after these says so at the next wait.
        let queued = std::iter::from_fn(|| changes.try_recv().ok());
        for changed in std::iter::once(first).chain(queued) {
            self.stale |= changes_waits(list, &changed);
            list.apply(changed);
        }
        Ok(())
    }

    /// The caller's timer ran out with no change: from a daemon that
    /// pushes none, the list is due again; else the background work is,
    /// while [`Self::awaits_background`], in case that work ended with no
    /// turn to say so, as when its results are held.
    pub fn elapsed(&mut self) {
        self.awaited = AwaitedRead::default();
        self.stale |= !self.is_pushed() || self.awaits_background();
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
        if let Source::Polled { list } = &mut self.source {
            let params = JobListParams {};
            *list = (self.daemon.client.request::<methods::JobList>(&params)).await?;
        }
        let jobs = &self.list().jobs;
        let asks = !says_activity(jobs) || jobs.iter().any(may_wait);
        self.background = if asks {
            self.daemon.background().await?
        } else {
            Vec::new()
        };
        self.stale = false;
        Ok(())
    }

    fn list(&self) -> &JobListResponse {
        match &self.source {
            Source::Pushed { list, .. } | Source::Polled { list } => list,
        }
    }
}

/// Whether the daemon says on its sessions' jobs whether they are settled.
fn says_activity(jobs: &[JobSummary]) -> bool {
    jobs.iter().any(|job| activity(job).is_some())
}

/// Whether `job`'s session is at rest but not settled. It may wait on work
/// of its own, or on another session's turn, or be about to settle: only
/// its background work says which.
fn may_wait(job: &JobSummary) -> bool {
    !job.state.in_progress() && activity(job).is_some_and(|activity| !activity.is_settled())
}

/// Whether `changed` leaves the background work to read again: where jobs
/// say whether their sessions are settled, as one comes to rest unsettled,
/// else as a job comes, goes or moves to another state.
fn changes_waits(list: &JobListResponse, changed: &JobChangedParams) -> bool {
    let says = says_activity(&list.jobs);
    let stands = |job: &JobSummary| (job.state, job.updated_at, activity(job));
    !says && !changed.removed.is_empty()
        || changed.jobs.iter().any(|job| {
            let listed = list.jobs.iter().find(|listed| listed.id == job.id);
            if says {
                may_wait(job) && listed.is_none_or(|listed| stands(listed) != stands(job))
            } else {
                listed.is_none_or(|listed| listed.state != job.state)
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes that come more often than background work is read again don't
    /// put that read off, and the next session to wait has its whole time.
    #[test]
    fn changes_do_not_put_the_awaited_read_off() {
        let secs = |secs| Some(Duration::from_secs(secs));
        let mut awaited = AwaitedRead::default();
        let mut now = Instant::now();
        for (wait, left) in [
            (secs(10), secs(10)),
            (secs(10), secs(6)),
            (secs(10), secs(2)),
            (secs(10), secs(0)),
            (None, None),
            (secs(10), secs(10)),
        ] {
            assert_eq!(awaited.due_in(wait, now), left);
            now += Duration::from_secs(4);
        }
    }
}
