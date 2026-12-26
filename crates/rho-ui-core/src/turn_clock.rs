//! Which of a transcript's turns runs, and since when, for the
//! time beside what it does. Once a turn ends, how long it worked comes from
//! the daemon's times ([`crate::Timeline::worked`]). [`TurnInstant`] is the
//! clock both run on, and a turn's waits too, such as a retry's
//! ([`crate::Delay::Retrying`]).

use std::time::Duration;

use web_time::{Instant, SystemTime};

/// A moment on the clock turns and their waits are timed on, which keeps
/// counting while the device sleeps. `Instant` alone doesn't on Linux,
/// macOS or iOS, so a turn that spans a sleep would come out short by the
/// sleep, and a wait long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    pub fn saturating_duration_since(self, earlier: Self) -> Duration {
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

    /// How long until it comes, as for a deadline: the shorter of what the
    /// monotonic and the wall clock say, as only the wall clock counts a
    /// sleep and only the monotonic one ignores the wall clock being set
    /// back. A wall clock set forward meanwhile takes its jump off. Zero
    /// once it has come.
    #[must_use]
    pub fn remaining(self) -> Duration {
        self.remaining_from(Self::now())
    }

    /// As [`Self::remaining`], from `now`.
    #[must_use]
    pub(crate) fn remaining_from(self, now: Self) -> Duration {
        let wall = self.wall.duration_since(now.wall).unwrap_or_default();
        self.monotonic
            .saturating_duration_since(now.monotonic)
            .min(wall)
    }

    /// The later of now and `duration` after it: the moment a timer set for
    /// `duration` then goes off.
    #[must_use]
    pub fn after(self, duration: Duration) -> Self {
        let due = self.checked_add(duration).unwrap_or(self);
        due.checked_add(due.elapsed()).unwrap_or(due)
    }

    /// The moment `duration` after it, if the clocks reach that far.
    #[must_use]
    pub(crate) fn checked_add(self, duration: Duration) -> Option<Self> {
        Some(Self {
            monotonic: self.monotonic.checked_add(duration)?,
            wall: self.wall.checked_add(duration)?,
        })
    }

    /// The moment `duration` before it, if the wall clock reaches that far
    /// back. A browser's monotonic clock starts with the page and doesn't:
    /// it then stays at this moment, and the wall clock alone tells how
    /// long ago it was.
    #[must_use]
    pub(crate) fn checked_sub(self, duration: Duration) -> Option<Self> {
        Some(Self {
            monotonic: self
                .monotonic
                .checked_sub(duration)
                .unwrap_or(self.monotonic),
            wall: self.wall.checked_sub(duration)?,
        })
    }

    /// When what a daemon dates `at` happened, heard at this moment: a
    /// device that slept hears it late. Not before `earliest`, as the
    /// daemon's clock may be behind, nor after this moment.
    #[must_use]
    pub(crate) fn dated(self, at: SystemTime, earliest: Self) -> Self {
        let ago = self.wall.duration_since(at).unwrap_or_default();
        self.checked_sub(ago.min(self.saturating_duration_since(earliest)))
            .unwrap_or(self)
    }

    /// Its reading on the wall clock, which counts a sleep but moves when
    /// the clock is set: for a clock still kept on the wall, or a date to
    /// show. To count down to it, use [`Self::remaining`].
    #[must_use]
    pub fn wall(self) -> SystemTime {
        self.wall
    }
}

/// The running turn, and when it began. It counts the turns of a
/// [`crate::Timeline`]; its owner keeps the two in step through
/// [`Self::extend`], [`Self::truncate`] and [`Self::prepend`].
#[derive(Clone, Debug, Default)]
pub struct TurnClock {
    turns: usize,
    running: Option<Running>,
    /// When the turn under way at the attach began, until the session
    /// catches up ([`Self::caught_up`]).
    attach: Option<TurnInstant>,
    /// The attach, or the start of the last turn that began since: the next
    /// one began no earlier.
    earliest: Option<TurnInstant>,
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
    /// A turn began: the next one, timed from when the daemon says it did.
    Began,
    /// The turn under way at the attach runs on: the newest, by its index
    /// among the timeline's turns, timed from its start.
    Resumed(usize),
    /// The running turn ended: this one, by its index among the
    /// timeline's turns, unless its opening row never came.
    Ended(Option<usize>),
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
    /// How many turns it counts.
    #[must_use]
    pub fn turns(&self) -> usize {
        self.turns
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

    /// Whether the running turn's prompt is in older history not loaded yet.
    #[must_use]
    pub fn began_in_older_history(&self) -> bool {
        self.running
            .is_some_and(|running| running.opened == Opened::Older)
    }

    /// Whether `turn` is over: every turn before the running one, and every
    /// turn while none runs.
    #[must_use]
    pub fn is_finished(&self, turn: usize) -> bool {
        self.running.is_none_or(|running| turn < running.turn)
    }

    /// Counts `added` turns the timeline added at the end.
    pub fn extend(&mut self, added: usize) {
        self.turns += added;
    }

    /// Counts only the first `turns`, as when the timeline forgot the
    /// turns after them.
    pub fn truncate(&mut self, turns: usize) {
        self.turns = self.turns.min(turns);
    }

    /// Counts `added` turns a page of older history brought before the
    /// first. The running turn keeps its place; one whose prompt was in
    /// older history gets the page's newest turn once the page has any.
    pub fn prepend(&mut self, added: usize) {
        self.turns += added;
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
        self.earliest = Some(since);
        self.running = Some(Running {
            turn: self.turns,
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
        self.earliest = Some(now);
    }

    /// The session is caught up with its daemon at `now`, in `state`: a
    /// turn began, the attach's runs on, the running one ended, or nothing
    /// changed (`None`). Call it on every change once the session has
    /// caught up. Only the first call after an attach may use the
    /// attach's start; it drops it either way. A turn that began did so at
    /// `began` on the daemon's clock, if it said ([`crate::Session::turn_since`]).
    pub fn caught_up(
        &mut self,
        state: TurnState,
        began: Option<SystemTime>,
        now: TurnInstant,
    ) -> Option<TurnChange> {
        let attach = self.attach.take();
        match (state, self.running.is_some()) {
            (TurnState::Running, false) if let Some(since) = attach => {
                Some(TurnChange::Resumed(self.resume(since)))
            }
            (TurnState::Running, false) => {
                let since = (began.zip(self.earliest))
                    .map_or(now, |(began, earliest)| now.dated(began, earliest));
                self.expect(since);
                Some(TurnChange::Began)
            }
            (TurnState::Sending, false) => {
                self.expect(now);
                Some(TurnChange::Began)
            }
            (TurnState::Idle, true) => Some(TurnChange::Ended(self.end())),
            _ => None,
        }
    }

    /// The turn under way at the attach, since `since`, runs on: it is the
    /// newest one, which it returns. A long one may have opened before the
    /// loaded rows, and is then turn 0 until [`Self::prepend`] brings its
    /// prompt.
    fn resume(&mut self, since: TurnInstant) -> usize {
        let (newest, opened) = match self.turns.checked_sub(1) {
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

    /// Forgets the running turn without ending it, as when the session is
    /// followed again and the attach says anew whether a turn runs. Returns
    /// the turn that ran.
    pub fn forget(&mut self) -> Option<usize> {
        self.attach = None;
        self.running.take().map(|running| running.turn)
    }

    /// The running turn ended. Returns it, unless no turn ran or its
    /// prompt never arrived, which leaves no turn to end.
    fn end(&mut self) -> Option<usize> {
        let running = self.running.take()?;
        self.ended(running)
    }

    /// A steer or a wake opened `turn` at `now` while another ran. The
    /// daemon's replay can't tell a steer from a prompt, nor a result
    /// delivered after the reply from a turn of the daemon's own, so each
    /// opens a turn of its own, as it will when the session replays: the
    /// turn it joined ends, and the running one is `turn`, timed from
    /// `now`. A wake that opens the running turn itself joins none.
    /// Returns the joined turn, unless its prompt is in older history: it
    /// has no index until a page brings it.
    pub fn split(&mut self, turn: usize, now: TurnInstant) -> Option<usize> {
        let joined = self
            .running
            .filter(|running| running.turn < turn || running.opened == Opened::Older)?;
        self.running = Some(Running {
            turn,
            since: now,
            opened: Opened::Loaded,
        });
        self.ended(joined).filter(|&joined| joined < turn)
    }

    /// `running`'s turn, if the clock counts it.
    fn ended(&self, running: Running) -> Option<usize> {
        (running.turn < self.turns).then_some(running.turn)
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
                    assert_eq!(clock.caught_up(TurnState::Idle, None, at), None);
                },
            ),
            (
                "it caught up idle with a prompt from here waiting to go",
                |clock, at| {
                    assert_eq!(
                        clock.caught_up(TurnState::Sending, None, at),
                        Some(TurnChange::Began)
                    );
                    assert!(clock.caught_up(TurnState::Idle, None, at).is_some());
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
                assert_eq!(clock.caught_up(TurnState::Running, None, at), None);
                assert!(clock.caught_up(TurnState::Idle, None, at).is_some());
            }),
        ];
        for (case, between) in cases {
            let attach = TurnInstant::now();
            let mut clock = TurnClock::default();
            clock.extend(1);
            clock.attached(Some(10 * MINUTE), attach);
            between(&mut clock, attach);
            let turns = clock.turns();
            let began = later(attach, 60, 60);
            assert_eq!(
                clock.caught_up(TurnState::Running, None, began),
                Some(TurnChange::Began),
                "{case}"
            );
            assert_eq!(clock.running_turn(), Some(turns), "{case}");
            let since = clock.running_since().expect("a turn runs");
            assert_eq!(
                later(began, 60, 60).saturating_duration_since(since),
                MINUTE,
                "{case}"
            );
            clock.extend(1);
            assert_eq!(
                clock.caught_up(TurnState::Idle, None, began),
                Some(TurnChange::Ended(Some(turns))),
                "{case}"
            );
        }
    }

    /// A turn that began while the device slept runs from when the daemon
    /// says, though it is heard of only at waking, after the end of another
    /// too. A daemon's clock that is behind or ahead moves its start no
    /// earlier than the attach, or the start of the turn before it, and no
    /// later than now.
    #[test]
    fn a_turn_begun_in_a_sleep_runs_from_its_start() {
        let attach = TurnInstant::now();
        let woke = later(attach, 1, 90);
        let cases = [
            ("15 s into the sleep", Some(15), 75),
            ("a daemon's clock behind", Some(-3600), 90),
            ("a daemon's clock ahead", Some(3600), 0),
            ("a daemon that doesn't say", None, 0),
        ];
        for (case, began, runs) in cases {
            let began = began.map(|began| later(attach, 0, began).wall());
            let mut clock = TurnClock::default();
            clock.attached(None, attach);
            clock.caught_up(TurnState::Idle, None, attach);
            clock.caught_up(TurnState::Running, began, woke);
            let since = clock.running_since().expect("a turn runs");
            let ran = woke.saturating_duration_since(since);
            assert_eq!(ran, Duration::from_secs(runs), "{case}");
        }

        let mut clock = TurnClock::default();
        clock.attached(Some(10 * MINUTE), attach);
        clock.caught_up(TurnState::Running, None, attach);
        clock.caught_up(TurnState::Idle, None, woke);
        let began = later(attach, 0, 20).wall();
        clock.caught_up(TurnState::Running, Some(began), woke);
        let since = clock.running_since().expect("the next turn runs");
        let ran = woke.saturating_duration_since(since);
        assert_eq!(ran, Duration::from_secs(70), "after another's end");

        let mut clock = TurnClock::default();
        clock.attached(None, attach);
        clock.expect(later(attach, 1, 60));
        clock.caught_up(TurnState::Idle, None, woke);
        let behind = later(attach, 0, -3600).wall();
        clock.caught_up(TurnState::Running, Some(behind), woke);
        let since = clock.running_since().expect("the next turn runs");
        let ran = woke.saturating_duration_since(since);
        assert_eq!(ran, Duration::from_secs(30), "after one begun here");
    }

    /// A steer ends a turn whose prompt is in older history too, and keeps
    /// its own place and time once a page brings that prompt.
    #[test]
    fn a_steer_ends_a_turn_that_began_in_older_history() {
        let attach = TurnInstant::now();
        let mut clock = TurnClock::default();
        clock.attached(Some(10 * MINUTE), attach);
        clock.caught_up(TurnState::Running, None, attach);
        assert!(clock.began_in_older_history());

        let steered = later(attach, 60, 60);
        clock.extend(1);
        assert_eq!(clock.split(0, steered), None);
        assert!(!clock.began_in_older_history());
        assert_eq!(clock.running_since(), Some(steered));

        clock.prepend(2);
        assert!(clock.is_finished(1), "the steered turn ended");
        assert_eq!(
            clock.caught_up(TurnState::Idle, None, steered),
            Some(TurnChange::Ended(Some(2)))
        );
    }

    /// A wait counts down through the time the device slept, which only
    /// the wall clock sees; the wall clock set back costs it nothing, and
    /// set forward takes its jump off.
    #[test]
    fn a_wait_counts_down_through_a_sleep_but_not_the_wall_clock_set_back() {
        let cases = [
            ("slept 20 s", 0, 20, 10),
            ("wall clock set back an hour", 5, -3600, 25),
            ("wall clock set forward an hour", 5, 3600, 0),
        ];
        for (case, monotonic, wall, left) in cases {
            let set = TurnInstant::now();
            let deadline = later(set, 30, 30);
            assert_eq!(
                deadline.remaining_from(later(set, monotonic, wall)),
                Duration::from_secs(left),
                "{case}"
            );
        }
    }

    /// A running turn's count takes in the time the device slept through,
    /// which only the wall clock sees; the wall clock set back costs it
    /// nothing.
    #[test]
    fn a_running_count_takes_in_a_sleep_but_not_the_wall_clock_set_back() {
        let cases = [
            ("slept an hour", 5, 3600, 3600),
            ("wall clock set back an hour", 5, -3600, 5),
        ];
        for (case, monotonic, wall, running) in cases {
            let began = TurnInstant::now();
            let now = later(began, monotonic, wall);
            assert_eq!(
                now.saturating_duration_since(began),
                Duration::from_secs(running),
                "{case}"
            );
        }
    }
}
