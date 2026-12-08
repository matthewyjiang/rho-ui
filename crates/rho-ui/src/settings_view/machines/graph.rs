//! The Machines page's graph, the other view of the machines beside the
//! list: every machine the settings list is a node, with its icon, its
//! name and how it is doing, as its row in the list says it, and the
//! devices paired with it are its satellite. Selecting a machine, or its
//! devices, shows the machine in the inspector, as picking its row does,
//! so the two views share one selection. Machines aren't linked to each
//! other yet, so the graph has no edges.
//!
//! The graph is a column beside the inspector, too narrow for a ring of
//! cards around this machine: a card each side of it would cover it. So
//! the cards stand in one column, this machine's first, each machine's
//! devices on its left ([`place`]).

use std::collections::HashMap;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    badge::Badge, h_flex, tooltip::Tooltip, v_flex, ActiveTheme as _, Icon, Sizable as _,
    Size as IconSize,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, rems, AnyElement, App, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Point, Rems, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, WeakEntity,
};
use rho_ui_core::PairedDevice;
use rho_ui_widgets::graph::{
    Graph, GraphModel, GraphState, ItemState, Layout, Node, Satellite, Selection, Side,
};

use super::devices::{self, DeviceFields};
use super::list::{self, State};
use super::{Inspected, SettingsView};
use crate::machines::{Connection, MachineId, Machines, RemoteMachine};
use crate::settings::Settings;
use crate::time;

/// A machine's card: its icon, and its name over how it is doing, 160 by
/// 44 pixels, what the graph has beside room for its devices. The longest
/// state, "Unreachable since 12:34", may not fit: its whole shows on hover.
const CARD: Size<Rems> = Size {
    width: rems(WIDTH.0 - DEVICE_ROOM.0),
    height: rems(2.75),
};

/// The graph's width inside its padding. Its box is as wide as the list,
/// so the inspector beside it stays put when the view changes.
const WIDTH: Rems = rems(list::WIDTH.0 - 2. * PADDING.0);

/// Room for a card's devices beside it: the graph widget's 1 rem between
/// a node and its satellites, a satellite's default 1.875 rems across, and
/// a little to spare.
const DEVICE_ROOM: Rems = rems(3.);

/// Between one card and the next, 16 pixels: ten machines, 600 pixels in
/// all, fit beside the inspector in a 1000 pixel tall window.
const APART: Rems = rems(1.);

/// Between the graph's edge and the cards.
const PADDING: Rems = rems(0.5);

/// An item of the graph: a machine, or the devices paired with it. Its
/// element ID is `machine-node-{machine}`, with `=devices` after it for
/// the devices, inside the graph's own naming ([`Selection::element_id`]).
/// `=` keeps them apart, as no host has one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Item {
    /// A machine's card.
    Machine(MachineId),
    /// The devices paired with the machine, as one satellite.
    Devices(MachineId),
}

impl Item {
    /// The machine the item is, or whose devices it is.
    fn machine(&self) -> &MachineId {
        match self {
            Self::Machine(machine) | Self::Devices(machine) => machine,
        }
    }
}

impl From<Item> for ElementId {
    fn from(item: Item) -> Self {
        let name = match item {
            Item::Machine(machine) => format!("machine-node-{machine}"),
            Item::Devices(machine) => format!("machine-node-{machine}=devices"),
        };
        Self::Name(name.into())
    }
}

/// The element ID of `item`'s element, which tests find it by.
#[cfg(test)]
pub(crate) fn element_id(item: Item) -> ElementId {
    Selection::Node(item).element_id()
}

impl SettingsView {
    /// Shows the machines the settings list now in the graph, with the
    /// devices last read of each, as after a machine came, went or was
    /// renamed, or a read of its devices landed.
    pub(super) fn sync_graph(&self, cx: &mut App) {
        let model = model(&self.machines.devices, cx);
        self.machines
            .graph
            .update(cx, |state, cx| state.set_model(model, cx));
    }
}

/// A node for every machine the settings list, this machine first, each
/// named as its row is to assistive technology, and a satellite for the
/// devices last read of each that has any.
fn model(devices: &DeviceFields, cx: &App) -> GraphModel<Item> {
    let settings = cx.global::<Settings>();
    let machines: Vec<MachineId> = std::iter::once(MachineId::local())
        .chain(settings.machines.iter().map(RemoteMachine::id))
        .collect();
    let now = time::now_unix();
    let satellites = machines
        .iter()
        .filter_map(|machine| {
            let label = match devices.listed(machine) {
                [] => return None,
                [paired] => devices::spoken(&paired.device, &devices::seen(&paired.device, now)),
                all => format!("{} devices", all.len()),
            };
            let parent = Item::Machine(machine.clone());
            Some(Satellite::new(
                Item::Devices(machine.clone()),
                parent,
                label,
            ))
        })
        .collect();
    let nodes = machines
        .into_iter()
        .map(|id| {
            let label = list::spoken_label(&id, cx);
            Node::new(Item::Machine(id), label)
        })
        .collect();
    GraphModel {
        nodes,
        edges: Vec::new(),
        satellites,
    }
}

/// The graph's column, as tall as what it stands beside: the graph of
/// `state` in its middle, `picked` shown as the
/// machine the inspector holds; selecting another, or its devices, shows
/// the machine there. `machines` says how each is doing, and `devices`
/// what each device is.
pub(super) fn machine_graph(
    state: &Entity<GraphState<Item>>,
    machines: &Entity<Machines>,
    picked: Option<&MachineId>,
    devices: &DeviceFields,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> impl IntoElement {
    let nodes = &state.read(cx).model().nodes;
    let (places, height) = place(nodes.len().saturating_sub(1));
    let spots: HashMap<Item, Point<f32>> = nodes
        .iter()
        .map(|node| node.id.clone())
        .zip(places)
        .collect();
    let listed: HashMap<MachineId, Vec<PairedDevice>> = nodes
        .iter()
        .map(|node| {
            let machine = node.id.machine();
            (machine.clone(), devices.listed(machine).to_vec())
        })
        .collect();
    let (machines, view) = (machines.clone(), view.clone());
    let graph = Graph::new(state, Layout::Fixed(spots))
        .aria_label("Machines")
        .node_size(CARD)
        .selected(picked.map(|id| Selection::Node(Item::Machine(id.clone()))))
        .satellite_side(Side::Left)
        .render_node(move |item, state, _, cx| match item {
            Item::Machine(id) => card(id, &state, machines.read(cx), cx),
            Item::Devices(id) => {
                let paired = listed.get(id).map_or(&[][..], Vec::as_slice);
                satellite(item, paired, cx)
            }
        })
        .on_select(move |selection, _, cx| {
            if let Selection::Node(item) = selection {
                let id = item.machine().clone();
                let _ = view.update(cx, |this, cx| this.inspect(Inspected::Machine(id), cx));
            }
        });
    v_flex()
        .id("machine-graph")
        .test_support()
        .w(list::WIDTH)
        .flex_shrink_0()
        .self_stretch()
        .justify_center()
        .p(PADDING)
        .rounded(cx.theme().radius)
        .bg(cx.theme().tokens.group_box)
        .child(div().w_full().h(height).child(graph))
}

/// Where this machine and each of `others` other machines go, top to
/// bottom, and how tall that makes the graph: one column on the right,
/// clear of the devices on the left, this machine first, the cards
/// [`APART`].
fn place(others: usize) -> (Vec<Point<f32>>, Rems) {
    if others == 0 {
        return (vec![point(1., 0.5)], CARD.height);
    }
    let spots = (0..=others)
        .map(|row| point(1., count(row) / count(others)))
        .collect();
    let height = CARD.height.0 * count(others + 1) + APART.0 * count(others);
    (spots, rems(height))
}

/// A count of machines as a float, far below where `f32` loses whole
/// numbers.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "counts of machines on screen, far below 2^24"
)]
fn count(things: usize) -> f32 {
    things as f32
}

/// The satellite `item` of a machine's `paired` devices: the device's
/// icon, marked green while it is connected, or how many there are, green
/// while one is; what they are shows on hover.
fn satellite(item: &Item, paired: &[PairedDevice], cx: &App) -> AnyElement {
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
        [one] => Badge::new()
            .dot()
            .color(status)
            .child(Icon::new(devices::icon(&one.device)).small())
            .into_any_element(),
        all => div()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(status)
            .child(all.len().to_string())
            .into_any_element(),
    };
    div()
        .id(ElementId::from(item.clone()))
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .cursor_pointer()
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(mark)
        .into_any_element()
}

/// Machine `id`'s card: its icon, marked as its row marks it, and its name
/// over how it is doing, if the page knows. This machine says so while it
/// is online, which its mark says too: the card has no room for both.
fn card(id: &MachineId, item: &ItemState, machines: &Machines, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let state = list::state(machines, id);
    let words: Option<SharedString> = match state {
        State::Link(Connection::Connected) if id.is_local() => Some("This machine".into()),
        _ => state.words().map(Into::into),
    };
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
        .bg(theme.background)
        .when(item.selected, |card| card.bg(theme.secondary))
        .when(!item.selected, |card| {
            card.hover(|style| style.bg(theme.secondary_hover))
        })
        .cursor_pointer()
        .child(
            cx.global::<Settings>()
                .icon(id)
                .with_status(IconSize::Medium, state.color(cx)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(list::label(id, cx)),
                )
                .children(words.map(|words| {
                    let tip = words.clone();
                    div()
                        .id(SharedString::from(format!("machine-node-state-{id}")))
                        .test_support()
                        .aria_label(words.clone())
                        .truncate()
                        .text_xs()
                        .text_color(state.text_color(cx))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .child(words)
                })),
        )
        .into_any_element()
}
