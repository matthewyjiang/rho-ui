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
//! A slow server isn't a lost one, so how long an answer may take follows
//! how long this server's took ([`Listening`]).
//!
//! A server from before the heartbeat refuses the WebSocket. Its
//! connections then never stall, and only their close is noticed.

use std::{
    future,
    sync::{Arc, Weak},
    time::Duration,
};

use super::{
    wire,
    ws::{self, Unopened},
    ServerTarget,
};
use crate::{
    connection::CONNECT_TIMEOUT,
    exec::{spawn_io, within},
    heartbeat::{Clock, Pulse, LOOK_EVERY, PROBE_AFTER},
    REDIAL_WAIT,
};

/// How long a server that answers at once may be silent, an ask waiting,
/// before the connection counts as stalled: as long as a keepalive or ping
/// may go unanswered (`heartbeat.rs` says why 3 s).
const PATIENCE_LEAST: Duration = Duration::from_secs(3);

/// How long any server may, however slow it was, and one that has yet to
/// answer at all: a connection to a slower one wouldn't have opened. With
/// [`PROBE_AFTER`] before the ask, a link that goes dark counts as stalled
/// 5 s after its last word where the server answers at once, and within
/// 17 s where it doesn't.
const PATIENCE_MOST: Duration = CONNECT_TIMEOUT;

/// How much of its longest silence each answer leaves a server: half after
/// 34 answers, about a minute and a half, so one slow spell isn't held
/// against the link for the rest of the day.
const REMEMBERED: f32 = 0.98;

/// A page's asks and the server's answers to them, as the looks between
/// found them.
///
/// While an answer is late the page asks on, every [`PROBE_AFTER`]. The
/// answers of a slow server then come as often as a quick one's, each only
/// later, and a silence is the link's, whatever the delay.
#[derive(Debug, Default)]
struct Listening {
    /// When the connection last heard something ([`Pulse::last`]).
    heard: u64,
    /// The asks yet to be answered.
    waiting: u32,
    /// The looks since the last ask.
    since_ask: Duration,
    /// The looks since the last word, while an ask waited.
    silence: Duration,
    /// The longest silence that a word ended, less what is forgotten of it
    /// ([`REMEMBERED`]); `None` until the first answer.
    longest: Option<Duration>,
}

impl Listening {
    /// The server answered an ask; the connection heard it at `heard`.
    fn answered(&mut self, heard: u64) {
        self.waiting = self.waiting.saturating_sub(1);
        let longest = self.longest.unwrap_or_default();
        self.longest = Some(longest.mul_f32(REMEMBERED));
        self.heard(heard);
    }

    /// The connection heard something at `heard`, an answer or not.
    fn heard(&mut self, heard: u64) {
        let silence = self.silence.min(PATIENCE_MOST);
        self.longest = self.longest.map(|longest| longest.max(silence));
        self.silence = Duration::ZERO;
        self.heard = heard;
    }

    /// A look that found no answer, on a connection that last heard
    /// something at `heard`, `quiet` ago: whether to ask now.
    fn look(&mut self, heard: u64, quiet: Duration) -> bool {
        if self.heard != heard {
            self.heard(heard);
        } else if self.waiting > 0 {
            self.silence += LOOK_EVERY;
        }
        self.since_ask += LOOK_EVERY;
        // The first goes however busy the connection is, to learn how long
        // this server takes; not at once, as a proxy may close on it.
        let due = if self.waiting > 0 || self.longest.is_none() {
            self.since_ask >= PROBE_AFTER
        } else {
            quiet >= PROBE_AFTER
        };
        if due {
            self.waiting += 1;
            self.since_ask = Duration::ZERO;
        }
        due
    }

    /// Whether the server has been silent for longer than it is when all is
    /// well: twice its longest silence, within bounds.
    fn is_stalled(&self) -> bool {
        let patience = self.longest.map_or(PATIENCE_MOST, |longest| {
            (longest * 2).clamp(PATIENCE_LEAST, PATIENCE_MOST)
        });
        self.silence >= patience
    }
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

/// Asks the server when `pulse` has been quiet, and has it stall, as
/// [`Listening`] says, until the WebSocket closes or nothing else holds
/// `pulse`.
async fn beat(mut send: ws::Send, mut receive: ws::Receive, pulse: &Weak<Pulse>) {
    let mut listening = Listening::default();
    loop {
        let answer = within(LOOK_EVERY, receive.recv()).await;
        let Some(pulse) = pulse.upgrade() else {
            return;
        };
        match answer {
            Ok(Some(_)) => {
                pulse.hear();
                listening.answered(pulse.last());
                continue;
            }
            Ok(None) => return,
            Err(_) => {}
        }
        let asks = listening.look(pulse.last(), pulse.quiet());
        if listening.is_stalled() {
            pulse.stall(pulse.quiet());
        }
        if asks {
            // One that can't be sent finds the WebSocket closed above.
            // Never empty: some proxies close a WebSocket on an empty message.
            let _ = send.send_text("?").await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use futures::StreamExt as _;
    use tokio::net::TcpListener;

    use super::{super::state::tests::accept, *};
    use crate::{exec::on_io, link::ScriptError, DaemonError};

    /// How many looks a page makes in `time`.
    fn looks(time: Duration) -> u64 {
        u64::try_from(time.as_millis() / LOOK_EVERY.as_millis()).expect("a test's few minutes")
    }

    /// The looks at which a page finds its server stalled, over `watched`,
    /// each only where it wasn't at the look before. The server answers an
    /// ask made at a look `delay` of it later, or never, and in order.
    fn stalls(watched: Duration, delay: impl Fn(Duration) -> Option<Duration>) -> Vec<Duration> {
        let mut listening = Listening::default();
        let mut answers: VecDeque<u64> = VecDeque::new();
        let (mut heard, mut lost, mut stalls) = (0, false, Vec::new());
        for look in 1..=looks(watched) {
            while answers.front().is_some_and(|&at| at <= look) {
                answers.pop_front();
                heard = look;
                listening.answered(heard);
            }
            let ago = |look: u64| LOOK_EVERY * u32::try_from(look).expect("a few minutes");
            if listening.look(heard, ago(look - heard)) {
                if let Some(delay) = delay(ago(look)) {
                    let before = answers.back().copied().unwrap_or_default();
                    answers.push_back(before.max(look + looks(delay).max(1)));
                }
            }
            let stalled = listening.is_stalled();
            if stalled && !lost {
                stalls.push(ago(look));
            }
            lost = stalled;
        }
        stalls
    }

    const WATCHED: Duration = Duration::from_secs(300);

    const fn secs(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    /// A server that answers every ask is never lost, however late it
    /// answers, up to the longest a connection to it may take to open.
    #[test]
    fn a_slow_server_that_answers_isnt_stalled() {
        for delay in [0, 2, 4, 6, 10, 14] {
            let found = stalls(WATCHED, |_| Some(secs(delay)));
            assert!(found.is_empty(), "it answers after {delay} s: {found:?}");
        }
    }

    /// A quick server that turns slow is taken for a lost one at most once:
    /// its first late answer says how slow it is now. So is one that a busy
    /// machine holds up again and again.
    #[test]
    fn a_server_that_turns_slow_stalls_at_most_once() {
        for delay in [4, 6, 10, 20] {
            let turns = |at| Some(secs(if at < secs(60) { 0 } else { delay }));
            let found = stalls(WATCHED, turns);
            assert_eq!(found.len(), 1, "it turns {delay} s late: {found:?}");
        }
        // Every 12 s, nothing gets through for 5 s.
        let held = |at: Duration| Some(secs(5).saturating_sub(secs(at.as_secs() % 12)));
        let found = stalls(WATCHED, held);
        assert!(found.len() <= 1, "held up every 12 s: {found:?}");
    }

    /// A connection asks once even while the daemon keeps it busy, or one
    /// that went dark in its first turn would take the longest to find out.
    /// It doesn't ask as it opens: behind a proxy that closes on the answer,
    /// no session would have the time to load.
    #[test]
    fn a_busy_connection_asks_once_and_not_at_once() {
        let mut listening = Listening::default();
        let mut asks = Vec::new();
        for look in 1..=looks(secs(20)) {
            if listening.look(look, Duration::ZERO) {
                asks.push(look);
                listening.answered(look);
            }
        }
        assert_eq!(asks, [looks(PROBE_AFTER)]);
    }

    /// A link that goes dark is found out in 5 s where the server answered
    /// at once, and within 17 s however slow it was, or if it never
    /// answered.
    #[test]
    fn a_silent_server_stalls_within_the_bound() {
        let dark = secs(120);
        let quick = stalls(WATCHED, |at| (at < dark).then_some(Duration::ZERO));
        assert_eq!(quick.len(), 1, "{quick:?}");
        assert!(quick[0] <= dark + secs(5), "it answered at once: {quick:?}");
        for delay in [4, 10, 14] {
            let found = stalls(WATCHED, |at| (at < dark).then_some(secs(delay)));
            let last = dark + secs(delay);
            assert_eq!(found.len(), 1, "it answered after {delay} s: {found:?}");
            assert!(
                found[0] <= last + secs(17),
                "it answered after {delay} s: {found:?}"
            );
        }
        let never = stalls(WATCHED, |_| None);
        assert_eq!(never.len(), 1, "it never answered: {never:?}");
        assert!(never[0] <= secs(17), "it never answered: {never:?}");

        // One slow minute is forgotten five minutes later.
        let slow_once = |at| (at < secs(360)).then_some(secs(if at < secs(60) { 6 } else { 0 }));
        let found = stalls(secs(480), slow_once);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0] <= secs(365), "it was slow once: {found:?}");
    }

    /// Some proxies close a WebSocket on an empty message, and the page
    /// would connect again for as long as it is open.
    #[test]
    fn an_ask_is_never_empty() {
        let asked = async {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
            let address = listener.local_addr().expect("its address");
            let target = ServerTarget::new(format!("http://{address}"), "token", "1.0.0");
            let _pulse = start(&target);
            let mut socket = accept(&listener, []).await;
            socket.next().await.expect("an ask").expect("it reads")
        };
        let ask = futures::executor::block_on(on_io(asked)).expect("the page's own task");
        assert!(ask.is_text() && !ask.is_empty(), "{ask:?}");
    }

    /// A script's own WebSocket may stay open though the way to the server is
    /// gone, so one with no deadline, such as an install, fails once the
    /// heartbeat's closes.
    #[test]
    fn a_script_fails_once_its_heartbeat_closes() {
        let ran = async {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
            let address = listener.local_addr().expect("its address");
            let target = ServerTarget::new(format!("http://{address}"), "token", "1.0.0");
            let link = target.link().watched();
            let heartbeat = accept(&listener, []).await;
            let script = link.script(b"sleep 60".to_vec(), None, wire::OnRestart::Waits);
            let server = async {
                let script = accept(&listener, []).await;
                drop(heartbeat);
                script
            };
            let (ended, _open) = within(PATIENCE_MOST, async { tokio::join!(script, server) })
                .await
                .expect("it fails");
            ended
        };
        let ended = futures::executor::block_on(on_io(ran)).expect("the page's own task");
        assert!(
            matches!(&ended, Err(ScriptError::Session(DaemonError::Offline(_)))),
            "{ended:?}"
        );
    }
}
