use crate::{progress, Clip, Error, Request};
use std::future::{poll_fn, Future};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::thread;

static BUSY: AtomicBool = AtomicBool::new(false);

/// Who waits for the permit ([`reserve_next`]).
static WAITING: Mutex<Vec<Waker>> = Mutex::new(Vec::new());

/// Exclusive admission for one host read, decode and retained clip.
#[derive(Debug)]
pub struct Permit(());

/// Reserve before requesting bytes on Play. No I/O, codec probe or thread starts here.
///
/// # Errors
/// Returns [`Error::Busy`] until the previous read, worker or last clip owner retires.
pub fn reserve() -> Result<Permit, Error> {
    if BUSY.swap(true, Ordering::Acquire) {
        return Err(Error::Busy);
    }
    progress::begin();
    Ok(Permit(()))
}

/// Reserve once the clip that holds the permit is gone: for one that was just
/// closed, whose threads end on their own time.
///
/// # Panics
/// If a thread panicked while it held the list of who waits.
pub async fn reserve_next() -> Permit {
    poll_fn(|cx| {
        if let Ok(permit) = reserve() {
            return Poll::Ready(permit);
        }
        WAITING
            .lock()
            .expect("permit waiters lock")
            .push(cx.waker().clone());
        // It may have gone just before the waker was in.
        reserve().map_or(Poll::Pending, Poll::Ready)
    })
    .await
}

impl Drop for Permit {
    fn drop(&mut self) {
        progress::end();
        BUSY.store(false, Ordering::Release);
        let waiting = std::mem::take(&mut *WAITING.lock().expect("permit waiters lock"));
        for waiter in waiting {
            waiter.wake();
        }
    }
}

impl Permit {
    /// Start decoding a complete authorized file on a dedicated thread.
    ///
    /// # Errors
    /// Rejects oversized input before spawning, or failure to start the thread.
    pub fn decode(self, bytes: Vec<u8>) -> Result<Decode, Error> {
        let request = Request {
            bytes,
            _permit: self,
        };
        progress::enter("decoder", "thread start");
        crate::check(
            crate::Payload::Input,
            request.bytes.len(),
            crate::INPUT_LIMIT,
        )?;
        Decode::start(move |cancel, ready| request.decode(cancel, ready))
    }
}

/// Start decoding only the first picture of a complete authorized file, which
/// [`Clip::at`] of its start then gives. The clip has no sound and is not to be
/// played. Needs no [`Permit`]: it holds one picture, and a clip may play
/// meanwhile.
///
/// # Errors
/// Rejects oversized input before spawning, or failure to start the thread.
pub fn still(bytes: Vec<u8>) -> Result<Decode, Error> {
    crate::check(crate::Payload::Input, bytes.len(), crate::INPUT_LIMIT)?;
    Decode::start(move |cancel, ready| {
        progress::leave_out_thread();
        crate::first_picture(&bytes, cancel, ready)
    })
}

type Outcome = Result<Arc<Clip>, Error>;

#[derive(Debug, Default)]
struct Completion {
    result: Option<Outcome>,
    waker: Option<Waker>,
}

/// Await for the clip and its first picture. Drop to cancel, or call [`Self::cancel`] and
/// then await to know when native cleanup has finished. Cancellation cannot
/// interrupt a synchronous system call or isolate a native crash.
#[derive(Debug)]
#[must_use = "dropping the future cancels decoding"]
pub struct Decode {
    cancel: Arc<AtomicBool>,
    completion: Arc<Mutex<Completion>>,
    /// The clip is handed over, and closes itself.
    taken: bool,
}

impl Decode {
    pub(crate) fn start(
        work: impl FnOnce(&Arc<AtomicBool>, Box<dyn FnOnce(Clip) + '_>) -> Result<(), Error>
            + Send
            + 'static,
    ) -> Result<Self, Error> {
        let job = Self {
            cancel: Arc::default(),
            completion: Arc::default(),
            taken: false,
        };
        let cancel = Arc::clone(&job.cancel);
        let completion = Arc::downgrade(&job.completion);
        thread::Builder::new()
            .name("media-decode".into())
            .spawn(move || {
                let complete = |result: Outcome| {
                    let Some(completion) = completion.upgrade() else {
                        return;
                    };
                    let waker = {
                        let mut state = completion.lock().expect("decode completion lock");
                        state.result = Some(result);
                        state.waker.take()
                    };
                    drop(completion);
                    if let Some(waker) = waker {
                        waker.wake();
                    }
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    work(&cancel, Box::new(|clip| complete(Ok(Arc::new(clip)))))
                }))
                .unwrap_or(Err(Error::Worker));
                if let Err(error) = result {
                    complete(Err(error));
                }
            })
            .map_err(|_| Error::Worker)?;
        Ok(job)
    }

    /// Discard even an already completed result if it hasn't been taken yet.
    pub fn cancel(&self) {
        if !self.taken {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Future for Decode {
    type Output = Outcome;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Outcome> {
        let waker = cx.waker().clone();
        let mut state = self.completion.lock().expect("decode completion lock");
        let Some(result) = state.result.take() else {
            let previous = state.waker.replace(waker);
            drop(state);
            drop(previous);
            return Poll::Pending;
        };
        drop(state);
        if self.cancel.load(Ordering::Relaxed) {
            Poll::Ready(Err(Error::Cancelled))
        } else {
            self.taken = true;
            Poll::Ready(result)
        }
    }
}

impl Drop for Decode {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::task::Wake;
    use std::time::Duration;

    // Test tripwire, as in rho-ui-core/tests/support. No product deadline.
    const WAIT: Duration = Duration::from_secs(10);

    struct Notify(mpsc::Sender<()>);

    impl Wake for Notify {
        fn wake(self: Arc<Self>) {
            self.0.send(()).unwrap();
        }
    }

    /// Native calls cannot be interrupted. Revocation must still win when
    /// an already-running call later succeeds, without admitting a second one.
    #[test]
    fn cancellation_waits_for_retirement_and_suppresses_late_success() {
        let _slot = crate::test_decoder::serial();
        let permit = reserve().unwrap();
        let (entered, ready) = mpsc::channel();
        let (release, held) = mpsc::channel();
        let (observed, cancelled) = mpsc::channel();
        let mut job = Decode::start(move |cancel, ready| {
            let _permit = permit;
            entered.send(thread::current().id()).unwrap();
            held.recv_timeout(WAIT).expect("worker release within 10 s");
            observed.send(cancel.load(Ordering::Relaxed)).unwrap();
            ready(Clip::still(vec![0], crate::Sound::Silent));
            Ok(())
        })
        .unwrap();
        let worker = ready.recv_timeout(WAIT).expect("worker entry within 10 s");
        assert_ne!(worker, thread::current().id());
        job.cancel();
        let (wake, notified) = mpsc::channel();
        let waker = Waker::from(Arc::new(Notify(wake)));
        let mut cx = Context::from_waker(&waker);
        assert!(Pin::new(&mut job).poll(&mut cx).is_pending());
        assert_eq!(reserve().unwrap_err(), Error::Busy);
        release.send(()).unwrap();
        notified
            .recv_timeout(WAIT)
            .expect("completion wake within 10 s");
        assert!(cancelled.try_recv().unwrap());
        assert!(matches!(
            Pin::new(&mut job).poll(&mut cx),
            Poll::Ready(Err(Error::Cancelled))
        ));
        crate::test_decoder::released();
    }
}
