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
/// vouching, needs an update; nas, whose setting is off, waits
/// for acceptance. Nothing is asked of a machine twice while it waits.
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
                ("nas".to_owned(), "VouchBlocked".to_owned()),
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

#[test]
fn a_policy_refusal_requires_a_change_in_reported_acceptance() {
    let workstation = machine("workstation", MeshMethods::JoinOnce);
    let nas = machine("nas", MeshMethods::JoinOnce);
    workstation.fake.link_with(&nas.fake);
    block_on(async {
        let via = Box::pin(pair(&workstation)).await;
        let stale = links(&via).await;
        let mut join = Join::new(&stale, &[]);
        let link = join.due(&stale, &[]).pop().expect("nas is due");
        nas.fake.set_vouch_setting(VouchSetting::Refuse);
        let result = Box::pin(add_through(&via, &link, &client(), "laptop", &[])).await;
        join.finish(&link.machine, result.map(drop));
        assert!(join.due(&stale, &[]).is_empty(), "ignore stale acceptance");
        assert!(
            Box::pin(run(&via, &mut join)).await.is_empty(),
            "still blocked"
        );
        nas.fake.set_vouch_setting(VouchSetting::Accept);
        assert_eq!(
            read(&Box::pin(run(&via, &mut join)).await),
            [("nas".to_owned(), "added nas".to_owned())]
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

fn asleep() -> LinkState {
    LinkState::Asleep {
        since: 1,
        reason: rho_ui_core::AwayReason::Sleep,
    }
}

fn online() -> LinkState {
    LinkState::Online {
        since: 2,
        rtt_ms: None,
    }
}

/// The names of the machines `daemon` is linked with.
async fn linked(daemon: &Daemon) -> Vec<String> {
    links(daemon)
        .await
        .into_iter()
        .map(|link| link.name)
        .collect()
}

/// Revoked everywhere from workstation, the client loses mac at once;
/// lab-gpu-1, asleep, owes the revoke until it wakes; nas, unlinked before
/// it took it, says so until a person dismisses it.
#[test]
fn revoking_a_client_everywhere_waits_for_each_machine_it_cant_tell_yet() {
    let workstation = machine("workstation", MeshMethods::JoinOnce);
    let mac = machine("mac", MeshMethods::JoinOnce);
    let lab = machine("lab-gpu-1", MeshMethods::JoinOnce);
    let nas = machine("nas", MeshMethods::JoinOnce);
    for other in [&mac, &lab, &nas] {
        workstation.fake.link_with(&other.fake);
    }
    block_on(async {
        let via = Box::pin(pair(&workstation)).await;
        for other in [&mac, &lab, &nas] {
            drop(Box::pin(pair(other)).await);
        }
        workstation.fake.set_link(&lab.fake, &asleep(), None);
        workstation.fake.set_link(&nas.fake, &asleep(), None);
        let sent = within(WAIT, "the revoke", via.revoke_everywhere(&client()))
            .await
            .expect("the revoke");
        assert_eq!(sent.revoked, ["laptop"]);
        let owed: Vec<&str> = sent
            .owed
            .iter()
            .map(|machine| machine.name.as_str())
            .collect();
        assert_eq!(owed, ["mac", "lab-gpu-1", "nas"]);
        assert_eq!(mac.fake.devices_of(&client()), Vec::<String>::new());
        assert_eq!(lab.fake.devices_of(&client()), ["laptop"]);
        let pending = |revokes: Vec<rho_ui_core::PendingRevoke>| {
            revokes
                .into_iter()
                .flat_map(|revoke| revoke.pending_on)
                .map(|on| (on.machine.name, on.state))
                .collect::<Vec<_>>()
        };
        assert!(within(WAIT, "the unlink", via.unlink_machine("nas"))
            .await
            .expect("nas unlinks"));
        let revokes = within(WAIT, "the revokes", via.revokes())
            .await
            .expect("revokes");
        let pending = pending(revokes);
        assert_eq!(
            pending[0],
            (
                "lab-gpu-1".to_owned(),
                rho_ui_core::PendingRevokeState::Waiting { link: asleep() }
            )
        );
        assert!(
            matches!(
                &pending[1],
                (name, rho_ui_core::PendingRevokeState::Unlinked { .. }) if name == "nas"
            ),
            "nas was unlinked first: {pending:?}"
        );
        let dismissed = within(
            WAIT,
            "the dismiss",
            via.dismiss_revoke(&client(), &nas.fake.daemon_id()),
        )
        .await
        .expect("the dismiss");
        assert!(dismissed, "nas's revoke was listed");

        workstation.fake.set_link(&lab.fake, &online(), None);
        assert_eq!(lab.fake.devices_of(&client()), Vec::<String>::new());
        let revokes = within(WAIT, "the revokes", via.revokes())
            .await
            .expect("revokes");
        assert!(revokes.is_empty(), "lab-gpu-1 took it: {revokes:?}");
    });
}

/// nas, linked with workstation alone, links with each machine
/// workstation is linked with that takes the vouch: mac does; lab-gpu-1,
/// asleep, and vps, on a Rho before vouching, say why not.
#[test]
fn a_machine_links_with_every_machine_another_is_linked_with() {
    let workstation = machine("workstation", MeshMethods::JoinOnce);
    let mac = machine("mac", MeshMethods::JoinOnce);
    let lab = machine("lab-gpu-1", MeshMethods::JoinOnce);
    let vps = machine("vps", MeshMethods::Served);
    let nas = machine("nas", MeshMethods::JoinOnce);
    for other in [&mac, &lab, &vps, &nas] {
        workstation.fake.link_with(&other.fake);
    }
    workstation.fake.set_link(&lab.fake, &asleep(), None);
    block_on(async {
        let on_nas = Box::pin(pair(&nas)).await;
        let joined = within(
            WAIT,
            "the link all",
            on_nas.link_all(&workstation.fake.daemon_id(), None),
        )
        .await
        .expect("workstation vouches");
        let said: Vec<(String, String)> = joined
            .into_iter()
            .map(|joined| {
                let outcome = match joined.outcome {
                    rho_ui_core::LinkAllOutcome::Linked(link) => format!("linked {}", link.name),
                    rho_ui_core::LinkAllOutcome::Refused { refusal, .. } => format!("{refusal:?}"),
                    rho_ui_core::LinkAllOutcome::Failed(why) => why,
                };
                (joined.machine.name, outcome)
            })
            .collect();
        assert_eq!(
            said,
            [
                ("mac".to_owned(), "linked mac".to_owned()),
                (
                    "lab-gpu-1".to_owned(),
                    format!(
                        "{:?}",
                        rho_ui_core::VouchRefusal::Unavailable { state: asleep() }
                    )
                ),
                ("vps".to_owned(), "NeedsUpdate".to_owned()),
            ]
        );
        assert_eq!(linked(&on_nas).await, ["mac", "workstation"]);
    });
}

/// Removed everywhere from workstation, nas is unlinked there and on mac
/// at once; lab-gpu-1, asleep, is listed as owing the removal until it
/// wakes.
#[test]
fn removing_a_machine_everywhere_waits_for_each_machine_asleep() {
    let workstation = machine("workstation", MeshMethods::JoinOnce);
    let mac = machine("mac", MeshMethods::JoinOnce);
    let lab = machine("lab-gpu-1", MeshMethods::JoinOnce);
    let nas = machine("nas", MeshMethods::JoinOnce);
    for other in [&mac, &lab, &nas] {
        workstation.fake.link_with(&other.fake);
        other.fake.link_with(&nas.fake);
    }
    workstation.fake.set_link(&lab.fake, &asleep(), None);
    block_on(async {
        let via = Box::pin(pair(&workstation)).await;
        let on_mac = Box::pin(pair(&mac)).await;
        let on_lab = Box::pin(pair(&lab)).await;
        let told = within(
            WAIT,
            "the removal",
            via.remove_everywhere(&nas.fake.daemon_id()),
        )
        .await
        .expect("nas is removed");
        let told: Vec<&str> = told.iter().map(|machine| machine.name.as_str()).collect();
        assert_eq!(told, ["mac", "lab-gpu-1"]);
        assert_eq!(linked(&on_mac).await, ["workstation"]);
        let mesh = within(WAIT, "the mesh", via.mesh())
            .await
            .expect("the mesh");
        let removals: Vec<(String, Vec<rho_ui_core::DaemonId>)> = mesh
            .removals
            .into_iter()
            .map(|removal| (removal.machine.name, removal.pending_on))
            .collect();
        assert_eq!(removals, [("nas".to_owned(), vec![lab.fake.daemon_id()])]);

        workstation.fake.set_link(&lab.fake, &online(), None);
        assert_eq!(linked(&on_lab).await, ["workstation"]);
        let mesh = within(WAIT, "the mesh", via.mesh())
            .await
            .expect("the mesh");
        assert!(mesh.removals.is_empty(), "lab-gpu-1 unlinked nas");
    });
}
