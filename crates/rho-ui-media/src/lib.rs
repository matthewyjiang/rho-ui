//! One short, self-contained AVC clip with optional mono AAC. Reserve on Play,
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
mod mp4;
mod native;
mod progress;
mod supervisor;

#[cfg(test)]
#[path = "../tests/decoder/mod.rs"]
mod test_decoder;

pub use progress::progress;
pub use supervisor::{reserve, Decode, Permit};

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

/// Compressed file limit in bytes, also the caller's host read limit.
/// A 30 s high-motion synthetic clip at 12 Mbit/s took 45.2 MB.
pub const INPUT_LIMIT: usize = 48 * 1024 * 1024;

// Two seconds of 1080p24 used 149.5 MB including padded AAC. These caps
// bound our allocations, not codec scratch, process RSS or execution time.
const DECODED_LIMIT: usize = 160 * 1024 * 1024;
const SECONDS: usize = 30;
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
    /// Not the supported self-contained AVC profile with optional AAC.
    Unsupported,
    /// The sound and picture cannot share one presentation interval.
    LengthMismatch,
    /// A clip budget was exceeded.
    Budget {
        /// Which payload was over budget.
        payload: &'static str,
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
            Self::Unsupported => f.write_str("unsupported clip format"),
            Self::LengthMismatch => f.write_str("sound and picture have different lengths"),
            Self::Budget {
                payload,
                requested,
                limit,
            } => write!(f, "{payload}: requested {requested}, limit {limit}"),
            Self::Unavailable(component) => write!(f, "{component:?} unavailable"),
            Self::Output { stage, stream, .. } => write!(f, "{stream} decoder failed at {stage}"),
            Self::Decode(code) => write!(f, "system decoder failed ({code})"),
        }
    }
}

impl std::error::Error for Error {}

fn check(payload: &'static str, requested: usize, limit: usize) -> Result<(), Error> {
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

/// One contiguous 48 kHz mono timeline, with constant-rate video.
pub struct Clip {
    video: Vec<u8>,
    pcm: Vec<i16>,
    sound: Sound,
    width: u16,
    height: u16,
    samples_per_frame: usize,
    _permit: Permit,
}

/// Borrowed outputs at the same presentation instant.
pub struct Position<'a> {
    /// Packed NV12 (full Y plane followed by interleaved half-resolution UV).
    pub nv12: &'a [u8],
    /// Signed mono samples remaining, zero-filled for a clip without sound.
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

fn storage(pixels: usize, frames: usize, audio_samples: usize) -> Result<usize, Error> {
    let video_size = (pixels + pixels / 2)
        .checked_mul(frames)
        .ok_or(Error::Invalid)?;
    let size = audio_samples
        .checked_mul(2)
        .and_then(|n| video_size.checked_add(n))
        .ok_or(Error::Invalid)?;
    check("decoded bytes", size, DECODED_LIMIT)?;
    Ok(video_size)
}

/// At 24 fps this 2.25 s picture sequence fits alone, but the decoder also
/// needs space for the AAC priming and final padded block.
#[test]
fn charges_padded_audio_against_the_same_budget_as_video() {
    assert_eq!(
        storage(1920 * 1078, 54, 107 * 1024),
        Err(Error::Budget {
            payload: "decoded bytes",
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
        let audio_samples = movie
            .audio
            .as_ref()
            .map_or(movie.duration, |aac| aac.packets.len() * 1024);
        let capacity = audio_samples.max(movie.duration);
        let video_size = storage(pixels, movie.video.len(), capacity)?;
        checkpoint(cancel)?;
        let mut video = Vec::new();
        video
            .try_reserve_exact(video_size)
            .map_err(|_| Error::Allocation)?;
        video.resize(video_size, 0);
        checkpoint(cancel)?;
        native::video(&movie, &mut video, cancel)?;
        checkpoint(cancel)?;
        let mut pcm = Vec::new();
        pcm.try_reserve_exact(capacity)
            .map_err(|_| Error::Allocation)?;
        pcm.resize(audio_samples, 0);
        checkpoint(cancel)?;
        let sound = if let Some(aac) = movie.audio {
            native::audio(&aac, &mut pcm, cancel)?;
            checkpoint(cancel)?;
            pcm.copy_within(aac.priming..aac.priming + aac.playable, 0);
            pcm.truncate(aac.playable);
            pcm.resize(movie.duration, 0);
            Sound::Recorded
        } else {
            Sound::Silent
        };
        progress::enter("clip", "decoded and held");
        Ok(Clip {
            _permit: self.permit,
            video,
            pcm,
            sound,
            width: movie.width,
            height: movie.height,
            samples_per_frame: movie.samples_per_frame,
        })
    }
}

impl Clip {
    /// Frame size in pixels.
    pub fn dimensions(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    /// Seek without decoding or mutating a cursor. End of clip yields `None`.
    pub fn at(&self, sample: usize) -> Option<Position<'_>> {
        if sample >= self.pcm.len() {
            return None;
        }
        let pixels = usize::from(self.width) * usize::from(self.height);
        let size = pixels + pixels / 2;
        let begin = sample / self.samples_per_frame * size;
        Some(Position {
            nv12: &self.video[begin..begin + size],
            pcm: &self.pcm[sample..],
        })
    }
}
