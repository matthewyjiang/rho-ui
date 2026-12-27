//! Following one machine's daemon for the session list, as rho-ui's
//! desktop follows it for its sidebar (`app/jobs.rs`): its jobs as
//! rho-ui-core's `JobFeed` says, refreshed when it pushes a change or its
//! timer runs out ([`JobFeed::next_wait`]), and its saved sessions again
//! whenever the sessions at work change, as a turn that started or ended
//! may have saved one, or when asked, as after a mark changed.

use std::{
    collections::{BTreeSet, HashMap},
    sync::Mutex,
    time::{Duration, Instant},
};

use rho_ui_core::{
    BranchLookup, Daemon, DaemonError, FeedWait, JobFeed, Jobs, PullRequestError, SessionId,
    SessionListing, SessionPullRequests,
};
use tokio::sync::{watch, Notify};

use crate::lock;

/// What one read of a machine's daemon says: its jobs, its saved sessions
/// when they were listed again.
pub(crate) struct Read {
    pub(super) jobs: Jobs,
    pub(super) saved: Option<SessionListing>,
    /// Why what it reads is not current, when one part failed and the rest
    /// was read: the list keeps this, stale.
    pub(crate) failed: Option<String>,
}

/// A list of sessions' pull requests, with how many events each session
/// had sent when it was asked. An event since may be newer than the answer.
pub(crate) struct PullRequestList {
    pub(crate) asked: HashMap<SessionId, u64>,
    pub(crate) sets: Vec<(SessionId, SessionPullRequests)>,
}

/// Follows the job list on `daemon`, with the saved sessions, and gives
/// `report` each read, or why it failed, until the connection ends. Each
/// note on `relist` lists the saved sessions again at once, as after a
/// mark changed, however many came meanwhile.
pub(crate) async fn follow(
    daemon: &Daemon,
    relist: &Notify,
    pull_request_events: &Mutex<HashMap<SessionId, u64>>,
    report: impl Fn(Result<Read, String>),
    enrich: impl Fn(PullRequestList),
) {
    // Only the latest membership matters. A slow PR lookup must not hold
    // back either the first list or subsequent changes to it.
    let (sessions, mut latest) = watch::channel(Vec::new());
    let enrichments = async {
        let mut reads = PullRequestReads::default();
        loop {
            tokio::select! {
                changed = latest.changed() => if changed.is_err() { return; },
                () = sleep(reads.due_in()) => {}
            }
            let ids = latest.borrow_and_update().clone();
            if let Some(list) = reads.read(daemon, &ids, pull_request_events).await {
                if *latest.borrow() == ids {
                    enrich(list);
                }
            }
        }
    };
    tokio::select! {
        () = follow_lists(daemon, relist, sessions, report) => {}
        () = enrichments => {}
    }
}

async fn follow_lists(
    daemon: &Daemon,
    relist: &Notify,
    sessions: watch::Sender<Vec<SessionId>>,
    report: impl Fn(Result<Read, String>),
) {
    let mut feed = loop {
        match daemon.follow_jobs().await {
            Ok(feed) => break feed,
            // The connection's loop says it ended.
            Err(DaemonError::Closed) => return,
            Err(error) => {
                report(Err(error.to_string()));
                tokio::time::sleep(JobFeed::POLL).await;
            }
        }
    };
    // The sessions at work when the saved ones were last listed; none
    // before the first listing.
    let mut working = None;
    let mut saved_sessions = BTreeSet::new();
    let mut awaited = AwaitedRead::default();
    loop {
        let read = read(
            daemon,
            &mut feed,
            &mut working,
            &mut saved_sessions,
            &sessions,
        )
        .await;
        let waiting: Result<(), &DaemonError> = match &read {
            Ok((_, None)) => Ok(()),
            Ok((_, Some(error))) | Err(error) => Err(error),
        };
        let wait = feed.next_wait(&waiting);
        match read {
            Ok((mut read, failed)) => {
                read.failed = failed.map(|error| error.to_string());
                report(Ok(read));
            }
            Err(DaemonError::Closed) => return,
            Err(error) => report(Err(error.to_string())),
        }
        let woke = match wait {
            FeedWait::Timer(wait) => tokio::select! {
                () = tokio::time::sleep(wait) => Woke::Timer,
                () = relist.notified() => Woke::Relist,
            },
            FeedWait::Changed(timer) => tokio::select! {
                changed = feed.changed() => if changed.is_ok() { Woke::Changed } else { Woke::Closed },
                () = sleep(awaited.due_in(timer)) => Woke::Timer,
                () = relist.notified() => Woke::Relist,
            },
        };
        match woke {
            Woke::Closed => return,
            Woke::Changed => {}
            Woke::Timer => {
                awaited = AwaitedRead::default();
                feed.elapsed();
            }
            // A relist restarts the wait, so what its timer would have
            // made due is due now too.
            Woke::Relist => {
                awaited = AwaitedRead::default();
                feed.elapsed();
                working = None;
            }
        }
    }
}

/// When the background work a session waits on is read again. The jobs'
/// changes don't put it off: on a busy machine they come more often than it
/// is due.
#[derive(Debug, Default)]
struct AwaitedRead {
    due: Option<tokio::time::Instant>,
}

impl AwaitedRead {
    /// How long until it is due, `wait` after it was first asked for; never
    /// while the feed sets no `wait`.
    fn due_in(&mut self, wait: Option<Duration>) -> Option<Duration> {
        let now = tokio::time::Instant::now();
        self.due = wait.map(|wait| self.due.unwrap_or(now + wait));
        self.due.map(|due| due.saturating_duration_since(now))
    }
}

/// What ended a wait between reads.
enum Woke {
    /// The daemon pushed a change.
    Changed,
    /// The feed closed with the connection.
    Closed,
    /// The feed's timer ran out.
    Timer,
    /// The saved sessions are to be listed again.
    Relist,
}

/// Reads what is due of `feed`, and the saved sessions when the sessions
/// at work changed since `working`, as a turn that started or ended may
/// have saved one. What failed stays due, but what did read is still
/// reported: a background list or a saved list that the daemon refuses
/// leaves the jobs it answered on screen, stale, rather than emptying or
/// freezing the list. A mark changed on a session the phone doesn't
/// follow waits for the next of these, as on the desktop. Only a closed
/// connection is `Err`.
async fn read(
    daemon: &Daemon,
    feed: &mut JobFeed,
    working: &mut Option<BTreeSet<SessionId>>,
    saved_sessions: &mut BTreeSet<SessionId>,
    sessions: &watch::Sender<Vec<SessionId>>,
) -> Result<(Read, Option<DaemonError>), DaemonError> {
    let mut failed = None;
    if let Err(error) = feed.refresh().await {
        if matches!(error, DaemonError::Closed) {
            return Err(error);
        }
        failed = Some(error);
    }
    let jobs = feed.jobs();
    let active: BTreeSet<SessionId> = (jobs.active.iter())
        .map(|job| job.session().clone())
        .collect();
    // A started worker's job can still contribute linked PRs after its
    // worktree disappears. Only active jobs drive saved-session relisting.
    let mut now = active.clone();
    now.extend(
        jobs.children
            .iter()
            .filter(|(_, child)| !child.is_delegated())
            .map(|(id, _)| id.clone()),
    );
    let mut saved = None;
    if working.as_ref() != Some(&active) {
        match daemon.list_sessions().await {
            Ok(listed) => {
                *working = Some(active);
                *saved_sessions = listed
                    .sessions
                    .iter()
                    .map(|session| session.id().clone())
                    .collect();
                saved = Some(listed);
            }
            Err(error) if matches!(error, DaemonError::Closed) => return Err(error),
            Err(error) => {
                failed.get_or_insert(error);
            }
        }
    }
    let ids: Vec<_> = saved_sessions.union(&now).cloned().collect();
    if *sessions.borrow() != ids {
        sessions.send_replace(ids);
    }
    Ok((
        Read {
            jobs,
            saved,
            failed: None,
        },
        failed,
    ))
}

/// How often the listed sessions' pull requests are listed again: rho-ui's
/// desktop's minute, five times inside the daemon's five-minute lease.
const PULL_REQUESTS_EVERY: Duration = Duration::from_secs(60);

/// How often they are listed instead while one is still being looked up:
/// rho-ui's desktop's five seconds.
const LOOKING_EVERY: Duration = Duration::from_secs(5);

/// When the listed sessions' pull requests were last read on this
/// connection, and whether the daemon serves them.
// rho-ui-core: rho-ui's desktop owns this re-reading (`pull_requests.rs`,
// `MachinePrs`): which sessions to list, when a lookup is due again, and
// how a list answer older than an event is left out.
#[derive(Debug, Default)]
struct PullRequestReads {
    last: Option<Instant>,
    /// The sessions the last list named: a row new to the list is read at
    /// once, not when the last list's minute runs out.
    listed: BTreeSet<SessionId>,
    unserved: bool,
    looking: bool,
}

impl PullRequestReads {
    /// When the next list is due; never from a daemon that doesn't serve
    /// it. The follow loop wakes for it even while the jobs push nothing.
    fn due_in(&self) -> Option<Duration> {
        if self.unserved || self.listed.is_empty() {
            return None;
        }
        let period = if self.looking {
            LOOKING_EVERY
        } else {
            PULL_REQUESTS_EVERY
        };
        Some(match self.last {
            None => Duration::ZERO,
            Some(last) => period.saturating_sub(last.elapsed()),
        })
    }

    /// The pull requests of `sessions`, when due: at once the first time,
    /// then as rho-ui's desktop reissues its list. A failure leaves what
    /// the machine last said and is tried again after the usual minute;
    /// a daemon from before pull requests is never asked again on this
    /// connection.
    async fn read(
        &mut self,
        daemon: &Daemon,
        sessions: &[SessionId],
        events: &Mutex<HashMap<SessionId, u64>>,
    ) -> Option<PullRequestList> {
        let listed: BTreeSet<SessionId> = sessions.iter().cloned().collect();
        if listed != self.listed {
            self.listed = listed;
            self.last = None;
        }
        if self.unserved || self.listed.is_empty() {
            return None;
        }
        let period = if self.looking {
            LOOKING_EVERY
        } else {
            PULL_REQUESTS_EVERY
        };
        if self.last.is_some_and(|last| last.elapsed() < period) {
            return None;
        }
        let asked = lock(events).clone();
        let answer = daemon.list_pull_requests(sessions).await;
        self.last = Some(Instant::now());
        match answer {
            Ok(sets) => {
                self.looking = sets.iter().any(|(_, set)| still_looking(set));
                Some(PullRequestList { asked, sets })
            }
            Err(PullRequestError::Unserved) => {
                self.unserved = true;
                None
            }
            Err(PullRequestError::Invalid(_) | PullRequestError::Daemon(_)) => None,
        }
    }
}

/// Whether the daemon is still looking up something of `set`, with no
/// trouble to say why it can't: it will have an answer in seconds.
fn still_looking(set: &SessionPullRequests) -> bool {
    let branch = set.branch.as_ref().is_some_and(|branch| {
        matches!(branch.lookup, BranchLookup::Looking) && branch.trouble.is_none()
    });
    let linked = set
        .linked
        .iter()
        .any(|linked| linked.summary.is_none() && linked.trouble.is_none());
    branch || linked
}

/// Sleeps for `wait`, or forever.
async fn sleep(wait: Option<Duration>) {
    match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes that come more often than background work is read again don't
    /// put that read off, and the next session to wait has its whole time.
    #[tokio::test(start_paused = true)]
    async fn changes_do_not_put_the_awaited_read_off() {
        let secs = |secs| Some(Duration::from_secs(secs));
        let mut awaited = AwaitedRead::default();
        for (wait, left) in [
            (secs(10), secs(10)),
            (secs(10), secs(6)),
            (secs(10), secs(2)),
            (secs(10), secs(0)),
            (None, None),
            (secs(10), secs(10)),
        ] {
            assert_eq!(awaited.due_in(wait), left);
            tokio::time::advance(Duration::from_secs(4)).await;
        }
    }
}
