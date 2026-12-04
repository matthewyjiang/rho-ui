//! `Host` against the fake daemon, which serves rho-protocol's real host
//! streams over a real Unix socket on the test's own files.

use std::{
    io::{BufRead as _, BufReader, Write as _},
    path::Path,
    time::Duration,
};

use futures::FutureExt;
use rho_ui_core::{
    fake_daemon::{FakeDaemon, Script},
    Daemon, DaemonEvents, ForgeFetchError, Host, HostError, HostFile,
};
use smol::block_on;

/// More than the daemon holds unread on one stream (1 MiB), so a read
/// takes several stream reads.
const BIG: usize = (5 << 20) / 2;

/// A connection to `fake`, kept open while its daemon and events are,
/// and its host calls.
async fn connect(fake: &FakeDaemon) -> (Daemon, DaemonEvents, Host) {
    let (daemon, events) = Daemon::connect(fake.target())
        .await
        .expect("the fake daemon answers the handshake");
    let host = daemon
        .host()
        .cloned()
        .expect("the fake daemon serves host calls");
    (daemon, events, host)
}

/// Writes `big` in `folder`, `len` bytes that don't repeat every
/// mebibyte, so a piece read out of place shows; returns them.
fn write_big(folder: &Path, len: usize) -> Vec<u8> {
    let bytes: Vec<u8> = (0..len)
        .map(|i| u8::try_from(i % 251).expect("below 251"))
        .collect();
    std::fs::write(folder.join("big"), &bytes).expect("the test folder takes a file");
    bytes
}

/// Whether `read` came whole as `bytes`, or why it failed: a summary
/// that a failed assertion prints instead of mebibytes.
fn whole(read: Result<HostFile, HostError>, bytes: &[u8]) -> Result<bool, HostError> {
    read.map(|file| matches!(file, HostFile::Bytes(read) if read == bytes))
}

/// A file larger than a stream holds reads whole, in order, through
/// several stream reads; one larger than the limit asked is too large,
/// and a listing cut at its limit says so.
#[test]
fn a_streamed_read_comes_whole_or_too_large() {
    let folder = tempfile::tempdir().unwrap();
    let bytes = write_big(folder.path(), BIG);
    std::fs::write(folder.path().join("small"), "hi").unwrap();
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (_daemon, _events, host) = connect(&fake).await;
        let limit = u64::try_from(BIG).unwrap();
        assert_eq!(
            whole(host.read(folder.path(), "big", limit).await, &bytes),
            Ok(true)
        );
        assert_eq!(
            host.read(folder.path(), "big", limit - 1).await,
            Ok(HostFile::TooLarge),
        );
        assert_eq!(
            host.read(folder.path(), "missing", limit).await,
            Ok(HostFile::Gone),
        );

        let all = host.files(folder.path(), 1 << 20).await.unwrap();
        let mut paths = all.paths.clone();
        paths.sort();
        assert_eq!(
            (paths, all.truncated),
            (vec!["big".into(), "small".into()], false)
        );
        // Room for either path and its NUL, but not both.
        let cut = host.files(folder.path(), 7).await.unwrap();
        assert_eq!((cut.paths.len(), cut.truncated), (1, true));
    });
}

/// A read dropped at any point, before the daemon answers with its stream
/// or partway through it, closes the stream: the connection never runs
/// out of the streams it may hold open (64), so a read after a hundred
/// dropped ones still comes whole.
#[test]
fn a_dropped_read_closes_its_stream() {
    let folder = tempfile::tempdir().unwrap();
    let bytes = write_big(folder.path(), BIG);
    let fake = FakeDaemon::start(Script::default());
    let limit = u64::try_from(BIG).unwrap();
    block_on(async {
        let (_daemon, _events, host) = connect(&fake).await;
        for dropped in 0..100_u64 {
            let read = host.read(folder.path(), "big", limit);
            // Dropped on its first poll, then after a little longer each
            // time, so some go before the answer and some partway.
            let wait = smol::Timer::after(Duration::from_micros(dropped * 100));
            futures::select! {
                _ = read.fuse() => {}
                _ = FutureExt::fuse(wait) => {}
            }
        }
        // The closes go on in the background: give them a moment.
        let mut last = None;
        for _ in 0..50 {
            let read = whole(host.read(folder.path(), "big", limit).await, &bytes);
            let done = read.is_ok();
            last = Some(read);
            if done {
                break;
            }
            smol::Timer::after(Duration::from_millis(100)).await;
        }
        assert_eq!(last, Some(Ok(true)));
    });
}

/// Serves `/big`, one byte over the most a picture may have, and a 404
/// for any other path, over HTTP on this machine; returns its address.
fn serve_big_picture() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on loopback");
    let address = format!(
        "http://{}",
        listener
            .local_addr()
            .expect("a bound listener has an address")
    );
    let big = usize::try_from(rho_protocol::FORGE_FETCH_MAX_BYTES).expect("10 MiB fits") + 1;
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
            let request = lines.next().unwrap_or_default();
            for line in lines.by_ref() {
                if line.is_empty() {
                    break;
                }
            }
            let body = if request.starts_with("GET /big ") {
                vec![0; big]
            } else {
                let head = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
                let _ = stream.write_all(head.as_bytes());
                continue;
            };
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    address
}

/// A picture over the most rho fetches is refused, as asking again won't
/// help; one the server lacks failed this time.
#[test]
fn a_picture_too_big_is_refused_and_a_missing_one_fails() {
    let pictures = serve_big_picture();
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (_daemon, _events, host) = connect(&fake).await;
        let big = host
            .fetch(&format!("{pictures}/big"), "127.0.0.1", None)
            .await;
        assert_eq!(
            big,
            Err(ForgeFetchError::Refused(
                "The picture is over 10 MiB.".to_owned()
            ))
        );
        let gone = host
            .fetch(&format!("{pictures}/gone"), "127.0.0.1", None)
            .await;
        assert!(matches!(gone, Err(ForgeFetchError::Failed(_))), "{gone:?}");
    });
}
