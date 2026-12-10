//! Tripwires the integration tests share: a test that waits on the fake
//! daemon, sshd or bridge fails loudly, naming what it waited for and how
//! long, rather than hanging.

use std::{future::Future, time::Duration};

/// How long a test waits on the fakes before it fails: far longer than
/// one on this machine takes to answer.
pub(crate) const WAIT: Duration = Duration::from_secs(10);

/// `future`'s output, failing the test, naming `what`, if it takes over
/// `budget`.
pub(crate) async fn within<T>(budget: Duration, what: &str, future: impl Future<Output = T>) -> T {
    let timeout = async {
        // timing-ok: the tripwire's deadline, not a synchronization
        smol::Timer::after(budget).await;
        None
    };
    smol::future::or(async { Some(future.await) }, timeout)
        .await
        .unwrap_or_else(|| panic!("{what} took over {budget:?}"))
}

/// Waits until `holds`, for what the fakes record but send no event for,
/// failing the test, naming `what`, after `budget`.
pub(crate) async fn poll_until(budget: Duration, what: &str, mut holds: impl FnMut() -> bool) {
    within(budget, what, async {
        while !holds() {
            // timing-ok: the poll interval inside the tripwire
            smol::Timer::after(Duration::from_millis(10)).await;
        }
    })
    .await;
}
