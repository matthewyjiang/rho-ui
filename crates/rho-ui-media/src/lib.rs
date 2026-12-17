//! Bounded short-clip decoder for a desktop media worker. Accepts complete,
//! trusted bytes only: decoding is synchronous, native and not sandboxed here.
//! No file, network or audio device is part of this interface.
//!
//! Linux x86-64 dynamically resolves the system `FFmpeg` 6.1 or 4.4 ABI
//! pair. Neither development headers nor a player executable are required.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

mod mp4;
mod native;
pub use native::check_support;

/// Byte limits supplied by the worker, independent of container metadata.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Maximum complete compressed file.
    pub input: usize,
    /// Maximum combined NV12 and PCM storage, including codec padding.
    pub decoded: usize,
}

/// Why a clip could not be decoded. No partial output is returned.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Truncated or inconsistent container.
    Invalid,
    /// Not the supported self-contained AVC + AAC profile.
    Unsupported,
    /// A caller-supplied byte budget was exceeded.
    Budget {
        /// Which payload was over budget.
        payload: &'static str,
        /// Requested bytes.
        requested: usize,
        /// Maximum bytes permitted.
        limit: usize,
    },
    /// Missing OS component, distinct from a decoder rejecting the input.
    Unavailable(&'static str),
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

/// One contiguous 48 kHz mono timeline, with constant-rate video.
#[derive(Debug)]
pub struct Clip {
    video: Vec<u8>,
    pcm: Vec<i16>,
    width: u16,
    height: u16,
    samples_per_frame: usize,
}

/// Borrowed outputs at the same presentation instant.
#[derive(Debug)]
pub struct Position<'a> {
    /// Packed NV12 (full Y plane followed by interleaved half-resolution UV).
    pub nv12: &'a [u8],
    /// Signed mono samples remaining, starting at the requested offset.
    pub pcm: &'a [i16],
}

impl Clip {
    /// Decode a self-contained, non-fragmented MP4 in memory. Currently only
    /// AVC with no composition offsets and mono 48 kHz AAC-LC are supported.
    ///
    /// # Errors
    /// Fails on unsupported formats, malformed input, budget violations,
    /// absent system codecs or any incomplete decode.
    pub fn decode(bytes: &[u8], limits: Limits) -> Result<Self, Error> {
        check("input", bytes.len(), limits.input)?;
        let movie = mp4::Movie::parse(bytes)?;
        let pixels = usize::from(movie.width) * usize::from(movie.height);
        let video_size = (pixels + pixels / 2)
            .checked_mul(movie.video.len())
            .ok_or(Error::Invalid)?;
        let audio_samples = movie.audio.len().checked_mul(1024).ok_or(Error::Invalid)?;
        let size = audio_samples
            .checked_mul(2)
            .and_then(|n| video_size.checked_add(n))
            .ok_or(Error::Invalid)?;
        check("decoded", size, limits.decoded)?;
        let mut video = vec![0; video_size];
        let mut pcm = vec![0; audio_samples];
        native::video(&movie, &mut video)?;
        native::audio(&movie, &mut pcm)?;
        pcm.copy_within(movie.priming.., 0);
        pcm.truncate(movie.duration);
        Ok(Self {
            video,
            pcm,
            width: movie.width,
            height: movie.height,
            samples_per_frame: movie.samples_per_frame,
        })
    }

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
