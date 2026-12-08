//! Settings → Machines' graph, the view beside the list: it shares the
//! list's selection and the inspector, and each machine's devices are its
//! satellites (`settings_view/machines/graph.rs`).

use rho_ui_core::fake_bridge::{FakeBridge, DEVICE};

use super::devices::{redeem_as, TOKEN};
use super::*;
use crate::settings_view::{graph_element_id, GraphItem};

/// The element ID of machine `id`'s node.
fn node(id: &str) -> ElementId {
    graph_element_id(GraphItem::Machine(MachineId::from(id)))
}

/// The element ID of machine `id`'s devices' satellite.
fn devices(id: &str) -> ElementId {
    graph_element_id(GraphItem::Devices(MachineId::from(id)))
}

/// What the status line of machine `id`'s node says.
fn node_says(window: &Window, id: &str) -> Option<String> {
    window
        .try_find(SharedString::from(format!("machine-node-state-{id}")))
        .and_then(|state| state.label().map(str::to_owned))
}

/// Graph | List picks the page's view, which the state database keeps for
/// the next run. The graph fills its column down to the dialog's foot. A
/// machine selected in one view is selected in the other, and the
/// inspector shows it.
#[test]
fn the_graph_and_the_list_share_the_inspector() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    // "gone" has no daemon to reach.
    settings.machines = vec![RemoteMachine::new("box"), RemoteMachine::new("gone")];
    let machines = || Machines {
        settings: settings.clone(),
        remote_sockets: vec![("box".to_owned(), remote_socket.clone())],
        ..Machines::default()
    };
    let mut ui = Harness::open_with("machine-graph", local.target(), Some(local), machines());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    ui.wait_until("the list", |window, _, _| {
        is_visible(window, "machine-row-box")
    });
    ui.act(|window, _| {
        assert_eq!(
            window.find("machines-view-list").checked(),
            Some(true),
            "the list until the graph is picked"
        );
        assert!(!is_visible(window, node("local")));
    });

    ui.click("machines-view-graph");
    ui.wait_until("each machine's node and state", |window, _, _| {
        node_says(window, "local").as_deref() == Some("This machine")
            && node_says(window, "box").as_deref() == Some("Online")
            && node_says(window, "gone").as_deref() == Some("Unreachable")
    });
    assert_eq!(ui.state.get(Key::MachinesView).as_deref(), Some("graph"));
    ui.act(|window, _| {
        assert!(!is_visible(window, "machine-row-box"), "one view at a time");
        for id in ["local", "box", "gone"] {
            assert_eq!(window.find(node(id)).label(), Some(id), "{id}'s node");
        }
        assert_eq!(window.find(node("local")).selected(), Some(true));
        assert!(
            is_visible(window, "machine-name-local"),
            "this machine in the inspector"
        );
        let dialog = window.find("settings-view").bounds();
        let graph = window.find("machine-graph").bounds();
        // The page's own padding, 16 pixels, is all below it.
        assert!(
            dialog.bottom() - graph.bottom() <= px(17.) && graph.bottom() <= dialog.bottom(),
            "the graph, at {graph:?}, doesn't fill to the foot of {dialog:?}"
        );
    });
    ui.settle();
    ui.shot("local");

    ui.act(|window, cx| window.click(node("box"), cx));
    ui.wait_until("box in the inspector", |window, _, _| {
        is_visible(window, "machine-name-box")
    });
    ui.act(|window, _| {
        assert_eq!(window.find(node("box")).selected(), Some(true));
        assert_eq!(window.find(node("local")).selected(), Some(false));
        assert!(!is_visible(window, "machine-name-local"));
    });
    ui.settle();
    ui.shot("box");

    ui.click("machines-view-list");
    ui.wait_until("the list", |window, _, _| {
        is_visible(window, "machine-row-box")
    });
    assert_eq!(ui.state.get(Key::MachinesView).as_deref(), Some("list"));
    ui.act(|window, _| {
        assert_eq!(window.find("machine-row-box").checked(), Some(true));
        assert!(is_visible(window, "machine-name-box"));
    });
    super::machines::inspect_machine(&mut ui, "gone");
    ui.click("machines-view-graph");
    ui.wait_until("the graph", |window, _, _| is_visible(window, node("gone")));
    ui.act(|window, _| {
        assert_eq!(window.find(node("gone")).selected(), Some(true));
        assert_eq!(window.find(node("box")).selected(), Some(false));
    });

    // The next run opens the page on the graph.
    let state = ui.state.clone();
    drop(ui);
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_on(
        "machine-graph-again",
        local.target(),
        Some(local),
        machines(),
        state,
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    ui.wait_until("the graph", |window, _, _| is_visible(window, node("box")));
    ui.act(|window, _| {
        assert_eq!(window.find("machines-view-graph").checked(), Some(true));
    });
}

/// Ten machines with this one fit the graph beside the inspector, with no
/// node over another.
#[test]
fn ten_machines_fit_the_graph() {
    let hosts = [
        "mac",
        "lab-gpu-1",
        "lab-gpu-2",
        "jetson-orin",
        "pi-garage",
        "cloud-runner",
        "vps",
        "nas",
        "office-desk",
    ];
    let mut settings = Settings::default();
    settings.machines = hosts.iter().map(|host| RemoteMachine::new(host)).collect();
    // All but cloud-runner answer: a card for each machine unreached would
    // push Settings out of the sidebar.
    let daemons: Vec<(&str, FakeDaemon)> = hosts
        .iter()
        .filter(|host| **host != "cloud-runner")
        .map(|host| (*host, FakeDaemon::start(Script::default())))
        .collect();
    let remote_sockets = daemons
        .iter()
        .map(|(host, daemon)| {
            let DaemonTarget::Socket(socket) = daemon.target() else {
                panic!("a fake daemon listens on a socket");
            };
            ((*host).to_owned(), socket)
        })
        .collect();
    let state = StateDb::in_memory();
    state.set(Key::MachinesView, "graph");
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_on(
        "machine-graph-ten",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets,
            // As tall as the graph of ten: in the default window the page
            // scrolls, as the list of ten does.
            window: Some(size(px(1200.), px(1000.))),
            ..Machines::default()
        },
        state,
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    let ids: Vec<&str> = std::iter::once("local").chain(hosts).collect();
    ui.wait_until("every node", |window, _, _| {
        ids.iter().all(|id| is_visible(window, node(id)))
    });
    ui.act(|window, _| {
        let dialog = window.find("settings-view").bounds();
        // The inspector's head, the leftmost thing in it.
        let inspector = window.find("machine-head-state-local").bounds().left();
        let nodes: Vec<(&str, Bounds<Pixels>)> = ids
            .iter()
            .map(|id| (*id, window.find(node(id)).bounds()))
            .collect();
        for (index, (id, bounds)) in nodes.iter().enumerate() {
            assert!(
                dialog.contains(&bounds.origin) && dialog.contains(&bounds.bottom_right()),
                "{id} at {bounds:?} is outside the dialog, {dialog:?}"
            );
            assert!(
                bounds.right() < inspector,
                "{id} at {bounds:?} reaches the inspector, at {inspector:?}"
            );
            for (other, theirs) in &nodes[index + 1..] {
                assert!(
                    !bounds.intersects(theirs),
                    "{id} at {bounds:?} overlaps {other} at {theirs:?}"
                );
            }
        }
    });
    ui.settle();
    ui.shot("ten");
}

/// A machine's device sits beside its card, clear of it, named with how
/// it is doing; more show as a count. Selecting them shows their machine
/// in the inspector.
#[test]
fn devices_are_satellites_of_their_machine() {
    let local = FakeDaemon::start(Script::default());
    let _local_bridge = FakeBridge::set_up(&local, TOKEN);
    let remote = FakeDaemon::start(Script::default());
    let remote_bridge = FakeBridge::set_up(&remote, TOKEN);
    for name in ["iPad", "Pixel-8"] {
        redeem_as(
            &remote_bridge.pairing_code(remote_bridge.address().as_str(), "box"),
            name,
        );
    }
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let state = StateDb::in_memory();
    state.set(Key::MachinesView, "graph");
    let mut ui = Harness::open_on(
        "machine-graph-devices",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("box".to_owned(), remote_socket)],
            ..Machines::default()
        },
        state,
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    ui.wait_until("each machine's devices", |window, _, _| {
        is_visible(window, devices("local")) && is_visible(window, devices("box"))
    });
    ui.act(|window, _| {
        let card = window.find(node("local")).bounds();
        let satellite = window.find(devices("local"));
        assert_eq!(
            satellite.label(),
            Some(format!("{DEVICE}, Never connected").as_str())
        );
        let bounds = satellite.bounds();
        assert!(
            bounds.right() < card.left(),
            "{bounds:?} isn't beside its machine at {card:?}"
        );
        assert_eq!(window.find(devices("box")).label(), Some("3 devices"));
    });
    ui.settle();
    ui.shot("devices");

    ui.act(|window, cx| window.click(devices("box"), cx));
    ui.wait_until("box in the inspector", |window, _, _| {
        is_visible(window, "machine-name-box")
    });
    ui.act(|window, _| {
        assert_eq!(window.find(node("box")).selected(), Some(true));
    });
}
