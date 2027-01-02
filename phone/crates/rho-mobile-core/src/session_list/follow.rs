//! Following one machine's daemon for the session list, as rho-ui's
//! desktop follows it for its sidebar (`app/jobs.rs`): its jobs as
//! rho-ui-core's `JobFeed` says, refreshed when it pushes a change or its
//! timer runs out ([`JobFeed::next_wait`]), and its saved sessions again
//! whenever the sessions at work change, as a turn that started or ended
//! may have saved one, or as [`Relist`] says.

use std::{
    collections::{BTreeSet, HashMap},
    sync::Mutex,
    time::{Duration, Instant},
};

use rho_ui_core::{
    pull_requests_every, rest_after, Daemon, DaemonError, FeedWait, JobFeed, Jobs,
    PullRequestError, SessionId, SessionListing, SessionPullRequests, PULL_REQUESTS_EVERY,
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
/// `report` each read, or why it failed, until the connection ends. `relist`
/// has the saved sessions listed again.
pub(crate) async fn follow(
    daemon: &Daemon,
    relist: &Relist,
    pull_request_events: &Mutex<HashMap<SessionId, u64>>,
    report: impl Fn(Result<Read, String>),
    enrich: impl Fn(PullRequestList),
) {
    // Only the latest membership matters. A slow PR lookup must not hold
    // back either the first list or subsequent changes to it.
    let (sessions, mut latest) = watch::channel(Vec::new());
    let enrichments = async {
        let mut reads = PullRequestReads::new();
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
    relist: &Relist,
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
    let mut rests = Rests::default();
    loop {
        let began = tokio::time::Instant::now();
        let heard = *relist.changed.borrow();
        let read = read(
            daemon,
            &mut feed,
            &mut working,
            &mut saved_sessions,
            &sessions,
        )
        .await;
        if let Ok((Read { saved: Some(_), .. }, _)) = &read {
            rests.listed(heard, began.elapsed());
        }
        let waiting: Result<(), &DaemonError> = match &read {
            Ok((_, None)) => Ok(()),
            Ok((_, Some(error))) | Err(error) => Err(error),
        };
        let wait = feed.next_wait(&waiting, tokio::time::Instant::now().into_std());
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
                () = relist.now.notified() => Woke::Relist,
                () = rests.over(&relist.changed) => Woke::Rested,
            },
            FeedWait::Changed(timer) => tokio::select! {
                changed = feed.changed() => if changed.is_ok() { Woke::Changed } else { Woke::Closed },
                () = sleep(timer) => Woke::Timer,
                () = relist.now.notified() => Woke::Relist,
                () = rests.over(&relist.changed) => Woke::Rested,
            },
        };
        match woke {
            Woke::Closed => return,
            Woke::Changed => {}
            Woke::Timer => {
                feed.elapsed();
            }
            Woke::Rested => {
                rests.heard = *relist.changed.borrow();
                working = None;
            }
            // A relist restarts the wait, so what its timer would have
            // made due is due now too.
            Woke::Relist => {
                feed.elapsed();
                working = None;
            }
        }
    }
}

/// Has the saved sessions listed again.
#[derive(Debug, Default)]
pub(crate) struct Relist {
    /// At once, as after a change made here.
    pub(crate) now: Notify,
    /// How often the daemon said itself that they changed, which a busy one
    /// may many times a second: once it has rested since the last list.
    pub(crate) changed: watch::Sender<u64>,
}

/// The rest between two lists that only the daemon's word asks for.
#[derive(Debug, Default)]
struct Rests {
    until: Option<tokio::time::Instant>,
    /// How often the daemon had said that they changed as the last list
    /// began, which so has all of those.
    heard: u64,
}

impl Rests {
    /// A list ended that `took` so long and had `heard` so much as it began.
    fn listed(&mut self, heard: u64, took: Duration) {
        self.until = Some(tokio::time::Instant::now() + rest_after(took));
        self.heard = heard;
    }

    /// Waits until the daemon says they `changed`, and has rested.
    async fn over(&self, changed: &watch::Sender<u64>) {
        let mut changed = changed.subscribe();
        // It fails only once the sender is gone, which is borrowed here.
        let _ = changed.wait_for(|said| *said != self.heard).await;
        if let Some(until) = self.until {
            tokio::time::sleep_until(until).await;
        }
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
    /// The daemon said that they changed, and has rested since the last list.
    Rested,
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

/// When the listed sessions' pull requests were last read on this
/// connection, and whether the daemon serves them.
// rho-ui-core: rho-ui's desktop owns this re-reading (`pull_requests.rs`,
// `MachinePrs`): which sessions to list, and how a list answer older than
// an event is left out.
#[derive(Debug)]
struct PullRequestReads {
    last: Option<Instant>,
    /// The sessions the last list named: a row new to the list is read at
    /// once, not when the last list's minute runs out.
    listed: BTreeSet<SessionId>,
    unserved: bool,
    /// How often they are listed, by what was last answered.
    every: Duration,
}

impl PullRequestReads {
    fn new() -> Self {
        Self {
            last: None,
            listed: BTreeSet::new(),
            unserved: false,
            every: PULL_REQUESTS_EVERY,
        }
    }

    /// When the next list is due; never from a daemon that doesn't serve
    /// it. The follow loop wakes for it even while the jobs push nothing.
    fn due_in(&self) -> Option<Duration> {
        if self.unserved || self.listed.is_empty() {
            return None;
        }
        Some(match self.last {
            None => Duration::ZERO,
            Some(last) => self.every.saturating_sub(last.elapsed()),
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
        if self.last.is_some_and(|last| last.elapsed() < self.every) {
            return None;
        }
        let asked = lock(events).clone();
        let answer = daemon.list_pull_requests(sessions).await;
        self.last = Some(Instant::now());
        match answer {
            Ok(sets) => {
                self.every = pull_requests_every(sets.iter().map(|(_, set)| set));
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

/// Sleeps for `wait`, or forever.
async fn sleep(wait: Option<Duration>) {
    match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => std::future::pending().await,
    }
}
