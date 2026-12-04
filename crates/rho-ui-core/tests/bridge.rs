//! `Daemon` over a machine's WebSocket bridge: `fake_bridge`, a bridge in
//! this process, relays to a fake daemon's socket, as `rho daemon serve
//! --http` relays to its daemon's.

use std::time::Duration;

use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{FakeDaemon, HostMethods, Script},
    BridgeAddress, BridgeRefusal, BridgeTarget, Daemon, DaemonError, DaemonEvent, DaemonTarget,
    Keychain,
};
use smol::block_on;

const TOKEN: &str = "rho_daemon_test";
const ACCOUNT: &str = "bridge-token/devbox";

/// A keychain that keeps `token` for the machine.
fn keychain_with(token: &str) -> Keychain {
    let keychain = Keychain::memory();
    keychain.set(ACCOUNT, token).expect("a memory keychain");
    keychain
}

fn target(address: BridgeAddress, keychain: &Keychain) -> DaemonTarget {
    DaemonTarget::Bridge(BridgeTarget::new(address, ACCOUNT, keychain.clone()))
}

/// The token goes from the keychain to the bridge, and the daemon behind it
/// answers, in binary frames of zstd once asked for it (unless
/// `RHO_PROTOCOL_COMPRESSION` is `off`, which takes the offer back). Each
/// refusal names the field the user fixes: a token the bridge doesn't know
/// (401) or none at all, and a host name it wasn't told to allow (403).
/// `ws://` never carries the token to a public address: refused before
/// any connection. (A private network's trust is `bridge.rs`'s unit
/// tests', which don't depend on this machine's networks.)
#[test]
fn the_keychains_token_reaches_the_daemon_and_each_refusal_names_its_field() {
    let fake = FakeDaemon::start(Script {
        host: HostMethods::Missing,
        ..Script::default()
    });
    let bridge = FakeBridge::start(fake.socket(), TOKEN);
    let keychain = keychain_with(TOKEN);
    block_on(async {
        let (daemon, _events) = within(
            "the hello",
            Box::pin(Daemon::connect(target(bridge.address(), &keychain))),
        )
        .await
        .expect("the fake daemon answers through the bridge");
        let sessions = within("a session list", daemon.list_sessions())
            .await
            .expect("a session list");
        assert!(!sessions.is_empty(), "the fake daemon's saved sessions");
        let offered = !rho_protocol::HandshakeOptions::compressed()
            .compression
            .is_empty();
        assert_eq!(bridge.binary_frames() > 0, offered, "zstd when offered");
        assert!(
            !daemon.info().serves_host(),
            "a daemon without host calls has its sessions alone"
        );

        let refused = |address: BridgeAddress, keychain: Keychain| async move {
            match Daemon::connect(target(address, &keychain)).await {
                Err(DaemonError::Bridge(refusal)) => refusal,
                other => panic!("a refusal, not {:?}", other.map(|(daemon, _)| daemon)),
            }
        };
        assert_eq!(
            refused(bridge.address(), keychain_with("rho_daemon_revoked")).await,
            BridgeRefusal::Token
        );
        assert_eq!(
            refused(bridge.address(), Keychain::memory()).await,
            BridgeRefusal::NoToken
        );
        assert_eq!(
            refused(bridge.address_by_name(), keychain.clone()).await,
            BridgeRefusal::Host {
                name: "localhost".to_owned()
            }
        );
        let public = BridgeAddress::parse("ws://8.8.8.8:9").expect("an address");
        assert_eq!(
            refused(public, keychain.clone()).await,
            BridgeRefusal::Cleartext {
                host: "8.8.8.8".to_owned()
            }
        );
    });
}

/// A daemon that serves host calls says its machine in the hello's answer
/// (rho 3.12): the connection knows its home, and its host calls know the
/// machine, with no `rho/host/info` round trip after the hello. One before
/// 3.12 is asked: by the connect, then by the host calls' first use.
#[test]
fn the_machine_comes_with_the_hello() {
    for (before_3_12, asked) in [(false, 0), (true, 2)] {
        let fake = FakeDaemon::start(Script::default());
        let home = tempfile::tempdir().expect("a home");
        fake.set_home(home.path());
        let bridge = FakeBridge::start(fake.socket(), TOKEN);
        if before_3_12 {
            bridge.as_before_3_12();
        }
        block_on(async {
            let (daemon, _events) = within(
                "the hello",
                Box::pin(Daemon::connect(target(
                    bridge.address(),
                    &keychain_with(TOKEN),
                ))),
            )
            .await
            .expect("the fake daemon answers through the bridge");
            assert_eq!(daemon.info().home(), Some(home.path()));
            let host = daemon.host().expect("a daemon that serves host calls");
            let info = within("the machine", host.info())
                .await
                .expect("its machine");
            assert_eq!(info.home.as_str(), home.path().to_str().expect("UTF-8"));
        });
        assert_eq!(bridge.asked("rho/hello"), 1);
        assert_eq!(
            bridge.asked("rho/host/info"),
            asked,
            "before 3.12: {before_3_12}"
        );
    }
}

/// A bridge whose WebSocket goes quiet, pongs included, stalls; it flows
/// again when it speaks. A stalled one is replaced by a fresh WebSocket
/// beside it, and closing the old one fails the request stuck on it.
#[test]
fn a_stalled_websocket_is_replaced_by_a_fresh_one_beside_it() {
    let fake = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::start(fake.socket(), TOKEN);
    let keychain = keychain_with(TOKEN);
    let quick = DaemonTarget::Bridge(
        BridgeTarget::new(bridge.address(), ACCOUNT, keychain)
            .with_stall_after(Duration::from_millis(400)),
    );
    block_on(async {
        let (daemon, mut events) = Daemon::connect(quick.clone())
            .await
            .expect("the fake daemon answers through the bridge");

        bridge.stall();
        let stalled = within("a stall", events.recv()).await;
        assert!(
            matches!(stalled, Some(DaemonEvent::Stalled { .. })),
            "{stalled:?}"
        );
        bridge.resume();
        let flowing = within("the WebSocket back", events.recv()).await;
        assert!(matches!(flowing, Some(DaemonEvent::Flowing)), "{flowing:?}");

        bridge.stall();
        let stuck = smol::spawn({
            let daemon = daemon.clone();
            async move { daemon.list_sessions().await }
        });
        let stalled = within("a stall", events.recv()).await;
        assert!(
            matches!(stalled, Some(DaemonEvent::Stalled { .. })),
            "{stalled:?}"
        );
        let (fresh, _fresh_events) = within(
            "a fresh WebSocket",
            Box::pin(Daemon::connect_running(quick)),
        )
        .await
        .expect("a fresh WebSocket reaches the daemon");
        within("a session list", fresh.list_sessions())
            .await
            .expect("the fresh WebSocket carries requests");

        daemon.close();
        let stuck = within("the stuck request", stuck).await;
        assert_eq!(stuck.err(), Some(DaemonError::Closed));
    });
}

const WAIT: Duration = Duration::from_secs(10);

async fn within<T>(what: &str, future: impl std::future::Future<Output = T>) -> T {
    let timeout = async {
        smol::Timer::after(WAIT).await;
        None
    };
    smol::future::or(async { Some(future.await) }, timeout)
        .await
        .unwrap_or_else(|| panic!("{what} took over {WAIT:?}"))
}
