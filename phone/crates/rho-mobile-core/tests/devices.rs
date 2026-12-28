//! A machine's paired devices through the `Client`, against rho-ui-core's
//! fake daemon behind a fake bridge set up for it, as `rho daemon bridge
//! setup` sets one up: listed with this device marked, paired from the
//! phone by a one-time code another device redeems, and revoked, after
//! which the bridge refuses the revoked token. The calls run on smol's
//! executor, not Tokio, as Swift's drives them in the app.

use std::{
    future::Future,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rho_mobile_core::{
    pair, BridgeRefusal, Client, ClientError, ClientEvent, ConnectionFailure, ConnectionState,
    FakeMachine, Machine, PairedDevices,
};
use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{DeviceMethods, FakeDaemon, Script},
    BridgePaste,
};
use smol::block_on;

const WAIT: Duration = Duration::from_secs(10);

/// The device the fake bridge's first token stands for, as `rho daemon
/// bridge setup` names it.
const DESKTOP: &str = rho_ui_core::fake_bridge::DEVICE;

async fn within<T>(what: &str, future: impl Future<Output = T>) -> T {
    let timeout = async {
        smol::Timer::after(WAIT).await;
        None
    };
    smol::future::or(async { Some(future.await) }, timeout)
        .await
        .unwrap_or_else(|| panic!("{what} took over {WAIT:?}"))
}

/// The state the client's one machine's connection settles in: connected,
/// or failed.
async fn settled(client: &Client) -> ConnectionState {
    within("the connection settles", async {
        loop {
            if let ClientEvent::Connection { state, .. } = client.next_event().await {
                if matches!(
                    state,
                    ConnectionState::Connected | ConnectionState::Failed { .. }
                ) {
                    return state;
                }
            }
        }
    })
    .await
}

/// A client connected to `machine`.
fn connected(machine: &Machine) -> Client {
    let client = Client::new();
    client.connect(machine).expect("a valid machine");
    assert_eq!(
        block_on(settled(&client)),
        ConnectionState::Connected,
        "the client connects"
    );
    client
}

fn now() -> i64 {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is past 1970")
        .as_secs();
    i64::try_from(seconds).expect("a time in range")
}

/// Each device's name, whether it is this one, and whether it is
/// connected.
fn shown(listed: &PairedDevices) -> Vec<(&str, bool, bool)> {
    listed
        .devices
        .iter()
        .map(|device| (device.name.as_str(), device.this_device, device.connected))
        .collect()
}

/// The phone mints a pairing; another device redeems it under its own
/// name and is listed, with its platform and when it paired, connected
/// once it connects; the phone revokes it, and again, which is no error,
/// and the bridge refuses its token from then on.
#[test]
fn pairs_lists_and_revokes_another_device() {
    let fake = FakeMachine::start();
    let phone = connected(&fake.machine("devbox".to_owned()));
    block_on(async {
        let listed = within("a device list", phone.devices("devbox"))
            .await
            .expect("the devices");
        assert_eq!(shown(&listed), [(DESKTOP, true, true)]);
        assert!(listed.revokes_on_the_bridge, "rho 3.14's devices");

        let before = now();
        let code = within("a pairing", phone.pair_device("devbox"))
            .await
            .expect("a pairing");
        let ttl = 600;
        assert!(
            (before + ttl..=now() + ttl).contains(&code.expires_at),
            "good for 10 minutes, not until {}",
            code.expires_at
        );
        assert!(
            code.pairing.starts_with("rho_pair_2_"),
            "a version-2 string"
        );
        let Ok(BridgePaste::Code { code: secret, .. }) = BridgePaste::read(&code.pairing) else {
            panic!("a code's pairing string");
        };
        assert!(
            !format!("{code:?}").contains(&code.pairing)
                && !format!("{code:?}").contains(secret.secret()),
            "Debug leaves the pairing out: {code:?}"
        );

        let ipad = within(
            "the redeem",
            pair(
                code.pairing.clone(),
                "Matt's iPad".to_owned(),
                "phone".to_owned(),
            ),
        )
        .await
        .expect("the code pairs");
        let listed = within("a device list", phone.devices("devbox"))
            .await
            .expect("the devices");
        assert_eq!(
            shown(&listed),
            [("Matts-iPad", false, false), (DESKTOP, true, true)]
        );
        let new = &listed.devices[0];
        assert_eq!(new.platform.as_deref(), Some(std::env::consts::OS));
        assert!(
            new.paired_at
                .is_some_and(|at| (before..=now()).contains(&at)),
            "paired just now: {new:?}"
        );

        let ipad_machine = Machine {
            id: "devbox".to_owned(),
            address: ipad.address.clone(),
            token: ipad.token.clone(),
        };
        let ipad_client = Client::new();
        ipad_client.connect(&ipad_machine).expect("a valid machine");
        assert_eq!(settled(&ipad_client).await, ConnectionState::Connected);
        let listed = within("a device list", phone.devices("devbox"))
            .await
            .expect("the devices");
        assert_eq!(
            shown(&listed),
            [("Matts-iPad", false, true), (DESKTOP, true, true)]
        );
        drop(ipad_client);

        let revoked = within("a revoke", phone.revoke_device("devbox", "Matts-iPad")).await;
        assert_eq!(revoked, Ok(()));
        let again = within("a revoke", phone.revoke_device("devbox", "Matts-iPad")).await;
        assert_eq!(again, Ok(()), "one not paired is no error");
        let listed = within("a device list", phone.devices("devbox"))
            .await
            .expect("the devices");
        assert_eq!(shown(&listed), [(DESKTOP, true, true)]);

        let refused = Client::new();
        refused.connect(&ipad_machine).expect("a valid machine");
        assert_eq!(
            settled(&refused).await,
            ConnectionState::Failed {
                failure: ConnectionFailure::Refused(BridgeRefusal::Token)
            },
            "the bridge refuses the revoked token"
        );
    });
}

/// The phone may revoke itself: the revoke answers, and its token gets in
/// no more.
#[test]
fn revokes_this_device() {
    let fake = FakeMachine::start();
    let first = connected(&fake.machine("devbox".to_owned()));
    let paired = block_on(within(
        "the redeem",
        pair(
            fake.pairing_code("devbox"),
            "iPhone".to_owned(),
            "phone".to_owned(),
        ),
    ))
    .expect("the code pairs");
    let machine = Machine {
        id: "devbox".to_owned(),
        address: paired.address,
        token: paired.token,
    };
    let phone = connected(&machine);
    block_on(async {
        let listed = within("a device list", phone.devices("devbox"))
            .await
            .expect("the devices");
        assert_eq!(
            shown(&listed),
            [("iPhone", true, true), (DESKTOP, false, true)]
        );
        let revoked = within("a revoke", phone.revoke_device("devbox", "iPhone")).await;
        assert_eq!(revoked, Ok(()));
        let listed = within("a device list", first.devices("devbox"))
            .await
            .expect("the devices");
        assert_eq!(shown(&listed), [(DESKTOP, true, true)]);
    });
    phone.remove("devbox");
    let again = Client::new();
    again.connect(&machine).expect("a valid machine");
    assert_eq!(
        block_on(settled(&again)),
        ConnectionState::Failed {
            failure: ConnectionFailure::Refused(BridgeRefusal::Token)
        }
    );
}

/// A machine the client doesn't have, or that isn't connected, lists no
/// devices; a daemon from before paired devices, or with no bridge set up,
/// says so.
#[test]
fn says_why_it_lists_no_devices() {
    let client = Client::new();
    assert_eq!(
        block_on(client.devices("nowhere")),
        Err(ClientError::UnknownMachine {
            machine: "nowhere".to_owned()
        })
    );

    let token = format!("rho_daemon_{}", "0a".repeat(32));
    let refusal = |script: Script, set_up: bool| {
        let fake = FakeDaemon::start(script);
        let bridge = if set_up {
            FakeBridge::set_up(&fake, &token)
        } else {
            FakeBridge::start(fake.socket(), &token)
        };
        let client = connected(&Machine {
            id: "devbox".to_owned(),
            address: bridge.address().to_string(),
            token: token.clone(),
        });
        let listed = block_on(within("a device list", client.devices("devbox")));
        let minted = block_on(within("a pairing", client.pair_device("devbox")));
        let revoked = block_on(within("a revoke", client.revoke_device("devbox", DESKTOP)));
        assert_eq!(listed.as_ref().err(), minted.as_ref().err());
        assert_eq!(listed.as_ref().err(), revoked.as_ref().err());
        listed.expect_err("refused")
    };
    let old = Script {
        devices: DeviceMethods::Missing,
        ..Script::default()
    };
    assert_eq!(
        refusal(old, true),
        ClientError::Daemon {
            message: "its Rho is too old to manage paired devices".to_owned()
        }
    );
    let ClientError::Daemon { message } = refusal(Script::default(), false) else {
        panic!("the daemon refuses");
    };
    assert!(message.contains("rho daemon bridge setup"), "{message}");

    // Nothing listens there, so it never connects.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    drop(listener);
    let client = Client::new();
    client
        .connect(&Machine {
            id: "devbox".to_owned(),
            address: format!("ws://127.0.0.1:{port}/ws"),
            token,
        })
        .expect("a valid machine");
    assert_eq!(
        block_on(client.pair_device("devbox")),
        Err(ClientError::NotConnected {
            machine: "devbox".to_owned()
        })
    );
}
