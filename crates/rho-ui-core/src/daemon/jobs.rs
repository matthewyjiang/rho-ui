//! The daemon's jobs, read once ([`Daemon::jobs`]) or followed
//! ([`Daemon::follow_jobs`]): a daemon that names `job_changes` pushes
//! what changes in its list (`rho/job/changed`), and an earlier one is
//! polled.
//!
//! Neither kind pushes the sessions' background work
//! (`rho/session/background/list`), which says what a session whose turn
//! ended still waits on. A followed list reads it again when a job's state
//! changes, as when a turn ends and when one starts to give the model a
//! result, and every [`JobFeed::AWAITED_POLL`] while a session waits on
//! such work. The read holds back only a job that ended, as until then the
//! session may seem done while it waits on work.

use std::{
    collections::HashMap,
    fmt,
    future::Future,
    sync::{Arc, Mutex, PoisonError},
    task::{Context, Poll},
    time::Duration,
};

use futures::{
    channel::mpsc,
    future::{poll_fn, LocalBoxFuture},
    FutureExt as _, StreamExt as _,
};
use rho_protocol::{
    methods, ErrorCode, FinishedJobs, JobChangedParams, JobId, JobListParams, JobListQuery,
    JobListResponse, JobState, JobSummary, ListedSessionBackground, SessionBackgroundListParams,
    SessionId,
};

use super::{Daemon, DaemonError};
use crate::jobs::{awaiting, Jobs};

/// The changes to the job list a connection receives, which
/// [`super::DaemonEvents`] sends on as they arrive: kept for the
/// connection's one [`Daemon::follow_jobs`], which takes them.
pub(crate) type JobChanges = Arc<Mutex<Option<mpsc::UnboundedReceiver<JobChangedParams>>>>;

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
        let (list, background) = self.list_jobs().await?;
        Ok(Jobs::from_list(list.jobs, &background.unwrap_or_default()))
    }

    /// Follows the daemon's jobs on this connection, finished ones
    /// included: the sidebar finds a job's starter among them, and the
    /// background panel a run's end. The feed waits by `timer`, which ends
    /// after the time given.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone,
    /// and then it follows nothing; [`DaemonError::Refused`] once this
    /// connection's jobs are followed already, since the changes of two
    /// follows on one connection can't be told apart.
    pub async fn follow_jobs<T>(
        &self,
        timer: impl Fn(Duration) -> T + 'static,
    ) -> Result<JobFeed, DaemonError>
    where
        T: Future<Output = ()> + 'static,
    {
        let (list, changes) = if self.info.pushes_jobs() {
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
            // The changes arrive only after the answer, and wait for the
            // feed in `changes` meanwhile.
            let query = JobListQuery::following(FinishedJobs::Include);
            match self.client.request::<methods::JobListQueried>(&query).await {
                Ok(list) => (list, Some(changes)),
                // Refused, it follows nothing, so the next follow may.
                Err(error) => {
                    *kept() = Some(changes);
                    return Err(error.into());
                }
            }
        } else {
            (JobListResponse { jobs: Vec::new() }, None)
        };
        Ok(JobFeed {
            daemon: self.clone(),
            timer: Box::new(move |wait| timer(wait).boxed_local()),
            list,
            changes,
            background: Vec::new(),
            serves_background: true,
            is_ready: false,
            ended: HashMap::new(),
            is_due: true,
            reading: None,
            pause: None,
            limit: None,
            failure: None,
        })
    }

    /// The whole job list, read once, and every loaded session's
    /// background work.
    async fn list_jobs(
        &self,
    ) -> Result<(JobListResponse, Option<Vec<ListedSessionBackground>>), DaemonError> {
        let (list, background) = futures::future::join(
            self.client.request::<methods::JobList>(&JobListParams {}),
            self.background(),
        )
        .await;
        Ok((list?, background?))
    }

    /// Every loaded session's background work; `None` from a daemon that
    /// predates the list.
    async fn background(&self) -> Result<Option<Vec<ListedSessionBackground>>, DaemonError> {
        let params = SessionBackgroundListParams {};
        match self
            .client
            .request::<methods::SessionBackgroundListAnswered>(&params)
            .await
        {
            Ok(background) => Ok(Some(background.sessions)),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

/// The daemon's jobs, kept current: by the changes the daemon pushes, or
/// by listing them again from one that pushes none. A caller loops: show
/// [`Self::jobs`] and [`Self::failure`], then wait for [`Self::next`].
pub struct JobFeed {
    daemon: Daemon,
    timer: Box<dyn Fn(Duration) -> Timer>,
    list: JobListResponse,
    /// What the daemon pushes; `None` from one that pushes nothing.
    changes: Option<mpsc::UnboundedReceiver<JobChangedParams>>,
    /// Each loaded session's background work, as last read.
    background: Vec<ListedSessionBackground>,
    serves_background: bool,
    /// Whether [`Self::jobs`] may show the list, which waits for the first
    /// read, or for [`Self::HOLD_LIMIT`] at most.
    is_ready: bool,
    /// The jobs that ended since the last read was asked for, shown as
    /// they were until one asked for afterwards answers.
    ended: HashMap<JobId, Ended>,
    /// Whether something is to be read once `reading` and `pause` allow.
    is_due: bool,
    reading: Option<LocalBoxFuture<'static, Result<Read, DaemonError>>>,
    /// Runs until the next read.
    pause: Option<Timer>,
    /// Runs while something is held back.
    limit: Option<Timer>,
    failure: Option<DaemonError>,
}

type Timer = LocalBoxFuture<'static, ()>;

/// What a read answered.
struct Read {
    /// The jobs, from a daemon that pushes nothing.
    list: Option<JobListResponse>,
    /// `None` from a daemon that predates the background list.
    background: Option<Vec<ListedSessionBackground>>,
}

/// A job that ended, held back.
struct Ended {
    /// The job before; `None` if the list first named it when it was over.
    was: Option<JobSummary>,
    session: Option<SessionId>,
    /// Whether the read under way was asked for after the end.
    is_asked: bool,
}

impl fmt::Debug for JobFeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JobFeed")
            .field("jobs", &self.list.jobs.len())
            .field("pushed", &self.changes.is_some())
            .field("ended", &self.ended.len())
            .finish_non_exhaustive()
    }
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
    /// sessions' background work while one waits on some, such as a task
    /// process: work that
    /// ends starts a turn, a pushed change that reads it again, but work
    /// whose results are held ends with none. One read of it was 83 bytes
    /// asked and 888 answered on a daemon with two sessions' work listed,
    /// so asking every 10 s is about 0.8 kbit/s while work runs, under the
    /// 1 kbit/s an idle connection may take, and nothing at all once it
    /// ends.
    pub const AWAITED_POLL: Duration = Duration::from_secs(10);

    /// How long a job that ended, or the first list, waits for the
    /// background work before it shows without.
    pub const HOLD_LIMIT: Duration = Duration::from_secs(10);

    /// The jobs as they are now, but for one that ended: it stays as it
    /// was until the daemon has said whether its session waits on
    /// background work. `None` until there is a list to show.
    pub fn jobs(&self) -> Option<Jobs> {
        if !self.is_ready {
            return None;
        }
        let jobs = self.list.jobs.iter().filter_map(|job| {
            let held = self.ended.get(&job.id);
            held.map_or(Some(job), |ended| ended.was.as_ref()).cloned()
        });
        Some(Jobs::from_list(jobs.collect(), &self.background))
    }

    /// Why the last read failed, until one succeeds.
    pub fn failure(&self) -> Option<&DaemonError> {
        self.failure.as_ref()
    }

    /// Waits until [`Self::jobs`] or [`Self::failure`] may say something
    /// new. Cancelling it loses nothing.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Closed`] once the connection has ended.
    pub async fn next(&mut self) -> Result<(), DaemonError> {
        poll_fn(|cx| self.poll_next(cx)).await
    }

    fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), DaemonError>> {
        let mut is_new = false;
        while let Some(changes) = &mut self.changes {
            match changes.poll_next_unpin(cx) {
                Poll::Ready(Some(changed)) => {
                    self.apply(changed);
                    is_new = true;
                }
                // What came before the end shows first.
                Poll::Ready(None) if is_new => break,
                Poll::Ready(None) => return Poll::Ready(Err(DaemonError::Closed)),
                Poll::Pending => break,
            }
        }
        if is_over(&mut self.pause, cx) {
            self.is_due = true;
        }
        if self.is_due && self.pause.is_none() && self.reading.is_none() {
            self.read();
        }
        let answer = self.reading.as_mut().map(|reading| reading.poll_unpin(cx));
        if let Some(Poll::Ready(answer)) = answer {
            self.reading = None;
            match answer {
                Ok(read) => self.answered(read),
                Err(DaemonError::Closed) => return Poll::Ready(Err(DaemonError::Closed)),
                Err(error) => self.failed(error),
            }
            is_new = true;
        }
        if self.is_ready && self.ended.is_empty() {
            self.limit = None;
        } else if self.limit.is_none() {
            self.limit = Some((self.timer)(Self::HOLD_LIMIT));
        }
        if is_over(&mut self.limit, cx) {
            self.is_ready = true;
            self.ended.clear();
            is_new = true;
        }
        if is_new {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }

    /// Applies what the daemon pushed. A change to a job's state, which a
    /// turn's start or end is, leaves the background work to read again,
    /// though it doesn't hurry a read that failed.
    fn apply(&mut self, changed: JobChangedParams) {
        if self.serves_background && moves_states(&self.list, &changed) {
            self.is_due = true;
            if self.failure.is_none() {
                self.pause = None;
            }
        }
        for id in &changed.removed {
            self.ended.remove(id);
        }
        for job in &changed.jobs {
            if job.state.in_progress() {
                // Its session is at work again, whatever ended before.
                self.ended.retain(|id, ended| {
                    *id != job.id && (ended.session.is_none() || ended.session != job.session)
                });
            } else if self.serves_background && !self.ended.contains_key(&job.id) {
                let was = self.list.jobs.iter().find(|listed| listed.id == job.id);
                let is_end = was.map_or(job.state != JobState::Idle, |was| was.state.in_progress());
                if is_end {
                    let ended = Ended {
                        was: was.cloned(),
                        session: job.session.clone(),
                        is_asked: false,
                    };
                    self.ended.insert(job.id.clone(), ended);
                }
            }
        }
        self.list.apply(changed);
    }

    /// Asks for what is due.
    fn read(&mut self) {
        self.is_due = false;
        for ended in self.ended.values_mut() {
            ended.is_asked = true;
        }
        let daemon = self.daemon.clone();
        self.reading = Some(if self.changes.is_some() {
            async move {
                let background = daemon.background().await?;
                Ok(Read {
                    list: None,
                    background,
                })
            }
            .boxed_local()
        } else {
            async move {
                let (list, background) = daemon.list_jobs().await?;
                Ok(Read {
                    list: Some(list),
                    background,
                })
            }
            .boxed_local()
        });
    }

    fn answered(&mut self, read: Read) {
        self.failure = None;
        self.is_ready = true;
        // The time a job ended since may be held starts now.
        self.limit = None;
        if let Some(list) = read.list {
            self.list = list;
        }
        if let Some(background) = read.background {
            self.background = background;
            self.ended.retain(|_, ended| !ended.is_asked);
        } else {
            self.serves_background = false;
            self.ended.clear();
            self.is_due = false;
        }
        let pause = if self.changes.is_none() {
            Some(Self::POLL)
        } else if !self.is_due && !awaiting(&self.background).is_empty() {
            Some(Self::AWAITED_POLL)
        } else {
            None
        };
        self.pause = pause.map(&self.timer);
    }

    fn failed(&mut self, error: DaemonError) {
        self.failure = Some(error);
        for ended in self.ended.values_mut() {
            ended.is_asked = false;
        }
        self.is_due = true;
        self.pause = Some((self.timer)(Self::POLL));
    }
}

/// Whether `timer` ran and is over, which clears it.
fn is_over(timer: &mut Option<Timer>, cx: &mut Context<'_>) -> bool {
    let is_over = timer
        .as_mut()
        .is_some_and(|timer| timer.poll_unpin(cx).is_ready());
    if is_over {
        *timer = None;
    }
    is_over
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
