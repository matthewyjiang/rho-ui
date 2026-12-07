//! When a transcript's turns ran, and how long each took, for its headers:
//! "Working for 38s" while a turn runs, "Worked for 1m 20s" once it ends.
//! The daemon replays a session's turns without times, so a UI keeps the
//! times it measures and hands them back as the turns replay.

use std::time::Duration;

use web_time::{Instant, SystemTime};

/// A moment on the clock turns are timed on, which keeps counting while the
/// device sleeps. `Instant` alone doesn't on Linux, macOS or iOS, so a turn
/// that spans a sleep would come out short by the sleep.
#[derive(Clone, Copy, Debug)]
pub struct TurnInstant {
    monotonic: Instant,
    wall: SystemTime,
}

impl TurnInstant {
    /// The moment it is.
    #[must_use]
    pub fn now() -> Self {
        Self {
            monotonic: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    /// How long after `earlier` it is: the longer of what the monotonic
    /// and the wall clock say, as only the wall clock counts a sleep and
    /// only the monotonic one ignores the wall clock being set back. A wall
    /// clock set forward meanwhile adds its jump. Zero when `earlier` is
    /// later.
    #[must_use]
    pub(crate) fn saturating_duration_since(self, earlier: Self) -> Duration {
        let wall = self.wall.duration_since(earlier.wall).unwrap_or_default();
        self.monotonic
            .saturating_duration_since(earlier.monotonic)
            .max(wall)
    }

    /// How long ago it was.
    #[must_use]
    pub fn elapsed(self) -> Duration {
        Self::now().saturating_duration_since(self)
    }

    /// The moment `duration` before it, if the clocks reach that far back.
    #[must_use]
    pub(crate) fn checked_sub(self, duration: Duration) -> Option<Self> {
        Some(Self {
            monotonic: self.monotonic.checked_sub(duration)?,
            wall: self.wall.checked_sub(duration)?,
        })
    }

    /// Its reading on the monotonic clock, which leaves sleep out on some
    /// platforms. A stopgap for clocks still kept as an `Instant`, such as
    /// [`crate::session_list::Activity`]'s.
    #[must_use]
    pub fn monotonic(self) -> Instant {
        self.monotonic
    }
}

/// The running turn, and how long each finished turn took. It keeps one
/// slot per turn of a [`crate::Timeline`]; its owner keeps the two in step
/// through [`Self::extend`], [`Self::truncate`] and [`Self::prepend`].
#[derive(Clone, Debug, Default)]
pub struct TurnClock {
    took: Vec<Option<Duration>>,
    running: Option<Running>,
    /// When the turn under way at the attach began, until the session
    /// catches up ([`Self::caught_up`]).
    attach: Option<TurnInstant>,
}

/// A turn [`TurnClock`] measured as it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timed {
    /// The turn, by its index among the timeline's turns.
    pub turn: usize,
    /// How long it took.
    pub took: Duration,
}

/// Whether a session runs a turn, as it reads once caught up with its
/// daemon ([`TurnClock::caught_up`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnState {
    /// The daemon runs a turn, or it waits on a person.
    Running,
    /// No turn runs yet, but a prompt from here goes to begin one.
    Sending,
    /// No turn runs.
    Idle,
}

/// What changed as the session caught up ([`TurnClock::caught_up`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnChange {
    /// A turn began: the next one, timed from when the session caught up.
    Began,
    /// The turn under way at the attach runs on: the newest, by its index
    /// among the timeline's turns, timed from its start.
    Resumed(usize),
    /// The running turn ended, with its time unless it had no prompt.
    Ended(Option<Timed>),
}

/// The turn in progress.
#[derive(Clone, Copy, Debug)]
struct Running {
    /// By its index among the timeline's turns. It may not have its opening
    /// row yet: the prompt's comes when the daemon echoes it, and a turn
    /// the daemon began itself opens with its first entry
    /// ([`crate::Entry::Wake`]).
    turn: usize,
    since: TurnInstant,
    opened: Opened,
}

/// Where the running turn's prompt is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opened {
    /// Among the loaded rows, or yet to come.
    Loaded,
    /// In older history not loaded yet: the rows before the first prompt
    /// are the turn's, and its index is the newest prompt's of the page
    /// that brings it.
    Older,
}

impl TurnClock {
    /// How many turns it has slots for.
    #[must_use]
    pub fn turns(&self) -> usize {
        self.took.len()
    }

    /// How long `turn` took, if it finished while measured or was given a
    /// saved time.
    #[must_use]
    pub fn took(&self, turn: usize) -> Option<Duration> {
        self.took.get(turn).copied().flatten()
    }

    /// The running turn, by its index among the timeline's turns.
    #[must_use]
    pub fn running_turn(&self) -> Option<usize> {
        self.running.map(|running| running.turn)
    }

    /// When the running turn began.
    #[must_use]
    pub fn running_since(&self) -> Option<TurnInstant> {
        self.running.map(|running| running.since)
    }

    /// Whether `turn` is over: every turn before the running one, and every
    /// turn while none runs.
    #[must_use]
    pub fn is_finished(&self, turn: usize) -> bool {
        self.running.is_none_or(|running| turn < running.turn)
    }

    /// Adds slots for turns the timeline added at the end, with the times
    /// saved for them, if any.
    pub fn extend(&mut self, saved: impl IntoIterator<Item = Option<Duration>>) {
        self.took.extend(saved);
    }

    /// Keeps the first `turns` slots, as when the timeline forgot the
    /// turns after them.
    pub fn truncate(&mut self, turns: usize) {
        self.took.truncate(turns);
    }

    /// Adds slots for turns a page of older history brought before the
    /// first, with the times saved for them, if any. The running turn keeps
    /// its place; one whose prompt was in older history gets the page's
    /// newest turn once the page has any.
    pub fn prepend(&mut self, saved: impl IntoIterator<Item = Option<Duration>>) {
        let before = self.took.len();
        self.took.splice(0..0, saved);
        let added = self.took.len() - before;
        if let Some(running) = &mut self.running {
            match running.opened {
                Opened::Older if added > 0 => {
                    running.turn = added - 1;
                    running.opened = Opened::Loaded;
                }
                Opened::Older => {}
                Opened::Loaded => running.turn += added,
            }
        }
    }

    /// A turn began `since`, here or in another client: it is the next
    /// one, though its prompt's row comes only when the daemon echoes the
    /// prompt.
    pub fn expect(&mut self, since: TurnInstant) {
        self.running = Some(Running {
            turn: self.took.len(),
            since,
            opened: Opened::Loaded,
        });
    }

    /// The session was attached at `now`, with a turn that had run for
    /// `elapsed` if one was under way. That turn runs on from its start if
    /// the session is still busy once it has caught up, unless a turn
    /// begun here runs already.
    pub fn attached(&mut self, elapsed: Option<Duration>, now: TurnInstant) {
        self.attach = elapsed.and_then(|elapsed| now.checked_sub(elapsed));
    }

    /// The session is caught up with its daemon at `now`, in `state`: a
    /// turn began, the attach's runs on, the running one ended, or nothing
    /// changed (`None`). Call it on every change once the session has
    /// caught up. Only the first call after an attach may use the
    /// attach's start; it drops it either way.
    pub fn caught_up(&mut self, state: TurnState, now: TurnInstant) -> Option<TurnChange> {
        let attach = self.attach.take();
        match (state, self.running.is_some()) {
            (TurnState::Running, false) if let Some(since) = attach => {
                Some(TurnChange::Resumed(self.resume(since)))
            }
            (TurnState::Running | TurnState::Sending, false) => {
                self.expect(now);
                Some(TurnChange::Began)
            }
            (TurnState::Idle, true) => Some(TurnChange::Ended(self.end(now))),
            _ => None,
        }
    }

    /// The turn under way at the attach, since `since`, runs on: it is the
    /// newest one, which it returns. A long one may have opened before the
    /// loaded rows, and is then turn 0 until [`Self::prepend`] brings its
    /// prompt.
    fn resume(&mut self, since: TurnInstant) -> usize {
        let (newest, opened) = match self.took.len().checked_sub(1) {
            Some(newest) => (newest, Opened::Loaded),
            None => (0, Opened::Older),
        };
        self.running = Some(Running {
            turn: newest,
            since,
            opened,
        });
        newest
    }

    /// Forgets the running turn without timing it, as when the session is
    /// followed again and the attach says anew whether a turn runs. Returns
    /// the turn that ran.
    pub fn forget(&mut self) -> Option<usize> {
        self.attach = None;
        self.running.take().map(|running| running.turn)
    }

    /// The running turn ended at `end`. Returns its time, unless no turn
    /// ran or its prompt never arrived, which leaves no turn to time.
    fn end(&mut self, end: TurnInstant) -> Option<Timed> {
        let running = self.running.take()?;
        self.time(running, end)
    }

    /// A steer or a wake opened `turn` at `now` while another ran. The
    /// daemon's replay can't tell a steer from a prompt, nor a result
    /// delivered after the reply from a turn of the daemon's own, so each
    /// opens a turn of its own, as it will when the session replays: the
    /// turn it joined ends, and the running one is `turn`, timed from
    /// `now`. Two steers the model read at once leave the first one's turn
    /// at about 0s. A wake that opens the running turn itself joins none.
    /// Returns the joined turn's time.
    pub fn split(&mut self, turn: usize, now: TurnInstant) -> Option<Timed> {
        let joined = self.running.filter(|running| running.turn < turn)?;
        self.running = Some(Running {
            turn,
            since: now,
            opened: Opened::Loaded,
        });
        self.time(joined, now)
    }

    fn time(&mut self, running: Running, end: TurnInstant) -> Option<Timed> {
        let Running { turn, since, .. } = running;
        let slot = self.took.get_mut(turn)?;
        let took = end.saturating_duration_since(since);
        *slot = Some(took);
        Some(Timed { turn, took })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    /// What a case does between the attach and the next turn.
    type Between = fn(&mut TurnClock, TurnInstant);

    /// `base` with the monotonic clock `monotonic` seconds on and the wall
    /// clock `wall` seconds on or back, as a sleep or a change of the wall
    /// clock leaves them.
    fn later(base: TurnInstant, monotonic: u64, wall: i64) -> TurnInstant {
        let wall_by = Duration::from_secs(wall.unsigned_abs());
        TurnInstant {
            monotonic: base.monotonic + Duration::from_secs(monotonic),
            wall: if wall < 0 {
                base.wall - wall_by
            } else {
                base.wall + wall_by
            },
        }
    }

    /// The start of the turn an attach found under way times only that
    /// turn: once the session has caught up without it, been followed
    /// again, or a turn begun here took its place, the next turn is a new
    /// one, timed from its own start.
    #[test]
    fn an_attach_start_times_no_later_turn() {
        let cases: [(&str, Between); 4] = [
            (
                "the attach's turn ended before the catch-up",
                |clock, at| {
                    assert_eq!(clock.caught_up(TurnState::Idle, at), None);
                },
            ),
            (
                "it caught up idle with a prompt from here waiting to go",
                |clock, at| {
                    assert_eq!(
                        clock.caught_up(TurnState::Sending, at),
                        Some(TurnChange::Began)
                    );
                    assert!(clock.caught_up(TurnState::Idle, at).is_some());
                },
            ),
            (
                "the session was followed again before it caught up",
                |clock, _| {
                    assert_eq!(clock.forget(), None);
                },
            ),
            ("a prompt sent here began a turn first", |clock, at| {
                clock.expect(at);
                assert_eq!(clock.caught_up(TurnState::Running, at), None);
                assert!(clock.caught_up(TurnState::Idle, at).is_some());
            }),
        ];
        for (case, between) in cases {
            let attach = TurnInstant::now();
            let mut clock = TurnClock::default();
            clock.extend([None]);
            clock.attached(Some(10 * MINUTE), attach);
            between(&mut clock, attach);
            let turns = clock.turns();
            let began = later(attach, 60, 60);
            assert_eq!(
                clock.caught_up(TurnState::Running, began),
                Some(TurnChange::Began),
                "{case}"
            );
            assert_eq!(clock.running_turn(), Some(turns), "{case}");
            clock.extend([None]);
            let ended = later(began, 60, 60);
            assert_eq!(
                clock.caught_up(TurnState::Idle, ended),
                Some(TurnChange::Ended(Some(Timed {
                    turn: turns,
                    took: MINUTE,
                }))),
                "{case}"
            );
        }
    }

    /// A turn counts the time the device slept through, which only the
    /// wall clock sees; the wall clock set back costs it nothing.
    #[test]
    fn a_turn_counts_a_sleep_but_not_the_wall_clock_set_back() {
        let cases = [
            ("slept an hour", 5, 3600, 3600),
            ("wall clock set back an hour", 5, -3600, 5),
        ];
        for (case, monotonic, wall, took) in cases {
            let began = TurnInstant::now();
            let mut clock = TurnClock::default();
            assert_eq!(
                clock.caught_up(TurnState::Running, began),
                Some(TurnChange::Began)
            );
            clock.extend([None]);
            let ended = later(began, monotonic, wall);
            assert_eq!(
                clock.caught_up(TurnState::Idle, ended),
                Some(TurnChange::Ended(Some(Timed {
                    turn: 0,
                    took: Duration::from_secs(took),
                }))),
                "{case}"
            );
        }
    }
}
