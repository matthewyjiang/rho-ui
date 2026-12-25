use crate::sound::{Aac, Format, PACKET};
use crate::stream::{self, Next};
use crate::{mp4::Movie, progress, Component, Error};
use std::ffi::{c_char, c_void, CStr};
use std::marker::PhantomData;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
#[derive(Default)]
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
struct Host {
    context: *const c_void,
    cancelled: unsafe extern "C" fn(*const c_void) -> bool,
    entered: unsafe extern "C" fn(*const c_void, *const c_char),
}

#[repr(C)]
struct Sound {
    packets: *const Packet,
    count: usize,
    config: Packet,
    rate: u32,
    channels: u32,
    host: Host,
}

#[repr(C)]
struct Pictures {
    width: u16,
    height: u16,
    config: Packet,
    sps: Packet,
    pps: Packet,
    full_range: bool,
    host: Host,
}

/// What the adapter's callbacks need, borrowed as long as they can be called.
pub(super) struct Job<'a> {
    pub cancel: &'a AtomicBool,
    pub stream: &'static str,
}

impl Job<'_> {
    fn host(&self) -> Host {
        progress::enter(self.stream, "adapter");
        Host {
            context: std::ptr::from_ref(self).cast(),
            cancelled,
            entered,
        }
    }
}

unsafe extern "C" fn cancelled(context: *const c_void) -> bool {
    // SAFETY: the job outlives the sound call and the picture decoder.
    let job = unsafe { &*context.cast::<Job<'_>>() };
    job.cancel.load(Ordering::Relaxed)
}

unsafe extern "C" fn entered(context: *const c_void, step: *const c_char) {
    // SAFETY: the job outlives the sound call and the picture decoder.
    let job = unsafe { &*context.cast::<Job<'_>>() };
    // SAFETY: the adapter passes only static ASCII literals.
    let step: &'static CStr = unsafe { CStr::from_ptr(step) };
    progress::enter(job.stream, step.to_str().unwrap_or("unknown"));
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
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
    fn rho_sound_decode(track: *const Sound, pcm: *mut i16, error: *mut OutputError) -> i32;
    fn rho_pictures_open(
        stream: *const Pictures,
        decoder: *mut *mut c_void,
        error: *mut OutputError,
    ) -> i32;
    fn rho_pictures_feed(
        decoder: *mut c_void,
        packet: Packet,
        place: usize,
        error: *mut OutputError,
    ) -> i32;
    fn rho_pictures_next(decoder: *mut c_void, place: *mut usize, error: *mut OutputError) -> i32;
    fn rho_pictures_copy(decoder: *mut c_void, frame: *mut u8, error: *mut OutputError) -> i32;
    fn rho_pictures_restart(decoder: *mut c_void, error: *mut OutputError) -> i32;
    fn rho_pictures_close(decoder: *mut c_void);
}

// From native/media.h.
const FAILED: i32 = 6;
const HUNGRY: i32 = 7;
const ENDED: i32 = 8;

/// The system's picture decoder. Only the thread that opened it may use it,
/// which the pointer sees to.
pub(super) struct Decoder<'a> {
    handle: NonNull<c_void>,
    /// What it did, for an error.
    output: OutputError,
    /// Of one picture.
    bytes: usize,
    borrowed: PhantomData<(&'a Job<'a>, &'a Movie<'a>)>,
}

impl<'a> Decoder<'a> {
    pub(super) fn open(movie: &'a Movie<'_>, job: &'a Job<'_>) -> Result<Self, Error> {
        let stream = Pictures {
            width: movie.width,
            height: movie.height,
            config: Packet::new(movie.avcc.record),
            sps: Packet::new(movie.avcc.sps),
            pps: Packet::new(movie.avcc.pps),
            full_range: movie.avcc.colors.full(),
            host: job.host(),
        };
        let mut output = OutputError::default();
        let mut handle = std::ptr::null_mut();
        // SAFETY: the movie's bytes and the job outlive the decoder. `stream`
        // itself is copied.
        let result =
            unsafe { rho_pictures_open(&raw const stream, &raw mut handle, &raw mut output) };
        output.check(result, "NV12")?;
        Ok(Self {
            handle: NonNull::new(handle).ok_or(Error::Decode(FAILED))?,
            output,
            bytes: usize::from(movie.width) * usize::from(movie.height) * 3 / 2,
            borrowed: PhantomData,
        })
    }

    /// Each error has its own details: decoding can go on after one.
    fn check(&mut self, result: i32) -> Result<(), Error> {
        let result = self.output.check(result, "NV12");
        if result.is_err() {
            self.output = OutputError::default();
        }
        result
    }
}

impl stream::Decoder for Decoder<'_> {
    fn feed(&mut self, packet: Option<(&[u8], usize)>) -> Result<(), Error> {
        progress::enter("video", "feed");
        let (packet, place) = packet.map_or_default(|(bytes, place)| (Packet::new(bytes), place));
        // SAFETY: the handle is open, and the packet is only read in the call.
        let result =
            unsafe { rho_pictures_feed(self.handle.as_ptr(), packet, place, &raw mut self.output) };
        self.check(result)
    }

    fn next(&mut self) -> Result<Next, Error> {
        progress::enter("video", "next");
        let mut place = 0;
        // SAFETY: the handle is open.
        let result = unsafe {
            rho_pictures_next(self.handle.as_ptr(), &raw mut place, &raw mut self.output)
        };
        match result {
            HUNGRY => Ok(Next::Hungry),
            ENDED => Ok(Next::Ended),
            _ => self.check(result).map(|()| Next::Picture(place)),
        }
    }

    fn copy(&mut self) -> Result<Vec<u8>, Error> {
        progress::enter("video", "copy");
        let mut frame = Vec::new();
        frame
            .try_reserve_exact(self.bytes)
            .map_err(|_| Error::Allocation)?;
        // SAFETY: the handle is open, and `frame` has room for one packed picture.
        let result = unsafe {
            rho_pictures_copy(
                self.handle.as_ptr(),
                frame.as_mut_ptr(),
                &raw mut self.output,
            )
        };
        self.check(result)?;
        // SAFETY: the adapter filled it.
        unsafe { frame.set_len(self.bytes) };
        Ok(frame)
    }

    fn restart(&mut self) -> Result<(), Error> {
        progress::enter("video", "restart");
        // SAFETY: the handle is open.
        let result = unsafe { rho_pictures_restart(self.handle.as_ptr(), &raw mut self.output) };
        self.check(result)
    }
}

impl Drop for Decoder<'_> {
    fn drop(&mut self) {
        progress::enter("video", "close");
        // SAFETY: the handle is open, and nothing uses it after this.
        unsafe { rho_pictures_close(self.handle.as_ptr()) };
    }
}

pub(super) fn audio(aac: &Aac<'_>, dest: &mut [i16], cancel: &AtomicBool) -> Result<(), Error> {
    let packets: Vec<_> = aac.packets.iter().map(|s| Packet::new(s)).collect();
    let Format { rate, channels } = aac.format;
    if dest.len() != packets.len() * PACKET * usize::from(channels) {
        return Err(Error::Invalid);
    }
    let job = Job {
        cancel,
        stream: "audio",
    };
    let track = Sound {
        packets: packets.as_ptr(),
        count: packets.len(),
        config: Packet::new(aac.config),
        rate: rate.into(),
        channels: channels.into(),
        host: job.host(),
    };
    let mut output = OutputError::default();
    // SAFETY: each packet can write 1024 samples of each channel, and neither
    // the packets nor the output are retained.
    let result = unsafe { rho_sound_decode(&raw const track, dest.as_mut_ptr(), &raw mut output) };
    output.check(result, "PCM")
}

impl OutputError {
    fn check(&self, result: i32, stream: &'static str) -> Result<(), Error> {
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
