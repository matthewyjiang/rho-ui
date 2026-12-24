use crate::sound::{Aac, Format, PACKET};
use crate::{mp4::Movie, progress, Component, Error};
use std::ffi::{c_char, c_void, CStr};
use std::sync::atomic::{AtomicBool, Ordering};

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
    places: *const usize,
    slots: *const usize,
    shown: usize,
    config: Packet,
    sps: Packet,
    pps: Packet,
    rate: u32,
    channels: u32,
    context: *const c_void,
    cancelled: unsafe extern "C" fn(*const c_void) -> bool,
    entered: unsafe extern "C" fn(*const c_void, *const c_char),
}

/// What the adapter's callbacks need, borrowed until it returns.
struct Job<'a> {
    cancel: &'a AtomicBool,
    stream: &'static str,
}

unsafe extern "C" fn cancelled(context: *const c_void) -> bool {
    // SAFETY: track borrows the job until the synchronous adapter returns.
    let job = unsafe { &*context.cast::<Job<'_>>() };
    job.cancel.load(Ordering::Relaxed)
}

unsafe extern "C" fn entered(context: *const c_void, step: *const c_char) {
    // SAFETY: track borrows the job until the synchronous adapter returns.
    let job = unsafe { &*context.cast::<Job<'_>>() };
    // SAFETY: the adapter passes only static ASCII literals.
    let step: &'static CStr = unsafe { CStr::from_ptr(step) };
    progress::enter(job.stream, step.to_str().unwrap_or("unknown"));
}

fn track(packets: &[Packet], config: &[u8], job: &Job<'_>) -> Track {
    Track {
        packets: packets.as_ptr(),
        count: packets.len(),
        places: std::ptr::null(),
        slots: std::ptr::null(),
        shown: 0,
        config: Packet::new(config),
        sps: Packet::new(&[]),
        pps: Packet::new(&[]),
        rate: 0,
        channels: 0,
        context: std::ptr::from_ref(job).cast(),
        cancelled,
        entered,
    }
}

#[repr(C)]
#[derive(Default)]
struct OutputError {
    requested: usize,
    received: usize,
    stride: u32,
    stream_flags: u32,
    changes: u32,
    events: u32,
    minimum_input: u32,
    local: u32,
    accepted: usize,
    stage: *const c_char,
}

unsafe extern "C" {
    fn rho_media_decode(
        width: u16,
        height: u16,
        track: Track,
        output: *mut c_void,
        error: *mut OutputError,
    ) -> i32;
}

fn packets(slices: &[&[u8]]) -> Vec<Packet> {
    slices.iter().map(|s| Packet::new(s)).collect()
}

pub(super) fn video(movie: &Movie<'_>, dest: &mut [u8], cancel: &AtomicBool) -> Result<(), Error> {
    let frames = packets(&movie.video);
    let pixels = usize::from(movie.width) * usize::from(movie.height);
    let timeline = &movie.timeline;
    if dest.len() != pixels * 3 / 2 * timeline.starts.len() {
        return Err(Error::Invalid);
    }
    if timeline.places.len() != frames.len() {
        return Err(Error::Invalid);
    }
    let job = Job {
        cancel,
        stream: "video",
    };
    progress::enter(job.stream, "adapter");
    let mut error = OutputError::default();
    let track = Track {
        places: timeline.places.as_ptr(),
        slots: timeline.slots.as_ptr(),
        shown: timeline.starts.len(),
        sps: Packet::new(movie.avcc.sps),
        pps: Packet::new(movie.avcc.pps),
        ..track(&frames, movie.avcc.record, &job)
    };
    // SAFETY: all packet storage and tables live through this synchronous
    // call. There is one place per packet and one slot per place, and dest
    // has room for one packed NV12 frame per slot (native/media.h).
    let result = unsafe {
        rho_media_decode(
            movie.width,
            movie.height,
            track,
            dest.as_mut_ptr().cast(),
            &raw mut error,
        )
    };
    error.finish(result, "NV12")
}

pub(super) fn audio(aac: &Aac<'_>, dest: &mut [i16], cancel: &AtomicBool) -> Result<(), Error> {
    let samples = packets(&aac.packets);
    let Format { rate, channels } = aac.format;
    if dest.len() != samples.len() * PACKET * usize::from(channels) {
        return Err(Error::Invalid);
    }
    let job = Job {
        cancel,
        stream: "audio",
    };
    progress::enter(job.stream, "adapter");
    let mut error = OutputError::default();
    let track = Track {
        rate: rate.into(),
        channels: channels.into(),
        ..track(&samples, aac.config, &job)
    };
    // SAFETY: width zero selects audio. Each packet can write 1024 samples of
    // each channel, and neither the packets nor the output are retained.
    let result = unsafe { rho_media_decode(0, 0, track, dest.as_mut_ptr().cast(), &raw mut error) };
    error.finish(result, "PCM")
}

impl OutputError {
    fn finish(self, result: i32, stream: &'static str) -> Result<(), Error> {
        if result != 0 && !self.stage.is_null() {
            // SAFETY: the adapter sets this only to static ASCII literals, never input data.
            let stage = unsafe { CStr::from_ptr(self.stage) };
            return Err(Error::Output {
                stage: stage.to_str().unwrap_or("unknown"),
                code: (self.local == 0).then_some(result),
                accepted: self.accepted,
                minimum_input: self.minimum_input,
                stream,
                expected: self.requested,
                received: self.received,
                stride: self.stride,
                stream_flags: self.stream_flags,
                changes: self.changes,
                events: self.events,
            });
        }
        status(result)
    }
}

fn status(result: i32) -> Result<(), Error> {
    match result {
        0 => Ok(()),
        1 => Err(Error::Unavailable(Component::Adapter)),
        2 => Err(Error::Unavailable(Component::Ffmpeg)),
        3 => Err(Error::Unavailable(Component::H264)),
        4 => Err(Error::Unavailable(Component::Aac)),
        5 => Err(Error::Unavailable(Component::MediaFoundation)),
        code => Err(Error::Decode(code)),
    }
}

/// A missing or failing picture transform must not hide an AAC regression.
#[test]
fn independent_aac_soundtrack() {
    use std::io::Write as _;
    // The progress record has one writer at a time.
    let _slot = crate::test_decoder::serial();
    let cancel = AtomicBool::new(false);
    let movie = Movie::parse(include_bytes!("../tests/bars.mp4"), &cancel).unwrap();
    let aac = movie.audio.unwrap();
    let mut pcm = vec![0; aac.packets.len() * PACKET];
    if let Err(error) = audio(&aac, &mut pcm, &cancel) {
        assert!(
            matches!(error, Error::Unavailable(_)) && !crate::test_decoder::required(),
            "AAC initialization: {error:?}"
        );
        writeln!(std::io::stderr(), "AAC NOT DECODED: {error:?}").unwrap();
        return;
    }
    let presentation = &pcm[aac.start..aac.start + movie.duration];
    assert_eq!(presentation.len(), 48000);
    for (k, block) in presentation.as_chunks::<6000>().0.iter().enumerate() {
        let cycles = block[300..2700]
            .windows(2)
            .filter(|p| p[0] < 0 && p[1] >= 0)
            .count();
        assert!(cycles.abs_diff(20 + k * 16) <= 1, "tone {k}: {cycles}");
        assert!(block[4000..5000].iter().all(|n| n.unsigned_abs() < 1024));
    }
    writeln!(
        std::io::stderr(),
        "AAC independently decoded: 48000 PCM samples, 8 tone/silence markers"
    )
    .unwrap();
}
