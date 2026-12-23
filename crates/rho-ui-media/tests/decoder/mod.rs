//! Decodes clips for this crate's unit tests and `playback.rs` alike, one
//! test at a time: the process has one decode slot.
use super::{progress, reserve, Clip, Error};
use std::future::Future;
use std::io::Write as _;
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

pub(super) const BARS: &[u8] = include_bytes!("../bars.mp4");

/// One test at a time: they share the slot and its progress record. A test
/// that panics holding this doesn't poison it for the next.
pub(super) fn serial() -> MutexGuard<'static, ()> {
    static SLOT: Mutex<()> = Mutex::new(());
    SLOT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a missing decoder or sound library fails the tests. CI sets it, as
/// it has both everywhere; without it, tests pass where there is none.
pub(super) fn required() -> bool {
    std::env::var("RHO_UI_REQUIRE_MEDIA").as_deref() == Ok("1")
}

/// [`serial`], for a test that times a decode: it decodes a clip first. A
/// process's first decode loads the system's codecs, which on Windows CI took
/// all of [`decode`]'s 10 s. Whether there is a decoder is the test's to find.
pub(super) fn started() -> MutexGuard<'static, ()> {
    /// Only a stuck decoder takes this long: over 5 times the slowest start
    /// seen, 10.3 s.
    const STUCK: Duration = Duration::from_secs(60);
    let serial = serial();
    match decode_within(STUCK, BARS) {
        Ok(_) | Err(Error::Unavailable(_)) => serial,
        Err(error) => panic!("{error:?}; decoder: {}", progress()),
    }
}

pub(super) fn decode(bytes: &[u8]) -> Result<Arc<Clip>, Error> {
    // Match the core test tripwire; decoding all local fixtures took 40 ms.
    decode_within(Duration::from_secs(10), bytes)
}

/// [`decode`], for a test that needs the clip. `None`, and a line in the log,
/// where there is no decoder and none is [`required`]: the test then ends.
#[track_caller]
pub(super) fn decoded(bytes: &[u8]) -> Option<Arc<Clip>> {
    match decode(bytes) {
        Ok(clip) => Some(clip),
        Err(error @ Error::Unavailable(_)) if !required() => {
            let thread = std::thread::current();
            let test = thread.name().unwrap_or_default();
            let mut log = std::io::stderr();
            writeln!(log, "{test} NOT DECODED: {error:?}").expect("stderr");
            None
        }
        Err(error) => panic!("{error:?}; decoder: {}", progress()),
    }
}

fn decode_within(limit: Duration, bytes: &[u8]) -> Result<Arc<Clip>, Error> {
    struct Caller(mpsc::Sender<()>);
    impl Wake for Caller {
        fn wake(self: Arc<Self>) {
            let _ = self.0.send(());
        }
    }
    let mut job = std::pin::pin!(reserve()?.decode(bytes.to_vec())?);
    let (notify, wake) = mpsc::channel();
    let waker = Waker::from(Arc::new(Caller(notify)));
    let mut cx = Context::from_waker(&waker);
    loop {
        match Future::poll(job.as_mut(), &mut cx) {
            Poll::Ready(result) => return result,
            Poll::Pending => wake
                .recv_timeout(limit)
                .map_err(|_| {
                    let step = format!("{limit:?}; decoder: {}", progress());
                    // Let a slow decode give up the slot, or the next test
                    // fails for it too. A stuck one never does.
                    job.cancel();
                    let _ = wake.recv_timeout(limit);
                    step
                })
                .expect("no decoder completion wake"),
        }
    }
}
