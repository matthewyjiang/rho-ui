#[derive(PartialEq)]
pub(super) enum Scan {
    Cancel,
    Manual,
    Denied,
    Unavailable,
    Code(String),
}

// PairScanner.Result. Only the code case carries text.
impl Scan {
    fn result(status: i32, text: Option<String>) -> Self {
        match (status, text) {
            (0, _) => Self::Cancel,
            (1, _) => Self::Manual,
            (2, _) => Self::Denied,
            (4, Some(code)) => Self::Code(code),
            _ => Self::Unavailable,
        }
    }
}

#[cfg(target_os = "ios")]
pub(super) async fn read() -> Scan {
    use block2::{DynBlock, RcBlock};
    use objc2_foundation::NSString;
    use std::{
        future::poll_fn,
        sync::{Arc, Mutex},
        task::{Poll, Waker},
    };

    unsafe extern "C" {
        fn rho_scan_pairing_code(reply: &DynBlock<dyn Fn(i32, *const NSString)>);
        fn rho_stop_pairing_scan();
    }

    struct Camera;
    impl Drop for Camera {
        fn drop(&mut self) {
            // Cancellation and presentation both run on the main queue, in order.
            unsafe { rho_stop_pairing_scan() };
        }
    }

    let pending = Arc::new(Mutex::new((None, None::<Waker>)));
    let sender = pending.clone();
    let reply = RcBlock::new(move |status: i32, text: *const NSString| {
        // Swift borrows this string for the synchronous block invocation only.
        let text = unsafe { text.as_ref() }.map(ToString::to_string);
        let mut state = sender.lock().unwrap();
        state.0 = Some(Scan::result(status, text));
        if let Some(waker) = state.1.take() {
            waker.wake();
        }
    });
    // Swift copies the block before returning. Its only capture is thread-safe.
    unsafe { rho_scan_pairing_code(&reply) };
    let _camera = Camera;
    poll_fn(|cx| {
        let mut state = pending.lock().unwrap();
        if let Some(result) = state.0.take() {
            return Poll::Ready(result);
        }
        state.1 = Some(cx.waker().clone());
        Poll::Pending
    })
    .await
}

#[cfg(not(target_os = "ios"))]
pub(super) async fn read() -> Scan {
    if nsh_core::prelude::os() != nsh_core::platform::Os::Ios {
        return Scan::Code(nsh_core::prelude::clipboard_text().await);
    }
    #[cfg(test)]
    if let Ok(result) = nsh_core::prelude::host_call("scan", nsh_core::JsonValue::Null).await {
        return if let Some(code) = result.as_str() {
            Scan::Code(code.into())
        } else {
            Scan::Denied
        };
    }
    Scan::result(3, None)
}
