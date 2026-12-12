//! Settings → Machines' graph, the default view once Rho links machines:
//! it fills the page until something is selected, shares the list's
//! selection and the inspector, lays the machines out by how many there
//! are and how they are linked, and each machine's devices are its
//! satellites (`settings_view/machines/graph.rs`, `spread.rs`).

use gpui_kit::component::{scroll::ScrollbarMode, Theme};
use gpui_kit::{point, Point, ScrollDelta};
use rho_ui_core::fake_bridge::{FakeBridge, DEVICE};
use rho_ui_core::{LinkPath, LinkState};

use super::devices::{redeem_as, TOKEN};
use super::machine_links::{chip, linking, node, open_machines, to_details};
use super::*;
use crate::settings_view::{graph_element_id, GraphItem};

/// The window of the graph's shots: its dialog is the widest, 1024 by 750
/// pixels, as the design's mockups are.
pub(super) const WIDE: Size<Pixels> = Size {
    width: px(1366.),
    height: px(1000.),
};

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

/// Online now, `rtt_ms` apart.
fn online(rtt_ms: u64) -> LinkState {
    LinkState::Online {
        since: super::machine_links::two_hours_ago(),
        rtt_ms: Some(rtt_ms),
    }
}

/// The graph is the page's view once Rho links machines, and fills the
/// page while nothing is selected: across beside the page list, and down
/// to the dialog's foot. Selecting a machine opens the inspector below the
/// graph, which keeps its size and its cards' places, and scrolls the
/// inspector into sight; its close button closes it. The list shares the
/// selection, and the state database keeps the view picked.
#[test]
fn the_graph_and_the_list_share_the_inspector() {
    let remote = FakeDaemon::start(linking());
    let state = StateDb::in_memory();
    let local = FakeDaemon::start(linking());
    let mut ui = open_machines(
        "machine-graph",
        &local,
        &[("box", Some(&remote)), ("gone", None)],
        size(px(1200.), px(800.)),
        state.clone(),
    );
    ui.wait_until("each machine's node and state", |window, _, _| {
        node_says(window, "local").as_deref() == Some("This machine")
            && node_says(window, "box").as_deref() == Some("Online")
            && node_says(window, "gone").as_deref() == Some("Unreachable")
    });
    ui.act(|window, _| {
        assert_eq!(window.find("machines-view-graph").checked(), Some(true));
        assert!(!is_visible(window, "machine-inspector"));
        let dialog = window.find("settings-view").bounds();
        let graph = window.find("machine-graph").bounds();
        // The page list and the page's padding, 224 pixels, beside it,
        // and the page's own padding, 16 pixels, below it.
        assert!(
            (dialog.size.width - graph.size.width - px(224.)).abs() <= px(1.),
            "the graph, at {graph:?}, doesn't fill across {dialog:?}"
        );
        assert!(
            dialog.bottom() - graph.bottom() <= px(17.) && graph.bottom() <= dialog.bottom(),
            "the graph, at {graph:?}, doesn't fill to the foot of {dialog:?}"
        );
    });
    ui.settle();
    ui.shot("nothing-selected");

    let ids = ["local", "box", "gone"];
    let mut unselected = None;
    ui.act(|window, _| unselected = Some(geometry(window, &ids)));
    let unselected = unselected.expect("measured");
    ui.act(|window, cx| window.click(node("box"), cx));
    ui.wait_until("box in the inspector", |window, _, _| {
        is_visible(window, "machine-head-state-box")
    });
    ui.settle();
    ui.act(|window, _| {
        assert_eq!(window.find(node("box")).selected(), Some(true));
        assert_eq!(geometry(window, &ids), unselected, "the graph as it was");
        let span = [node("box")];
        assert_revealed(window, &span, "machine-head-state-box", Revealed::Inspector);
    });
    ui.shot("box");

    ui.click("machine-inspector-close");
    ui.wait_until("the inspector closed", |window, _, _| {
        !is_visible(window, "machine-inspector")
    });

    ui.click("machines-view-list");
    ui.wait_until("the list", |window, _, _| {
        is_visible(window, "machine-row-box")
    });
    assert_eq!(state.get(Key::MachinesView).as_deref(), Some("list"));
    super::machines::inspect_machine(&mut ui, "gone");
    ui.click("machines-view-graph");
    ui.wait_until("the graph", |window, _, _| is_visible(window, node("gone")));
    ui.act(|window, _| {
        let span = [node("gone")];
        assert_revealed(
            window,
            &span,
            "machine-head-state-gone",
            Revealed::Inspector,
        );
        assert_eq!(window.find(node("gone")).selected(), Some(true));
        assert_eq!(window.find(node("box")).selected(), Some(false));
    });
    assert_eq!(state.get(Key::MachinesView).as_deref(), Some("graph"));
}

/// While no machine's Rho links machines, the page shows the list alone.
#[test]
fn without_linking_the_page_is_the_list() {
    let local = FakeDaemon::start(Script::default());
    let mut ui = open_machines(
        "machine-graph-unlinked",
        &local,
        &[],
        size(px(1200.), px(800.)),
        StateDb::in_memory(),
    );
    ui.wait_until("the list", |window, _, _| {
        is_visible(window, "machine-row-local")
    });
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "machines-view-graph"),
            "no view to pick"
        );
        assert!(!is_visible(window, "machines-link"));
        assert!(!is_visible(window, node("local")));
    });
}

/// The centre of element `id`.
fn center(window: &Window, id: ElementId) -> Point<Pixels> {
    window.find(id).bounds().center()
}

/// One to four machines stand in fixed slots across the whole page: this
/// machine alone in the middle; with others, this one left of the
/// middle, the one it links with to its right, the rest below.
#[test]
fn few_machines_take_their_slots() {
    // One.
    let local = FakeDaemon::start(linking());
    let mut ui = open_machines("machine-graph-1", &local, &[], WIDE, StateDb::in_memory());
    ui.wait_until("this machine", |window, _, _| {
        is_visible(window, node("local"))
    });
    ui.act(|window, _| {
        let graph = window.find("machine-graph").bounds().center();
        let card = center(window, node("local"));
        assert!(
            (card.x - graph.x).abs() <= px(1.),
            "{card:?} in the middle of {graph:?}"
        );
    });
    ui.settle();
    ui.shot("nothing-selected");
    drop(ui);

    // Two, linked.
    let mac = FakeDaemon::start(linking());
    let local = FakeDaemon::start(linking());
    local.link_with(&mac);
    local.set_link(&mac, &online(84), Some(LinkPath::Relayed));
    let mut ui = open_machines(
        "machine-graph-2",
        &local,
        &[("mac", Some(&mac))],
        WIDE,
        StateDb::in_memory(),
    );
    ui.wait_until("the link", |window, _, _| {
        is_visible(window, chip("local", "mac"))
    });
    ui.act(|window, _| {
        assert!(center(window, node("local")).x < center(window, node("mac")).x);
        assert_eq!(
            window.find(chip("local", "mac")).label(),
            Some("workstation and mac: Relayed · 84 ms")
        );
    });
    ui.settle();
    ui.shot("nothing-selected");
    ui.click("machines-view-list");
    ui.wait_until("the list", |window, _, _| {
        is_visible(window, "machine-row-mac")
    });
    ui.settle();
    ui.shot("list");
    drop(ui);

    // Four: mac linked, vps's Rho too old, lab-gpu-1 unlinked.
    let mac = FakeDaemon::start(linking());
    let vps = FakeDaemon::start(Script::default());
    let lab = FakeDaemon::start(linking());
    let local = FakeDaemon::start(linking());
    local.link_with(&mac);
    local.set_link(&mac, &online(84), Some(LinkPath::Relayed));
    let mut ui = open_machines(
        "machine-graph-4",
        &local,
        &[
            ("mac", Some(&mac)),
            ("vps", Some(&vps)),
            ("lab-gpu-1", Some(&lab)),
        ],
        WIDE,
        StateDb::in_memory(),
    );
    ui.wait_until("the link, and vps's Rho", |window, _, _| {
        is_visible(window, chip("local", "mac"))
            && node_says(window, "vps").as_deref() == Some("Update Rho to link")
    });
    ui.act(|window, _| {
        let this = center(window, node("local"));
        assert!(center(window, node("mac")).x > this.x, "mac to the right");
        for id in ["vps", "lab-gpu-1"] {
            assert!(center(window, node(id)).y > this.y, "{id} below");
        }
    });
    ui.settle();
    ui.shot("nothing-selected");

    let ids = ["local", "mac", "vps", "lab-gpu-1"];
    let mut unselected = None;
    ui.act(|window, _| unselected = Some(geometry(window, &ids)));
    let unselected = unselected.expect("measured");
    ui.act(|window, cx| window.click(chip("local", "mac"), cx));
    ui.wait_until("the link in the inspector", |window, _, _| {
        window.try_find("link-state").is_some()
    });
    ui.settle();
    ui.act(|window, _| {
        assert_eq!(geometry(window, &ids), unselected, "the graph as it was");
        let span = [node("local"), node("mac"), chip("local", "mac")];
        assert_revealed(window, &span, "link-state", Revealed::Inspector);
    });
    ui.shot("link-selected");
}

/// The graph's size, and where each of `ids`' cards is in it.
pub(super) fn geometry(window: &Window, ids: &[&str]) -> (Size<Pixels>, Vec<Bounds<Pixels>>) {
    let graph = window.find("machine-graph").bounds();
    let cards = ids
        .iter()
        .map(|id| {
            let card = window.find(node(id)).bounds();
            Bounds {
                origin: point(card.left() - graph.left(), card.top() - graph.top()),
                size: card.size,
            }
        })
        .collect();
    (graph.size, cards)
}

/// Where `revealed` scrolls the graph's view to, as the UI tests see it;
/// its unit tests cover the third place, the selection 8 pixels below the
/// view's top.
#[derive(Clone, Copy)]
pub(super) enum Revealed {
    /// The inspector's top 112 pixels above the view's foot
    /// (`INSPECTOR_IN_SIGHT`).
    Inspector,
    /// The line under the inspector's title at the view's foot, the title
    /// row just in sight (`TITLE_ROW`).
    TitleRow,
}

/// Asserts the view scrolled to the inspector below the graph `at` where
/// `revealed` says: the line under the inspector's title, `under_title`,
/// in sight, and so the title; and `span`, what is selected, in sight but
/// where the title row cuts it.
pub(super) fn assert_revealed(
    window: &Window,
    span: &[ElementId],
    under_title: impl Into<ElementId>,
    at: Revealed,
) {
    let view = window.find("machine-graph-view").bounds();
    let graph = window.find("machine-graph").bounds();
    let inspector = window.find("machine-inspector").bounds();
    let under_title = window.find(under_title).bounds();
    let span: Vec<_> = span
        .iter()
        .map(|id| window.find(id.clone()).bounds())
        .collect();
    let all = format!("the inspector at {inspector:?}, its title over {under_title:?} and the selection at {span:?} in {view:?}");
    assert!(graph.bottom() < inspector.top(), "the inspector below");
    assert!(
        under_title.top() <= view.bottom() + px(1.),
        "the title out of sight: {all}"
    );
    let near = |a: Pixels, b: Pixels| (a - b).abs() <= px(1.);
    let (placed, whole) = match at {
        Revealed::Inspector => (near(view.bottom() - inspector.top(), px(112.)), true),
        Revealed::TitleRow => (near(under_title.top(), view.bottom()), false),
    };
    assert!(placed, "not where the view scrolls to: {all}");
    for part in &span {
        assert!(
            part.bottom() <= view.bottom(),
            "the selection below the view: {all}"
        );
        assert!(
            !whole || part.top() >= view.top(),
            "the selection cut: {all}"
        );
    }
}

/// Asserts each of `ids`' nodes is inside the graph and over no other.
fn assert_clear(window: &Window, ids: &[&str]) {
    let graph = window.find("machine-graph").bounds();
    let nodes: Vec<(&str, Bounds<Pixels>)> = ids
        .iter()
        .map(|id| (*id, window.find(node(id)).bounds()))
        .collect();
    for (index, (id, bounds)) in nodes.iter().enumerate() {
        assert!(
            graph.contains(&bounds.origin) && graph.contains(&bounds.bottom_right()),
            "{id} at {bounds:?} is outside the graph, {graph:?}"
        );
        for (other, theirs) in &nodes[index + 1..] {
            assert!(
                !bounds.intersects(theirs),
                "{id} at {bounds:?} overlaps {other} at {theirs:?}"
            );
        }
    }
}

/// The ten machines' ids, this one's first.
const TEN: [&str; 10] = [
    "local",
    "mac",
    "lab-gpu-1",
    "lab-gpu-2",
    "jetson-orin",
    "pi-garage",
    "dev-vm",
    "cloud-runner",
    "vps",
    "nas",
];

/// The page with ten machines, [`TEN`], drawn in a `window`-sized window
/// whose shots are named `name`, and the daemons it reaches, which must
/// outlive it.
fn ten_machines(name: &'static str, window: Size<Pixels>) -> (Harness, Vec<FakeDaemon>) {
    let linked = ["lab-gpu-1", "lab-gpu-2", "jetson-orin", "pi-garage"];
    let local = FakeDaemon::start(linking());
    let mac = FakeDaemon::start(linking());
    local.link_with(&mac);
    let asleep = LinkState::Asleep {
        since: super::machine_links::two_hours_ago(),
        reason: rho_ui_core::AwayReason::Sleep,
    };
    local.set_link(&mac, &asleep, Some(LinkPath::Relayed));
    let daemons: Vec<(&str, FakeDaemon)> = linked
        .iter()
        .map(|host| (*host, FakeDaemon::start(linking())))
        .collect();
    for (index, (_, daemon)) in daemons.iter().enumerate() {
        local.link_with(daemon);
        let path = if index == 1 {
            LinkPath::Relayed
        } else {
            LinkPath::Direct
        };
        local.set_link(daemon, &online(if index == 1 { 84 } else { 1 }), Some(path));
    }
    // dev-vm links with lab-gpu-2 alone.
    let dev_vm = FakeDaemon::start(linking());
    daemons[1].1.link_with(&dev_vm);
    let vps = FakeDaemon::start(Script::default());
    let nas = FakeDaemon::start(linking());
    let mut remotes: Vec<(&str, Option<&FakeDaemon>)> = vec![("mac", None)];
    remotes.extend(daemons.iter().map(|(host, daemon)| (*host, Some(daemon))));
    remotes.extend([
        ("dev-vm", Some(&dev_vm)),
        ("cloud-runner", None),
        ("vps", Some(&vps)),
        ("nas", Some(&nas)),
    ]);
    let state = StateDb::in_memory();
    state.set(Key::MachineDaemons, &format!("mac\t{}", mac.daemon_id()));
    let mut ui = open_machines(name, &local, &remotes, window, state);
    ui.wait_until("every node, and the links", |window, _, _| {
        TEN.iter().all(|id| is_visible(window, node(id)))
            && is_visible(window, chip("local", "mac"))
            && is_visible(window, chip("lab-gpu-2", "dev-vm"))
    });
    let mut kept = vec![local, mac, dev_vm, vps, nas];
    kept.extend(daemons.into_iter().map(|(_, daemon)| daemon));
    (ui, kept)
}

/// Ten machines go round this one, the unlinked ones in the tray, none
/// over another; selecting a link or a machine leaves them where they
/// were, the inspector below them.
#[test]
fn ten_machines_fit_the_graph() {
    let (mut ui, _daemons) = ten_machines("machine-graph-10", WIDE);
    let ids = TEN;
    ui.act(|window, _| assert_clear(window, &ids));
    ui.settle();
    ui.shot("nothing-selected");
    let mut unselected = None;
    ui.act(|window, _| unselected = Some(geometry(window, &ids)));
    let unselected = unselected.expect("measured");

    ui.act(|window, cx| window.click(chip("local", "lab-gpu-1"), cx));
    ui.wait_until("the link in the inspector", |window, _, _| {
        window.try_find("link-state").is_some()
    });
    ui.settle();
    ui.act(|window, _| {
        assert_eq!(geometry(window, &ids), unselected, "the graph as it was");
        let span = [node("local"), node("lab-gpu-1"), chip("local", "lab-gpu-1")];
        assert_revealed(window, &span, "link-state", Revealed::Inspector);
    });
    ui.shot("link-selected");

    ui.act(|window, cx| window.click(node("lab-gpu-2"), cx));
    ui.wait_until("lab-gpu-2 in the inspector", |window, _, _| {
        window.try_find("machine-head-state-lab-gpu-2").is_some()
    });
    ui.settle();
    ui.act(|window, _| {
        assert_eq!(geometry(window, &ids), unselected, "the graph as it was");
        let span = [node("lab-gpu-2")];
        assert_revealed(
            window,
            &span,
            "machine-head-state-lab-gpu-2",
            Revealed::Inspector,
        );
    });
    ui.shot("machine-selected");
}

/// In the default window, selecting a machine at the top of ten still
/// brings the inspector's title row into sight, the graph scrolling up
/// past the machine's top.
#[test]
fn a_machine_at_the_top_scrolls_to_the_title_row() {
    let (mut ui, _daemons) = ten_machines("machine-graph-10-default", size(px(1200.), px(800.)));
    let mut top = None;
    ui.act(|window, _| {
        top = TEN[1..]
            .iter()
            .min_by_key(|id| window.find(node(id)).bounds().top())
            .copied();
    });
    let top = top.expect("ten machines");
    ui.act(|window, cx| window.click(node(top), cx));
    let under_title = format!("machine-head-state-{top}");
    ui.wait_until("the machine in the inspector", |window, _, _| {
        window.try_find(under_title.clone()).is_some()
    });
    ui.settle();
    ui.act(|window, _| {
        assert_revealed(
            window,
            &[node(top)],
            under_title.clone(),
            Revealed::TitleRow,
        );
    });
    ui.shot("top-selected");
}

/// A machine's device sits beside its card, clear of it, named with how
/// it is doing; more show as a count. Selecting them shows their machine
/// in the inspector.
#[test]
fn devices_are_satellites_of_their_machine() {
    let local = FakeDaemon::start(linking());
    let _local_bridge = FakeBridge::set_up(&local, TOKEN);
    let remote = FakeDaemon::start(linking());
    let remote_bridge = FakeBridge::set_up(&remote, TOKEN);
    for name in ["iPad", "Pixel-8"] {
        redeem_as(
            &remote_bridge.pairing_code(remote_bridge.address().as_str(), "box"),
            name,
        );
    }
    let mut ui = open_machines(
        "machine-graph-devices",
        &local,
        &[("box", Some(&remote))],
        size(px(1200.), px(800.)),
        StateDb::in_memory(),
    );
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
        assert!(
            !satellite.bounds().intersects(&card),
            "{:?} isn't clear of its machine at {card:?}",
            satellite.bounds()
        );
        assert_eq!(window.find(devices("box")).label(), Some("3 devices"));
        // Without clients the graph keeps no room for names beside them.
        assert!(window.try_find("machine-devices-label-local").is_none());
    });
    ui.settle();
    ui.shot("devices");

    ui.act(|window, cx| window.click(devices("box"), cx));
    ui.wait_until("box in the inspector", |window, _, _| {
        is_visible(window, "machine-head-state-box")
    });
    ui.act(|window, _| {
        assert_eq!(window.find(node("box")).selected(), Some(true));
    });
}

/// The nodes the state database keeps a card's place for.
fn kept_places(state: &StateDb) -> Vec<String> {
    state.query(
        "SELECT node FROM graph_positions ORDER BY node",
        [],
        |row| row.get(0),
    )
}

/// Where box's card is from this machine's.
fn box_from_local(window: &Window) -> Point<Pixels> {
    center(window, node("box")) - center(window, node("local"))
}

/// A card dragged by its body stays where it was let go, and so does
/// every other card: the state database keeps each one's place, and the
/// page opens on them again. Reset layout puts the cards back in their
/// slots and forgets every place, and removing a machine forgets its.
#[test]
fn a_moved_machine_stays_where_it_was_put() {
    let remote = FakeDaemon::start(linking());
    let local = FakeDaemon::start(linking());
    let state = StateDb::in_memory();
    let open = |name| {
        let mut ui = open_machines(name, &local, &[("box", Some(&remote))], WIDE, state.clone());
        ui.wait_until("both machines' cards", |window, _, _| {
            is_visible(window, node("local")) && is_visible(window, node("box"))
        });
        ui.settle();
        ui
    };
    let mut ui = open("machine-graph-moved");
    let mut slot = None;
    ui.act(|window, cx| {
        assert!(window.try_find("graph-reset").is_none(), "nothing moved");
        slot = Some(box_from_local(window));
        // Left of the middle, clear of the link handle on the right edge.
        let from = center(window, node("box")) - point(px(60.), px(0.));
        window.drag(from, from + point(px(0.), px(150.)), cx);
    });
    let slot = slot.expect("measured");
    let moved = slot + point(px(0.), px(150.));
    ui.wait_until("Reset layout", |window, _, _| {
        is_visible(window, "graph-reset")
    });
    ui.act(|window, _| {
        let at = box_from_local(window);
        assert!(
            (at - moved).x.abs() <= px(1.) && (at - moved).y.abs() <= px(1.),
            "{at:?}"
        );
    });
    assert_eq!(kept_places(&state), ["machine:box", "machine:local"]);
    ui.shot("moved");
    drop(ui);

    // Opened again, the view fits the world, which now reaches down to
    // box: box keeps its place from this machine at that zoom.
    let mut ui = open("machine-graph-moved-again");
    ui.act(|window, _| {
        let at = box_from_local(window);
        let zoom = f32::from(at.y) / f32::from(moved.y);
        assert!(zoom <= 1., "zoomed in to {zoom}");
        let want = moved * zoom;
        assert!(
            (at - want).x.abs() <= px(1.) && (at - want).y.abs() <= px(1.),
            "{at:?}, not {want:?} at {zoom}"
        );
    });
    ui.click("graph-reset");
    ui.wait_until("box back in its slot", |window, _, _| {
        let at = box_from_local(window);
        !is_visible(window, "graph-reset")
            && (at - slot).x.abs() <= px(1.)
            && (at - slot).y.abs() <= px(1.)
    });
    assert_eq!(kept_places(&state), Vec::<String>::new());

    ui.act(|window, cx| {
        let from = center(window, node("box")) - point(px(60.), px(0.));
        window.drag(from, from + point(px(0.), px(150.)), cx);
    });
    ui.wait_until("Reset layout", |window, _, _| {
        is_visible(window, "graph-reset")
    });
    ui.act(|window, cx| window.click(node("box"), cx));
    to_details(&mut ui);
    ui.click("remove-machine-box");
    ui.wait_until("box gone", |window, _, _| !is_visible(window, node("box")));
    assert_eq!(kept_places(&state), ["machine:local"]);
}

/// The zoom its button says, as "40%".
fn zoom_says(window: &Window) -> Option<String> {
    let button = window.find("graph-zoom");
    let label = button.label()?;
    label.strip_suffix(", actual size").map(str::to_owned)
}

/// In the smallest window, ten machines fit at 37%, each inside the
/// canvas and none over another or under the zoom controls, the cards by
/// name alone, their state in their marks. Zoomed in two steps, to 58%,
/// they are still brief; two more, past 75%, their state lines come back.
#[test]
fn ten_machines_fit_the_smallest_window() {
    // `main.rs`'s smallest window.
    let (mut ui, _daemons) = ten_machines("machine-graph-10-smallest", size(px(720.), px(480.)));
    ui.settle();
    ui.act(|window, _| {
        assert_clear(window, &TEN);
        let controls = window.find("graph-controls").bounds();
        for id in TEN {
            let card = window.find(node(id)).bounds();
            assert!(
                !card.intersects(&controls),
                "{id} at {card:?} under {controls:?}"
            );
        }
        assert_eq!(zoom_says(window).as_deref(), Some("37%"));
        assert_eq!(node_says(window, "lab-gpu-1"), None, "brief");
        // One line, as two don't fit: vps's warning is its name's colour.
        assert_eq!(node_says(window, "vps"), None, "vps on one line");
    });
    shots(&mut ui, "fitted");

    for _ in 0..2 {
        ui.click("graph-zoom-in");
    }
    ui.settle();
    ui.act(|window, _| {
        assert_eq!(zoom_says(window).as_deref(), Some("58%"));
        assert_eq!(node_says(window, "lab-gpu-1"), None, "still brief");
    });
    shots(&mut ui, "zoomed-in");

    for _ in 0..2 {
        ui.click("graph-zoom-in");
    }
    ui.wait_until("the state lines", |window, _, _| {
        node_says(window, "lab-gpu-1").as_deref() == Some("Online")
    });
}

/// Finding a machine below the fold must open its own settings, even
/// when the inspector can't sit beside the list.
#[test]
fn find_a_machine_and_inspect_it() {
    let (mut ui, _daemons) = ten_machines("machine-find", size(px(720.), px(480.)));
    ui.click("machines-view-list");
    ui.wait_until("the filter", |window, _, _| {
        is_visible(window, "machine-filter")
    });
    ui.click("machine-filter");
    ui.act(|window, cx| window.input("GPU-2", cx));
    ui.wait_until("just lab-gpu-2", |window, _, _| {
        is_visible(window, "machine-row-lab-gpu-2") && !is_visible(window, "machine-row-local")
    });
    ui.click("machine-row-lab-gpu-2");
    ui.wait_until("lab-gpu-2 in the inspector", |window, _, _| {
        is_visible(window, "machine-head-state-lab-gpu-2")
    });
    ui.settle();
    ui.shot("selected");
    assert_eq!(ui.label("settings-scope").as_deref(), Some("lab-gpu-2"));
    ui.click("machines-link");
    ui.wait_until("the second machine picker", |window, _, _| {
        is_visible(window, "link-to")
    });
    ui.click("link-to");
    ui.settle();
    ui.act(|window, cx| window.input("dev-vm", cx));
    ui.settle();
    ui.shot("link-search");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the existing link to dev-vm", |window, _, _| {
        is_visible(window, "link-already")
    });
}

/// A wheel's glide over the graph stays a scroll when Ctrl (Cmd on macOS)
/// goes down before it ends, as to zoom next: it doesn't zoom.
#[test]
fn a_glide_over_the_graph_doesnt_zoom_when_ctrl_goes_down() {
    use gpui_kit::{
        Capslock, InputEvent as _, Modifiers, ModifiersChangedEvent, MouseMoveEvent, ScrollEvent,
    };

    let (mut ui, _daemons) = ten_machines("machine-graph-glide", size(px(1200.), px(800.)));
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.smooth_scroll = SmoothScroll::On;
        settings.apply(cx);
    });
    ui.settle();
    let mut was = None;
    ui.act(|window, cx| {
        was = zoom_says(window);
        let at = window.find("machine-graph").bounds().center();
        let to = MouseMoveEvent {
            position: at,
            ..Default::default()
        };
        window.dispatch_event(to.to_platform_input(), cx);
        let notch = ScrollEvent {
            position: at,
            delta: ScrollDelta::Lines(point(0., -3.)),
            ..Default::default()
        };
        window.dispatch_event(notch.to_platform_input(), cx);
        let held = ModifiersChangedEvent {
            modifiers: Modifiers::secondary_key(cx),
            capslock: Capslock::default(),
        };
        window.dispatch_event(held.to_platform_input(), cx);
    });
    // The glide runs on animation frames, which `settle` doesn't draw.
    for _ in 0..30 {
        ui.cx
            .update_window(ui.window, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            })
            .expect("window is open");
    }
    ui.act(|window, _| assert_eq!(zoom_says(window), was, "the glide zoomed"));
}

/// The graph's view scrolls as the page, under the page's scrollbar: a
/// plain wheel over the graph scrolls the view down to the
/// inspector's foot, and the bar then sits at the page's right edge, beside
/// the graph and the inspector rather than over them, its thumb at the
/// view's foot and not at its top.
#[test]
fn the_view_scrolls_under_the_pages_scrollbar() {
    let (mut ui, _daemons) = ten_machines("machine-graph-scrollbar", size(px(1200.), px(800.)));
    ui.act(|window, cx| window.click(node("lab-gpu-2"), cx));
    ui.wait_until("lab-gpu-2 in the inspector", |window, _, _| {
        window.try_find("machine-head-state-lab-gpu-2").is_some()
    });
    ui.settle();
    let before = ui.bounds_of("machine-inspector").bottom();
    // Always shown, as on Windows, rather than faded in and out by the
    // wall clock, as on Linux.
    ui.cx
        .update(|cx| Theme::set_scrollbar_mode(ScrollbarMode::Always, cx));
    let down = ScrollDelta::Pixels(point(px(0.), px(-5000.)));
    ui.act(|window, cx| window.scroll(node("local"), down, cx));
    ui.shot("scrolled");
    let view = ui.bounds_of("machine-graph-view");
    let graph = ui.bounds_of("machine-graph");
    let inspector = ui.bounds_of("machine-inspector");
    assert!(
        inspector.bottom() < before,
        "the wheel over the graph scrolled the view"
    );
    assert!(
        (inspector.bottom() - view.bottom()).abs() <= px(1.),
        "the view at the inspector's foot: {inspector:?} in {view:?}"
    );
    // The graph, as tall as the view, and the inspector below it are over
    // 4/3 of the view, so the thumb is under 3/4 of it: at the foot, it is
    // clear of the view's top quarter.
    assert!(
        graph.size.height + inspector.size.height > view.size.height * (4. / 3.),
        "the view's content too short to tell where its thumb is"
    );
    // Kit's bar is 16 pixels wide, its thumb inset from its edges: the
    // middle of the page's right padding, beside the graph.
    let edge = f64::from(graph.right());
    let (top, bottom) = (f64::from(view.top()), f64::from(view.bottom()));
    // The page's left padding, one flat color.
    let blank = f64::from(view.left()) - 8.;
    let rows = ui.drawn_rows(blank, edge + 2.0..edge + 14.0, top..bottom);
    let quarter = (bottom - top) / 4.;
    assert!(
        rows.iter().any(|&y| y > bottom - quarter),
        "no bar at the page's edge by the view's foot: rows {rows:?} in {view:?}"
    );
    assert!(
        rows.iter().all(|&y| y > top + quarter),
        "the bar's thumb near the view's top, scrolled to its foot: rows {rows:?} in {view:?}"
    );
}
