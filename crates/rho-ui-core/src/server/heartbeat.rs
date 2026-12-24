//! A page's heartbeat: whether `rho-ui serve` still answers it. A browser
//! says nothing of a WebSocket whose network went dark, as while a laptop
//! slept, nor lets a page send a ping, so each daemon connection has a
//! second WebSocket, to [`wire::PULSE`], which answers whatever is sent on
//! it. Of its own, so a long message on the daemon's holds no answer up.
//!
//! A page counts looks, not time: a browser runs the timers of a hidden
//! page as seldom as once a minute, and none while it is frozen, so time
//! alone would call every such page's connection stalled. The looks a page
//! gets to make while an ask goes unanswered say it did listen.
//!
//! A server from before the heartbeat refuses the WebSocket. Its
//! connections then never stall, and only their close is noticed.

use std::{
    future,
    sync::{Arc, Weak},
};

use super::{
    wire,
    ws::{self, Unopened},
    ServerTarget,
};
use crate::{
    exec::{spawn_io, within},
    heartbeat::{Clock, Pulse, LOOK_EVERY, PROBE_AFTER},
    REDIAL_WAIT,
};

/// How many looks in a row an ask may go unanswered before the connection
/// counts as stalled: 3 s of them, as long as a keepalive or ping may go
/// unanswered (`heartbeat.rs` says why 3 s).
const LOOKS_UNANSWERED: u32 = 6;

/// An ask the server has yet to answer.
struct Asked {
    /// When the connection had last heard something ([`Pulse::last`]).
    heard: u64,
    /// How many looks found nothing heard since.
    looks: u32,
}

/// The pulse of a new connection to `target`'s server, kept until nothing
/// else holds it.
pub(super) fn start(target: &ServerTarget) -> Arc<Pulse> {
    let pulse = Arc::new(Pulse::new(Clock::Wall));
    let kept = Arc::downgrade(&pulse);
    let (url, target) = (target.link().url(wire::PULSE, &[]), target.clone());
    spawn_io(async move {
        while kept.strong_count() > 0 {
            match ws::open(&url, &target).await {
                Ok((send, receive)) => {
                    beat(send, receive, &kept).await;
                    // Its end is the link's: the daemon's WebSocket went
                    // with it, or would go on with nothing watching it.
                    if let Some(pulse) = kept.upgrade() {
                        pulse.cut();
                    }
                    return;
                }
                Err(Unopened::Away(_)) => {
                    let _ = within(REDIAL_WAIT, future::pending::<()>()).await;
                }
                Err(Unopened::Refused(_) | Unopened::Page(_) | Unopened::Updated(_)) => return,
            }
        }
    });
    pulse
}

/// Asks the server after [`PROBE_AFTER`] with nothing heard, and has
/// `pulse` stall once [`LOOKS_UNANSWERED`] looks found no answer, until the
/// WebSocket closes or nothing else holds `pulse`.
async fn beat(mut send: ws::Send, mut receive: ws::Receive, pulse: &Weak<Pulse>) {
    let mut asked: Option<Asked> = None;
    loop {
        let answer = within(LOOK_EVERY, receive.recv()).await;
        let Some(pulse) = pulse.upgrade() else {
            return;
        };
        match answer {
            Ok(Some(_)) => {
                pulse.hear();
                continue;
            }
            Ok(None) => return,
            Err(_) => {}
        }
        let heard = pulse.last();
        asked = match asked.take() {
            Some(asked) if asked.heard == heard => {
                let looks = asked.looks + 1;
                if looks >= LOOKS_UNANSWERED {
                    pulse.stall(pulse.quiet());
                }
                Some(Asked { looks, ..asked })
            }
            _ if pulse.quiet() < PROBE_AFTER => None,
            _ => {
                // One that can't be sent finds the WebSocket closed above.
                let _ = send.send_text("").await;
                Some(Asked { heard, looks: 0 })
            }
        };
    }
}
