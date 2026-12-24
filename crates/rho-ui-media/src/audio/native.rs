use super::AudioError;
use std::ffi::c_void;
use std::ptr::NonNull;

#[derive(Default)]
#[repr(C)]
struct Latency {
    requested: usize,
    limit: usize,
}

unsafe extern "C" {
    fn rho_audio_open(ahead: usize, budget: *mut Latency) -> *mut c_void;
    fn rho_audio_step(
        output: *mut c_void,
        samples: *const i16,
        count: usize,
        draining: bool,
        accepted: *mut usize,
        presented: *mut usize,
    ) -> bool;
    fn rho_audio_close(output: *mut c_void) -> bool;
    #[cfg(target_os = "linux")]
    fn rho_audio_library() -> bool;
}

/// Whether the system has the library that sound plays through.
fn library() -> bool {
    #[cfg(target_os = "linux")]
    // SAFETY: no arguments. It loads the system's library and retains nothing.
    return unsafe { rho_audio_library() };
    #[cfg(not(target_os = "linux"))]
    true
}

pub(super) struct Output {
    handle: NonNull<c_void>,
    started: bool,
}

impl Output {
    pub(super) fn open() -> Result<Self, AudioError> {
        let mut budget = Latency::default();
        // SAFETY: the calling thread owns the adapter until Drop, including
        // partially initialized streams; null means no ownership transferred.
        NonNull::new(unsafe { rho_audio_open(super::AHEAD, &raw mut budget) })
            .map(|handle| Self {
                handle,
                started: false,
            })
            .ok_or_else(|| {
                if budget.requested > budget.limit {
                    AudioError::Latency {
                        requested: budget.requested,
                        limit: budget.limit,
                    }
                } else if library() {
                    AudioError::Unavailable
                } else {
                    AudioError::Library
                }
            })
    }
}

impl super::Output for Output {
    fn step(&mut self, offer: Option<&[i16]>) -> Result<(usize, usize), AudioError> {
        let samples = offer.unwrap_or_default();
        let mut accepted = 0;
        let mut presented = 0;
        // SAFETY: one synchronous writer. Native buffers copy accepted PCM;
        // neither the input slice nor the two output pointers escape the call.
        let success = unsafe {
            rho_audio_step(
                self.handle.as_ptr(),
                samples.as_ptr(),
                samples.len(),
                offer.is_none(),
                &raw mut accepted,
                &raw mut presented,
            )
        };
        if !success {
            return Err(if self.started {
                AudioError::Interrupted
            } else {
                AudioError::Unavailable
            });
        }
        self.started |= accepted > 0;
        Ok((accepted, presented))
    }

    fn retire(self) -> Result<(), AudioError> {
        let out = std::mem::ManuallyDrop::new(self);
        // SAFETY: consume the unique handle even on failure. Drop is reserved
        // for best-effort cleanup after an earlier error or unwind.
        if unsafe { rho_audio_close(out.handle.as_ptr()) } {
            Ok(())
        } else {
            Err(AudioError::Interrupted)
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // SAFETY: unique handle from open, released once on its owning thread.
        unsafe { rho_audio_close(self.handle.as_ptr()) };
    }
}

/// Verify the platform's conversion at a picture boundary or sample extrema
/// without enumerating, opening, or connecting to an audio endpoint.
#[cfg(any(
    target_os = "macos",
    windows,
    all(
        target_os = "linux",
        target_arch = "x86_64",
        target_pointer_width = "64"
    )
))]
#[test]
fn native_pcm_format_matches_the_mono_timeline() {
    use std::io::Write as _;
    unsafe extern "C" {
        fn rho_audio_check_pcm() -> bool;
    }
    if !library() {
        assert!(!crate::test_decoder::required(), "libpulse is missing");
        writeln!(
            std::io::stderr(),
            "Native PCM NOT CHECKED: libpulse unavailable"
        )
        .unwrap();
        return;
    }
    // SAFETY: no arguments or retained objects. Uses only memory and the OS clock.
    let valid = unsafe { rho_audio_check_pcm() };
    assert!(valid, "native PCM format or clock mismatch");
    writeln!(
        std::io::stderr(),
        "Native PCM format checked without opening a device"
    )
    .unwrap();
}
