//! When a transcript's turns ran, and how long each took, for its headers:
//! "Working for 38s" while a turn runs, "Worked for 1m 20s" once it ends.
//! The daemon replays a session's turns without times, so a UI keeps the
//! times it measures and hands them back as the turns replay.

use std::time::Duration;

use web_time::Instant;

/// The running turn, and how long each finished turn took. It keeps one
/// slot per turn of a [`crate::Timeline`]; its owner keeps the two in step
/// through [`Self::extend`], [`Self::truncate`] and [`Self::prepend`].
#[derive(Clone, Debug, Default)]
pub struct TurnClock {
    took: Vec<Option<Duration>>,
    running: Option<Running>,
}

/// A turn [`TurnClock`] measured as it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timed {
    /// The turn, by its index among the timeline's turns.
    pub turn: usize,
    /// How long it took.
    pub took: Duration,
}

/// The turn in progress.
#[derive(Clone, Copy, Debug)]
struct Running {
    /// By its index among the timeline's turns. It may not have its opening
    /// row yet: the prompt's comes when the daemon echoes it, and a turn
    /// the daemon began itself opens with its first entry
    /// ([`crate::Entry::Wake`]).
    turn: usize,
    since: Instant,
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
    pub fn running_since(&self) -> Option<Instant> {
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
    pub fn expect(&mut self, since: Instant) {
        self.running = Some(Running {
            turn: self.took.len(),
            since,
            opened: Opened::Loaded,
        });
    }

    /// The session was attached with a turn under way since `since`: it is
    /// the newest one, which it returns. A long one may have opened before
    /// the loaded rows, and is then turn 0 until [`Self::prepend`] brings
    /// its prompt.
    pub fn resume(&mut self, since: Instant) -> usize {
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
        self.running.take().map(|running| running.turn)
    }

    /// The running turn ended at `end`. Returns its time, unless no turn
    /// ran or its prompt never arrived, which leaves no turn to time.
    pub fn end(&mut self, end: Instant) -> Option<Timed> {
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
    pub fn split(&mut self, turn: usize, now: Instant) -> Option<Timed> {
        let joined = self.running.filter(|running| running.turn < turn)?;
        self.running = Some(Running {
            turn,
            since: now,
            opened: Opened::Loaded,
        });
        self.time(joined, now)
    }

    fn time(&mut self, running: Running, end: Instant) -> Option<Timed> {
        let Running { turn, since, .. } = running;
        let slot = self.took.get_mut(turn)?;
        let took = end.saturating_duration_since(since);
        *slot = Some(took);
        Some(Timed { turn, took })
    }
}
