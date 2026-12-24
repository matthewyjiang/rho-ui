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
mod mp4;
mod native;
mod progress;
mod resample;
mod sound;
mod supervisor;
mod timeline;
mod turn;

#[cfg(test)]
#[path = "../tests/decoder/mod.rs"]
mod test_decoder;

pub use progress::progress;
pub use supervisor::{reserve, Decode, Permit};

use crate::turn::Turn;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

/// Compressed file limit in bytes, also the caller's host read limit.
/// A 30 s high-motion synthetic clip at 12 Mbit/s took 45.2 MB.
pub const INPUT_LIMIT: usize = 48 * 1024 * 1024;

// Two seconds of 1080p24 used 149.5 MB including padded AAC. These caps
// bound our allocations, not codec scratch, process RSS or execution time.
const DECODED_LIMIT: usize = 160 * 1024 * 1024;
const SECONDS: usize = 30;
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
    /// Tracks that are extra, disabled or left out of the movie.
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
    /// The decoded pictures and sound, in bytes.
    Decoded,
}

/// Why a clip could not be decoded. No partial output is returned.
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
    video: Vec<u8>,
    pcm: Vec<i16>,
    sound: Sound,
    width: u16,
    height: u16,
    turn: Turn,
    /// The sample each picture starts at: rising, from zero.
    starts: Vec<usize>,
    _permit: Permit,
}

/// Borrowed outputs at the same presentation instant.
pub struct Position<'a> {
    /// Packed NV12 (full Y plane followed by interleaved half-resolution UV),
    /// not turned upright: [`Clip::stored`] says where a shown pixel is.
    pub nv12: &'a [u8],
    /// Signed mono samples remaining, zero-filled wherever sound is absent.
    pub pcm: &'a [i16],
}

impl fmt::Debug for Clip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Clip")
            .field("dimensions", &self.dimensions())
            .field("samples", &self.pcm.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Position<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Position")
            .field("remaining", &self.pcm.len())
            .finish_non_exhaustive()
    }
}

fn storage(pixels: usize, frames: usize, sound: usize) -> Result<usize, Error> {
    let video_size = (pixels + pixels / 2)
        .checked_mul(frames)
        .ok_or(Error::Invalid)?;
    let size = sound
        .checked_mul(2)
        .and_then(|n| video_size.checked_add(n))
        .ok_or(Error::Invalid)?;
    check(Payload::Decoded, size, DECODED_LIMIT)?;
    Ok(video_size)
}

/// At 24 fps this 2.25 s picture sequence fits alone, but the decoder also
/// needs space for the AAC priming and final padded block.
#[test]
fn charges_padded_audio_against_the_same_budget_as_video() {
    assert_eq!(
        storage(1920 * 1078, 54, 107 * 1024),
        Err(Error::Budget {
            payload: Payload::Decoded,
            requested: 167_650_560 + 107 * 2048,
            limit: 160 * 1024 * 1024,
        })
    );
}

// Drop order matters even on a failed spawn or decode: release the compressed
// storage before admitting another host read. Success moves the permit to Clip.
struct Request {
    bytes: Vec<u8>,
    permit: Permit,
}

impl Request {
    fn decode(self, cancel: &AtomicBool) -> Result<Clip, Error> {
        progress::enter("file", "parse");
        let movie = mp4::Movie::parse(&self.bytes, cancel)?;
        let pixels = usize::from(movie.width) * usize::from(movie.height);
        let duration = movie.duration;
        let sound = movie.audio.as_ref();
        let room = sound.map_or(duration, |aac| aac.room(duration));
        let video_size = storage(pixels, movie.timeline.starts.len(), room)?;
        checkpoint(cancel)?;
        let mut video = Vec::new();
        video
            .try_reserve_exact(video_size)
            .map_err(|_| Error::Allocation)?;
        video.resize(video_size, 0);
        checkpoint(cancel)?;
        native::video(&movie, &mut video, cancel)?;
        checkpoint(cancel)?;
        let (sound, mut pcm) = match sound {
            Some(aac) => (Sound::Recorded, aac.samples(duration, cancel)?),
            None => (Sound::Silent, sound::reserve(duration)?),
        };
        checkpoint(cancel)?;
        pcm.resize(duration, 0);
        progress::enter("clip", "decoded and held");
        Ok(Clip {
            _permit: self.permit,
            video,
            pcm,
            sound,
            width: movie.width,
            height: movie.height,
            turn: movie.turn,
            starts: movie.timeline.starts,
        })
    }
}

impl Clip {
    /// Frame size in pixels, upright.
    pub fn dimensions(&self) -> (u16, u16) {
        self.turn.shown(self.width, self.height)
    }

    /// Where in [`Position::nv12`] the pixel shown at `x`, `y` has its luma,
    /// and where its pair of chroma values starts.
    #[inline]
    pub fn stored(&self, x: usize, y: usize) -> (usize, usize) {
        let (width, height) = (usize::from(self.width), usize::from(self.height));
        let (column, row) = self.turn.stored(x, y, width, height);
        let pair = (height + row / 2) * width + (column & !1);
        (row * width + column, pair)
    }

    /// Seek without decoding or mutating a cursor. End of clip yields `None`.
    pub fn at(&self, sample: usize) -> Option<Position<'_>> {
        if sample >= self.pcm.len() {
            return None;
        }
        let pixels = usize::from(self.width) * usize::from(self.height);
        let size = pixels + pixels / 2;
        // The first starts at zero, and the last is held to the end.
        let frame = self.starts.partition_point(|&start| start <= sample) - 1;
        let begin = frame * size;
        Some(Position {
            nv12: &self.video[begin..begin + size],
            pcm: &self.pcm[sample..],
        })
    }
}
