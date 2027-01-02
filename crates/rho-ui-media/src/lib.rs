//! One short, self-contained AVC clip with optional AAC. Reserve on Play,
//! read at most [`INPUT_LIMIT`] bytes, then await [`Permit::decode`]'s job.
//! Start [`audio::Playback`] explicitly with the resulting shared clip.
//! No paths or URLs cross the media boundary. Parsing
//! and system codecs run off the caller's thread, **not** in a sandbox.
//!
//! Linux x86-64 uses the system's `FFmpeg` 4 to 9. Only clips with sound
//! need an AAC decoder and the `PulseAudio` client library. Neither
//! development headers nor a player executable are required.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

pub mod audio;
mod avc;
mod colors;
mod mp4;
mod native;
mod progress;
mod resample;
mod sound;
mod stream;
mod supervisor;
mod timeline;
mod turn;

#[cfg(test)]
#[path = "../tests/decoder/mod.rs"]
mod test_decoder;

pub use colors::Colors;
pub use progress::progress;
pub use supervisor::{reserve, reserve_next, still, Decode, Permit};

use crate::stream::{Plan, Stream};
use crate::turn::Turn;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

// With the file limit these bound our own memory to about 160 MiB: 48 of file,
// 9 of sound and, at 1080p, 101 of pictures (`stream::HELD`). Ordinary files
// have half as many. The system's decoder has its own memory on top.
pub use rho_ui_mp4::INPUT_LIMIT;
use rho_ui_mp4::SECONDS;

/// Every clip's clock and sound, in samples per second.
const RATE: u16 = 48_000;
const MAX_SAMPLES: usize = SECONDS * 48_000;

fn checkpoint(cancel: &AtomicBool) -> Result<(), Error> {
    if cancel.load(Ordering::Relaxed) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

/// What this system lacks to decode a clip.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Component {
    /// An adapter for this processor. Linux has one for x86-64 only.
    Adapter,
    /// Linux: `FFmpeg`'s libraries, in a version this crate knows.
    Ffmpeg,
    /// An H.264 decoder. On Linux, `FFmpeg` is there without one.
    H264,
    /// An AAC decoder. On Linux, `FFmpeg` is there without one.
    Aac,
    /// Windows: the Media Foundation platform.
    MediaFoundation,
}

/// What a readable file has that can't be played here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// It isn't an MP4.
    Container,
    /// An MP4 written in pieces, as while recording.
    Fragmented,
    /// Pictures other than H.264's, by name where it is known.
    Codec(Option<&'static str>),
    /// Wider or higher than allowed, in pixels, either way up.
    Size(u32, u32),
    /// Colors other than 8-bit 4:2:0.
    Color,
    /// Two half pictures woven into one.
    Interlaced,
    /// A second set of H.264 parameters, midway.
    Changes,
    /// No keyframe at or before the first picture to show.
    NoStart,
    /// Several edits, or one that changes the speed or delays a track.
    Cuts,
    /// No pictures at all.
    NoPicture,
    /// A second picture track, or only ones that are disabled or left out of the
    /// movie.
    Tracks,
    /// Sound other than AAC-LC in mono or stereo at up to 48 kHz, by name
    /// where it has one.
    Sound(Option<&'static str>),
    /// Sound that overlaps, or a clock other than its rate.
    SoundTiming,
    /// Tables, references or sizes that this reader doesn't take.
    Layout,
}

/// What a clip has too much of.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Payload {
    /// The file, in bytes.
    Input,
    /// Pictures in the file.
    Pictures,
    /// Samples at 48 kHz, from start to end.
    Length,
}

/// Why a clip could not be decoded, or stops while it plays.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Another read, decode or retained clip already holds the slot.
    Busy,
    /// The owner revoked this decode before accepting its result.
    Cancelled,
    /// A worker could not start or unwound unexpectedly.
    Worker,
    /// Memory for the decoded clip could not be reserved.
    Allocation,
    /// Truncated or inconsistent container.
    Invalid,
    /// A readable file, but not one that can be played here.
    Unsupported(Refusal),
    /// A clip budget was exceeded.
    Budget {
        /// Which payload was over budget.
        payload: Payload,
        /// Requested amount.
        requested: usize,
        /// Maximum amount permitted.
        limit: usize,
    },
    /// Missing OS component, distinct from a decoder rejecting the input.
    Unavailable(Component),
    /// A transform failed or did not fill the required format or presentation range.
    Output {
        /// Transform operation or local validation step that failed.
        stage: &'static str,
        /// Original failed HRESULT, absent for a local validation error.
        code: Option<i32>,
        /// Number of packets accepted before the failure.
        accepted: usize,
        /// Last reported minimum input buffer size in bytes.
        minimum_input: u32,
        /// Which output failed validation.
        stream: &'static str,
        /// Expected byte count, stride or remaining capacity.
        expected: usize,
        /// Bytes actually supplied.
        received: usize,
        /// Reported NV12 row bytes, or zero for PCM or an unspecified stride.
        stride: u32,
        /// Media Foundation output allocation flags.
        stream_flags: u32,
        /// Output type changes during decode.
        changes: u32,
        /// Events consumed without a sample.
        events: u32,
    },
    /// A native decoder failed or returned unexpected output.
    Decode(i32),
    /// A native decoder gave other pictures than the file has, and how so.
    Pictures(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("another clip is still in use"),
            Self::Cancelled => f.write_str("decoding cancelled"),
            Self::Worker => f.write_str("decoder thread failed"),
            Self::Allocation => f.write_str("not enough memory for this clip"),
            Self::Invalid => f.write_str("invalid or incomplete MP4"),
            Self::Unsupported(why) => write!(f, "unsupported clip: {why:?}"),
            Self::Budget {
                payload,
                requested,
                limit,
            } => write!(f, "{payload:?}: requested {requested}, limit {limit}"),
            Self::Unavailable(component) => write!(f, "{component:?} unavailable"),
            Self::Output { stage, stream, .. } => write!(f, "{stream} decoder failed at {stage}"),
            Self::Decode(code) => write!(f, "system decoder failed ({code})"),
            Self::Pictures(why) => write!(f, "system decoder failed ({why})"),
        }
    }
}

impl std::error::Error for Error {}

impl From<Refusal> for Error {
    fn from(why: Refusal) -> Self {
        Self::Unsupported(why)
    }
}

fn check(payload: Payload, requested: usize, limit: usize) -> Result<(), Error> {
    if requested > limit {
        return Err(Error::Budget {
            payload,
            requested,
            limit,
        });
    }
    Ok(())
}

enum Sound {
    Silent,
    Recorded,
}

/// One contiguous 48 kHz mono timeline, and pictures that each start at
/// their own sample of it.
pub struct Clip {
    stream: Arc<Stream>,
    pcm: Vec<i16>,
    sound: Sound,
    width: u16,
    height: u16,
    turn: Turn,
    colors: Colors,
    /// The sample each picture starts at: rising, from zero.
    starts: Vec<usize>,
}

impl Drop for Clip {
    fn drop(&mut self) {
        self.stream.close();
    }
}

/// A decoded picture.
pub struct Picture {
    /// Its number among the clip's shown pictures ([`Clip::index`]).
    pub index: usize,
    /// Packed NV12 (full Y plane followed by interleaved half-resolution UV),
    /// not turned upright: [`Clip::stored`] says where a shown pixel is.
    pub nv12: Vec<u8>,
}

impl fmt::Debug for Clip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Clip")
            .field("dimensions", &self.dimensions())
            .field("samples", &self.pcm.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

// Drop order matters even on a failed spawn or decode: release the compressed
// storage before admitting another host read.
struct Request {
    bytes: Vec<u8>,
    _permit: Permit,
}

impl Request {
    /// Hands over the clip with its first picture, and goes on decoding until
    /// it is dropped.
    fn decode(self, cancel: &Arc<AtomicBool>, ready: impl FnOnce(Clip)) -> Result<(), Error> {
        progress::enter("file", "parse");
        let movie = mp4::Movie::parse(&self.bytes, cancel)?;
        let duration = movie.duration;
        let (sound, mut pcm) = match movie.audio.as_ref() {
            Some(aac) => (Sound::Recorded, aac.samples(duration, cancel)?),
            None => (Sound::Silent, sound::reserve(duration)?),
        };
        checkpoint(cancel)?;
        pcm.resize(duration, 0);
        let stream = Arc::new(Stream::new(Arc::clone(cancel)));
        let job = native::Job {
            cancel,
            stream: "video",
        };
        let plan = Plan {
            packets: &movie.video,
            keys: &movie.keys,
            timeline: &movie.timeline,
        };
        let open = || native::Decoder::open(&movie, &job);
        // Not made earlier: dropping it after an error would say it was closed.
        stream.serve(&plan, open, || {
            ready(Clip::of(&movie, &stream, pcm, sound));
        })
    }
}

/// Hands over a clip without its sound that stays at its first picture.
fn first_picture(
    bytes: &[u8],
    cancel: &Arc<AtomicBool>,
    ready: impl FnOnce(Clip),
) -> Result<(), Error> {
    let movie = mp4::Movie::parse(bytes, cancel)?;
    // Closed apart from `cancel`, which would say that the clip isn't wanted.
    let stream = Arc::new(Stream::new(Arc::default()));
    let job = native::Job {
        cancel,
        stream: "still",
    };
    let plan = Plan {
        packets: &movie.video,
        keys: &movie.keys,
        timeline: &movie.timeline,
    };
    let open = || native::Decoder::open(&movie, &job);
    stream.serve(&plan, open, || {
        stream.close();
        ready(Clip::of(&movie, &stream, Vec::new(), Sound::Silent));
    })
}

#[cfg(test)]
impl Clip {
    /// One that is never decoded.
    fn still(pcm: Vec<i16>, sound: Sound) -> Self {
        Self {
            stream: Arc::new(Stream::new(Arc::default())),
            pcm,
            sound,
            width: 2,
            height: 2,
            turn: Turn::default(),
            colors: Colors::of(None, colors::Range::Limited, 2),
            starts: vec![0],
        }
    }
}

impl Clip {
    fn of(movie: &mp4::Movie<'_>, stream: &Arc<Stream>, pcm: Vec<i16>, sound: Sound) -> Self {
        Self {
            stream: Arc::clone(stream),
            pcm,
            sound,
            width: movie.width,
            height: movie.height,
            turn: movie.turn,
            colors: movie.avcc.colors,
            starts: movie.timeline.starts.clone(),
        }
    }

    /// Frame size in pixels, upright.
    pub fn dimensions(&self) -> (u16, u16) {
        self.turn.shown(self.width, self.height)
    }

    /// Where in [`Picture::nv12`] the pixel shown at `x`, `y` has its luma,
    /// and where its pair of chroma values starts.
    #[inline]
    pub fn stored(&self, x: usize, y: usize) -> (usize, usize) {
        let (width, height) = (usize::from(self.width), usize::from(self.height));
        let (column, row) = self.turn.stored(x, y, width, height);
        let pair = (height + row / 2) * width + (column & !1);
        (row * width + column, pair)
    }

    /// What the values in [`Picture::nv12`] mean.
    pub fn colors(&self) -> Colors {
        self.colors
    }

    /// Its sound, zero wherever there is none: as long as the clip.
    pub fn pcm(&self) -> &[i16] {
        &self.pcm
    }

    /// Which picture belongs to `sample`.
    pub fn index(&self, sample: usize) -> usize {
        // The first starts at zero, and the last is held to the end.
        self.starts.partition_point(|&start| start <= sample) - 1
    }

    /// Says that the clip stands at `sample`, and returns the newest picture
    /// for it that is decoded: none from before `from`, where it last jumped
    /// to. Never waits.
    ///
    /// # Errors
    /// The file turned out to be faulty, or its decoder failed.
    pub fn at(&self, from: usize, sample: usize) -> Result<Option<Arc<Picture>>, Error> {
        self.stream.newest(self.index(from), self.index(sample))
    }
}
