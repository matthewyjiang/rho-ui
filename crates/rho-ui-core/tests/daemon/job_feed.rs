//! What a [`JobFeed`] shows while the daemon is slow to say what the
//! sessions wait on. Its timers run out only when a test says so.

use std::{cell::RefCell, path::Path, pin::pin, rc::Rc, time::Duration};

use futures::{
    channel::oneshot,
    future::{pending, select, Either},
    FutureExt as _,
};
use rho_ui_core::{
    fake_daemon::{Answers, FakeDaemon, Pose, Script, SessionLists},
    DaemonError, DaemonEvents, JobActivity, JobFeed,
};
use smol::block_on;

use super::{connect, poll_until, within, WAIT};

/// The timers a feed started, by how long each is.
#[derive(Clone, Default)]
struct Timers(Rc<RefCell<Vec<Timer>>>);

/// How long a timer is, and what ends it.
type Timer = (Duration, oneshot::Sender<()>);

impl Timers {
    async fn follow(&self, fake: &FakeDaemon) -> Followed {
        let (daemon, events) = connect(fake).await;
        let started = Rc::clone(&self.0);
        let timer = move |wait| {
            let (over, ends) = oneshot::channel();
            started.borrow_mut().push((wait, over));
            // A timer the test dropped never ends.
            async move {
                if ends.await.is_err() {
                    pending::<()>().await;
                }
            }
        };
        let feed = daemon.follow_jobs(timer).await.expect("it follows");
        Followed { feed, events }
    }

    /// Ends every timer of `wait` the feed still waits for.
    fn end(&self, wait: Duration) {
        let mut ended = 0;
        for (_, over) in self.0.borrow_mut().extract_if(.., |(of, _)| *of == wait) {
            ended += usize::from(over.send(()).is_ok());
        }
        assert!(ended > 0, "no timer of {wait:?} runs");
    }
}

/// A feed, and the connection's events, whose reader hands it the changes.
struct Followed {
    feed: JobFeed,
    events: DaemonEvents,
}

impl Followed {
    async fn next(&mut self) -> Result<(), DaemonError> {
        let read = async {
            while self.events.recv().await.is_some() {}
            pending::<()>().await;
        };
        match select(pin!(self.feed.next()), pin!(read)).await {
            Either::Left((next, _)) => next,
            Either::Right(_) => unreachable!("the reader never ends"),
        }
    }

    /// Follows until `done` holds.
    async fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        within(WAIT, what, async {
            while !done(self) {
                self.next().await.expect("the connection is up");
            }
        })
        .await;
    }

    fn shows(&self) -> bool {
        self.feed.jobs().is_some()
    }

    /// What session `id` does, `None` at rest.
    fn activity(&self, id: &str) -> Option<JobActivity> {
        let jobs = self.feed.jobs().expect("the jobs show");
        let mut active = jobs.active.iter();
        active
            .find(|job| job.session().as_str() == id)
            .map(rho_ui_core::Job::activity)
    }
}

/// A daemon with sessions "busy", at work, and "other", at rest.
fn busy(script: Script) -> FakeDaemon {
    let fake = FakeDaemon::start(script);
    for id in ["busy", "other"] {
        fake.save_session(id, Path::new("/w/plain"), id);
    }
    fake.pose("busy", Pose::Working);
    fake
}

/// While the background work is being read, a question shows, but a turn's
/// end only once a read asked for after it has answered: the session may
/// wait on work that turn started, and isn't done.
#[test]
fn a_slow_background_read_holds_back_only_a_turns_end() {
    let fake = busy(Script::default());
    block_on(async {
        let mut feed = Timers::default().follow(&fake).await;
        feed.until("the first list", Followed::shows).await;

        fake.hold(Answers::BackgroundLists);
        fake.pose("other", Pose::Question("Which one?"));
        feed.until("the question", |feed| {
            feed.activity("other") == Some(JobActivity::Waiting)
        })
        .await;
        let asked = || fake.waiting(Answers::BackgroundLists) == 1;
        poll_until(WAIT, "a read before the end", asked).await;

        fake.finish("busy");
        fake.save_session("later", Path::new("/w/plain"), "later");
        fake.pose("later", Pose::Working);
        feed.until("a turn begun after the end", |feed| {
            feed.activity("later") == Some(JobActivity::Working)
        })
        .await;
        assert_eq!(feed.activity("busy"), Some(JobActivity::Working));

        // The answer to the read from before the end says nothing of it.
        fake.release(Answers::BackgroundLists);
        fake.hold(Answers::BackgroundLists);
        within(WAIT, "that answer", feed.next())
            .await
            .expect("the connection is up");
        assert_eq!(feed.activity("busy"), Some(JobActivity::Working));

        fake.release(Answers::BackgroundLists);
        feed.until("the end", |feed| feed.activity("busy").is_none())
            .await;
    });
}

/// Background work the daemon never lists holds the jobs, and later a
/// turn's end, back for [`JobFeed::HOLD_LIMIT`] and no longer. A connection
/// lost meanwhile ends the feed.
#[test]
fn background_work_never_listed_holds_nothing_back_for_long() {
    let fake = busy(Script::default());
    fake.hold(Answers::BackgroundLists);
    block_on(async {
        let timers = Timers::default();
        let mut feed = timers.follow(&fake).await;
        assert!(feed.next().now_or_never().is_none());
        assert!(!feed.shows());
        timers.end(JobFeed::HOLD_LIMIT);
        feed.until("the jobs", Followed::shows).await;
        assert_eq!(feed.activity("busy"), Some(JobActivity::Working));

        fake.finish("busy");
        fake.pose("other", Pose::Working);
        feed.until("a turn begun after the end", |feed| {
            feed.activity("other") == Some(JobActivity::Working)
        })
        .await;
        assert_eq!(feed.activity("busy"), Some(JobActivity::Working));
        timers.end(JobFeed::HOLD_LIMIT);
        feed.until("the end", |feed| feed.activity("busy").is_none())
            .await;

        fake.crash();
        let ended = within(WAIT, "the feed's end", async {
            loop {
                if let Err(error) = feed.next().await {
                    break error;
                }
            }
        })
        .await;
        assert!(matches!(ended, DaemonError::Closed), "{ended:?}");
    });
}

/// A daemon from before the background list has nothing to wait for: a
/// turn's end shows as it comes.
#[test]
fn a_daemon_without_background_lists_holds_nothing_back() {
    let fake = busy(Script {
        session_lists: SessionLists::Plain,
        ..Script::default()
    });
    block_on(async {
        let mut feed = Timers::default().follow(&fake).await;
        feed.until("the first list", Followed::shows).await;
        assert_eq!(feed.activity("busy"), Some(JobActivity::Working));
        fake.finish("busy");
        within(WAIT, "the end", feed.next())
            .await
            .expect("the connection is up");
        assert_eq!(feed.activity("busy"), None, "with the change itself");
    });
}
