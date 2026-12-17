use crate::{mp4::Movie, Error};

#[repr(C)]
struct Packet {
    data: *const u8,
    len: usize,
}

impl Packet {
    fn new(bytes: &[u8]) -> Self {
        Self {
            data: bytes.as_ptr(),
            len: bytes.len(),
        }
    }
}

#[repr(C)]
struct Track {
    packets: *const Packet,
    count: usize,
    config: Packet,
    sps: Packet,
    pps: Packet,
}

fn track(packets: &[Packet], config: &[u8], sps: &[u8], pps: &[u8]) -> Track {
    Track {
        packets: packets.as_ptr(),
        count: packets.len(),
        config: Packet::new(config),
        sps: Packet::new(sps),
        pps: Packet::new(pps),
    }
}

#[repr(C)]
#[derive(Default)]
struct OutputError {
    requested: usize,
    received: usize,
    stream: i32,
}

unsafe extern "C" {
    fn rho_media_support() -> i32;
    fn rho_media_decode(
        width: u16,
        height: u16,
        period: usize,
        video: Track,
        audio: Track,
        nv12: *mut u8,
        pcm: *mut i16,
        error: *mut OutputError,
    ) -> i32;
}

pub(super) fn decode(movie: &Movie<'_>, video: &mut [u8], audio: &mut [i16]) -> Result<(), Error> {
    let packets = |slices: &[&[u8]]| slices.iter().map(|s| Packet::new(s)).collect::<Vec<_>>();
    let frames = packets(&movie.video);
    let samples = packets(&movie.audio);
    if video.len() != usize::from(movie.width) * usize::from(movie.height) * 3 / 2 * frames.len()
        || audio.len() != samples.len() * 1024
    {
        return Err(Error::Invalid);
    }
    let mut error = OutputError::default();
    // SAFETY: native/media.h borrows these packet tables and their backing
    // bytes synchronously, writing at most one fixed-size output per packet.
    let result = unsafe {
        rho_media_decode(
            movie.width,
            movie.height,
            movie.samples_per_frame,
            track(&frames, movie.avcc.record, movie.avcc.sps, movie.avcc.pps),
            track(&samples, movie.audio_config, &[], &[]),
            video.as_mut_ptr(),
            audio.as_mut_ptr(),
            &raw mut error,
        )
    };
    if error.stream != 0 {
        return Err(Error::OutputSize {
            stream: if error.stream == 1 { "NV12" } else { "PCM" },
            expected: error.requested,
            received: error.received,
        });
    }
    status(result)
}

/// Check for the system components without reading media or opening a device.
/// Call only after an explicit play request, on the worker thread.
///
/// # Errors
/// Returns the missing component or an initialization failure. Success does
/// not guarantee a given file will decode.
pub fn check_support() -> Result<(), Error> {
    // SAFETY: this synchronous platform check takes no arguments or callbacks.
    status(unsafe { rho_media_support() })
}

fn status(result: i32) -> Result<(), Error> {
    match result {
        0 => Ok(()),
        1 => Err(Error::Unavailable(
            "libavcodec development headers at build time",
        )),
        2 => Err(Error::Unavailable("libavcodec or libavutil runtime")),
        3 => Err(Error::Unavailable("H.264 decoder")),
        4 => Err(Error::Unavailable("AAC decoder")),
        5 => Err(Error::Unavailable("Media Foundation platform")),
        code => Err(Error::Decode(code)),
    }
}
