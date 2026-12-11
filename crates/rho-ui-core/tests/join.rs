//! A client paired with one machine adds the machines it is linked with
//! through it (`join.rs`): fake daemons linked with one another, each
//! behind a fake bridge of its own, as rho 3.19's daemons are behind
//! theirs. Each vouched code is redeemed at its own machine's bridge.

use rho_ui_core::{
    add_through,
    fake_bridge::FakeBridge,
    fake_daemon::{FakeDaemon, MeshMethods, Script},
    redeem, Added, BridgePaste, BridgeTarget, BridgeToken, Daemon, DaemonTarget, DeviceClientId,
    Join, LinkState, MachineLink, NotAdded, VouchSetting,
};
use smol::block_on;

#[expect(dead_code, reason = "this file has no use for `poll_until`")]
mod support;
use support::{within, WAIT};

const TOKEN: &str = "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";

/// A fake machine named `name`, behind a bridge set up for it.
struct Machine {
    fake: FakeDaemon,
    bridge: FakeBridge,
}

fn machine(name: &str, mesh: MeshMethods) -> Machine {
    let fake = FakeDaemon::start(Script {
        mesh,
        ..Script::default()
    });
    fake.name_machine(name);
    let bridge = FakeBridge::set_up(&fake, TOKEN);
    Machine { fake, bridge }
}

fn client() -> DeviceClientId {
    DeviceClientId::new("laptop-client").expect("a client id")
}

/// The client's connection to `machine` with `token`.
async fn connect(machine: &Machine, token: BridgeToken) -> Daemon {
    let target = DaemonTarget::Bridge(BridgeTarget::with_token(machine.bridge.address(), token));
    let (daemon, _events) = within(WAIT, "the hello", Box::pin(Daemon::connect(target)))
        .await
        .expect("the token reaches the daemon");
    daemon
}

/// Pairs the client with `machine` by a one-time code, as a person does,
/// and connects to it.
async fn pair(machine: &Machine) -> Daemon {
    let at = machine.bridge.address().to_string();
    let pairing = machine
        .bridge
        .pairing_code(&at, &machine.fake.machine_name());
    let Ok(BridgePaste::Code { address, code, .. }) = BridgePaste::read(&pairing) else {
        panic!("a code's pairing string");
    };
    let token = within(
        WAIT,
        "the redeem",
        redeem(address.into(), code, "laptop".to_owned(), client()),
    )
    .await
    .expect("the code redeems");
    Box::pin(connect(machine, token)).await
}

async fn links(via: &Daemon) -> Vec<MachineLink> {
    within(WAIT, "the links", via.links())
        .await
        .expect("the links")
}

/// Tries each machine `join` says is due, through `via`, and says how
/// each went: by name, what came of it.
async fn run(via: &Daemon, join: &mut Join) -> Vec<(String, Result<Added, NotAdded>)> {
    let mut outcomes = Vec::new();
    for link in join.due(&links(via).await, &[]) {
        let added = within(
            WAIT,
            "an add",
            Box::pin(add_through(via, &link, &client(), "laptop", &[])),
        )
        .await;
        join.finish(
            &link.machine,
            added.as_ref().map(drop).map_err(Clone::clone),
        );
        outcomes.push((link.name, added));
    }
    outcomes
}

/// How each outcome reads: the machine added, by name, or why not.
fn read(outcomes: &[(String, Result<Added, NotAdded>)]) -> Vec<(String, String)> {
    outcomes
        .iter()
        .map(|(name, added)| {
            let said = match added {
                Ok(added) => format!("added {}", added.machine.name),
                Err(why) => format!("{why:?}"),
            };
            (name.clone(), said)
        })
        .collect()
}

/// Paired with workstation, the client gets a token of mac's own from
/// mac's bridge, as workstation vouched for it there; lab-gpu-1, asleep,
/// is added once workstation's links show it online; vps, on a Rho before
/// vouching, needs an update; nas, whose setting is off, is paired
/// directly. Nothing is asked of a machine twice while it waits.
#[test]
fn a_client_paired_with_one_machine_adds_the_others_through_it() {
    let workstation = machine("workstation", MeshMethods::JoinOnce);
    let mac = machine("mac", MeshMethods::JoinOnce);
    let lab = machine("lab-gpu-1", MeshMethods::JoinOnce);
    let vps = machine("vps", MeshMethods::Served);
    let nas = machine("nas", MeshMethods::JoinOnce);
    for other in [&mac, &lab, &vps, &nas] {
        workstation.fake.link_with(&other.fake);
    }
    let asleep = LinkState::Asleep {
        since: 1,
        reason: rho_ui_core::AwayReason::Sleep,
    };
    workstation.fake.set_link(&lab.fake, &asleep, None);
    nas.fake.set_vouch_setting(VouchSetting::Refuse);
    block_on(async {
        let via = Box::pin(pair(&workstation)).await;
        let mut join = Join::new(&links(&via).await, &[]);
        let first = Box::pin(run(&via, &mut join)).await;
        assert_eq!(
            read(&first),
            [
                ("lab-gpu-1".to_owned(), "Asleep".to_owned()),
                ("mac".to_owned(), "added mac".to_owned()),
                ("nas".to_owned(), "PairDirectly".to_owned()),
                ("vps".to_owned(), "NeedsUpdate".to_owned()),
            ]
        );
        let Some((_, Ok(added))) = first.iter().find(|(name, _)| name == "mac") else {
            panic!("mac was added");
        };
        assert_eq!(added.address, mac.bridge.address());
        let on_mac = Box::pin(connect(&mac, added.token.clone())).await;
        let mine = within(WAIT, "mac's devices", on_mac.devices())
            .await
            .expect("mac's devices")
            .into_iter()
            .find(|paired| paired.this_device)
            .expect("mac lists this device");
        assert_eq!(mine.device.client_id, Some(client()));
        assert_eq!(mine.device.vouched_by, Some(workstation.fake.daemon_id()));
        assert!(
            Box::pin(run(&via, &mut join)).await.is_empty(),
            "each waits"
        );

        let online = LinkState::Online {
            since: 2,
            rtt_ms: None,
        };
        workstation.fake.set_link(&lab.fake, &online, None);
        assert_eq!(
            read(&Box::pin(run(&via, &mut join)).await),
            [("lab-gpu-1".to_owned(), "added lab-gpu-1".to_owned())]
        );
        assert_eq!(join.added(), 2);
        assert_eq!(
            join.waiting()
                .into_iter()
                .map(|machine| machine.name)
                .collect::<Vec<_>>(),
            ["vps"]
        );
    });
}

/// A vouched code that expires before it is redeemed is asked for again,
/// once; a second that expires too is said.
#[test]
fn an_expired_code_is_asked_for_again_once() {
    let workstation = machine("workstation", MeshMethods::JoinOnce);
    let mac = machine("mac", MeshMethods::JoinOnce);
    workstation.fake.link_with(&mac.fake);
    block_on(async {
        let via = Box::pin(pair(&workstation)).await;
        mac.bridge.expire_next_codes(1);
        let mut join = Join::new(&links(&via).await, &[]);
        assert_eq!(
            read(&Box::pin(run(&via, &mut join)).await),
            [("mac".to_owned(), "added mac".to_owned())]
        );
        mac.bridge.expire_next_codes(2);
        let mut again = Join::new(&links(&via).await, &[]);
        assert_eq!(
            read(&Box::pin(run(&via, &mut again)).await),
            [("mac".to_owned(), "Expired".to_owned())]
        );
    });
}
