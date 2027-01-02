//! `Daemon` over a machine's WebSocket bridge: `fake_bridge`, a bridge in
//! this process, relays to a fake daemon's socket, as `rho daemon serve
//! --http` relays to its daemon's.

use std::{
    net::SocketAddr,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use rho_ui_core::{
    end_key, end_replaced_key,
    fake_bridge::{self, FakeBridge},
    fake_daemon::{FakeDaemon, HostMethods, MeshMethods, Script},
    redeem, BridgeAddress, BridgePaste, BridgeRefusal, BridgeRoute, BridgeTarget, BridgeToken,
    CertificateProblem, Daemon, DaemonError, DaemonEvent, DaemonTarget, DeviceClientId,
    DevicePushRegisterParams, DevicePushRegisterResponse, KeyThere, PairError, PairingCode,
    PushEnvironment, PushError,
};
#[cfg(feature = "keychain")]
use rho_ui_core::{Keychain, MachineId};
use smol::block_on;

#[expect(dead_code, reason = "this file has no use for `poll_until`")]
mod support;
use support::{within, WAIT};

const TOKEN: &str = "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
#[cfg(feature = "keychain")]
const DEVBOX: &str = "devbox";

/// Only a daemon advertising direct limits gets the opt-in, on both reads.
/// Its monitor remains anonymous even alongside an authorized direct provider.
#[test]
fn a_paired_machine_refreshes_direct_limits_without_exposing_the_local_monitor() {
    use rho_ui_core::{
        fake_daemon::{LimitsReadParams, LimitsScope, LimitsSection, LimitsSectionId},
        LimitsError, LimitsOrigin, LimitsSample, LimitsWindow,
    };
    let fake = FakeDaemon::start(Script::default());
    let mut direct = LimitsSection::new(
        LimitsSectionId::new("antigravity".into()),
        "Antigravity".into(),
    );
    direct.refreshable = true;
    let mut monitor = LimitsSection::new(
        LimitsSectionId::new(format!("cliproxyapi:{}", "a".repeat(64))),
        "CLIProxyAPI".into(),
    );
    fake.answer_limits(vec![direct.clone(), monitor.clone()]);
    let bridge = FakeBridge::set_up(&fake, TOKEN);
    block_on(async {
        let (device, _events) = Daemon::connect(target(bridge.address()))
            .await
            .expect("device");
        let rows = device.provider_limits().await.expect("snapshot");
        assert_eq!(
            rows.iter()
                .map(rho_ui_core::ProviderLimit::label)
                .collect::<Vec<_>>(),
            ["Antigravity", "CLIProxyAPI"]
        );
        let live = rows[0]
            .refresh()
            .await
            .expect("refresh")
            .expect("Antigravity");
        assert!(live.same_source(&rows[0]));
        assert_eq!(
            fake.limits_reads(),
            [
                LimitsReadParams::snapshot(LimitsScope::Stored).with_direct_providers(),
                LimitsReadParams::refresh(LimitsScope::Stored, direct.id.clone())
                    .with_direct_providers()
            ]
        );
        monitor.sample = Some(LimitsSample::new(
            LimitsOrigin::Cached,
            10,
            vec![LimitsWindow::new("Codex 1 / Weekly".into())],
        ));
        fake.answer_limits(vec![direct, monitor]);
        assert_eq!(
            device.provider_limits().await.unwrap_err(),
            LimitsError::Denied
        );
    });
}

/// Without the opt-in even a bridge forwarding a machine socket's full reply
/// must not expose local sources or account detail to a paired client.
#[test]
fn provider_limits_on_a_bridge_are_anonymous_proxy_only() {
    use rho_ui_core::{
        fake_daemon::{LimitsSection, LimitsSectionId},
        LimitsError, LimitsOrigin, LimitsProxyProvider, LimitsProxyWindow, LimitsSample,
        LimitsWindow,
    };
    let fake = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::set_up(&fake, TOKEN);
    block_on(async {
        let (device, _events) = Daemon::connect(target(bridge.address()))
            .await
            .expect("device");
        assert_eq!(
            device.provider_limits().await.unwrap_err(),
            LimitsError::Denied
        );
        // Drop the stamp to simulate a server sending unfiltered answers.
        bridge.as_before_3_12();
        let (relay, _relay_events) = Daemon::connect(target(bridge.address()))
            .await
            .expect("relay");
        let mut proxy = LimitsSection::new(
            LimitsSectionId::new(format!("cliproxyapi:{}", "a".repeat(64))),
            "CLIProxyAPI (daemon)".into(),
        );
        proxy.refreshable = true;
        let mut local = proxy.clone();
        local.id = LimitsSectionId::new("claude-code".into());
        fake.answer_limits(vec![local, proxy.clone()]);
        assert_eq!(
            relay.provider_limits().await.unwrap_err(),
            LimitsError::Denied
        );
        fake.answer_limits(vec![proxy.clone()]);
        let row = relay
            .provider_limits()
            .await
            .expect("anonymous monitor")
            .remove(0);
        assert_eq!(row.label(), "CLIProxyAPI");
        proxy.label = "CLIProxyAPI".into();
        for (label, note, allowed) in [
            ("Account 1 / Window 1", None, true),
            ("Monitor", Some("quota: 1024 B > 512 B"), true),
            ("Monitor", Some("quota: +001 B > 02 B"), false),
            ("Codex 1 / Weekly", None, false),
            ("Account 1", Some("private diagnostic"), false),
        ] {
            let mut window = LimitsWindow::new(label.into());
            window.note = note.map(str::to_owned);
            proxy.sample = Some(LimitsSample::new(LimitsOrigin::Live, 10, vec![window]));
            fake.answer_limits(vec![proxy.clone()]);
            let answer = row.refresh().await;
            if allowed {
                let refreshed = answer.expect("anonymous").expect("monitor");
                assert_eq!(refreshed.label(), "CLIProxyAPI");
                assert!(refreshed.sample().is_some());
            } else {
                assert_eq!(answer.unwrap_err(), LimitsError::Denied);
            }
        }
        let mut named = LimitsWindow::new("Account 1 / Window 1".into());
        named.proxy = Some(LimitsProxyWindow::new(
            LimitsProxyProvider::Codex,
            std::num::NonZeroUsize::MIN,
        ));
        proxy.sample = Some(LimitsSample::new(LimitsOrigin::Cached, 10, vec![named]));
        fake.answer_limits(vec![proxy]);
        assert_eq!(row.refresh().await.unwrap_err(), LimitsError::Denied);
        assert!(relay
            .cliproxyapi_limits()
            .await
            .expect("no quota")
            .is_none());
        fake.answer_limits(vec![]);
        assert!(row.refresh().await.expect("access lost").is_none());
    });
}

/// A session opens with its machine's setting for projects' hooks, unless the
/// login environment there sets the variable, to either value. A prompt to
/// one already open claims nothing, so it runs whatever trust that has.
#[test]
fn a_login_environment_decides_hook_trust_over_the_setting() {
    use rho_ui_core::HookTrust::{self, Trusted, Untrusted};
    let cases: [(Option<&str>, HookTrust, HookTrust); 5] = [
        (None, Untrusted, Untrusted),
        (None, Trusted, Trusted),
        (Some(""), Trusted, Trusted),
        (Some("1"), Untrusted, Trusted),
        (Some("0"), Trusted, Untrusted),
    ];
    let open = async |daemon: &Daemon| {
        daemon
            .new_session(
                std::path::Path::new("/w/a"),
                &[],
                rho_ui_core::Checkout::Local,
                rho_ui_core::OpenWith::on(rho_ui_core::Runtime::Rho),
            )
            .await
            .expect("the fake opens a session")
    };
    for (variable, setting, trust) in cases {
        let fake = FakeDaemon::start(Script::default());
        let bridge = FakeBridge::start(fake.socket(), TOKEN);
        block_on(async {
            let connect = async || Daemon::connect(target(bridge.address())).await;
            fake.trust_hooks(match trust {
                Trusted => Untrusted,
                Untrusted => Trusted,
            });
            let (elsewhere, _events) = connect().await.expect("the bridge relays");
            let other = open(&elsewhere).await;

            fake.trust_hooks(setting);
            let variable = variable.map(|it| ("RHO_TRUST_PROJECT_HOOKS".to_owned(), it.to_owned()));
            fake.set_login_environment(variable.into_iter().collect());
            let (daemon, _events) = connect().await.expect("the bridge relays");
            let opened = open(&daemon).await;
            assert_eq!(fake.session_hook_trust(opened.id().as_str()), Some(trust));
            assert_ne!(fake.session_hook_trust(other.id().as_str()), Some(trust));
            daemon
                .prompt(
                    other.id(),
                    &"hello".into(),
                    &rho_ui_core::PromptKey::generate(),
                )
                .await
                .expect("a session of the other trust takes prompts");
        });
    }
}

/// The id every redeem here sends, as a client makes once.
fn client() -> DeviceClientId {
    DeviceClientId::new("rho-ui-test").expect("a client id")
}

/// The bridge at `address`, handed `token`, as the iOS app hands in the one
/// its own Keychain keeps.
fn given(address: BridgeAddress, token: &str) -> BridgeTarget {
    BridgeTarget::with_token(address, token.parse().expect("a bridge's token"))
}

fn target(address: BridgeAddress) -> DaemonTarget {
    DaemonTarget::Bridge(given(address, TOKEN))
}

/// A keychain that keeps `token` for the machine.
#[cfg(feature = "keychain")]
fn keychain_with(token: &str) -> Keychain {
    let keychain = Keychain::memory();
    keychain
        .set(&format!("bridge-token/{DEVBOX}"), token)
        .expect("a memory keychain");
    keychain
}

/// The token goes to the bridge, handed in or read from the keychain, and
/// the daemon behind it answers, in binary frames of zstd once asked for
/// it (unless `RHO_PROTOCOL_COMPRESSION` is `off`, which takes the offer
/// back). Each refusal names the field the user fixes: a token the bridge
/// doesn't know (401) or none in the keychain, and a host name it wasn't
/// told to allow (403). `ws://` never carries the token to a public
/// address: refused before any connection. (A private network's trust is
/// `bridge.rs`'s unit tests', which don't depend on this machine's
/// networks.)
#[test]
fn the_token_reaches_the_daemon_and_each_refusal_names_its_field() {
    let fake = FakeDaemon::start(Script {
        host: HostMethods::Missing,
        ..Script::default()
    });
    let bridge = FakeBridge::start(fake.socket(), TOKEN);
    block_on(async {
        let (daemon, _events) = within(
            WAIT,
            "the hello",
            Box::pin(Daemon::connect(target(bridge.address()))),
        )
        .await
        .expect("the fake daemon answers through the bridge");
        let sessions = within(WAIT, "a session list", daemon.list_sessions())
            .await
            .expect("a session list")
            .sessions;
        assert!(!sessions.is_empty(), "the fake daemon's saved sessions");
        let offered = !rho_protocol::ClientHello::frontend(rho_protocol::ClientInfo {
            name: "test".into(),
            version: "0".into(),
        })
        .compressed()
        .compression
        .is_empty();
        assert_eq!(bridge.binary_frames() > 0, offered, "zstd when offered");
        assert!(
            !daemon.info().serves_host(),
            "a daemon without host calls has its sessions alone"
        );

        let refused = |target: BridgeTarget| async move {
            match Daemon::connect(DaemonTarget::Bridge(target)).await {
                Err(DaemonError::Bridge(refusal)) => refusal,
                other => panic!("a refusal, not {:?}", other.map(|(daemon, _)| daemon)),
            }
        };
        let revoked = TOKEN.replace("0a", "0b");
        assert_eq!(
            refused(given(bridge.address(), &revoked)).await,
            BridgeRefusal::Token
        );
        assert_eq!(
            refused(given(bridge.address_by_name(), TOKEN)).await,
            BridgeRefusal::Host {
                name: "localhost".to_owned()
            }
        );
        let public = BridgeAddress::parse("ws://8.8.8.8:9").expect("an address");
        assert_eq!(
            refused(given(public, TOKEN)).await,
            BridgeRefusal::Cleartext {
                host: "8.8.8.8".to_owned()
            }
        );

        #[cfg(feature = "keychain")]
        {
            let kept = |keychain: Keychain| {
                BridgeTarget::new(bridge.address(), &MachineId::remote(DEVBOX), keychain)
            };
            within(
                WAIT,
                "the hello with the keychain's token",
                Box::pin(Daemon::connect(DaemonTarget::Bridge(kept(keychain_with(
                    TOKEN,
                ))))),
            )
            .await
            .expect("the keychain's token reaches the daemon");
            assert_eq!(
                refused(kept(keychain_with(&revoked))).await,
                BridgeRefusal::Token
            );
            assert_eq!(
                refused(kept(Keychain::memory())).await,
                BridgeRefusal::NoToken
            );
        }
    });
}

/// Only a key that a code gave this client is ended, and of those only the
/// one asked for: another app's, one pasted whole and this client's others
/// go on. One the bridge takes no more is gone.
#[test]
fn only_the_clients_own_key_is_ended() {
    let fake = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    let bridge = FakeBridge::set_up(&fake, TOKEN);
    let at = bridge.address();
    let pair = |name: &str, client| {
        let pairing = bridge.pairing_code(at.as_str(), "devbox");
        let Ok(BridgePaste::Code { address, code, .. }) = BridgePaste::read(&pairing) else {
            panic!("a code's pairing string, not {pairing}");
        };
        redeem(address.into(), code, name.to_owned(), client)
    };
    let end = |key, daemon| {
        let ending = end_key(at.clone().into(), key, client(), daemon);
        within(WAIT, "the end of a key", ending)
    };
    block_on(async {
        let other = DeviceClientId::new("another-app").expect("a client id");
        let theirs = pair("a", other).await.expect("the code redeems");
        let mine = pair("b", client()).await.expect("the code redeems");
        pair("c", client()).await.expect("the code redeems");
        let everyone = ["a", "b", "c", fake_bridge::DEVICE];

        let whole = TOKEN.parse().expect("a token");
        for not_mine in [theirs, whole] {
            assert_eq!(end(not_mine, None).await, KeyThere::Stays);
        }
        let elsewhere = FakeDaemon::start(Script {
            mesh: MeshMethods::Served,
            ..Script::default()
        });
        let elsewhere = Some(elsewhere.daemon_id());
        assert_eq!(end(mine.clone(), elsewhere).await, KeyThere::Stays);
        assert_eq!(bridge.devices(), everyone);

        let here = Some(fake.daemon_id());
        assert_eq!(end(mine.clone(), here).await, KeyThere::Gone);
        assert_eq!(bridge.devices(), ["a", "c", fake_bridge::DEVICE]);
        assert_eq!(end(mine, None).await, KeyThere::Gone, "gone already");
    });
}

/// The key that a new one replaced goes only to the daemon that has it: not
/// where the new one opens another, or none.
#[test]
fn a_replaced_key_goes_only_to_its_own_daemon() {
    let daemon = || {
        FakeDaemon::start(Script {
            mesh: MeshMethods::Served,
            ..Script::default()
        })
    };
    let (fake, elsewhere) = (daemon(), daemon());
    let known = fake.daemon_id();
    let there = FakeBridge::set_up(&elsewhere, TOKEN);
    let old: BridgeToken = TOKEN.replace("0a", "0b").parse().expect("a token");
    for new in [TOKEN.to_owned(), TOKEN.replace("0a", "0c")] {
        let before = there.connections();
        let new = new.parse().expect("a token");
        let route = there.address().into();
        let ending = end_replaced_key(route, old.clone(), new, client(), known.clone());
        let ended = block_on(within(WAIT, "the end of a key", ending));
        assert_eq!(ended, KeyThere::Stays);
        assert_eq!(there.connections(), before + 1, "the new key's alone");
    }
}

/// Another app replaced the token, so the one this process read is refused:
/// it connects with the one the keychain has now.
#[cfg(feature = "keychain")]
#[test]
fn a_token_that_another_app_replaced_is_read_again() {
    let fake = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::start(fake.socket(), TOKEN);
    let (id, one) = (MachineId::remote(DEVBOX), Keychain::memory());
    let account = id.token_account(&bridge.address());
    let keep = |keychain: &Keychain, token: &str| {
        let kept = keychain.keep_token(&account, token);
        kept.expect("a memory keychain");
    };
    keep(&one, &TOKEN.replace("0a", "0b"));
    keep(&one.in_another_process(), TOKEN);
    let target = DaemonTarget::Bridge(BridgeTarget::new(bridge.address(), &id, one));
    let connecting = Box::pin(Daemon::connect(target));
    let connected = block_on(within(WAIT, "the hello", connecting));
    connected.expect("the token kept now opens it");
}

/// A pairing's code, redeemed on the bridge, gets the new device a token
/// that reaches the daemon, where the device is "this device" and
/// connected, and the device that paired it is connected but not this one.
/// A revoke unpairs a device, says so only the first time, and its token
/// no longer reaches the daemon.
#[test]
fn a_paired_device_is_this_device_until_revoked() {
    let fake = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::set_up(&fake, TOKEN);
    let now = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("the clock is past 1970")
            .as_secs()
    };
    let connect = |token: BridgeToken| {
        let target = DaemonTarget::Bridge(BridgeTarget::with_token(bridge.address(), token));
        Box::pin(Daemon::connect(target))
    };
    block_on(async {
        let (daemon, _events) = within(WAIT, "the hello", connect(TOKEN.parse().expect("a token")))
            .await
            .expect("the fake daemon answers through the bridge");
        let before = now();
        let pairing = within(WAIT, "a pairing", daemon.pair_device())
            .await
            .expect("a pairing");
        let ttl = rho_protocol::PAIRING_CODE_TTL_SECS;
        assert!(
            (before + ttl..=now() + ttl).contains(&pairing.expires_at),
            "expires {ttl} s after it was minted, not at {}",
            pairing.expires_at
        );
        let Ok(BridgePaste::Code { address, code, .. }) = BridgePaste::read(&pairing.pairing)
        else {
            panic!("a code's pairing string, not {pairing:?}");
        };
        let token = within(
            WAIT,
            "the redeem",
            redeem(address.into(), code, "Matt's phone".to_owned(), client()),
        )
        .await
        .expect("the code redeems");
        let (phone, _events) = within(WAIT, "the phone's hello", connect(token.clone()))
            .await
            .expect("the phone's token reaches the daemon");
        let listed = within(WAIT, "a device list", phone.devices())
            .await
            .expect("a device list")
            .into_iter()
            .map(|paired| {
                (
                    paired.device.name,
                    paired.this_device,
                    paired.device.connected,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            listed,
            [
                ("Matts-phone".to_owned(), true, true),
                (fake_bridge::DEVICE.to_owned(), false, true),
            ]
        );

        let revoke = |by: &'static str, daemon| async move {
            within(
                WAIT,
                "a revoke",
                Daemon::revoke_device(daemon, "Matts-phone"),
            )
            .await
            .unwrap_or_else(|error| panic!("{by} revokes: {error}"))
        };
        assert!(revoke("the phone", &phone).await, "the phone was paired");
        assert!(!revoke("the desktop", &daemon).await, "and is no longer");
        assert_eq!(
            within(WAIT, "the revoked hello", connect(token))
                .await
                .err(),
            Some(DaemonError::Bridge(BridgeRefusal::Token))
        );
    });
}

/// A device registers for push on its own token, as the hello offers it.
/// A push token reaches one device, so registering one another device
/// holds moves it from that one, as the device list shows; unregistering
/// says whether the device was registered. A key rho refuses, padded, is
/// refused as invalid, and a device revoked while connected is no device
/// to register.
#[test]
fn a_device_registers_for_push_on_its_own_token() {
    const KEY: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA";
    async fn register(daemon: &Daemon, key: &str) -> Result<DevicePushRegisterResponse, PushError> {
        let registration =
            DevicePushRegisterParams::new("0a1b2c3d", PushEnvironment::Production, key);
        within(WAIT, "a registration", daemon.register_push(&registration)).await
    }
    async fn unregister(daemon: &Daemon) -> Result<bool, PushError> {
        within(WAIT, "an unregistration", daemon.unregister_push()).await
    }
    let fake = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::set_up(&fake, TOKEN);
    let at = bridge.address().to_string();
    let connect = |token: BridgeToken| {
        let target = DaemonTarget::Bridge(BridgeTarget::with_token(bridge.address(), token));
        Box::pin(Daemon::connect(target))
    };
    block_on(async {
        let phone_token = within(
            WAIT,
            "the redeem",
            redeem(
                bridge.address().into(),
                code_of(&bridge.pairing_code(&at, "devbox")),
                "phone".to_owned(),
                client(),
            ),
        )
        .await
        .expect("the code redeems");
        let (desktop, _events) =
            within(WAIT, "the hello", connect(TOKEN.parse().expect("a token")))
                .await
                .expect("the desktop's token reaches the daemon");
        let (phone, _events) = within(WAIT, "the phone's hello", connect(phone_token))
            .await
            .expect("the phone's token reaches the daemon");
        assert!(phone.info().sends_push(), "push is set up");

        assert_eq!(
            register(&desktop, KEY).await,
            Ok(DevicePushRegisterResponse::registered(fake_bridge::DEVICE))
        );
        assert_eq!(
            register(&phone, KEY).await,
            Ok(DevicePushRegisterResponse::registered("phone")
                .with_moved_from(Some(fake_bridge::DEVICE.to_owned())))
        );
        let pushes = within(WAIT, "a device list", phone.devices())
            .await
            .expect("a device list")
            .into_iter()
            .map(|paired| (paired.device.name, paired.device.push))
            .collect::<Vec<_>>();
        assert_eq!(
            pushes,
            [
                ("phone".to_owned(), Some(PushEnvironment::Production)),
                (fake_bridge::DEVICE.to_owned(), None),
            ]
        );
        assert_eq!(unregister(&desktop).await, Ok(false), "the token moved");
        assert_eq!(unregister(&phone).await, Ok(true));
        assert_eq!(unregister(&phone).await, Ok(false), "and is gone");
        assert!(
            matches!(
                register(&phone, &format!("{KEY}=")).await,
                Err(PushError::Invalid(message)) if !message.is_empty()
            ),
            "a padded key is refused"
        );
        within(WAIT, "a revoke", desktop.revoke_device("phone"))
            .await
            .expect("the desktop revokes the phone");
        assert_eq!(
            register(&phone, KEY).await,
            Err(PushError::NotABridgeDevice)
        );
    });
}

/// The one-time code of `pairing`, a version-2 pairing string.
fn code_of(pairing: &str) -> PairingCode {
    match BridgePaste::read(pairing) {
        Ok(BridgePaste::Code { code, .. }) => code,
        other => panic!("a code's pairing string, not {other:?}"),
    }
}

/// A one-time code redeems once (rho 3.12), for a token of the device's
/// own that reaches the daemon, sent with the name and platform the device
/// gives. Each refusal says why: a code used already or never issued (403,
/// alike), one expired (410), and a bridge before 3.12, which has no
/// `/pair` (404). A host name the bridge refuses is said as a connection's
/// is, and leaves the code good.
#[test]
fn a_code_redeems_once_for_a_token_of_the_devices_own() {
    let fake = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::start(fake.socket(), TOKEN);
    let at = bridge.address().to_string();
    let redeemed = |route: BridgeAddress, pairing: &str| {
        block_on(within(
            WAIT,
            "the redeem",
            redeem(
                route.into(),
                code_of(pairing),
                "laptop".to_owned(),
                client(),
            ),
        ))
    };
    let pairing = bridge.pairing_code(&at, "devbox");
    assert_eq!(
        redeemed(bridge.address_by_name(), &pairing),
        Err(PairError::Refused(BridgeRefusal::Host {
            name: "localhost".to_owned()
        }))
    );
    let token = redeemed(bridge.address(), &pairing).expect("the code redeems");
    assert_ne!(token.secret(), TOKEN, "a token of the device's own");
    assert_eq!(
        bridge.paired(),
        vec![("laptop".to_owned(), Some(std::env::consts::OS.to_owned()))]
    );
    block_on(async {
        let target = DaemonTarget::Bridge(BridgeTarget::with_token(bridge.address(), token));
        let (daemon, _events) = within(WAIT, "the hello", Box::pin(Daemon::connect(target)))
            .await
            .expect("the device's token reaches the daemon");
        within(WAIT, "a session list", daemon.list_sessions())
            .await
            .expect("a session list");
    });

    let never_issued = format!("rho_code_{}", "f".repeat(32));
    let foreign = rho_protocol::CodePairing::new(
        at.parse().expect("a bridge's address"),
        never_issued.parse().expect("a pairing code"),
        "devbox",
    )
    .to_string();
    let expired = bridge.pairing_code(&at, "devbox");
    bridge.expire_codes();
    for (what, pairing, refused) in [
        ("used", &pairing, PairError::Unknown),
        ("never issued", &foreign, PairError::Unknown),
        ("expired", &expired, PairError::Expired),
    ] {
        assert_eq!(redeemed(bridge.address(), pairing), Err(refused), "{what}");
    }
    bridge.as_before_3_12();
    let fresh = bridge.pairing_code(&at, "devbox");
    assert_eq!(redeemed(bridge.address(), &fresh), Err(PairError::TooOld));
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
                WAIT,
                "the hello",
                Box::pin(Daemon::connect(target(bridge.address()))),
            )
            .await
            .expect("the fake daemon answers through the bridge");
            assert_eq!(daemon.info().home(), Some(home.path()));
            let host = daemon.host().expect("a daemon that serves host calls");
            let info = within(WAIT, "the machine", host.info())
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
    let target = DaemonTarget::Bridge(
        given(bridge.address(), TOKEN).with_heartbeat_clock(bridge.heartbeat_clock()),
    );
    block_on(async {
        let (daemon, mut events) = Daemon::connect(target.clone())
            .await
            .expect("the fake daemon answers through the bridge");

        bridge.stall();
        let stalled = within(WAIT, "a stall", events.recv()).await;
        assert!(
            matches!(stalled, Some(DaemonEvent::Stalled { .. })),
            "{stalled:?}"
        );
        bridge.resume();
        let flowing = within(WAIT, "the WebSocket back", events.recv()).await;
        assert!(matches!(flowing, Some(DaemonEvent::Flowing)), "{flowing:?}");

        bridge.stall();
        let stuck = smol::spawn({
            let daemon = daemon.clone();
            async move { daemon.list_sessions().await }
        });
        let stalled = within(WAIT, "a stall", events.recv()).await;
        assert!(
            matches!(stalled, Some(DaemonEvent::Stalled { .. })),
            "{stalled:?}"
        );
        let (fresh, _fresh_events) = within(
            WAIT,
            "a fresh WebSocket",
            Box::pin(Daemon::connect_running(target)),
        )
        .await
        .expect("a fresh WebSocket reaches the daemon");
        within(WAIT, "a session list", fresh.list_sessions())
            .await
            .expect("the fresh WebSocket carries requests");

        daemon.close();
        let stuck = within(WAIT, "the stuck request", stuck).await;
        assert_eq!(stuck.err(), Some(DaemonError::Closed));
    });
}

/// `wss://` reaches a bridge whose certificate a CA it trusts signed, as
/// the OS checks it (Security.framework on macOS and iOS), and the daemon
/// behind it answers; without that trust, the same bridge is refused for
/// its certificate, which the user must fix, not as a network that failed.
#[test]
fn wss_reaches_a_bridge_whose_certificate_it_trusts() {
    let fake = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::start(fake.socket(), TOKEN);
    let front = TlsFront::start(&bridge);
    let secure = |roots: Option<Vec<u8>>| {
        let route = BridgeRoute::new(front.address());
        let route = match roots {
            Some(ca) => route.trusting_root(ca),
            None => route,
        };
        DaemonTarget::Bridge(BridgeTarget::with_token(
            route,
            TOKEN.parse().expect("a bridge's token"),
        ))
    };
    block_on(async {
        let (daemon, _events) = within(
            WAIT,
            "the hello over TLS",
            Box::pin(Daemon::connect(secure(Some(front.ca.clone())))),
        )
        .await
        .expect("the fake daemon answers through TLS");
        within(WAIT, "a session list", daemon.list_sessions())
            .await
            .expect("a session list over TLS");

        match within(WAIT, "a refusal", Box::pin(Daemon::connect(secure(None)))).await {
            Err(DaemonError::Bridge(BridgeRefusal::Certificate { host, problem })) => {
                assert_eq!(host, "127.0.0.1");
                // webpki names a CA it doesn't know; macOS and Windows may
                // word it their own way.
                let named = problem == CertificateProblem::UnknownIssuer;
                assert!(
                    named
                        || (cfg!(not(target_os = "linux"))
                            && matches!(problem, CertificateProblem::Other(_))),
                    "{problem:?}"
                );
            }
            other => panic!(
                "the system doesn't trust the test CA, not {:?}",
                other.map(|(daemon, _)| daemon)
            ),
        }
    });
}

/// TLS in front of a fake bridge, on 127.0.0.1, with a certificate for
/// that address that a CA of its own signed.
struct TlsFront {
    addr: SocketAddr,
    /// The CA's certificate, DER.
    ca: Vec<u8>,
    _runtime: tokio::runtime::Runtime,
}

impl TlsFront {
    fn start(bridge: &FakeBridge) -> Self {
        use rcgen::{
            BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer,
            KeyPair, KeyUsagePurpose,
        };
        // Apple's verifier takes a server certificate valid for 825 days at
        // most, so these say a short while around now.
        let now = time::OffsetDateTime::now_utc();
        let valid = |params: &mut CertificateParams| {
            params.not_before = now - time::Duration::days(1);
            params.not_after = now + time::Duration::days(30);
        };
        let ca_key = KeyPair::generate().expect("a CA key");
        let mut ca = CertificateParams::new(Vec::new()).expect("CA parameters");
        // A name of its own: rcgen names every certificate alike, and a
        // server certificate whose issuer is its own subject is self-signed
        // to Windows, which then checks its signature with its own key.
        ca.distinguished_name
            .push(DnType::CommonName, "rho-ui test CA");
        ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        valid(&mut ca);
        let ca_cert = ca.self_signed(&ca_key).expect("a CA certificate");
        let issuer = Issuer::new(ca, ca_key);
        let key = KeyPair::generate().expect("a server key");
        let mut server =
            CertificateParams::new(vec!["127.0.0.1".to_owned()]).expect("server parameters");
        server.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        valid(&mut server);
        let cert = server
            .signed_by(&key, &issuer)
            .expect("a server certificate");

        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into()),
            )
            .expect("a server certificate and its key");
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime for TLS");
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .expect("TLS listens on 127.0.0.1");
        let addr = listener.local_addr().expect("a listener has an address");
        let behind = bridge.address();
        let behind = format!("127.0.0.1:{}", behind.port());
        runtime.spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let (acceptor, behind) = (acceptor.clone(), behind.clone());
                tokio::spawn(async move {
                    let Ok(mut tls) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let Ok(mut bridge) = tokio::net::TcpStream::connect(behind).await else {
                        return;
                    };
                    let _ = tokio::io::copy_bidirectional(&mut tls, &mut bridge).await;
                });
            }
        });
        Self {
            addr,
            ca: ca_cert.der().to_vec(),
            _runtime: runtime,
        }
    }

    fn address(&self) -> BridgeAddress {
        BridgeAddress::parse(&format!("wss://{}/ws", self.addr)).expect("a bridge address")
    }
}
