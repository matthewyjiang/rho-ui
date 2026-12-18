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
    presented: usize,
}

impl<F: FnMut(usize, &[i16])> Output for Offline<F> {
    fn step(&mut self, offer: Option<&[i16]>) -> Result<(usize, usize), AudioError> {
        let due = self.clock.elapsed().as_nanos() * 48_000 / 1_000_000_000;
        let due = usize::try_from(due).map_err(|_| AudioError::Interrupted)?;
        let count = (due - self.presented).min(self.queue.len());
        if count > 0 {
            (self.observe.lock().expect("offline observer"))(
                self.start + self.presented,
                &self.queue.make_contiguous()[..count],
            );
            self.queue.drain(..count);
            self.presented += count;
        }
        let samples = offer.unwrap_or_default();
        self.queue.extend(samples);
        Ok((samples.len(), self.presented))
    }
}
