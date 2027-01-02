//! The Machines page's graph, the default view once a machine's Rho links
//! machines: every machine the settings list is a node, with its icon, its
//! name and how it is doing, and the devices paired with it are its
//! satellite, as is each client of its MCP server ([`super::mcp`]). Each link between two machines is an edge, with a chip that
//! says how it is doing and selects it ([`super::links`]); a machine linked
//! with one in Rho UI that Rho UI doesn't have is a node of its own,
//! outlined. The machines stand where [`spread`] puts them, on a canvas
//! as big as the page leaves it, which pans and zooms; zoomed out below
//! 75%, cards show their names alone and chips their icons.
//!
//! Selecting a machine, or its devices, shows the machine in the
//! inspector, as picking its row does, so the two views share one
//! selection; selecting a link shows its grants, and selecting a client
//! lights its way to the machines it reaches. Dragging a card moves it,
//! and it stays where it was put ([`super::places`]). Dragging from the
//! handle on the edge of a machine that can link now onto another links
//! them, after the Link dialog shows what the link will allow
//! ([`super::link_dialog`]); a drop on a machine already linked shows
//! that link, and one on empty canvas does nothing.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    badge::Badge,
    button::{Button, ButtonVariants as _},
    h_flex,
    tag::Tag,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Icon, Sizable as _, Size as IconSize,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, size, AnyElement, App, ElementId, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Point, Rems, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
};
use rho_ui_core::{DaemonId, LinkPath, LinkState, PairedDevice};
use rho_ui_widgets::graph::{
    Canvas, ConnectRole, Detail, Edge, Emphasis, Graph, GraphModel, GraphState, ItemState, Layout,
    Node, Satellite, Selection, Side, Spotlight, Tone, Verdict,
};

use super::devices::{self, DeviceFields};
use super::links::{machine_ids, Linked, Mesh};
use super::list::{self, State};
use super::mcp::{
    self, ClientSatellite, Labels, McpFields, McpShown, CLIENT_LABEL_GAP, CLIENT_LABEL_WIDTH,
};
use super::places::{Laid, Places};
use super::spread::{spread, Spread, PIXEL};
use super::{link_dialog, Inspected, SettingsView};
use crate::machines::{MachineId, Machines, Presence, THIS_MACHINE_TAG};
use crate::settings::Settings;
use crate::status_mark::{Mark, StatusMark};
use crate::time;

/// Between the graph's edge and the cards.
const PADDING: Rems = rems(0.5);

/// A card's name's text size, `text_sm`'s, which zooming out shrinks no
/// further than [`ItemState::legible`] lets it.
const NAME_TEXT: Rems = rems(0.875);

/// A card's status line's text size, `text_xs`'s, as [`NAME_TEXT`].
const STATUS_TEXT: Rems = rems(0.75);

/// How far a machine's devices reach out from its card, 46 pixels: the
/// graph widget's 30-pixel satellite and the 16 pixels between it and
/// the card.
const SATELLITE_ROOM: Rems = rems(2.875);

/// How much room a client's name and when it was last seen take beside
/// its satellite: the label's widest and the gap between.
const CLIENT_LABEL_ROOM: Rems = rems(CLIENT_LABEL_WIDTH.0 + CLIENT_LABEL_GAP.0);

/// An item of the graph: a machine in Rho UI, the devices paired with one,
/// a client of its MCP server, or a machine linked with one that Rho UI
/// doesn't have. Its element ID is `machine-node-{machine}`, with
/// `=devices` after it for the devices, `=client-{token}` for a client or
/// `=more-clients` for the clients past the most it shows,
/// or `machine-peer-{daemon id}`, inside the graph's own naming
/// ([`Selection::element_id`]). `=` keeps them apart, as no host has one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Item {
    /// A machine's card.
    Machine(MachineId),
    /// The devices paired with the machine, as one satellite.
    Devices(MachineId),
    /// The client that last called the machine's MCP server with a token,
    /// by the token's name.
    Client(MachineId, String),
    /// The machine's clients past the room for them, as one satellite.
    MoreClients(MachineId),
    /// A machine linked with one in Rho UI, which Rho UI doesn't have.
    Peer(DaemonId),
}

impl From<Item> for ElementId {
    fn from(item: Item) -> Self {
        let name = match item {
            Item::Machine(machine) => format!("machine-node-{machine}"),
            Item::Devices(machine) => format!("machine-node-{machine}=devices"),
            Item::Client(machine, token) => format!("machine-node-{machine}=client-{token}"),
            Item::MoreClients(machine) => format!("machine-node-{machine}=more-clients"),
            Item::Peer(daemon) => format!("machine-peer-{daemon}"),
        };
        Self::Name(name.into())
    }
}

/// The element ID of `item`'s element, which tests find it by.
#[cfg(test)]
pub(crate) fn element_id(item: Item) -> ElementId {
    Selection::Node(item).element_id()
}

/// The element ID of the chip of the link between `a` and `b`, in the
/// graph's order, which tests find it by.
#[cfg(test)]
pub(crate) fn link_element_id(a: Item, b: Item) -> ElementId {
    Selection::Edge(a, b).element_id()
}

impl SettingsView {
    /// Shows the machines the settings list now in the graph, with their
    /// links and the devices and clients last read of each, as after a
    /// machine came, went or was renamed, or a read of its links, devices
    /// or MCP server landed.
    pub(super) fn sync_graph(&self, cx: &mut App) {
        let mesh = self.mesh(cx);
        let model = model(&mesh, &self.machines.devices, &self.machines.mcp, cx);
        self.machines
            .graph
            .update(cx, |state, cx| state.set_model(model, cx));
    }
}

/// A node for every machine the settings list, this machine first, then
/// one for each machine linked with them that Rho UI doesn't have; an
/// edge for each link; a satellite for the devices last read of each
/// machine that has any, then one on a dashed tether for each client of
/// its MCP server.
fn model(mesh: &Mesh, devices: &DeviceFields, mcp: &McpFields, cx: &App) -> GraphModel<Item> {
    let machines = machine_ids(cx);
    let now = time::now_unix();
    let has_devices = |machine: &MachineId| !devices.listed(machine).is_empty();
    let clients = mcp.clients(has_devices).into_iter().map(|satellite| {
        let (item, machine, spoken) = match satellite {
            ClientSatellite::One(machine, token) => (
                Item::Client(machine.clone(), token.name.clone()),
                machine,
                mcp::spoken(token, now),
            ),
            ClientSatellite::More(machine, folded) => {
                (Item::MoreClients(machine.clone()), machine, folded.spoken())
            }
        };
        Satellite::new(item, Item::Machine(machine), spoken).dashed()
    });
    let satellites = machines
        .iter()
        .filter_map(|machine| {
            let paired = devices.listed(machine);
            if paired.is_empty() {
                return None;
            }
            let label = device_lines(paired, now).join(", ");
            let parent = Item::Machine(machine.clone());
            Some(Satellite::new(
                Item::Devices(machine.clone()),
                parent,
                label,
            ))
        })
        .chain(clients)
        .collect();
    let nodes = machines
        .into_iter()
        .map(|id| {
            let label = list::spoken_label(&id, cx);
            Node::new(Item::Machine(id), label)
        })
        .chain(
            (mesh.peers.iter()).map(|(id, name)| Node::new(Item::Peer(id.clone()), name.clone())),
        )
        .collect();
    let edges = mesh
        .links
        .iter()
        .map(|link| {
            let [a, b] = &link.ends;
            let spoken = format!(
                "{} and {}: {}",
                item_label(a, mesh, cx),
                item_label(b, mesh, cx),
                chip_words(link, mesh, cx)
            );
            let edge = Edge::new(a.clone(), b.clone(), spoken);
            match link.state() {
                LinkState::Online { .. } => edge,
                LinkState::Connecting => edge.dashed(),
                _ if link.asleep() => edge.dashed(),
                _ => edge.dashed().tone(Tone::Danger),
            }
        })
        .collect();
    GraphModel {
        nodes,
        edges,
        satellites,
    }
}

/// What the page calls `item`'s machine.
pub(super) fn item_label(item: &Item, mesh: &Mesh, cx: &App) -> SharedString {
    match item {
        Item::Machine(id) | Item::Devices(id) | Item::Client(id, _) | Item::MoreClients(id) => {
            list::label(id, cx)
        }
        Item::Peer(daemon) => mesh.peers.iter().find(|(id, _)| id == daemon).map_or_else(
            || daemon.to_string().into(),
            |(_, name)| name.clone().into(),
        ),
    }
}

/// What a link's chip says: how it crosses the network and how far apart
/// its ends are while it is up, else why it is down.
pub(super) fn chip_words(link: &Linked, mesh: &Mesh, cx: &App) -> String {
    // The end the state is about: the one Rho UI doesn't reach, as the
    // other reports it.
    let reached = link.reached_index().unwrap_or(0);
    let far = || item_label(&link.ends[1 - reached], mesh, cx);
    match link.state() {
        LinkState::Online { rtt_ms, .. } => {
            let path = match link.reached().and_then(|half| half.link.path) {
                Some(LinkPath::Direct) => Some("Direct"),
                Some(LinkPath::Relayed) => Some("Relayed"),
                _ => None,
            };
            let rtt = rtt_ms.map(|ms| format!("{ms} ms"));
            match (path, rtt) {
                (Some(path), Some(rtt)) => format!("{path} · {rtt}"),
                (Some(path), None) => path.to_owned(),
                (None, Some(rtt)) => rtt,
                (None, None) => "Online".to_owned(),
            }
        }
        LinkState::Connecting => "Connecting".to_owned(),
        LinkState::NeedsUpdate { .. } => {
            let update_here = link.reached().is_some_and(|half| half.link.update_here);
            let older = if update_here { reached } else { 1 - reached };
            format!("Update {}", item_label(&link.ends[older], mesh, cx))
        }
        LinkState::Unlinked { .. } => format!("Unlinked by {}", far()),
        _ if link.asleep() => format!("Waits for {}", far()),
        _ if matches!(link.presence(), Some(Presence::UnreachableSince(_))) => {
            "Unreachable".to_owned()
        }
        _ => "Unknown".to_owned(),
    }
}

/// Whether a machine can take a link now, as a drag's target or source.
#[derive(Clone, Debug)]
enum Linkable {
    Ready,
    /// It is asleep, as a machine linked with it says.
    Asleep,
    /// Rho UI doesn't reach it now, and it isn't asleep.
    Unreached,
    /// Its Rho can't link machines.
    TooOld,
    /// Rho UI doesn't have it.
    NotInRhoUi,
}

/// What a drag between machines may do, read once a frame.
struct Rules {
    mesh: Mesh,
    linkable: HashMap<Item, (Linkable, SharedString)>,
}

impl Rules {
    /// The rules for the page's machines, `ids`, and the machines `mesh`
    /// knows of that the page doesn't.
    fn new(view: &SettingsView, ids: &[MachineId], mesh: Mesh, cx: &App) -> Self {
        let machines = view.machine_list.read(cx);
        let linkable = ids
            .iter()
            .map(|id| {
                let linkable = if view.machines.links.links_machines(id, cx) {
                    Linkable::Ready
                } else {
                    match list::state(machines, id, cx) {
                        list::State(Presence::Online) => Linkable::TooOld,
                        list::State(Presence::Asleep(_)) => Linkable::Asleep,
                        _ => Linkable::Unreached,
                    }
                };
                (Item::Machine(id.clone()), (linkable, list::label(id, cx)))
            })
            .chain(mesh.peers.iter().map(|(id, name)| {
                (
                    Item::Peer(id.clone()),
                    (Linkable::NotInRhoUi, name.clone().into()),
                )
            }))
            .collect();
        Self { mesh, linkable }
    }

    /// The machines whose cards show a link's handle: those that can link
    /// now.
    fn handles(&self) -> HashSet<Item> {
        self.linkable
            .iter()
            .filter(|(_, (linkable, _))| matches!(linkable, Linkable::Ready))
            .map(|(item, _)| item.clone())
            .collect()
    }

    fn verdict(&self, from: &Item, to: &Item) -> Verdict {
        if self.mesh.between(from, to).is_some() {
            return Verdict::Allow;
        }
        let refuse = |words: String| Verdict::Refuse(words.into());
        // One machine added twice, as over ssh and its bridge.
        if let (Item::Machine(a), Item::Machine(b)) = (from, to) {
            if self.mesh.same_machine(a, b) {
                return refuse("Same machine".to_owned());
            }
        }
        if let Some((linkable, name)) = self.linkable.get(from) {
            match linkable {
                Linkable::Ready => {}
                Linkable::Asleep => return refuse(format!("Link when {name} is awake")),
                Linkable::Unreached => return refuse(format!("Link once Rho UI reaches {name}")),
                Linkable::TooOld => return refuse(format!("Update Rho on {name} first")),
                Linkable::NotInRhoUi => return refuse(format!("Add {name} to Rho UI first")),
            }
        }
        match self.linkable.get(to) {
            Some((Linkable::Ready, _)) => Verdict::Allow,
            Some((Linkable::Asleep, name)) => refuse(format!("Link when {name} is awake")),
            Some((Linkable::Unreached, name)) => refuse(format!("Link once Rho UI reaches {name}")),
            Some((Linkable::TooOld, _)) => refuse("Update Rho there first".to_owned()),
            Some((Linkable::NotInRhoUi, name)) => refuse(format!("Add {name} to Rho UI first")),
            None => refuse(String::new()),
        }
    }
}

/// A connect from `from` to `to`, which [`Rules::verdict`] allowed: onto
/// a machine it links with, that link is selected; onto another machine,
/// the Link dialog opens.
fn connect(
    rules: &Rules,
    view: &WeakEntity<SettingsView>,
    from: &Item,
    to: &Item,
    window: &mut Window,
    cx: &mut App,
) {
    // Selecting a link needs neither end awake.
    if let Some(link) = rules.mesh.between(from, to) {
        let ends = link.ends.clone();
        let _ = view.update(cx, |this, cx| {
            this.inspect(Some(Inspected::Link(ends)), cx);
        });
        return;
    }
    if let (Item::Machine(from), Item::Machine(to)) = (from, to) {
        link_dialog::open(view, Some(from.clone()), Some(to.clone()), window, cx);
    }
}

/// Where `this` machine and the `others` go in `room`, inside its
/// padding: see [`spread`]. A graph as short as its cards allow is
/// `satellites_room` taller, and this machine's card keeps `left` clear on
/// its left where it can.
fn place(
    this: &Item,
    others: &[Item],
    mesh: &Mesh,
    room: Size<Rems>,
    satellites_room: Rems,
    left: Rems,
) -> Spread<Item> {
    let spread_in = |height: Rems| {
        spread(
            this,
            others,
            // As the edges are drawn: a duplicate's card has none.
            |a, b| mesh.links.iter().any(|link| link.joins(a, b)),
            size(inside(room.width), height),
            left,
        )
    };
    let least = spread_in(rems(0.)).canvas.height.0 + satellites_room.0;
    spread_in(rems(inside(room.height).0.max(least)))
}

/// Where the graph puts the page's machines in a room, worked out before
/// it is drawn: the links, the machines, their cards laid out, and where
/// this machine's satellites stand, which sets how many clients show.
pub(super) struct Arranged {
    mesh: Mesh,
    ids: Vec<MachineId>,
    laid: Laid<Item>,
    pub(super) labels: Labels,
}

impl Arranged {
    fn canvas(&self, room: Size<Rems>) -> Canvas {
        Canvas {
            origin: self.laid.origin,
            world: self.laid.spread.canvas,
            view: size(inside(room.width), inside(room.height)),
        }
    }

    /// At the graph widget's minimum zoom (graph/canvas.rs), fitting a
    /// tall tray may still cover the controls. Reserve that space first.
    pub(super) fn extra_height(&self, room: Size<Rems>, fill: Rems) -> Rems {
        let canvas = self.canvas(room);
        let available = Canvas::room(canvas.view).height.0;
        rems((canvas.world.height.0 * 0.35 - available).clamp(0., fill.0 - room.height.0))
    }

    /// Keep manual zoom and pan unless the shorter canvas would lose the
    /// selection. Fit changes only the viewport, never the stored places.
    pub(super) fn reveal(
        &self,
        view: &SettingsView,
        room: Size<Rems>,
        extra: Rems,
        cx: &mut App,
    ) -> Rems {
        let Some(selection) = view
            .machines
            .inspected
            .as_ref()
            .and_then(|i| selection_of(i, &self.mesh))
        else {
            return extra;
        };
        let canvas = self.canvas(room);
        let graph = &view.machines.graph;
        let client_offset = match &selection {
            Selection::Node(item @ (Item::Client(id, _) | Item::MoreClients(id)))
                if id.is_local() && matches!(self.labels, Labels::InALine { .. }) =>
            {
                // The widget centres the column on its host in model order.
                // A client folded by the shorter view uses the final count.
                let host = Item::Machine(id.clone());
                let mut offset = None;
                let mut last = -SATELLITE_ROOM.0;
                for child in &graph.read(cx).model().satellites {
                    if child.parent == host {
                        last += SATELLITE_ROOM.0;
                        if child.id == *item {
                            offset = Some(last);
                        }
                    }
                }
                Some(offset.unwrap_or(last) - last / 2.)
            }
            _ => None,
        };
        let span = |shown: rho_ui_widgets::graph::View| {
            let y = |item| {
                self.laid
                    .spread
                    .corner(item)
                    .map(|corner| shown.shown(self.laid.origin + corner).y)
            };
            let (top, last) = match &selection {
                // The widget places clients around their host, not in the spread.
                Selection::Node(Item::Client(id, _) | Item::MoreClients(id)) => {
                    let top = y(&Item::Machine(id.clone()))?;
                    if let Some(offset) = client_offset {
                        let center =
                            top + (self.laid.spread.card.height.0 / 2. + offset) * shown.zoom();
                        // Keep the two-line name visible too, as in line_holds.
                        return Some((center - shown.zoom(), center + shown.zoom()));
                    }
                    let reach = SATELLITE_ROOM.0 * shown.zoom();
                    (top - reach, top + reach)
                }
                Selection::Node(item) => {
                    let top = y(item)?;
                    (top, top)
                }
                Selection::Edge(a, b) => {
                    let (a, b) = (y(a)?, y(b)?);
                    (a.min(b), a.max(b))
                }
            };
            Some((top, last + self.laid.spread.card.height.0 * shown.zoom()))
        };
        if span(graph.read(cx).view(canvas))
            .is_some_and(|(top, bottom)| top < 0. || bottom > Canvas::room(canvas.view).height.0)
        {
            graph.update(cx, |graph, cx| graph.refit("Fit machines", cx));
        }
        // Even at minimum zoom the tray can be taller than the space
        // above the inspector. Never scroll past the selected card.
        span(graph.read(cx).view(canvas)).map_or(extra, |(top, _)| rems(top.clamp(0., extra.0)))
    }
}

/// What of `length` the graph's box's padding leaves inside it.
fn inside(length: Rems) -> Rems {
    rems((length - PADDING * 2.).0.max(0.))
}

/// Where the page's machines go in `room`, above the canvas's zoom
/// controls, or where they were put: see [`Arranged`].
pub(super) fn arrange(view: &SettingsView, room: Size<Rems>, cx: &App) -> Arranged {
    // At 100% the cards keep clear of the controls, as a fit does.
    let room = Canvas::room(room);
    let (devices, mcp) = (&view.machines.devices, &view.machines.mcp);
    let mesh = view.mesh(cx);
    let ids = machine_ids(cx);
    let this = Item::Machine(MachineId::local());
    let mut others: Vec<Item> = ids
        .iter()
        .skip(1)
        .map(|id| Item::Machine(id.clone()))
        .chain(mesh.peers.iter().map(|(id, _)| Item::Peer(id.clone())))
        .collect();
    others.sort_by_key(|item| item_label(item, &mesh, cx).to_lowercase());
    // Satellites go round their machine's card, above or below it too.
    let satellites_room = if ids
        .iter()
        .any(|id| !devices.listed(id).is_empty() || mcp.has_clients(id))
    {
        SATELLITE_ROOM * 2.
    } else {
        rems(0.)
    };
    // This machine's satellites go on its left where there is room: its
    // clients' names need more.
    let named = mcp.has_clients(&MachineId::local());
    let left = if named {
        SATELLITE_ROOM + CLIENT_LABEL_ROOM
    } else {
        SATELLITE_ROOM
    };
    let spread = place(&this, &others, &mesh, room, satellites_room, left);
    let laid = Places::laid_out(spread, left, cx);
    let labels = left_clear(&this, &laid.spread, &mesh, left)
        .map_or(Labels::OnHover, |holds| Labels::InALine { holds, named });
    Arranged {
        mesh,
        ids,
        laid,
        labels,
    }
}

/// The graph's box, `room` big: the graph of the page's machines on a
/// canvas in it, `selected` shown selected. Selecting a machine, its devices, a
/// client of its MCP server or a link shows it in the inspector; dragging
/// a card moves it, and dragging from a machine's handle links it.
pub(super) fn machine_graph(
    view: &SettingsView,
    arranged: Arranged,
    selected: Option<&Inspected>,
    room: Size<Rems>,
    entity: &WeakEntity<SettingsView>,
    cx: &App,
) -> AnyElement {
    let state = &view.machines.graph;
    let machines_entity = view.machine_list.clone();
    let devices = &view.machines.devices;
    let mcp = &view.machines.mcp;
    let canvas = arranged.canvas(room);
    let Arranged {
        mesh,
        ids,
        laid: Laid {
            spread: placed,
            any_kept,
            ..
        },
        labels,
    } = arranged;
    let any_mesh = view.machines.links.any_links_machines(cx);
    let owing = Rc::new(view.owing(cx));
    let rules = Rc::new(Rules::new(view, &ids, mesh.clone(), cx));
    let listed: HashMap<MachineId, Vec<PairedDevice>> = ids
        .iter()
        .map(|machine| (machine.clone(), devices.listed(machine).to_vec()))
        .collect();
    let has_devices = |machine: &MachineId| !devices.listed(machine).is_empty();
    let shown = mcp.shown(selected, labels, has_devices, entity);
    // A client folded into its machine's count is selected as the count.
    let folded = match selected {
        Some(Inspected::Client(machine, token)) if shown.folded(machine, token) => {
            Some(Selection::Node(Item::MoreClients(machine.clone())))
        }
        _ => None,
    };
    let selection =
        (folded.clone()).or_else(|| selected.and_then(|inspected| selection_of(inspected, &mesh)));
    let spotlight = spotlight(view, selected, &mesh, folded);
    let (render_rules, chip_mesh, connect_rules) =
        (Rc::clone(&rules), Rc::new(mesh), Rc::clone(&rules));
    let (select_view, connect_view, name_view) = (entity.clone(), entity.clone(), entity.clone());
    let on_move = keep_moves(entity.clone());
    let graph = Graph::new(state, Layout::Fixed(placed.spots), canvas)
        .when(matches!(labels, Labels::InALine { .. }), |graph| {
            graph.satellite_side(Item::Machine(MachineId::local()), Side::Left)
        })
        .aria_label("Machines")
        .node_size(placed.card)
        .selected(selection)
        .spotlight(spotlight)
        .render_node(move |item, state, _, cx| match item {
            Item::Machine(id) => {
                let card = Card {
                    id,
                    item: &state,
                    rules: &render_rules,
                    any_mesh,
                    mcp: &shown,
                };
                marked(card.render(machines_entity.read(cx), cx), item, &owing, cx)
            }
            Item::Peer(_) => marked(peer_card(item, &state, &render_rules, cx), item, &owing, cx),
            Item::Devices(id) => {
                let paired = listed.get(id).map_or(&[][..], Vec::as_slice);
                // Named as its machine's clients are, beside them.
                // Zoomed out, the words beside would be too small: on hover
                // instead.
                let named = (labels.named(id) && state.detail() == Detail::Full).then(|| {
                    let (view, selection) = (name_view.clone(), Selection::Node(item.clone()));
                    let select = move |cx: &mut App| inspect_from(&view, &selection, cx);
                    (state.side.unwrap_or(Side::Left), select)
                });
                satellite(id, paired, named, cx)
            }
            Item::Client(machine, name) => shown.client(machine, name, &state, cx),
            Item::MoreClients(machine) => shown.more(machine, &state, cx),
        })
        .render_chip(move |edge, state, _, cx| chip(edge, &state, &chip_mesh, cx))
        .connects_from(rules.handles())
        .can_connect(move |from, to, _| rules.verdict(from, to))
        .on_connect(move |from, to, window, cx| {
            connect(&connect_rules, &connect_view, from, to, window, cx);
        })
        .on_move(on_move)
        .when(any_kept, |graph| {
            graph.tool(reset_button(state.clone(), entity.clone()))
        })
        .on_select(move |selection, _, cx| inspect_from(&select_view, selection, cx));
    framed(graph, room, cx)
}

/// What `selected` lights: a client, its way to the machines it reaches,
/// and its machine's count where it is `folded` into it.
fn spotlight(
    view: &SettingsView,
    selected: Option<&Inspected>,
    mesh: &Mesh,
    folded: Option<Selection<Item>>,
) -> Option<Spotlight<Item>> {
    let Some(Inspected::Client(machine, token)) = selected else {
        return None;
    };
    let mut spotlight = view.client_spotlight(machine, token, mesh)?;
    spotlight.lit.extend(folded);
    Some(spotlight)
}

/// Keeps where a card was let go, and shows it there in `view`.
fn keep_moves(view: WeakEntity<SettingsView>) -> impl Fn(&Item, Point<f32>, &mut App) {
    move |item, by, cx| {
        Places::keep(item, by, cx);
        let _ = view.update(cx, |_, cx| cx.notify());
    }
}

/// The button that forgets where every card was put, which shows while
/// any card stands where it was put: the graph is the spread again, fit to
/// the view.
fn reset_button(state: Entity<GraphState<Item>>, view: WeakEntity<SettingsView>) -> Button {
    Button::new("graph-reset")
        .ghost()
        .small()
        .icon(Lucide::RotateCcw)
        .tooltip("Reset layout")
        .accessibility_label("Reset layout")
        .on_click(move |_, _, cx| {
            Places::reset(cx);
            state.update(cx, |state, cx| state.refit("Layout reset", cx));
            let _ = view.update(cx, |_, cx| cx.notify());
        })
}

/// How many of `this` machine's satellites, `room` wide, a line on its
/// left holds, where they go there: all its links run to its right, as
/// where few machines stand in their slots, and its card leaves them room
/// there inside the graph's box, across and for at least [`mcp::FANNED`]
/// of them down ([`line_holds`]).
fn left_clear(this: &Item, placed: &Spread<Item>, mesh: &Mesh, room: Rems) -> Option<usize> {
    let corner = placed.corner(this)?;
    let holds = line_holds(corner.y, placed);
    let links_right = mesh.links_of(this).all(|(link, far)| {
        placed
            .corner(&link.ends[far])
            .is_some_and(|other| other.x > corner.x)
    });
    // A pixel's slack: where the cards were put, the leftmost stands just
    // `room` from the world's edge, give or take a rounding.
    let clear = corner.x + PIXEL >= room.0;
    (links_right && clear && holds >= mcp::FANNED).then_some(holds)
}

/// How many satellites a line beside a card whose top is `top` rems down
/// `placed`'s canvas holds. The widget clips at the canvas edge, before
/// the frame's padding. The line is centred on the card, one satellite
/// and gap per step, with half a two-line label at each end.
fn line_holds(top: f32, placed: &Spread<Item>) -> usize {
    let above = top + placed.card.height.0 / 2.;
    let below = placed.canvas.height.0 - above;
    let span = (above.min(below) - 1.) * 2.;
    if span < 0. {
        return 0;
    }
    // One satellite, then one more for each step the span holds.
    let (mut holds, mut taken) = (1, SATELLITE_ROOM.0);
    while taken <= span {
        holds += 1;
        taken += SATELLITE_ROOM.0;
    }
    holds
}

/// What selecting `selection` in the graph shows in the inspector: a
/// machine's devices show the machine.
/// Shows `selection` in `view`'s inspector, as selecting it in the graph
/// does.
fn inspect_from(view: &WeakEntity<SettingsView>, selection: &Selection<Item>, cx: &mut App) {
    let inspected = inspected_of(selection);
    let _ = view.update(cx, |this, cx| this.inspect(Some(inspected), cx));
}

fn inspected_of(selection: &Selection<Item>) -> Inspected {
    match selection {
        Selection::Node(Item::Machine(id) | Item::Devices(id)) => Inspected::Machine(id.clone()),
        Selection::Node(Item::Peer(id)) => Inspected::Peer(id.clone()),
        Selection::Node(Item::Client(machine, token)) => {
            Inspected::Client(machine.clone(), token.clone())
        }
        Selection::Node(Item::MoreClients(machine)) => Inspected::Clients(machine.clone()),
        Selection::Edge(a, b) => Inspected::Link([a.clone(), b.clone()]),
    }
}

/// What `inspected` selects in the graph, by the links in `mesh`.
fn selection_of(inspected: &Inspected, mesh: &Mesh) -> Option<Selection<Item>> {
    match inspected {
        Inspected::Machine(id) => Some(Selection::Node(Item::Machine(id.clone()))),
        Inspected::Peer(id) => Some(Selection::Node(Item::Peer(id.clone()))),
        Inspected::Link([a, b]) => mesh
            .between(a, b)
            .map(|link| Selection::Edge(link.ends[0].clone(), link.ends[1].clone())),
        Inspected::Client(machine, token) => Some(Selection::Node(Item::Client(
            machine.clone(),
            token.clone(),
        ))),
        Inspected::Clients(machine) => Some(Selection::Node(Item::MoreClients(machine.clone()))),
        Inspected::AddMachine | Inspected::SetUp(_) | Inspected::Sync => None,
    }
}

/// The graph's box, `room` big, its padding around the canvas.
fn framed(graph: Graph<Item>, room: Size<Rems>, cx: &App) -> AnyElement {
    v_flex()
        .id("machine-graph")
        .test_support()
        .w_full()
        .h(room.height)
        .flex_shrink_0()
        .p(PADDING)
        .rounded(cx.theme().radius)
        .bg(cx.theme().tokens.group_box)
        .child(
            div()
                .id("machine-canvas")
                .test_support()
                .size_full()
                .child(graph),
        )
        .into_any_element()
}

/// The widest a chip's words are, so one that names a machine stays between
/// two cards side by side.
const CHIP_WORDS_WIDTH: Rems = rems(6.);

/// A link's chip: which ways it lets sessions be driven, and
/// [`chip_words`] unless zoomed out; in the ring colour while selected or on a selected
/// client's way, the danger colour while it needs attention.
fn chip(edge: &Edge<Item>, state: &ItemState, mesh: &Mesh, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let Some(link) = mesh.between(&edge.a, &edge.b) else {
        return div().into_any_element();
    };
    let words = chip_words(link, mesh, cx);
    let sessions = |index| link.kept(index).grant().is_none_or(|grant| grant.sessions);
    let icon = if link.asleep() {
        Lucide::Moon
    } else {
        match (sessions(0), sessions(1)) {
            // What end 1 keeps says what end 0 may do there, so end 0
            // drives end 1 alone: the arrow points from 0 to 1.
            (false, true) => Lucide::ArrowRight,
            (true, false) => Lucide::ArrowLeft,
            (true, true) => Lucide::ArrowLeftRight,
            // Each may only see the other's sessions.
            (false, false) => Lucide::Eye,
        }
    };
    let lit = state.selected || state.emphasis == Emphasis::Lit;
    let color = match (lit, edge.tone) {
        (true, _) => theme.ring,
        (false, Tone::Danger) => theme.danger,
        (false, _) => theme.muted_foreground,
    };
    let border = if state.selected || state.focused {
        theme.ring
    } else {
        theme.border
    };
    Tag::custom(theme.background, color, border)
        .small()
        .cursor_pointer()
        .child(
            h_flex()
                .gap_1()
                .child(Icon::new(icon).xsmall())
                // Zoomed out, the icon alone: its colour says the link is in
                // trouble, and the words are in its label.
                .when(state.detail() == Detail::Full, |chip| {
                    chip.child(div().max_w(CHIP_WORDS_WIDTH).truncate().child(words))
                }),
        )
        .into_any_element()
}

/// A machine's card.
struct Card<'a> {
    id: &'a MachineId,
    item: &'a ItemState,
    rules: &'a Rules,
    /// Whether a machine's Rho links machines, so one whose can't is
    /// worth saying so of.
    any_mesh: bool,
    /// What the graph shows of the machines' MCP servers: its tag, and
    /// whether a client of its server is selected.
    mcp: &'a McpShown,
}

impl Card<'_> {
    /// The card: the machine's icon, marked as its row marks it, and its
    /// name, with an MCP tag while it serves MCP, over how it is doing.
    /// During a drag, a machine that can't take the link says why instead,
    /// and one already linked says so. In the ring colour while a client
    /// of its MCP server is selected.
    fn render(self, machines: &Machines, cx: &App) -> AnyElement {
        let Self {
            id,
            item,
            rules,
            any_mesh,
            mcp,
        } = self;
        let theme = cx.theme();
        let state = list::state(machines, id, cx);
        let this = Item::Machine(id.clone());
        let asleep = matches!(state, State(Presence::Asleep(_)));
        let linkable = rules.linkable.get(&this).map(|(linkable, _)| linkable);
        let refused = matches!(item.connect, Some(ConnectRole::Target(Verdict::Refuse(_))));
        let too_old = state.online() && matches!(linkable, Some(Linkable::TooOld)) && any_mesh;
        let (words, color): (Option<SharedString>, Hsla) = match &item.connect {
            Some(ConnectRole::Target(Verdict::Refuse(why))) => {
                (Some(why.clone()), theme.muted_foreground)
            }
            _ if too_old => (Some("Update Rho to link".into()), theme.warning),
            _ if state.online() && id.is_local() => {
                (THIS_MACHINE_TAG.map(Into::into), state.text_color(cx))
            }
            _ => (state.words().map(Into::into), state.text_color(cx)),
        };
        // Zoomed out, one line, as two don't fit: the name, in the colour of
        // a warning, of what is wrong or of sleep where there is one, which
        // the line says on hover; while a drop here is refused, why instead.
        // The status is the icon's mark, and the whole of it is in the
        // card's label.
        let brief = item.detail() == Detail::Brief;
        let named = !(brief && refused);
        let flag = brief && (too_old || state.wrong() || asleep);
        let flagged = words
            .clone()
            .filter(|_| flag)
            .map(|words| (color, words_tip(words)));
        let words = words.filter(|_| !brief || refused);
        let icon = cx.global::<Settings>().icon(id);
        let mark = if asleep {
            StatusMark::new(
                Icon::new(icon).with_size(IconSize::Medium),
                Mark::Icon(Lucide::Moon, theme.muted_foreground),
            )
            .into_any_element()
        } else {
            icon.with_status(IconSize::Medium, state.color(cx))
                .into_any_element()
        };
        let name = div()
            .id(SharedString::from(format!("machine-node-name-{id}")))
            .min_w_0()
            .truncate()
            .text_size(item.legible(NAME_TEXT))
            .font_weight(FontWeight::MEDIUM)
            .when(asleep, |name| name.text_color(theme.muted_foreground))
            .when_some(flagged, |name, (color, tip)| {
                name.text_color(color).tooltip(tip)
            })
            .child(list::label(id, cx));
        frame(item, Border::Solid, cx)
            .when(mcp.via(id), |card| card.border_color(theme.ring))
            .when(refused, |card| card.opacity(0.5))
            // The name shrinks less than its card, so it takes room here.
            .when(brief, gpui_kit::Styled::pr_1)
            .child(mark)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .when(named, |lines| {
                        lines.child(
                            h_flex()
                                .min_w_0()
                                .gap_1p5()
                                .child(name)
                                .children(mcp.tag(id, cx)),
                        )
                    })
                    .children(words.map(|words| status(id.as_str(), words, color, item))),
            )
            .into_any_element()
    }
}

/// `item`'s card, with a warning clock on its corner while `owing` names
/// its machine, as yet to make a revoke or a removal another machine sent
/// everywhere.
fn marked(card: AnyElement, item: &Item, owing: &[DaemonId], cx: &App) -> AnyElement {
    let daemon = match item {
        Item::Machine(id) => crate::machines::KnownDaemons::of(id, cx),
        Item::Peer(daemon) => Some(daemon.clone()),
        Item::Devices(_) | Item::Client(..) | Item::MoreClients(_) => None,
    };
    let Some(daemon) = daemon.filter(|daemon| owing.contains(daemon)) else {
        return card;
    };
    // Kit's badge can't be sized: a one-cell grid stretches it, and so
    // the card, to the node.
    div()
        .id(SharedString::from(format!("machine-owes-{daemon}")))
        .test_support()
        .size_full()
        .grid()
        .grid_cols(1)
        .grid_rows(1)
        .child(
            Badge::new()
                .icon(Icon::new(Lucide::Clock))
                .color(cx.theme().warning)
                .child(card),
        )
        .into_any_element()
}

/// A tooltip that says `words`.
fn words_tip(words: SharedString) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| Tooltip::new(words.clone()).build(window, cx)
}

/// A card's status line, `words` in `color`, whose whole shows on hover;
/// legible at `item`'s zoom.
fn status(id: &str, words: SharedString, color: Hsla, item: &ItemState) -> impl IntoElement {
    let tip = words_tip(words.clone());
    div()
        .id(SharedString::from(format!("machine-node-state-{id}")))
        .test_support()
        .aria_label(words.clone())
        .truncate()
        .text_size(item.legible(STATUS_TEXT))
        .text_color(color)
        .tooltip(tip)
        .child(words)
}

/// How a card's border is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Border {
    Solid,
    /// For a machine Rho UI doesn't have.
    Dashed,
}

/// The box every card is: bordered, in the ring colour while selected or
/// focused, `border` drawn so. Its fill lets nothing through, whatever the
/// theme: the links run under it from centre to centre, and would strike its
/// name through.
fn frame(item: &ItemState, border_style: Border, cx: &App) -> gpui_kit::Div {
    let dashed = border_style == Border::Dashed;
    let theme = cx.theme();
    let border = if item.selected || item.focused {
        theme.ring
    } else {
        theme.border
    };
    h_flex()
        .size_full()
        .px_2()
        .gap_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(border)
        .when(dashed, gpui_kit::Styled::border_dashed)
        .bg(theme.background)
        .when(item.selected, |card| {
            card.bg(theme.background.blend(theme.secondary))
        })
        .when(!item.selected, |card| {
            card.hover(|style| style.bg(theme.background.blend(theme.list_hover)))
        })
        .cursor_pointer()
}

/// The card of a machine linked with one in Rho UI, which Rho UI doesn't
/// have: its name, said so, outlined.
fn peer_card(item: &Item, state: &ItemState, rules: &Rules, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let name = rules
        .linkable
        .get(item)
        .map_or_else(SharedString::default, |(_, name)| name.clone());
    let Item::Peer(daemon) = item else {
        return div().into_any_element();
    };
    let linked = rules
        .mesh
        .links_of(item)
        .any(|(link, _)| !matches!(link.state(), LinkState::Unlinked { .. }));
    frame(state, Border::Dashed, cx)
        .child(Icon::new(Lucide::Server).text_color(theme.muted_foreground))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(state.legible(NAME_TEXT))
                        .font_weight(FontWeight::MEDIUM)
                        .child(name),
                )
                .when(state.detail() == Detail::Full, |card| {
                    card.child(status(
                        &format!("peer-{daemon}"),
                        if linked {
                            "Linked, not added"
                        } else {
                            "Unlinked"
                        }
                        .into(),
                        theme.muted_foreground,
                        state,
                    ))
                }),
        )
        .into_any_element()
}

/// `since`, a Unix time, as the page says a time: today's time, or an
/// earlier day's date.
pub(super) fn clock(since: u64) -> String {
    time::day_of(web_time::UNIX_EPOCH + web_time::Duration::from_secs(since))
}

/// The satellite of `machine`'s `paired` devices: the device's
/// icon, marked green while it is connected, or how many there are, green
/// while one is; what they are shows on hover, or beside it on its side
/// where it is `named`, which selects it as the satellite does.
fn satellite(
    machine: &MachineId,
    paired: &[PairedDevice],
    named: Option<(Side, impl Fn(&mut App) + 'static)>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let status = if paired.iter().any(|paired| paired.device.connected) {
        theme.success
    } else {
        theme.muted_foreground
    };
    let now = time::now_unix();
    let tip: SharedString = paired
        .iter()
        .map(|paired| devices::spoken(&paired.device, &devices::seen(&paired.device, now)))
        .collect::<Vec<_>>()
        .join("\n")
        .into();
    // A device's icon is marked as a machine's is; a count, which the mark
    // would cover, is in green instead.
    let mark = match paired {
        [one] => StatusMark::new(
            Icon::new(devices::icon(&one.device)).small(),
            Mark::Dot(status),
        )
        .into_any_element(),
        all => div()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(status)
            .child(all.len().to_string())
            .into_any_element(),
    };
    let base = div()
        .id(ElementId::from(Item::Devices(machine.clone())))
        .relative()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .cursor_pointer()
        .child(mark);
    let Some((side, select)) = named else {
        return base
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .into_any_element();
    };
    let id = SharedString::from(format!("machine-devices-label-{machine}"));
    base.child(mcp::beside(
        id,
        &device_lines(paired, now),
        side,
        select,
        cx,
    ))
    .into_any_element()
}

/// What a machine's `paired` devices' satellite says, as of `now`: the
/// device and whether it is connected or when it was last seen, or how
/// many there are. Its words beside it are these lines; its spoken label,
/// them joined.
fn device_lines(paired: &[PairedDevice], now: i64) -> Vec<String> {
    match paired {
        [one] => vec![one.device.name.clone(), devices::seen(&one.device, now)],
        all => vec![format!("{} devices", all.len())],
    }
}
