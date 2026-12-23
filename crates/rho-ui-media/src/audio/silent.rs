use super::{AudioError, Output};
use std::time::{Duration, Instant};

pub(super) struct Silent {
    start: Instant,
    tick: u128,
    presented: usize,
}

impl Silent {
    pub(super) fn new() -> Self {
        Self {
            start: Instant::now(),
            tick: 0,
            presented: 0,
        }
    }

    fn advance(&mut self, elapsed: Duration, available: usize) -> (usize, usize) {
        // Count from stream start to retain fractional ticks. Discard time
        // beyond this window (e.g. suspend), not credit against future frames.
        let due = elapsed.as_nanos() * 48_000 / 1_000_000_000;
        let count = usize::try_from(due.saturating_sub(self.tick))
            .unwrap_or(usize::MAX)
            .min(available);
        self.tick = due;
        self.presented += count;
        (count, self.presented)
    }
}

impl Output for Silent {
    // No device clock to lose. Only the playback thread itself can be late.
    const CAN_STALL: bool = false;

    fn step(&mut self, offer: Option<&[i16]>) -> Result<(usize, usize), AudioError> {
        Ok(self.advance(self.start.elapsed(), offer.unwrap_or_default().len()))
    }
}

#[test]
fn suspension_cannot_skip_the_rest_of_a_clip_or_bank_time() {
    let mut clock = Silent::new();
    let gap = Duration::from_secs(60);
    assert_eq!(
        clock.advance(Duration::from_millis(10), super::AHEAD),
        (480, 480)
    );
    assert_eq!(
        clock.advance(gap, super::AHEAD),
        (super::AHEAD, 480 + super::AHEAD)
    );
    assert_eq!(
        clock.advance(gap + Duration::from_millis(1), super::AHEAD),
        (48, 528 + super::AHEAD)
    );
}
