//! Script replies the real daemon won't send, on a private daemon socket.

use std::path::Path;

use rho_protocol::{methods, HostInfo, HostPath, PROTOCOL_VERSION};
use rho_ui_core::{Daemon, DaemonEvents, DaemonTarget, HostError, HostFile};
use serde_json::{json, Value};
use smol::{
    block_on,
    future::zip,
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    net::unix::{UnixListener, UnixStream},
};

use super::support::{within, WAIT};

struct Peer(BufReader<UnixStream>);

impl Peer {
    async fn connect() -> (Self, Daemon, DaemonEvents) {
        let dir = tempfile::tempdir().expect("a private socket directory");
        let path = dir.path().join("socket");
        let listener = UnixListener::bind(&path).expect("bind the private socket");
        let accept = async {
            let (socket, _) = listener.accept().await.expect("the client connects");
            let mut peer = Self(BufReader::new(socket));
            let info = HostInfo::new(
                HostPath::new("/home"),
                HostPath::new("/rho"),
                rho_protocol::ClientEnvironment::default(),
            );
            peer.reply(methods::HELLO, json!({
                "protocol": PROTOCOL_VERSION, "daemon": {"version":"test", "pid":1, "build":"test"},
                "features":["host", "host_fs", "host_git", "host_forge", "host_stream_queued_reads"],
                "host_info":info,
            })).await;
            peer
        };
        let (peer, connected) = zip(accept, Daemon::connect(DaemonTarget::Socket(path))).await;
        let (daemon, events) = connected.expect("the peer answers the handshake");
        (peer, daemon, events)
    }

    async fn reply(&mut self, method: &str, result: Value) -> Value {
        let mut line = String::new();
        self.0.read_line(&mut line).await.expect("read a request");
        let request: Value = serde_json::from_str(&line).expect("a JSON request");
        assert_eq!(
            request["method"], method,
            "unexpected host request: {request}"
        );
        let reply = json!({"jsonrpc":"2.0", "id":request["id"], "result":result});
        self.0
            .get_mut()
            .write_all(format!("{reply}\n").as_bytes())
            .await
            .expect("write the reply");
        request["params"].clone()
    }

    async fn file(&mut self, content: Value) {
        let result = json!({"kind":"file", "size":0, "content":content});
        self.reply(methods::FS_READ, result).await;
    }
}

/// The daemon ignores the limit and never marks the file truncated.
#[test]
fn the_caller_limits_both_inline_and_streamed_bytes() {
    block_on(within(WAIT, "bounded reads", async {
        let (mut peer, daemon, _events) = Peer::connect().await;
        let host = daemon.host().unwrap();
        let read = || host.read(Path::new("/"), "clip", 2);
        let (inline, ()) = zip(read(), peer.file(json!({"kind":"inline", "data":"YWJj"}))).await;
        let (stream, ()) = zip(read(), async {
            peer.file(json!({"kind":"stream", "stream":"s"})).await;
            peer.reply(methods::HOST_STREAM_READ, json!({"offset":0,"data":"YQ=="}))
                .await;
            peer.reply(
                methods::HOST_STREAM_READ,
                json!({"offset":1,"data":"YmM=", "end":{"kind":"done"}}),
            )
            .await;
        })
        .await;
        assert_eq!(
            [inline, stream],
            [Ok(HostFile::TooLarge), Ok(HostFile::TooLarge)]
        );
    }));
}

/// Dropping the caller after its reply wakes it, but before it polls again,
/// must close the stream just as dropping it before the reply does.
#[test]
fn cancellation_closes_even_a_delivered_but_unread_stream() {
    use std::{
        future::Future as _,
        sync::Arc,
        task::{Context, Wake, Waker},
    };
    struct Ready(smol::channel::Sender<()>);
    impl Wake for Ready {
        fn wake(self: Arc<Self>) {
            let _ = self.0.try_send(());
        }
    }
    block_on(within(WAIT, "closing the unread stream", async {
        let (mut peer, daemon, _events) = Peer::connect().await;
        let host = daemon.host().unwrap();
        let (wake, ready) = smol::channel::bounded(1);
        let waker = Waker::from(Arc::new(Ready(wake)));
        let mut read = Box::pin(host.read(Path::new("/"), "clip", 2));
        assert!(read
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending());
        peer.file(json!({"kind":"stream", "stream":"late"})).await;
        ready.recv().await.unwrap();
        drop(read);
        let close = peer.reply(methods::HOST_STREAM_CLOSE, json!({})).await;
        assert_eq!(close["stream"], "late");
    }));
}

/// A stream must make contiguous progress. Refuse it before another read
/// and close that stream, not the connection.
#[test]
fn a_bad_chunk_stops_and_closes_only_its_read() {
    block_on(within(WAIT, "closing a refused stream", async {
        let (mut peer, daemon, _events) = Peer::connect().await;
        let host = daemon.host().unwrap();
        for (chunk, expected) in [
            (json!({"offset":1,"data":"YQ=="}), Err(HostError::Unknown)),
            (json!({"data":"YQ=="}), Err(HostError::Unknown)),
            (json!({"offset":0,"data":""}), Err(HostError::Unknown)),
            (json!({"offset":0,"data":"????"}), Err(HostError::Unknown)),
            (json!({"offset":0,"data":"YWJj"}), Ok(HostFile::TooLarge)),
        ] {
            let (result, ()) = zip(host.read(Path::new("/"), "bad", 2), async {
                peer.file(json!({"kind":"stream","stream":"bad"})).await;
                peer.reply(methods::HOST_STREAM_READ, chunk).await;
                let close = peer.reply(methods::HOST_STREAM_CLOSE, json!({})).await;
                assert_eq!(close["stream"], "bad");
            })
            .await;
            assert_eq!(result, expected);
        }
        let (result, ()) = zip(host.read(Path::new("/"), "good", 2), async {
            peer.file(json!({"kind":"stream","stream":"good"})).await;
            peer.reply(methods::HOST_STREAM_READ, json!({"offset":0,"data":"YWI="}))
                .await;
            let last = peer
                .reply(
                    methods::HOST_STREAM_READ,
                    json!({"offset":2,"data":"", "end":{"kind":"done"}}),
                )
                .await;
            assert_eq!(last["offset"], 2);
        })
        .await;
        assert_eq!(result, Ok(HostFile::Bytes(b"ab".to_vec())));
    }));
}
