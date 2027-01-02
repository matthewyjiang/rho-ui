//! How often what a daemon doesn't push is asked for again: a machine's
//! saved sessions after it says they changed, and its sessions' pull
//! requests.

use std::time::Duration;

use crate::{still_looking, SessionPullRequests};

/// The least time between two reads that no person asks for: a busy daemon
/// may say many times a second that its sessions changed.
pub const REREAD: Duration = Duration::from_secs(5);

/// How long a daemon rests after a read that `took` so long, before what it
/// says itself has the list read again.
pub fn rest_after(took: Duration) -> Duration {
    REREAD.max(took)
}

/// How often a machine's listed sessions are listed again while they
/// are in sight. A `list` reads no GitHub: it answers from the daemon's
/// last read and runs `git` twice a session, 3 to 4 ms each, so about
/// 0.2 s of `git` a minute for 30 rows. Nothing pushes a change to a session
/// listed but not followed, so this is how far a row trails the daemon's
/// read; it renews the daemon's 10-minute lease ten times over.
pub const PULL_REQUESTS_EVERY: Duration = Duration::from_secs(60);

/// How often a machine is listed again instead of [`PULL_REQUESTS_EVERY`]
/// while its last answer holds a listed session still looking, with no trouble:
/// a daemon's first read of 100 summaries took 3.0 s, and the marks of a
/// just-started app shouldn't wait a minute. It ends by itself: a read
/// that fails sets a trouble.
const LOOKING_EVERY: Duration = Duration::from_secs(5);

/// How often a machine's listed sessions are listed for their pull requests,
/// whose `sets` it last answered: [`LOOKING_EVERY`] while it still looks
/// something up, else [`PULL_REQUESTS_EVERY`].
pub fn pull_requests_every<'a>(
    mut sets: impl Iterator<Item = &'a SessionPullRequests>,
) -> Duration {
    if sets.any(still_looking) {
        LOOKING_EVERY
    } else {
        PULL_REQUESTS_EVERY
    }
}
