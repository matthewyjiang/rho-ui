//! The page's upload client against the fake daemon, which checks each
//! part's place and each file's digest.

use std::{cell::Cell, future::pending, time::Duration};

use smol::block_on;

use super::*;
use crate::{
    fake_daemon::{Answers, FakeDaemon, Script},
    Daemon, SessionId as Session,
};

/// A file in memory; `len` is what it said it had when it was picked. A read
/// from `stalls_at` or after never ends, so its upload can't either.
struct Picked {
    name: &'static str,
    bytes: Vec<u8>,
    len: usize,
    stalls_at: u64,
}

impl Picked {
    fn of(len: usize) -> Self {
        let bytes = (0..=u8::MAX).cycle().take(len).collect();
        Self {
            name: "guide.pdf",
            bytes,
            len,
            stalls_at: u64::MAX,
        }
    }

    fn stalling_at(len: usize, stalls_at: u64) -> Self {
        Self {
            stalls_at,
            ..Self::of(len)
        }
    }
}

impl Slices for Picked {
    fn name(&self) -> &'static str {
        self.name
    }

    fn descriptor(&self) -> UploadFile {
        UploadFile {
            bytes: u64::try_from(self.len).expect("a short file"),
            extension: None,
        }
    }

    fn slice(&self, offset: u64, len: u32) -> impl Future<Output = io::Result<Vec<u8>>> + Send {
        let start = usize::try_from(offset).expect("a short file");
        let end = start + usize::try_from(len).expect("a short part");
        let part = self.bytes.get(start..end).map(<[u8]>::to_vec);
        let stalls = offset >= self.stalls_at;
        async move {
            if stalls {
                pending::<()>().await;
            }
            part.ok_or_else(|| io::ErrorKind::InvalidData.into())
        }
    }
}

async fn start(fake: &FakeDaemon) -> (Daemon, crate::DaemonEvents) {
    fake.enable_uploads();
    Daemon::connect(fake.target())
        .await
        .expect("the fake daemon")
}

async fn upload_to(
    daemon: &Daemon,
    files: &[Picked],
    cancel: impl Future<Output = ()>,
    mut progress: impl FnMut(UploadProgress),
) -> Result<Vec<UploadedAttachment>, RemoteSendError> {
    let session = Session::from("s1").to_wire();
    upload(&daemon.client, session, files, cancel, &mut progress).await
}

/// Waits for `holds`, which the fake records but sends no event for.
async fn until(what: &str, holds: impl Fn() -> bool) {
    let held = async {
        while !holds() {
            smol::future::yield_now().await;
        }
        true
    };
    let timeout = async {
        // timing-ok: the tripwire's deadline, not a synchronization
        smol::Timer::after(Duration::from_secs(10)).await;
        false
    };
    assert!(
        smol::future::or(held, timeout).await,
        "{what} took over 10 s"
    );
}

/// A page must omit the new field entirely until the peer advertises it.
#[test]
fn page_names_follow_the_connection() {
    for named in [false, true] {
        let fake = FakeDaemon::start(Script::default());
        if named {
            fake.enable_named_uploads();
        } else {
            fake.enable_uploads();
        }
        block_on(async {
            let (daemon, _events) = Daemon::connect(fake.target()).await.unwrap();
            let picks = ["guide.pdf", "", "   ", "../private", ".."].map(|name| Picked {
                name,
                ..Picked::of(1)
            });
            let files = upload_to(&daemon, &picks, pending(), |_| {}).await.unwrap();
            assert!(files[0]
                .uri
                .ends_with(if named { "/guide.pdf" } else { "/0" }));
            for (index, file) in files.iter().enumerate().skip(1) {
                assert!(file.uri.ends_with(&format!("/{index}")), "{}", file.uri);
            }
        });
    }
}

/// Empty, exact and uneven last parts all arrive whole and in order.
#[test]
fn files_arrive_in_parts() {
    const PART: usize = 256 * 1024;
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = start(&fake).await;
        let files = [Picked::of(0), Picked::of(PART), Picked::of(2 * PART + 5)];
        let mut acknowledged = Vec::new();
        let sent = upload_to(&daemon, &files, pending(), |p| {
            acknowledged.push((p.file, p.acknowledged));
        });
        let sent = sent.await.unwrap();
        let part = u64::try_from(PART).unwrap();
        assert_eq!(
            acknowledged,
            [
                (0, 0),
                (1, 0),
                (1, part),
                (2, 0),
                (2, part),
                (2, 2 * part),
                (2, 2 * part + 5)
            ]
        );
        let sizes: Vec<_> = sent.iter().map(|file| file.bytes).collect();
        assert_eq!(sizes, [0, part, 2 * part + 5]);
        assert_eq!(fake.open_uploads(), 0);
    });
}

/// However it stops, the daemon keeps no batch open, which would refuse
/// this connection's next.
#[test]
fn an_upload_that_stops_is_given_up() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = start(&fake).await;
        // Its first part arrives, and it is stopped at the second.
        let files = [Picked::stalling_at(600_000, 1)];
        let (stop, stopped) = oneshot::channel::<()>();
        let stop = Cell::new(Some(stop));
        let cancelled = upload_to(
            &daemon,
            &files,
            async {
                let _ = stopped.await;
            },
            |p| {
                if p.acknowledged > 0 {
                    drop(stop.take());
                }
            },
        );
        assert!(matches!(cancelled.await, Err(RemoteSendError::Cancelled)));
        until("the cancelled batch", || fake.open_uploads() == 0).await;

        let shrunk = Picked {
            len: 300_000,
            ..Picked::of(270_000)
        };
        assert!(matches!(
            upload_to(&daemon, &[Picked::of(1), shrunk], pending(), |_| {}).await,
            Err(RemoteSendError::Source { files }) if files == [1]
        ));
        until("the unreadable batch", || fake.open_uploads() == 0).await;

        // Dropped after one poll, as a rule before the daemon says which
        // batch it opened.
        let files = [Picked::stalling_at(600_000, 0)];
        let unanswered = upload_to(&daemon, &files, pending(), |_| {});
        assert!(futures::FutureExt::now_or_never(unanswered).is_none());
        until("the batch to begin", || fake.upload_sessions().len() == 3).await;
        until("the dropped batch", || fake.open_uploads() == 0).await;
    });
}

#[test]
fn a_refusal_and_a_lost_connection_say_which() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = start(&fake).await;
        fake.limit_uploads(1_000);
        assert!(matches!(
            upload_to(&daemon, &[Picked::of(1_001)], pending(), |_| panic!("sent")).await,
            Err(RemoteSendError::Limit {
                asked: 1_001,
                limit: 1_000,
                ..
            })
        ));
        fake.hold(Answers::Uploads);
        let files = [Picked::of(9)];
        let lost = upload_to(&daemon, &files, pending(), |_| {});
        let stop = async {
            until("the finish", || fake.waiting(Answers::Uploads) == 1).await;
            fake.stop();
        };
        let (lost, ()) = futures::join!(lost, stop);
        assert!(matches!(lost, Err(RemoteSendError::Interrupted)));
    });
}
