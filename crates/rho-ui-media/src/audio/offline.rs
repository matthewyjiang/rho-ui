use super::{AudioError, Output, Playback};
use crate::Clip;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

impl Playback {
    /// Use a real-time, in-memory output queue instead of any device. The
    /// observer receives absolute source offsets and consumed PCM, not writes.
    ///
    /// # Errors
    /// As for [`Self::play`].
    pub fn offline(
        clip: Arc<Clip>,
        observe: impl FnMut(usize, &[i16]) + Send + 'static,
    ) -> Result<Self, AudioError> {
        let observe = Arc::new(Mutex::new(observe));
        Self::start(clip, move |start| {
            Ok(Offline {
                start,
                observe: Arc::clone(&observe),
                queue: VecDeque::with_capacity(super::AHEAD),
                clock: Instant::now(),
                tick: 0,
                presented: 0,
            })
        })
    }
}

struct Offline<F> {
    start: usize,
    observe: Arc<Mutex<F>>,
    queue: VecDeque<i16>,
    clock: Instant,
    tick: usize,
    presented: usize,
}

impl<F: FnMut(usize, &[i16])> Output for Offline<F> {
    fn step(&mut self, offer: Option<&[i16]>) -> Result<(usize, usize), AudioError> {
        let due = self.clock.elapsed().as_nanos() * 48_000 / 1_000_000_000;
        let due = usize::try_from(due).map_err(|_| AudioError::Interrupted)?;
        self.advance(due, offer.unwrap_or_default());
        Ok((offer.map_or(0, <[i16]>::len), self.presented))
    }
}

impl<F: FnMut(usize, &[i16])> Offline<F> {
    fn advance(&mut self, due: usize, samples: &[i16]) {
        // Empty time is not credit against a later write.
        let count = (due - self.tick).min(self.queue.len());
        self.tick = due;
        if count > 0 {
            (self.observe.lock().expect("offline observer"))(
                self.start + self.presented,
                &self.queue.make_contiguous()[..count],
            );
            self.queue.drain(..count);
            self.presented += count;
        }
        self.queue.extend(samples);
    }
}

#[test]
fn starvation_does_not_preplay_a_later_refill() {
    let mut out = Offline {
        start: 0,
        queue: VecDeque::new(),
        clock: Instant::now(),
        tick: 0,
        presented: 0,
        observe: Arc::new(Mutex::new(|_: usize, _: &[i16]| {})),
    };
    out.advance(0, &[1, 2]);
    out.advance(10, &[3, 4]);
    out.advance(11, &[]);
    assert_eq!(out.presented, 3);
    assert_eq!(out.queue, [4]);
}
