//! Push registration through the `Client`, against rho-ui-core's fake
//! daemon behind a fake bridge set up for it: each paired device registers
//! on its own token where the daemon sends push, a push token moves to the
//! device that registers it last, and a revoke drops the revoked device's
//! registration. The calls run on smol's executor, not Tokio, as Swift's
//! drives them in the app.

use std::{future::Future, time::Duration};

use rho_mobile_core::{
    pair, Client, ClientError, ClientEvent, ConnectionState, FakeMachine, Machine, PairedDevices,
    PushEnvironment, PushOwnership, PushRegistration,
};
use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{DeviceMethods, FakeDaemon, Script},
};
use smol::block_on;

const WAIT: Duration = Duration::from_secs(10);

/// The device the fake bridge's first token stands for.
const DESKTOP: &str = rho_ui_core::fake_bridge::DEVICE;

/// An APNs device token, as hex.
const TOKEN: &str = "0a1b2c3d";

/// An X25519 public key: 32 bytes, unpadded base64url.
const KEY: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA";

async fn within<T>(what: &str, future: impl Future<Output = T>) -> T {
    let timeout = async {
        smol::Timer::after(WAIT).await;
        None
    };
    smol::future::or(async { Some(future.await) }, timeout)
        .await
        .unwrap_or_else(|| panic!("{what} took over {WAIT:?}"))
}

/// A client connected to `machine`.
fn connected(machine: &Machine) -> Client {
    connected_with_push(machine, PushOwnership::default())
}

fn connected_with_push(machine: &Machine, ownership: PushOwnership) -> Client {
    let client = Client::new();
    client
        .connect_with_push(machine, ownership)
        .expect("a valid machine");
    let state = block_on(within("the connection settles", async {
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
    }));
    assert_eq!(state, ConnectionState::Connected, "the client connects");
    client
}

/// A client connected to a fresh fake daemon run as `script`, behind a
/// bridge set up for it.
fn connected_to(script: Script) -> (FakeDaemon, FakeBridge, Client) {
    let token = format!("rho_daemon_{}", "0a".repeat(32));
    let fake = FakeDaemon::start(script);
    let bridge = FakeBridge::set_up(&fake, &token);
    let client = connected(&Machine {
        id: "devbox".to_owned(),
        address: bridge.address().to_string(),
        token,
    });
    (fake, bridge, client)
}

/// `client` registers [`TOKEN`] and [`KEY`] in `environment`.
fn pairing(client: &Client) -> u64 {
    client
        .machine_pairing("devbox")
        .expect("devbox is connected")
}

async fn register_with(
    client: &Client,
    token: &str,
    environment: PushEnvironment,
) -> Result<PushRegistration, ClientError> {
    within(
        "a registration",
        client.register_push("devbox", pairing(client), token, environment, KEY),
    )
    .await
}

async fn register(
    client: &Client,
    environment: PushEnvironment,
) -> Result<PushRegistration, ClientError> {
    register_with(client, TOKEN, environment).await
}

async fn unregister(client: &Client) -> Result<bool, ClientError> {
    within(
        "an unregistration",
        client.unregister_push("devbox", pairing(client)),
    )
    .await
}

fn registered(device: &str, moved_from: Option<&str>) -> PushRegistration {
    PushRegistration {
        device: device.to_owned(),
        moved_from: moved_from.map(str::to_owned),
    }
}

/// Where the daemon sends push, each device registers on its own token,
/// and again, which replaces its registration. The same push token
/// registered from another device moves to it; unregistering says whether
/// the device was registered. A revoked device's registration goes with
/// it, so its token is on no device when registered again.
#[test]
fn a_device_registers_for_push_where_its_machine_sends_it() {
    let fake = FakeMachine::start();
    let desktop = connected(&fake.machine("devbox".to_owned()));
    let paired = block_on(within(
        "the redeem",
        pair(
            fake.pairing_code("devbox"),
            "iPhone".to_owned(),
            "phone".to_owned(),
        ),
    ))
    .expect("the code pairs");
    let phone = connected(&Machine {
        id: "devbox".to_owned(),
        address: paired.address,
        token: paired.token,
    });
    assert!(phone.sends_push("devbox"), "push is set up");
    block_on(async {
        assert_eq!(
            register(&desktop, PushEnvironment::Sandbox).await,
            Ok(registered(DESKTOP, None))
        );
        assert_eq!(
            register(&desktop, PushEnvironment::Production).await,
            Ok(registered(DESKTOP, None)),
            "registering again replaces its own"
        );
        assert_eq!(
            register(&phone, PushEnvironment::Production).await,
            Ok(registered("iPhone", Some(DESKTOP))),
            "the token moves to the phone"
        );
        assert_eq!(unregister(&desktop).await, Ok(false), "the token moved");
        assert_eq!(unregister(&phone).await, Ok(true));
        assert_eq!(unregister(&phone).await, Ok(false), "and is gone");

        assert_eq!(
            register(&phone, PushEnvironment::Production).await,
            Ok(registered("iPhone", None))
        );
        within("a revoke", desktop.revoke_device("devbox", "iPhone"))
            .await
            .expect("the revoke");
        assert_eq!(
            register(&desktop, PushEnvironment::Production).await,
            Ok(registered(DESKTOP, None)),
            "the revoked phone's registration went with it"
        );
    });
}

/// Two phones can reuse a v1 bridge paste. A switch that never registered,
/// or already finished turning off, must not unregister the other phone.
#[test]
fn a_reusable_pairing_does_not_imply_ownership() {
    let fake = FakeMachine::start();
    let machine = fake.machine("devbox".to_owned());
    let first = connected(&machine);
    let second = connected(&machine);
    block_on(async {
        register(&first, PushEnvironment::Production)
            .await
            .expect("first registers");
        assert_eq!(unregister(&second).await, Ok(false), "never enabled");
        assert_eq!(unregister(&first).await, Ok(true), "first still owns push");
        register(&second, PushEnvironment::Sandbox)
            .await
            .expect("second registers");
        assert_eq!(unregister(&first).await, Ok(false), "already off");
        first.connect(&machine).expect("same device reconnects");
        within("the reconnect", async {
            loop {
                if let ClientEvent::Connection {
                    state: ConnectionState::Connected,
                    ..
                } = first.next_event().await
                {
                    break;
                }
            }
        })
        .await;
        assert_eq!(unregister(&first).await, Ok(false), "off after reconnect");
        assert!(
            first.remove_unregistering_push("devbox", pairing(&first)),
            "remove the idle pairing"
        );
        first.connect(&machine).expect("re-add the first device");
        within("the new connection", async {
            loop {
                if let ClientEvent::Connection {
                    state: ConnectionState::Connected,
                    ..
                } = first.next_event().await
                {
                    break;
                }
            }
        })
        .await;
        assert_eq!(
            unregister(&first).await,
            Ok(false),
            "removal cleanup completed"
        );
        assert_eq!(
            unregister(&second).await,
            Ok(true),
            "the second phone kept its registration"
        );
    });
}

/// Forgetting a pairing removes it from the client at once, while its own
/// connection unregisters in the background. A replacement under the same
/// machine ID is another pairing: neither that background unregister nor
/// a stale explicit write can remove the replacement's registration.
#[test]
fn removal_unregisters_the_old_pairing_not_its_replacement() {
    const REPLACEMENT_TOKEN: &str = "replacement-device-token";

    let fake = FakeMachine::start();
    let client = connected(&fake.machine("devbox".to_owned()));
    block_on(async {
        assert_eq!(
            register(&client, PushEnvironment::Production).await,
            Ok(registered(DESKTOP, None))
        );
        let old_pairing = pairing(&client);
        assert!(
            client.remove_unregistering_push("devbox", old_pairing),
            "the connected pairing is removed"
        );
        assert_eq!(client.machine_pairing("devbox"), None, "it goes at once");
        within("the removal fence", async {
            loop {
                if let ClientEvent::MachineRemoved { machine } = client.next_event().await {
                    assert_eq!(machine, "devbox");
                    break;
                }
            }
        })
        .await;
        assert!(
            !client.remove_unregistering_push("devbox", old_pairing),
            "and only once"
        );

        let paired = within(
            "the replacement pairing",
            pair(
                fake.pairing_code("devbox"),
                "replacement".to_owned(),
                "phone".to_owned(),
            ),
        )
        .await
        .expect("the code pairs");
        client
            .connect(&Machine {
                id: "devbox".to_owned(),
                address: paired.address,
                token: paired.token,
            })
            .expect("a valid replacement");
        let event_pairing = within("the replacement connects", async {
            loop {
                if let ClientEvent::Connection { state, pairing, .. } = client.next_event().await {
                    if state == ConnectionState::Connected {
                        return pairing;
                    }
                }
            }
        })
        .await;
        let replacement_pairing = pairing(&client);
        assert_eq!(event_pairing, replacement_pairing);
        assert_ne!(old_pairing, replacement_pairing);
        assert_eq!(
            register_with(&client, REPLACEMENT_TOKEN, PushEnvironment::Production).await,
            Ok(registered("replacement", None))
        );
        assert_eq!(
            within(
                "a stale write",
                client.unregister_push("devbox", old_pairing),
            )
            .await,
            Err(ClientError::UnknownMachine {
                machine: "devbox".to_owned()
            }),
            "a completion of the old pairing can't write through the replacement"
        );

        within("the unregistration settles", async {
            loop {
                let listed = within("a device list", client.devices("devbox"))
                    .await
                    .expect("the devices");
                let pushes = pushes(&listed);
                if pushes.iter().all(|(device, push)| {
                    (*device != DESKTOP || push.is_none())
                        && (*device != "replacement" || *push == Some(PushEnvironment::Production))
                }) {
                    break;
                }
                smol::Timer::after(Duration::from_millis(10)).await;
            }
        })
        .await;
    });
}

fn pushes(listed: &PairedDevices) -> Vec<(&str, Option<PushEnvironment>)> {
    listed
        .devices
        .iter()
        .map(|device| (device.name.as_str(), device.push))
        .collect()
}

/// Re-pairing a machine replaces its bridge device. The old device's own
/// connection unregisters it in the background, while the replacement can
/// register afresh; a normal reconnect never replaces the pairing, so it
/// sends no such unregister.
#[test]
fn replacing_a_pairing_unregisters_its_old_device() {
    const REPLACEMENT_TOKEN: &str = "replacement-device-token";
    let (fake, reader, client) = paired_phone();
    block_on(async {
        assert_eq!(
            register(&client, PushEnvironment::Production).await,
            Ok(registered("iPhone", None)),
            "the original phone registers"
        );
        replace_phone(&client, &fake).await;
        within("the old device unregisters", async {
            loop {
                let listed = within("a device list", reader.devices("reader"))
                    .await
                    .expect("the devices");
                if pushes(&listed)
                    .iter()
                    .all(|(device, push)| *device != "iPhone" || push.is_none())
                {
                    break;
                }
                smol::Timer::after(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert_eq!(
            register_with(&client, REPLACEMENT_TOKEN, PushEnvironment::Production).await,
            Ok(registered("iPhone-2", None)),
            "the replacement's registration is its own"
        );
    });
}

/// The daemon moves an APNs token to its last writer. Leave the first
/// registration's answer unconsumed until the second starts: if the second
/// skips the cleanup queue it moves the token directly from the old device.
#[test]
fn replacement_waits_for_the_previous_registration_of_the_same_token() {
    overlap_registration(|_, _| {});
}

#[test]
fn removal_does_not_let_a_new_pairing_pass_the_previous_registration() {
    overlap_registration(|client, _| {
        assert!(
            client.remove_unregistering_push("devbox", pairing(client)),
            "the original pairing is removed"
        );
    });
}

#[test]
fn replacing_an_intermediate_link_keeps_the_first_registration_in_order() {
    overlap_registration(|client, fake| {
        client
            .connect(&fake.machine("devbox".to_owned()))
            .expect("the intermediate link starts");
    });
}

fn overlap_registration(between: impl FnOnce(&Client, &FakeMachine)) {
    let (fake, reader, client) = paired_phone();
    block_on(async {
        let mut old = std::pin::pin!(register(&client, PushEnvironment::Production));
        assert!(
            futures::poll!(&mut old).is_pending(),
            "the first write is in flight"
        );
        observe_registration(&reader, "iPhone").await;
        between(&client, &fake);
        replace_phone(&client, &fake).await;
        let mut new = std::pin::pin!(register(&client, PushEnvironment::Production));
        assert!(
            futures::poll!(&mut new).is_pending(),
            "the replacement waits"
        );
        assert_eq!(
            old.await,
            Ok(registered("iPhone", None)),
            "the first write settles"
        );
        assert_eq!(
            new.await,
            Ok(registered("iPhone-2", None)),
            "cleanup precedes the new write"
        );
    });
}

fn paired_phone() -> (FakeMachine, Client, Client) {
    let fake = FakeMachine::start();
    let reader = connected(&fake.machine("reader".to_owned()));
    let first = block_on(within(
        "the first pairing",
        pair(
            fake.pairing_code("devbox"),
            "iPhone".to_owned(),
            "phone".to_owned(),
        ),
    ))
    .expect("the first code pairs");
    let client = connected_with_push(
        &Machine {
            id: "devbox".to_owned(),
            address: first.address,
            token: first.token,
        },
        PushOwnership {
            redeemed: first.redeemed,
            cleanup_due: false,
        },
    );
    (fake, reader, client)
}

async fn replace_phone(client: &Client, fake: &FakeMachine) {
    let replacement = within(
        "the replacement pairing",
        pair(
            fake.pairing_code("devbox"),
            "iPhone".to_owned(),
            "phone".to_owned(),
        ),
    )
    .await
    .expect("the replacement code pairs");
    client
        .connect(&Machine {
            id: "devbox".to_owned(),
            address: replacement.address,
            token: replacement.token,
        })
        .expect("a valid replacement");
    let current = pairing(client);
    within("the replacement connects", async {
        loop {
            if let ClientEvent::Connection { state, pairing, .. } = client.next_event().await {
                if pairing == current && state == ConnectionState::Connected {
                    break;
                }
            }
        }
    })
    .await;
}

/// A reusable credential's first registration can commit before the reply
/// is read. Re-pasting that credential must let the write finish, keep the
/// confirmed ownership, and still leave a later opt-out able to clear it.
/// The replacement must not unregister a shared token on its own.
#[test]
fn same_credential_replacement_completes_an_unanswered_registration() {
    let fake = FakeMachine::start();
    let machine = fake.machine("devbox".to_owned());
    let reader = connected(&fake.machine("reader".to_owned()));
    let phone = connected(&machine);
    block_on(async {
        let mut pending = std::pin::pin!(register(&phone, PushEnvironment::Production));
        assert!(
            futures::poll!(&mut pending).is_pending(),
            "registration is in flight"
        );
        observe_registration(&reader, DESKTOP).await;
        phone
            .connect(&machine)
            .expect("the same reusable credential connects again");
        assert_eq!(
            pending.await,
            Ok(registered(DESKTOP, None)),
            "the held reply still confirms the write"
        );
        within("the same device connects", async {
            loop {
                if let ClientEvent::Connection {
                    state: ConnectionState::Connected,
                    ..
                } = phone.next_event().await
                {
                    break;
                }
            }
        })
        .await;
        let listed = reader.devices("reader").await.expect("the device list");
        assert!(
            pushes(&listed).contains(&(DESKTOP, Some(PushEnvironment::Production))),
            "the replacement kept the registration: {:?}",
            pushes(&listed)
        );
        assert_eq!(
            unregister(&phone).await,
            Ok(true),
            "confirmed ownership can still opt out"
        );
        let listed = reader.devices("reader").await.expect("the device list");
        assert!(
            pushes(&listed).contains(&(DESKTOP, None)),
            "the later opt-out cleared the registration: {:?}",
            pushes(&listed)
        );
    });
}

/// Replacing a connection with the same bridge device token is not
/// re-pairing: its registration must survive, since unregistering the old
/// connection's device would unregister the replacement's too.
#[test]
fn replacing_with_the_same_device_keeps_its_registration() {
    let fake = FakeMachine::start();
    let machine = fake.machine("devbox".to_owned());
    let client = connected(&machine);
    block_on(async {
        assert_eq!(
            register(&client, PushEnvironment::Production).await,
            Ok(registered(DESKTOP, None))
        );
        client
            .connect(&machine)
            .expect("the same device connects again");
        within("the same device connects", async {
            loop {
                if let ClientEvent::Connection { state, .. } = client.next_event().await {
                    if state == ConnectionState::Connected {
                        break;
                    }
                }
            }
        })
        .await;
        let listed = within("a device list", client.devices("devbox"))
            .await
            .expect("the devices");
        assert_eq!(
            pushes(&listed),
            vec![(DESKTOP, Some(PushEnvironment::Production))],
            "the same device's registration stays"
        );
    });
}

/// A stalled unregister is bounded best-effort, not a reason to keep the
/// removed pairing's link open: once the transport budget expires the
/// connection closes, which the daemon sees in the device list.
#[test]
fn removal_cleanup_is_bounded_and_closes_a_stalled_link() {
    // rho-ui-core: re-export rho-protocol's DEVICE_PUSH_UNREGISTER for
    // FakeBridge::swallow.
    const DEVICE_PUSH_UNREGISTER: &str = "rho/device/push/unregister";

    let (_fake, bridge, reader) = connected_to(Script::default());
    let paired = block_on(within(
        "the phone pairing",
        pair(
            bridge.pairing_code(&bridge.address().to_string(), "devbox"),
            "iPhone".to_owned(),
            "phone".to_owned(),
        ),
    ))
    .expect("the code pairs");
    let phone = connected(&Machine {
        id: "devbox".to_owned(),
        address: paired.address,
        token: paired.token,
    });
    phone.set_timing(Duration::from_millis(10), Duration::from_millis(100));
    block_on(async {
        assert_eq!(
            register(&phone, PushEnvironment::Production).await,
            Ok(registered("iPhone", None))
        );
        bridge.swallow(DEVICE_PUSH_UNREGISTER);
        let old_pairing = pairing(&phone);
        assert!(phone.remove_unregistering_push("devbox", old_pairing));

        within("the bounded cleanup closes", async {
            loop {
                let listed = within("a device list", reader.devices("devbox"))
                    .await
                    .expect("the devices");
                let phone = listed
                    .devices
                    .iter()
                    .find(|device| device.name == "iPhone")
                    .expect("the phone is listed");
                if !phone.connected {
                    break;
                }
                smol::Timer::after(Duration::from_millis(10)).await;
            }
        })
        .await;
    });
}

/// A daemon whose machine has no push set up doesn't send it, nor does a
/// machine the client doesn't have.
#[test]
fn a_machine_without_push_set_up_sends_none() {
    let (_fake, _bridge, client) = connected_to(Script {
        devices: DeviceMethods::NoPush,
        ..Script::default()
    });
    assert!(!client.sends_push("devbox"));
    assert!(!client.sends_push("nowhere"));
}

/// A registration rho refuses says why in rho's words, and carries neither
/// the push token nor the key: a token that isn't one, a padded key, a
/// daemon from before push. A machine the client doesn't have registers
/// nothing.
#[test]
fn a_refused_registration_says_why_without_the_secrets() {
    let refused = |script: Script, token: &str, key: &str| {
        let (_fake, _bridge, client) = connected_to(script);
        let registered = block_on(within(
            "a registration",
            client.register_push(
                "devbox",
                pairing(&client),
                token,
                PushEnvironment::Production,
                key,
            ),
        ));
        let Err(ClientError::Daemon { message }) = registered else {
            panic!("the daemon refuses: {registered:?}");
        };
        assert!(
            [token, key, TOKEN, KEY]
                .iter()
                .all(|secret| !message.contains(secret)),
            "no secret in {message:?}"
        );
        message
    };
    let message = refused(Script::default(), "not a token!", KEY);
    assert!(message.contains("push token"), "names the token: {message}");
    let message = refused(Script::default(), TOKEN, &format!("{KEY}="));
    assert!(message.contains("push key"), "names the key: {message}");
    let old = Script {
        devices: DeviceMethods::Missing,
        ..Script::default()
    };
    assert_eq!(
        refused(old, TOKEN, KEY),
        "its Rho is too old to send push notifications"
    );

    let client = Client::new();
    assert_eq!(
        block_on(client.register_push("nowhere", 1, TOKEN, PushEnvironment::Production, KEY)),
        Err(ClientError::UnknownMachine {
            machine: "nowhere".to_owned()
        })
    );
}

#[test]
fn offline_opt_out_after_interrupted_registration_reconnects() {
    interrupted_registration(Recovery::Reconnect);
}

#[test]
fn offline_opt_out_after_interrupted_registration_restarts() {
    interrupted_registration(Recovery::Restart);
}

#[derive(Clone, Copy)]
enum Recovery {
    Reconnect,
    Restart,
}

fn interrupted_registration(recovery: Recovery) {
    let fake = FakeMachine::start();
    let reader = connected(&fake.machine("reader".to_owned()));
    let paired = block_on(pair(
        fake.pairing_code("devbox"),
        "iPhone".to_owned(),
        "phone".to_owned(),
    ))
    .expect("the code pairs");
    let machine = Machine {
        id: "devbox".to_owned(),
        address: paired.address,
        token: paired.token,
    };
    assert!(
        paired.redeemed,
        "one-time redemption owns a distinct device"
    );
    let phone = connected_with_push(
        &machine,
        PushOwnership {
            redeemed: paired.redeemed,
            cleanup_due: false,
        },
    );
    interrupt(&phone, &reader, "iPhone");
    // The app kept an attempted write before sending, but got no answer.
    phone.begin_suspend();
    block_on(phone.suspend());
    assert!(!phone.sends_push("devbox"), "the phone is offline");
    assert!(
        block_on(unregister(&phone)).is_err(),
        "offline opt-out needs reconciliation"
    );
    let resumed = if matches!(recovery, Recovery::Restart) {
        drop(phone);
        connected_with_push(
            &machine,
            PushOwnership {
                redeemed: paired.redeemed,
                cleanup_due: true,
            },
        )
    } else {
        phone.resume_now();
        block_on(within("reconnect", async {
            while !phone.sends_push("devbox") {
                smol::future::yield_now().await;
            }
        }));
        phone
    };
    let removed = block_on(unregister(&resumed));
    let devices = block_on(reader.devices("reader")).expect("the device list");
    assert!(
        pushes(&devices).contains(&("iPhone", None)),
        "reconciliation returned {removed:?}, but the bridge still reports {:?}",
        pushes(&devices)
    );
    assert_eq!(removed, Ok(true), "the interrupted write is removed");
    assert_eq!(block_on(unregister(&resumed)), Ok(false), "already off");
    block_on(register(&resumed, PushEnvironment::Sandbox)).expect("turn back on");
    let devices = block_on(reader.devices("reader")).expect("the device list");
    assert!(
        pushes(&devices).contains(&("iPhone", Some(PushEnvironment::Sandbox))),
        "the new choice wins"
    );
}

fn interrupt(phone: &Client, reader: &Client, device: &str) {
    block_on(async {
        let mut pending = std::pin::pin!(register(phone, PushEnvironment::Production));
        assert!(
            futures::poll!(&mut pending).is_pending(),
            "registration is in flight"
        );
        observe_registration(reader, device).await;
    });
}

async fn observe_registration(reader: &Client, device: &str) {
    within(
        "the bridge commits before the client reads the answer",
        async {
            loop {
                let devices = reader.devices("reader").await.expect("the device list");
                if pushes(&devices).contains(&(device, Some(PushEnvironment::Production))) {
                    return;
                }
                smol::future::yield_now().await;
            }
        },
    )
    .await;
}

#[test]
fn a_late_registration_reply_cannot_overtake_an_opt_out() {
    let (_fake, reader, phone) = paired_phone();
    block_on(async {
        let mut on = std::pin::pin!(register(&phone, PushEnvironment::Production));
        assert!(
            futures::poll!(&mut on).is_pending(),
            "registration is in flight"
        );
        observe_registration(&reader, "iPhone").await;
        let mut off = std::pin::pin!(unregister(&phone));
        assert!(
            futures::poll!(&mut off).is_pending(),
            "opt-out waits for the first write"
        );
        assert_eq!(
            on.await,
            Ok(registered("iPhone", None)),
            "the answer arrives"
        );
        assert_eq!(off.await, Ok(true), "the later choice wins");
        let listed = reader.devices("reader").await.expect("the devices");
        assert!(
            pushes(&listed).contains(&("iPhone", None)),
            "the bridge stopped push"
        );
    });
}

#[test]
fn an_unanswered_write_does_not_claim_a_reusable_token() {
    let fake = FakeMachine::start();
    let machine = fake.machine("devbox".to_owned());
    let first = connected(&machine);
    let other = connected(&machine);
    let reader = connected(&fake.machine("reader".to_owned()));
    interrupt(&first, &reader, DESKTOP);
    block_on(register(&other, PushEnvironment::Sandbox)).expect("other phone registers");
    assert_eq!(
        block_on(unregister(&first)),
        Ok(false),
        "no ownership from a paste"
    );
    assert_eq!(
        block_on(unregister(&other)),
        Ok(true),
        "other phone still owns push"
    );
}
