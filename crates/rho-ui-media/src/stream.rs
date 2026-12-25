//! A clip's pictures, decoded while it plays: a few ahead of where it stands.
//! The player says only where that is. What to decode next follows from it,
//! so a newer jump replaces an older one by itself.
use crate::timeline::{Timeline, HIDDEN, REORDERED};
use crate::{Error, Picture};
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Shown pictures to have ready beyond the one that is due. At 60 a second in
/// 1080p, a macOS runner came down to 7 of 16, and ran out with 8.
const AHEAD: usize = 16;

/// The most pictures to hold: the one shown, the one that is due, those ahead
/// and those that wait for an earlier one. If there were more, that one isn't
/// coming.
const HELD: usize = 2 + AHEAD + REORDERED;

/// On a machine that can't keep up, how often a late picture is shown: chosen
/// so that it still moves. Each costs a copy.
const LATE: Duration = Duration::from_millis(250);

const MISSING: Error = Error::Pictures("a picture is missing");
const UNEXPECTED: Error = Error::Pictures("an unexpected picture");

pub(crate) enum Next {
    /// By its place in the order of all pictures' times.
    Picture(usize),
    Hungry,
    Ended,
}

/// The system's decoder, or a test's.
pub(crate) trait Decoder {
    /// A packet with its picture's place, or `None` at the end. Only once
    /// [`Self::next`] is hungry.
    fn feed(&mut self, packet: Option<(&[u8], usize)>) -> Result<(), Error>;
    fn next(&mut self) -> Result<Next, Error>;
    /// The picture that [`Self::next`] just gave.
    fn copy(&mut self) -> Result<Vec<u8>, Error>;
    /// Forgets every packet and picture. A keyframe comes next.
    fn restart(&mut self) -> Result<(), Error>;
}

/// What there is to decode. Counts packets from the first one.
pub(crate) struct Plan<'a> {
    pub packets: &'a [&'a [u8]],
    /// The packets to start at, rising from zero.
    pub keys: &'a [usize],
    pub timeline: &'a Timeline,
}

struct State {
    /// The pictures that may be shown now, by index in `starts`: none before
    /// the last jump's target, and at best the last one.
    from: usize,
    due: usize,
    ring: BTreeMap<usize, Arc<Picture>>,
    fault: Option<Error>,
}

/// Between the decoder's thread and the clip's owners. The lock is never held
/// while decoding or copying.
pub(crate) struct Stream {
    state: Mutex<State>,
    changed: Condvar,
    closed: Arc<AtomicBool>,
}

impl Stream {
    pub(crate) fn new(closed: Arc<AtomicBool>) -> Self {
        let state = State {
            from: 0,
            due: 0,
            ring: BTreeMap::new(),
            fault: None,
        };
        Self {
            state: Mutex::new(state),
            changed: Condvar::new(),
            closed,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("stream lock")
    }

    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        drop(self.lock()); // Its thread is either waiting or yet to look.
        self.changed.notify_all();
    }

    /// The clip stops with `error`. Returns once it is closed.
    fn fail(&self, error: Error) {
        crate::progress::enter("clip", "stopped");
        let mut state = self.lock();
        state.fault = Some(error);
        while !self.closed.load(Ordering::Relaxed) {
            state = self.changed.wait(state).expect("stream lock");
        }
    }

    /// The clip stands at `due` and may show nothing before `from`. The newest
    /// picture there is.
    pub(crate) fn newest(&self, from: usize, due: usize) -> Result<Option<Arc<Picture>>, Error> {
        let mut state = self.lock();
        if let Some(fault) = state.fault {
            return Err(fault);
        }
        if (state.from, state.due) != (from, due) {
            (state.from, state.due) = (from, due);
            self.changed.notify_all();
        }
        let newest = state.ring.range(from..=due.max(from)).next_back();
        Ok(newest.map(|(_, picture)| Arc::clone(picture)))
    }

    /// Rests while enough is ready. The first picture that isn't, or `None`
    /// once the clip is closed.
    fn wanted(&self, count: usize) -> Option<usize> {
        let mut state = self.lock();
        loop {
            if self.closed.load(Ordering::Relaxed) {
                return None;
            }
            let due = state.due;
            let last = (due + AHEAD).min(count - 1);
            let missing = (due..=last).find(|index| !state.ring.contains_key(index));
            if missing.is_some() {
                return missing;
            }
            crate::progress::enter("clip", "rest");
            state = self.changed.wait(state).expect("stream lock");
        }
    }

    /// Decodes until the clip is closed, also after a fault: until then its
    /// memory is in use. `ready` is told of the first picture. Only an error
    /// before that is returned.
    pub(crate) fn serve<D: Decoder>(
        &self,
        plan: &Plan<'_>,
        open: impl FnOnce() -> Result<D, Error>,
        ready: impl FnOnce(),
    ) -> Result<(), Error> {
        let mut ready = Some(ready);
        let run = AssertUnwindSafe(|| Run::new(self, plan, open()?).run(&mut ready));
        // The decoder is closed by now.
        match (catch_unwind(run).unwrap_or(Err(Error::Worker)), ready) {
            (Err(error), None) => self.fail(error),
            (result, Some(_)) => return result.and(Err(Error::Cancelled)),
            (Ok(()), None) => {}
        }
        Ok(())
    }

    /// Whether to copy picture `index`: one that is due or yet to be, or a late
    /// one now and then.
    fn wants(&self, index: usize, copied: Option<Instant>) -> bool {
        let state = self.lock();
        index >= state.due || index >= state.from && copied.is_none_or(|at| at.elapsed() >= LATE)
    }

    fn keep(&self, picture: Picture) -> Result<(), Error> {
        let mut state = self.lock();
        state.ring.insert(picture.index, Arc::new(picture));
        let old = state.passed();
        let count = state.ring.len();
        drop(state);
        drop(old);
        if count > HELD {
            return Err(MISSING);
        }
        Ok(())
    }

    /// The decoder starts again. What is wanted and ready stays: it may be in
    /// another keyframe's group. The rest comes once more.
    fn trim(&self) {
        let mut state = self.lock();
        let end = state.due + AHEAD + 1;
        let later = state.ring.split_off(&end);
        let old = state.passed();
        drop(state);
        drop((old, later));
    }
}

impl State {
    /// Takes out the pictures before the newest one that may be shown. To be
    /// dropped without the lock.
    fn passed(&mut self) -> BTreeMap<usize, Arc<Picture>> {
        let newest = self.ring.range(..=self.due).next_back();
        let first = newest.map_or(0, |(&index, _)| index);
        let kept = self.ring.split_off(&first);
        std::mem::replace(&mut self.ring, kept)
    }
}

/// Where the decoder is in the file.
struct Run<'a, D> {
    stream: &'a Stream,
    plan: &'a Plan<'a>,
    decoder: D,
    /// By place, its packet.
    packets: Vec<usize>,
    /// By index in `starts`, its place.
    shown: Vec<usize>,
    /// By place, whether the decoder has its packet and gave no picture yet.
    inside: Vec<bool>,
    /// The packet to feed next.
    next: usize,
    /// How many failures were put down to hidden pictures.
    excused: usize,
    /// The decoder ended or failed: it has to start again.
    over: bool,
    /// One past the last packet whose picture came back, since it started.
    reached: usize,
    /// What that was at the last failure, until a later one comes.
    failed: Option<usize>,
    /// When a picture was last copied.
    copied: Option<Instant>,
}

impl<'a, D: Decoder> Run<'a, D> {
    fn new(stream: &'a Stream, plan: &'a Plan<'a>, decoder: D) -> Self {
        let Timeline { places, slots, .. } = plan.timeline;
        let mut packets = vec![0; slots.len()];
        for (packet, &place) in places.iter().enumerate() {
            packets[place] = packet;
        }
        let shown = (0..slots.len()).filter(|&place| slots[place] != HIDDEN);
        Self {
            stream,
            plan,
            decoder,
            packets,
            shown: shown.collect(),
            inside: vec![false; slots.len()],
            next: 0,
            excused: 0,
            over: false,
            reached: 0,
            failed: None,
            copied: None,
        }
    }

    fn run(mut self, ready: &mut Option<impl FnOnce()>) -> Result<(), Error> {
        while let Some(missing) = self.stream.wanted(self.shown.len()) {
            let place = self.shown[missing];
            let packet = self.packets[place];
            let key = self.plan.keys.partition_point(|&key| key <= packet) - 1;
            let key = self.plan.keys[key];
            let gone = packet < self.next && !self.inside[place];
            // One that falls behind goes on at a later keyframe, but not before
            // it has shown something, or it never would.
            let behind = self.reached > 0 && key > self.next;
            if self.over || gone || behind {
                self.decoder.restart()?;
                self.stream.trim();
                self.inside.fill(false);
                self.next = key;
                self.excused = 0;
                self.over = false;
                self.reached = 0;
                self.copied = None;
            }
            match self.step() {
                Ok(Some(0)) => {
                    if let Some(ready) = ready.take() {
                        ready();
                    }
                }
                Ok(_) => {}
                // A system can take a decoder away, as while it sleeps. A
                // fault in the file comes again at the same place.
                Err(_) if self.failed.is_none() => {
                    self.failed = Some(self.reached);
                    self.over = true;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// The picture that was copied, if one was.
    fn step(&mut self) -> Result<Option<usize>, Error> {
        let result = match self.decoder.next() {
            Ok(Next::Hungry) => self.feed(),
            Ok(Next::Picture(place)) => return self.picture(place),
            Ok(Next::Ended) if self.shown.iter().any(|&place| self.inside[place]) => {
                return Err(MISSING)
            }
            Ok(Next::Ended) => {
                self.over = true;
                Ok(())
            }
            Err(error) => Err(error),
        };
        // A hidden one may fail, or be missing: a file cut before a keyframe
        // can start with pictures that need others it no longer has. Which one
        // failed isn't known: FFmpeg says so some packets later.
        let slots = &self.plan.timeline.slots;
        let missing =
            (0..slots.len()).filter(|&place| slots[place] == HIDDEN && self.inside[place]);
        if result.is_err() && self.excused < missing.count() {
            self.excused += 1;
            return Ok(None);
        }
        result.map(|()| None)
    }

    fn feed(&mut self) -> Result<(), Error> {
        let Some(&bytes) = self.plan.packets.get(self.next) else {
            return self.decoder.feed(None);
        };
        let place = self.plan.timeline.places[self.next];
        self.inside[place] = true;
        self.next += 1;
        self.decoder.feed(Some((bytes, place)))
    }

    /// Copies the decoder's picture if it will be seen: its index then.
    fn picture(&mut self, place: usize) -> Result<Option<usize>, Error> {
        // Neither one that wasn't fed nor the same one twice.
        if !self.inside.get_mut(place).is_some_and(std::mem::take) {
            return Err(UNEXPECTED);
        }
        self.reached = self.reached.max(self.packets[place] + 1);
        self.failed = self.failed.filter(|&failed| failed >= self.reached);
        let index = self.plan.timeline.slots[place];
        if index == HIDDEN || !self.stream.wants(index, self.copied) {
            return Ok(None);
        }
        let nv12 = self.decoder.copy()?;
        self.copied = Some(Instant::now());
        self.stream.keep(Picture { index, nv12 })?;
        Ok(Some(index))
    }
}

#[cfg(test)]
mod tests;
