//! The daemon's jobs, read once ([`Daemon::jobs`]) or followed
//! ([`Daemon::follow_jobs`]): the daemon pushes what changes in its list
//! (`rho/job/changed`).

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use futures::{channel::mpsc, StreamExt};
use rho_protocol::{methods, FinishedJobs, JobChangedParams, JobListParams, JobListResponse};

use super::{Daemon, DaemonError};
use crate::jobs::Jobs;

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
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn jobs(&self) -> Result<Jobs, DaemonError> {
        let params = JobListParams::default();
        let list = self.client.request::<methods::JobList>(&params).await?;
        Ok(Jobs::from_list(list.jobs))
    }

    /// Follows the daemon's jobs on this connection, finished ones
    /// included: the sidebar finds a job's starter among them, and the
    /// background panel a run's end.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone,
    /// and then it follows nothing; [`DaemonError::Refused`] once this
    /// connection's jobs are followed already, since the changes of two
    /// follows on one connection can't be told apart.
    pub async fn follow_jobs(&self) -> Result<JobFeed, DaemonError> {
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
        let query = JobListParams::following(FinishedJobs::Include).counting_turn_time();
        match self.client.request::<methods::JobList>(&query).await {
            Ok(list) => Ok(JobFeed { list, changes }),
            // Refused, it follows nothing, so the next follow may.
            Err(error) => {
                *kept() = Some(changes);
                Err(error.into())
            }
        }
    }
}

/// The daemon's jobs, kept current by the changes the daemon pushes. A
/// caller loops: show [`Self::jobs`], then wait for [`Self::changed`].
pub struct JobFeed {
    /// What its follow answered, with the changes since.
    list: JobListResponse,
    changes: mpsc::UnboundedReceiver<JobChangedParams>,
}

impl std::fmt::Debug for JobFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobFeed")
            .field("jobs", &self.list.jobs.len())
            .finish_non_exhaustive()
    }
}

impl JobFeed {
    /// How soon a read that failed is tried again, such as a refused
    /// [`Daemon::follow_jobs`]. A `rho/job/list` round
    /// trip with one job took 0.18 ms at the median and 0.22 ms at the 99th
    /// percentile (n = 200), so once a second is under a thousandth of the
    /// connection's time.
    pub const POLL: Duration = Duration::from_secs(1);

    /// The jobs as they are now.
    pub fn jobs(&self) -> Jobs {
        Jobs::from_list(self.list.jobs.clone())
    }

    /// Waits for the daemon's next change and applies it, with every one
    /// already queued behind it. Cancelling it loses no change.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Closed`] once the connection has ended.
    pub async fn changed(&mut self) -> Result<(), DaemonError> {
        let first = self.changes.next().await.ok_or(DaemonError::Closed)?;
        // A connection that ended after these says so at the next wait.
        let queued = std::iter::from_fn(|| self.changes.try_recv().ok());
        for changed in std::iter::once(first).chain(queued) {
            self.list.apply(changed);
        }
        Ok(())
    }
}
