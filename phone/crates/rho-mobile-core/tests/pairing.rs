//! Pairing by a pairing string against rho-ui-core's fake bridge, which
//! redeems one-time codes as rho 3.12's does, and the token it gives
//! connecting. The calls run on smol's executor, not Tokio, as Swift's
//! drives them in the app.

use std::{net::TcpListener, time::Duration};

use rho_mobile_core::{
    certificate_words, pair, pairing_needs_client_id, BridgeRefusal, CertificateProblem, Client,
    ClientEvent, ConnectionState, FakeDevice, FakeMachine, Machine, PairFailure, PairedMachine,
};
use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{FakeDaemon, Script},
    BridgePaste,
};
use smol::block_on;

const WAIT: Duration = Duration::from_secs(10);

/// What this device calls itself to the bridge.
const DEVICE: &str = "Matt's iPhone";

/// The one-time code `paste` carries, to look for where it mustn't be.
fn code_of(paste: &str) -> String {
    match BridgePaste::read(paste) {
        Ok(BridgePaste::Code { code, .. }) => code.secret().to_owned(),
        _ => panic!("a version-2 pairing string"),
    }
}

/// An address on 127.0.0.1 where nothing listens.
fn closed_address() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    drop(listener);
    format!("ws://127.0.0.1:{port}/ws")
}

/// The client connects to `machine`, or the test fails after [`WAIT`].
fn connects(machine: &Machine) {
    let client = Client::new();
    client.connect(machine).expect("a valid machine");
    block_on(async {
        let connected = async {
            loop {
                match client.next_event().await {
                    ClientEvent::Connection {
                        state: ConnectionState::Connected,
                        ..
                    } => return true,
                    ClientEvent::Connection {
                        state: ConnectionState::Failed { failure },
                        ..
                    } => panic!("connecting failed: {failure:?}"),
                    _ => {}
                }
            }
        };
        let late = async {
            smol::Timer::after(WAIT).await;
            false
        };
        assert!(
            smol::future::or(connected, late).await,
            "connected within {WAIT:?}"
        );
    });
}

fn machine_of(paired: &PairedMachine) -> Machine {
    Machine {
        id: "devbox".to_owned(),
        address: paired.address.clone(),
        token: paired.token.clone(),
    }
}

/// A version-2 string's code is redeemed on the bridge for a token of
/// this device's own, named as the device asked, and that token
/// connects. Describing what it paired leaves the token out.
#[test]
fn a_code_pairs_this_device_with_a_token_of_its_own() {
    let fake = FakeMachine::start();
    let started_with = fake.machine("devbox".to_owned());
    let code = fake.pairing_code("devbox");
    assert!(pairing_needs_client_id(&code));
    let paired =
        block_on(pair(code, DEVICE.to_owned(), "phone".to_owned())).expect("the code pairs");
    assert!(paired.redeemed, "the token came from redemption");
    assert_eq!(paired.name, "devbox");
    assert_eq!(paired.address, started_with.address);
    assert!(paired.token.starts_with("rho_daemon_"), "a bridge's token");
    assert_ne!(paired.token, started_with.token, "a token of its own");
    assert_eq!(
        fake.paired(),
        [FakeDevice {
            name: DEVICE.to_owned(),
            platform: Some(std::env::consts::OS.to_owned()),
        }]
    );
    assert!(!format!("{paired:?}").contains(&paired.token), "{paired:?}");
    connects(&machine_of(&paired));
}

/// A version-1 string carries the bridge's token, which connects as it
/// is: nothing is redeemed. What a paste brings around it doesn't count.
#[test]
fn a_version_1_string_carries_its_token() {
    let fake = FakeMachine::start();
    let paste = format!(" {}\n", fake.pairing("devbox"));
    assert!(!pairing_needs_client_id(&paste));
    let paired = block_on(pair(paste, DEVICE.to_owned(), String::new())).expect("the string pairs");
    assert!(!paired.redeemed, "a reusable paste is not a redemption");
    let started_with = fake.machine("devbox".to_owned());
    assert_eq!(
        (paired.name.as_str(), &paired.address, &paired.token),
        ("devbox", &started_with.address, &started_with.token)
    );
    assert_eq!(fake.paired(), [], "nothing redeemed");
    connects(&machine_of(&paired));
}

/// A machine that gave no name goes by its address's host, as on the
/// desktop.
#[test]
fn a_machine_without_a_name_goes_by_its_host() {
    let fake = FakeMachine::start();
    let paired = block_on(pair(
        fake.pairing(""),
        DEVICE.to_owned(),
        "phone".to_owned(),
    ))
    .expect("the string pairs");
    assert_eq!(paired.name, "127.0.0.1");
}

/// A code pairs once; one used already, or expired, says so, without the
/// code.
#[test]
fn a_code_pairs_once_and_not_once_expired() {
    let fake = FakeMachine::start();
    let paste = fake.pairing_code("devbox");
    block_on(pair(paste.clone(), DEVICE.to_owned(), "phone".to_owned())).expect("the code pairs");
    let used = block_on(pair(paste, DEVICE.to_owned(), "phone".to_owned()));
    assert_eq!(used, Err(PairFailure::Used));

    let paste = fake.pairing_code("devbox");
    fake.expire_codes();
    let expired = block_on(pair(paste.clone(), DEVICE.to_owned(), "phone".to_owned()));
    assert_eq!(expired, Err(PairFailure::Expired));
    assert_eq!(fake.paired().len(), 1, "one device paired");
    let code = code_of(&paste);
    for failure in [used, expired].into_iter().filter_map(Result::err) {
        assert!(
            !format!("{failure} {failure:?}").contains(&code),
            "{failure:?}"
        );
    }
}

/// A bridge before rho 3.12 has no `/pair`.
#[test]
fn a_bridge_before_3_12_is_too_old_to_pair_by_code() {
    let daemon = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::start(daemon.socket(), &format!("rho_daemon_{}", "0a".repeat(32)));
    bridge.as_before_3_12();
    let paste = bridge.pairing_code(&bridge.address().to_string(), "devbox");
    assert_eq!(
        block_on(pair(paste, DEVICE.to_owned(), "phone".to_owned())),
        Err(PairFailure::TooOld)
    );
}

/// `ws://` carries a code where it would carry a token alone, and the
/// code isn't sent elsewhere; a bridge that can't be reached says why,
/// without the code.
#[test]
fn a_code_crosses_the_network_as_a_token_does() {
    let daemon = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::start(daemon.socket(), &format!("rho_daemon_{}", "0a".repeat(32)));
    let lan = bridge.pairing_code("ws://192.168.1.20:8767/ws", "home");
    assert_eq!(
        block_on(pair(lan, DEVICE.to_owned(), "phone".to_owned())),
        Err(PairFailure::Refused {
            refusal: BridgeRefusal::Untrusted {
                host: "192.168.1.20".to_owned(),
                network: None,
            },
        })
    );

    let closed = bridge.pairing_code(&closed_address(), "gone");
    let failed = block_on(pair(closed.clone(), DEVICE.to_owned(), "phone".to_owned()));
    let Err(PairFailure::Failed { message }) = &failed else {
        panic!("an unreachable bridge fails: {failed:?}");
    };
    assert!(!message.contains(&code_of(&closed)), "{message}");
    assert_eq!(bridge.paired(), [], "no device paired");
}

/// What isn't a pairing string says which way it isn't.
#[test]
fn what_isnt_a_pairing_string_says_why() {
    let fake = FakeMachine::start();
    let paste = fake.pairing("devbox");
    let token = fake.machine("devbox".to_owned()).token;
    for (what, text, failure) in [
        ("a word", "hello".to_owned(), PairFailure::NotPairing),
        (
            "cut short",
            paste[..paste.len() - 12].to_owned(),
            PairFailure::Damaged,
        ),
        (
            "a later version",
            paste.replacen("rho_pair_1_", "rho_pair_3_", 1),
            PairFailure::Newer,
        ),
        ("a token alone", token, PairFailure::TokenAlone),
    ] {
        assert_eq!(
            block_on(pair(text, DEVICE.to_owned(), "phone".to_owned())),
            Err(failure),
            "{what}"
        );
    }
}

/// A certificate refusal's words are rho-ui-core's, which the desktop
/// shows.
#[test]
fn certificate_words_are_rho_ui_cores() {
    assert_eq!(certificate_words(&CertificateProblem::Expired), "expired");
    assert_eq!(
        certificate_words(&CertificateProblem::Other("not trusted".to_owned())),
        "was refused: not trusted"
    );
}
