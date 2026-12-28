//! Join-once pairing through `Client` against rho-ui-core's fake daemons and
//! fake bridges. Runs on smol's executor, as Swift drives the core in the app.

use std::{future::Future, time::Duration};

use rho_mobile_core::{
    pair, Client, ClientEvent, ConnectionState, JoinRow, JoinStep, Machine, NotAdded,
};
use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{FakeDaemon, MeshMethods, Script},
    AwayReason, LinkState, VouchSetting,
};
use smol::block_on;

const WAIT: Duration = Duration::from_secs(10);
const TOKEN: &str = "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
const CLIENT_ID: &str = "iphone-client-id";

struct TestMachine {
    fake: FakeDaemon,
    bridge: FakeBridge,
}

fn test_machine(name: &str, mesh: MeshMethods) -> TestMachine {
    let fake = FakeDaemon::start(Script {
        mesh,
        ..Script::default()
    });
    fake.name_machine(name);
    let bridge = FakeBridge::set_up(&fake, TOKEN);
    TestMachine { fake, bridge }
}

async fn within<T>(what: &str, future: impl Future<Output = T>) -> T {
    let timeout = async {
        smol::Timer::after(WAIT).await;
        None
    };
    smol::future::or(async { Some(future.await) }, timeout)
        .await
        .unwrap_or_else(|| panic!("{what} took over {WAIT:?}"))
}

async fn wait_connected(client: &Client, machine_id: &str) {
    within("connection", async {
        loop {
            if let ClientEvent::Connection {
                machine,
                state: ConnectionState::Connected,
                ..
            } = client.next_event().await
            {
                if machine == machine_id {
                    return;
                }
            }
        }
    })
    .await;
}

async fn wait_join_until(
    client: &Client,
    via: &str,
    mut predicate: impl FnMut(&[JoinRow]) -> bool,
) -> Vec<JoinRow> {
    within("join state", async {
        let current = client.join_rows(via);
        if predicate(&current) {
            return current;
        }
        loop {
            if let ClientEvent::JoinChanged { machine, rows } = client.next_event().await {
                // Verify no event debug output leaks any token.
                let debug = format!("{rows:?}");
                assert!(
                    !debug.contains("rho_daemon_"),
                    "JoinChanged must never expose a token: {debug}"
                );
                if machine == via && predicate(&rows) {
                    return rows;
                }
            }
        }
    })
    .await
}

async fn pair_and_connect(client: &Client, id: &str, machine: &TestMachine) {
    let code = machine.bridge.pairing_code(
        &machine.bridge.address().to_string(),
        &machine.fake.machine_name(),
    );
    let paired = within(
        "pair",
        Box::pin(pair(code, "iPhone".to_owned(), CLIENT_ID.to_owned())),
    )
    .await
    .expect("pairing code redeems");
    client
        .connect(&Machine {
            id: id.to_owned(),
            address: paired.address,
            token: paired.token,
        })
        .expect("connect");
    wait_connected(client, id).await;
}

fn step_of(rows: &[JoinRow], name: &str) -> JoinStep {
    rows.iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("missing row {name} in {rows:?}"))
        .step
        .clone()
}

#[test]
fn links_machines_reflects_daemon_capability() {
    let plain = test_machine("plain", MeshMethods::Missing);
    let mesh = test_machine("workstation", MeshMethods::JoinOnce);
    block_on(async {
        let client = Client::new();
        pair_and_connect(&client, "plain", &plain).await;
        pair_and_connect(&client, "workstation", &mesh).await;
        assert!(
            !client.links_machines("plain"),
            "daemon without mesh should report false"
        );
        assert!(
            client.links_machines("workstation"),
            "daemon with mesh should report true"
        );
        assert!(
            !client.links_machines("unknown"),
            "unknown machine should report false"
        );
    });
}

async fn wait_resynced(client: &Client, machine_id: &str) {
    within("resync", async {
        loop {
            if let ClientEvent::SessionListState { machine, .. } = client.next_event().await {
                if machine == machine_id {
                    return;
                }
            }
        }
    })
    .await;
}

fn asleep_state() -> LinkState {
    LinkState::Asleep {
        since: 1,
        reason: AwayReason::Sleep,
    }
}

fn online_state() -> LinkState {
    LinkState::Online {
        since: 2,
        rtt_ms: None,
    }
}

#[test]
fn join_adds_linked_machines_skips_already_paired_and_retries_when_links_change() {
    let workstation = test_machine("workstation", MeshMethods::JoinOnce);
    let already = test_machine("already", MeshMethods::JoinOnce);
    let mac = test_machine("mac", MeshMethods::JoinOnce);
    let lab = test_machine("lab-gpu", MeshMethods::JoinOnce);
    let vps = test_machine("vps", MeshMethods::Served);
    let nas = test_machine("nas", MeshMethods::JoinOnce);

    for other in [&already, &mac, &lab, &vps, &nas] {
        workstation.fake.link_with(&other.fake);
    }
    workstation.fake.set_link(&lab.fake, &asleep_state(), None);
    nas.fake.set_vouch_setting(VouchSetting::Refuse);

    block_on(async {
        let client = Client::new();
        client.set_join_poll(Duration::from_millis(25));
        pair_and_connect(&client, "workstation", &workstation).await;
        pair_and_connect(&client, "already", &already).await;
        wait_resynced(&client, "already").await;

        let initial = within(
            "start_join",
            client.start_join("workstation", "iPhone", CLIENT_ID),
        )
        .await
        .expect("start_join");
        assert!(
            !initial.iter().any(|row| row.name == "already"),
            "already-paired machine must be skipped: {initial:?}"
        );

        let settled = wait_join_until(&client, "workstation", |rows| {
            rows.len() == 4
                && rows
                    .iter()
                    .all(|row| !matches!(row.step, JoinStep::Pending | JoinStep::Adding))
        })
        .await;

        assert_eq!(step_of(&settled, "mac"), JoinStep::Added, "mac added");
        assert_eq!(
            step_of(&settled, "lab-gpu"),
            JoinStep::NotAdded {
                reason: NotAdded::Asleep
            },
            "lab-gpu asleep"
        );
        assert_eq!(
            step_of(&settled, "vps"),
            JoinStep::NotAdded {
                reason: NotAdded::NeedsUpdate
            },
            "vps needs update"
        );
        assert_eq!(
            step_of(&settled, "nas"),
            JoinStep::NotAdded {
                reason: NotAdded::VouchBlocked
            },
            "nas vouch blocked"
        );

        let joined = client.take_joined_machines("workstation");
        assert_eq!(joined.len(), 1, "only mac should be ready to store");
        assert_eq!(joined[0].machine.name, "mac", "joined machine name");
        assert_eq!(
            joined[0].machine.address,
            mac.bridge.address().to_string(),
            "joined machine address"
        );
        assert!(joined[0].machine.redeemed, "vouched token is redeemed");
        assert!(
            client.take_joined_machines("workstation").is_empty(),
            "second take should be empty"
        );

        client
            .connect(&Machine {
                id: "mac".to_owned(),
                address: joined[0].machine.address.clone(),
                token: joined[0].machine.token.clone(),
            })
            .expect("connect to joined mac");
        wait_connected(&client, "mac").await;

        workstation.fake.set_link(&lab.fake, &online_state(), None);
        wait_join_until(&client, "workstation", |rows| {
            rows.iter()
                .any(|row| row.name == "lab-gpu" && row.step == JoinStep::Added)
        })
        .await;
        let lab_joined = client.take_joined_machines("workstation");
        assert_eq!(lab_joined.len(), 1, "lab-gpu ready to store");
        assert_eq!(lab_joined[0].machine.name, "lab-gpu", "lab-gpu name");
    });
}

#[test]
fn retry_and_dismiss_join() {
    let workstation = test_machine("workstation", MeshMethods::JoinOnce);
    let mac = test_machine("mac", MeshMethods::JoinOnce);
    workstation.fake.link_with(&mac.fake);

    block_on(async {
        let client = Client::new();
        client.set_join_poll(Duration::from_millis(25));
        pair_and_connect(&client, "workstation", &workstation).await;

        // Expire two codes so add_through finishes with NotAdded::Expired.
        mac.bridge.expire_next_codes(2);
        within(
            "start_join",
            client.start_join("workstation", "iPhone", CLIENT_ID),
        )
        .await
        .expect("start_join");

        let expired = wait_join_until(&client, "workstation", |rows| {
            rows.iter().any(|row| {
                row.name == "mac"
                    && row.step
                        == JoinStep::NotAdded {
                            reason: NotAdded::Expired,
                        }
            })
        })
        .await;
        let mac_id = expired[0].id.clone();

        // Retry adds mac once codes stop expiring.
        client
            .retry_join("workstation", &mac_id)
            .expect("retry_join");
        wait_join_until(&client, "workstation", |rows| {
            rows.iter()
                .any(|row| row.name == "mac" && row.step == JoinStep::Added)
        })
        .await;

        // Report save failure marks it Failed via Join::finish.
        client.report_join_save_failed("workstation", &mac_id, "Keychain locked");
        let failed = wait_join_until(&client, "workstation", |rows| {
            rows.iter().any(|row| {
                row.name == "mac"
                    && row.step
                        == JoinStep::NotAdded {
                            reason: NotAdded::Failed {
                                reason: "Keychain locked".to_owned(),
                            },
                        }
            })
        })
        .await;
        assert_eq!(failed.len(), 1, "one row");

        // Dismiss clears rows and emits empty JoinChanged.
        client.dismiss_join("workstation");
        let cleared = wait_join_until(&client, "workstation", <[JoinRow]>::is_empty).await;
        assert!(cleared.is_empty(), "dismissed join should have no rows");
        assert!(
            client.join_rows("workstation").is_empty(),
            "join_rows after dismiss should be empty"
        );
    });
}

#[test]
fn token_paired_machine_gets_pair_directly() {
    let workstation = test_machine("workstation", MeshMethods::JoinOnce);
    let mac = test_machine("mac", MeshMethods::JoinOnce);
    workstation.fake.link_with(&mac.fake);

    block_on(async {
        let client = Client::new();
        client.set_join_poll(Duration::from_millis(25));
        // Connect with a raw v1 token (not redeemed with a DeviceClientId), so
        // workstation refuses to vouch for this unknown client -> PairDirectly.
        client
            .connect(&Machine {
                id: "workstation".to_owned(),
                address: workstation.bridge.address().to_string(),
                token: TOKEN.to_owned(),
            })
            .expect("connect");
        wait_connected(&client, "workstation").await;

        within(
            "start_join",
            client.start_join("workstation", "iPhone", CLIENT_ID),
        )
        .await
        .expect("start_join");

        let rows = wait_join_until(&client, "workstation", |rows| {
            rows.iter().any(|row| {
                row.name == "mac"
                    && row.step
                        == JoinStep::NotAdded {
                            reason: NotAdded::PairDirectly,
                        }
            })
        })
        .await;
        assert_eq!(rows.len(), 1, "one linked machine");
    });
}

#[test]
fn remembered_paired_machine_is_skipped_before_it_connects_and_offered_after_remove() {
    let workstation = test_machine("workstation", MeshMethods::JoinOnce);
    let already = test_machine("already", MeshMethods::JoinOnce);
    let mac = test_machine("mac", MeshMethods::JoinOnce);
    workstation.fake.link_with(&already.fake);
    workstation.fake.link_with(&mac.fake);

    block_on(async {
        // First run learns `already`'s daemon ID when it connects.
        let persisted_id = {
            let first = Client::new();
            pair_and_connect(&first, "already", &already).await;
            first
                .machine_daemon_id("already")
                .expect("connected machine reports daemon id")
        };

        // Second run simulates relaunch: `already` is saved on the phone but has
        // not connected in this process (e.g. offline or refused token).
        let client = Client::new();
        client.set_join_poll(Duration::from_millis(25));
        client.remember_daemon_id("already", &persisted_id);
        pair_and_connect(&client, "workstation", &workstation).await;

        let initial = within(
            "start_join",
            client.start_join("workstation", "iPhone", CLIENT_ID),
        )
        .await
        .expect("start_join");
        assert!(
            !initial.iter().any(|row| row.name == "already"),
            "persisted paired machine must be skipped before connecting: {initial:?}"
        );
        assert!(
            initial.iter().any(|row| row.name == "mac"),
            "unpaired mac should still be offered: {initial:?}"
        );

        wait_join_until(&client, "workstation", |rows| {
            rows.iter()
                .any(|row| row.name == "mac" && row.step == JoinStep::Added)
        })
        .await;

        // After forgetting `already`, a new join offers it again.
        client.dismiss_join("workstation");
        client.remove("already");
        let after_remove = within(
            "start_join after remove",
            client.start_join("workstation", "iPhone", CLIENT_ID),
        )
        .await
        .expect("start_join after remove");
        assert!(
            after_remove.iter().any(|row| row.name == "already"),
            "removed machine should be offered again: {after_remove:?}"
        );
    });
}
