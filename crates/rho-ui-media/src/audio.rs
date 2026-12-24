//! Local output for a supervised clip. Redraw from the confirmed sample, not
//! from time since the click. Only a clip with sound opens a device.

mod native;
#[cfg(any(test, feature = "test-support"))]
mod offline;
mod silent;

use crate::Clip;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Failure to start or continue a presentation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioError {
    /// This clip already has a playback owner.
    Busy,
    /// The audio thread failed.
    Worker,
    /// No compatible system output is available.
    Unavailable,
    /// Linux: the `PulseAudio` client library, which `PipeWire` takes too, is missing.
    Library,
    /// The reported route latency exceeds the available playout window.
    Latency {
        /// Reported downstream latency in 48 kHz samples (rounded up).
        requested: usize,
        /// Maximum latency in the same units.
        limit: usize,
    },
    /// The output was lost or stopped reporting a usable playback clock.
    Interrupted,
    /// A responsive endpoint reported no new presentation boundary.
    Stalled {
        /// Observed interval without progress.
        elapsed: Duration,
        /// Maximum tolerated no-progress interval.
        limit: Duration,
    },
}

impl std::fmt::Display for AudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("another player is active"),
            Self::Worker => f.write_str("audio thread failed"),
            Self::Unavailable => f.write_str("sound output unavailable"),
            Self::Library => f.write_str("libpulse unavailable"),
            Self::Latency { requested, limit } => write!(
                f,
                "output latency: {requested} samples, limit {limit} at 48 kHz"
            ),
            Self::Interrupted => f.write_str("sound output interrupted"),
            Self::Stalled { elapsed, limit } => {
                write!(f, "sound output stalled for {elapsed:?} (limit {limit:?})")
            }
        }
    }
}

impl std::error::Error for AudioError {}

/// Only `Closed` and `Failed` release the player's clip reference.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// Opening, or retiring submitted audio before applying a control.
    Preparing,
    /// The sample follows output presentation, including while draining.
    Playing,
    /// All previously submitted samples have finished playing.
    Paused,
    /// The final sample played or the user sought to the end.
    Ended,
    /// Output and clip ownership have retired.
    Closed,
    /// Playback stopped and retired; never fall back to silent playback.
    Failed(AudioError),
}

/// Read state and position together, once per repaint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    /// Absolute 48 kHz sample boundary. Clamp to the last sample for the end still.
    pub sample: usize,
    /// Transport state at this boundary.
    pub state: State,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Pending {
    None,
    Retire,
    Seek(usize),
    Close,
}

#[derive(Debug)]
struct Control {
    snapshot: Snapshot,
    pending: Pending,
    playing: bool,
}

#[derive(Debug)]
struct Shared {
    control: Mutex<Control>,
    changed: Condvar,
    #[cfg(test)]
    observed: Condvar,
}

/// Nonblocking control of a single presentation. Dropping requests close.
#[derive(Debug)]
pub struct Playback(Arc<Shared>);

// The decoder's reservation excludes other clips, but not a second player
// using another Arc to the same clip.
static ACTIVE: AtomicBool = AtomicBool::new(false);
struct Admission;
impl Drop for Admission {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

impl Playback {
    /// Start playback, opening local system output only for a sound track.
    ///
    /// # Errors
    /// Fails for concurrent playback or a thread start failure. Device errors
    /// arrive asynchronously as [`State::Failed`].
    pub fn play(clip: Arc<Clip>) -> Result<Self, AudioError> {
        match clip.sound {
            crate::Sound::Recorded => Self::start(clip, |_| native::Output::open()),
            crate::Sound::Silent => Self::start(clip, |_| Ok(silent::Silent::new())),
        }
    }

    fn start<O: Output>(
        clip: Arc<Clip>,
        open: impl FnMut(usize) -> Result<O, AudioError> + Send + 'static,
    ) -> Result<Self, AudioError> {
        if ACTIVE.swap(true, Ordering::Acquire) {
            return Err(AudioError::Busy);
        }
        let admission = Admission;
        let shared = Arc::new(Shared {
            control: Mutex::new(Control {
                snapshot: Snapshot {
                    sample: 0,
                    state: State::Preparing,
                },
                pending: Pending::None,
                playing: true,
            }),
            changed: Condvar::new(),
            #[cfg(test)]
            observed: Condvar::new(),
        });
        let owner = Arc::clone(&shared);
        thread::Builder::new()
            .name("media-output".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    owner.run(&clip.pcm, open)
                }))
                .unwrap_or(Err(AudioError::Worker));
                drop(clip);
                drop(admission);
                owner.lock().snapshot.state =
                    outcome.map_or_else(State::Failed, |()| State::Closed);
                #[cfg(test)]
                owner.observed.notify_all();
            })
            .map_err(|_| AudioError::Worker)?;
        Ok(Self(shared))
    }

    /// Latest confirmed position. No device call or wait for a worker.
    pub fn snapshot(&self) -> Snapshot {
        self.0.lock().snapshot
    }

    fn request(&self, update: impl FnOnce(&mut Control)) {
        let mut control = self.0.lock();
        if control.pending == Pending::Close
            || matches!(control.snapshot.state, State::Closed | State::Failed(_))
        {
            return;
        }
        update(&mut control);
        control.snapshot.state = State::Preparing;
        self.0.changed.notify_one();
    }

    /// Stop feeding the device. Observe [`State::Paused`] before assuming quiet.
    pub fn pause(&self) {
        self.request(|c| {
            c.playing = false;
            // Resume changes intent but cannot cancel an accepted retirement.
            if c.pending == Pending::None {
                c.pending = Pending::Retire;
            }
        });
    }

    /// Continue at the paused boundary. Use [`Self::replay`] at end.
    pub fn resume(&self) {
        self.request(|c| c.playing = true);
    }

    /// Seek without changing play/pause intent. Beyond the last sample means end.
    pub fn seek(&self, sample: usize) {
        self.request(|c| c.pending = Pending::Seek(sample));
    }

    /// Play from the start without another read or decode.
    pub fn replay(&self) {
        self.request(|c| {
            c.pending = Pending::Seek(0);
            c.playing = true;
        });
    }

    /// Revoke further playback. Wait for Closed or Failed before replacing.
    pub fn close(&self) {
        self.request(|c| c.pending = Pending::Close);
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.close();
    }
}

// Two 33 ms gaps (worst observed headless sink stall), rounded up to a
// whole 60 Hz picture count. Also bounds the media tail on pause or seek.
const AHEAD: usize = 4 * 800;
const TICK: Duration = Duration::from_micros(1_000_000 / (60 * 4));

trait Output {
    const CAN_STALL: bool = true;

    // None means drain, Some(empty) means wait for room. Return the accepted
    // prefix length and the stream-relative presentation clock.
    fn step(&mut self, samples: Option<&[i16]>) -> Result<(usize, usize), AudioError>;

    fn retire(self) -> Result<(), AudioError>
    where
        Self: Sized,
    {
        Ok(())
    }
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Control> {
        self.control.lock().expect("audio control")
    }

    fn run<O: Output>(
        &self,
        pcm: &[i16],
        mut open: impl FnMut(usize) -> Result<O, AudioError>,
    ) -> Result<(), AudioError> {
        loop {
            let mut control = self.lock();
            match control.pending {
                Pending::Close => return Ok(()),
                Pending::Seek(sample) => control.snapshot.sample = sample.min(pcm.len()),
                Pending::Retire | Pending::None => {}
            }
            control.pending = Pending::None;
            let start = control.snapshot.sample;
            if start == pcm.len() || !control.playing {
                control.snapshot.state = if start == pcm.len() {
                    control.playing = false;
                    State::Ended
                } else {
                    State::Paused
                };
                #[cfg(test)]
                self.observed.notify_all();
                drop(self.changed.wait(control).expect("audio control"));
                continue;
            }
            control.snapshot.state = State::Preparing;
            drop(control);
            self.stream(&pcm[start..], start, open(start)?)?;
        }
    }

    fn stream<O: Output>(
        &self,
        pcm: &[i16],
        start: usize,
        mut output: O,
    ) -> Result<(), AudioError> {
        // 30 s is an entire longest supported presentation without advancing
        // even one sample. A wedged native call is not interruptible.
        const STALL: Duration = Duration::from_secs(30);
        let mut written = 0;
        let mut presented = 0;
        let mut progress = Instant::now();
        loop {
            let draining = self.lock().pending != Pending::None || written == pcm.len();
            if draining && written == presented {
                break;
            }
            let end = if draining {
                written
            } else {
                pcm.len().min(presented + AHEAD)
            };
            let (accepted, position) = output.step((!draining).then_some(&pcm[written..end]))?;
            if accepted > end - written || position < presented || position > written + accepted {
                return Err(AudioError::Interrupted);
            }
            written += accepted;
            if position > presented {
                progress = Instant::now();
            } else if O::CAN_STALL && progress.elapsed() >= STALL {
                return Err(AudioError::Stalled {
                    elapsed: progress.elapsed(),
                    limit: STALL,
                });
            }
            presented = position;
            let mut control = self.lock();
            control.snapshot.sample = start + presented;
            if control.pending == Pending::None && presented != 0 {
                control.snapshot.state = State::Playing;
            }
            if presented == pcm.len() || (draining && presented == written) {
                break;
            }
            drop(
                self.changed
                    .wait_timeout(control, TICK)
                    .expect("audio control"),
            );
        }
        output.retire()
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::wait;
