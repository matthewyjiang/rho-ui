//! Drawing a graph: the canvas of lines, and above it an element for each
//! satellite, edge chip and node, each centred on where
//! [`Placement::locate`](super::layout::Placement::locate) puts it.

use std::{cell::Cell, collections::HashMap, hash::Hash, rc::Rc};

use gpui_kit::{
    base::ObservedElement, canvas, component::ActiveTheme as _, div, prelude::*, relative, rems,
    App, Div, ElementId, EntityId, Point, Role, SharedString, Stateful, TestSupportExt as _,
    Window,
};

use super::{
    behavior::{Behavior, Frame},
    layout::{Placement, Spot},
    paint::{self, Ink, Palette},
    state::Item,
    Edge, Graph, ItemState, RenderChip, RenderItem, Satellite, Selection,
};

/// An item's element, which tests can find.
type ItemElement = ObservedElement<Stateful<Div>>;

/// One frame of a graph: what it draws and the owner's choices.
struct Scene<Id: 'static> {
    graph: EntityId,
    behavior: Rc<Behavior<Id>>,
    selected: Option<Selection<Id>>,
    render_node: Rc<RenderItem<Id>>,
    palette: Palette,
}

impl<Id: Clone + Eq + Hash + Into<ElementId> + 'static> RenderOnce for Graph<Id> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.state.read(cx);
        let placement = Placement::new(
            &state.model,
            &self.layout,
            self.node_size,
            self.satellite_size,
        );
        let inset = placement.inset();
        let model = state.model.clone();
        let labels = Rc::clone(&state.labels);
        let theme = cx.theme();
        let scene = Scene {
            graph: self.state.entity_id(),
            behavior: Rc::new(Behavior {
                frame: Frame {
                    placement,
                    bounds: Cell::new(None),
                },
                on_select: self.on_select,
            }),
            selected: self.selected,
            render_node: self.render_node.unwrap_or_else(|| label_only(labels)),
            palette: Palette {
                edge: theme.muted_foreground,
                tether: theme.border,
                danger: theme.danger,
                selected: theme.ring,
            },
        };

        let satellites: Vec<_> = model
            .satellites
            .iter()
            .filter_map(|each| scene.satellite(each, self.satellite_size, window, cx))
            .collect();
        let chips: Vec<_> = self.render_chip.map_or_else(Vec::new, |render_chip| {
            let chip = |edge| scene.chip(edge, &*render_chip, window, cx);
            model.edges.iter().filter_map(chip).collect()
        });
        let nodes: Vec<_> = model
            .nodes
            .iter()
            .filter_map(|node| scene.node(&node.id, &node.label, self.node_size, window, cx))
            .collect();
        div()
            .id(("graph", scene.graph))
            .role(Role::ListBox)
            .when_some(self.label, StatefulInteractiveElement::aria_label)
            .relative()
            .size_full()
            .child(scene.lines(model.edges, model.satellites))
            .child(
                div()
                    .absolute()
                    .top(inset.height)
                    .bottom(inset.height)
                    .left(inset.width)
                    .right(inset.width)
                    .children(satellites)
                    .children(chips)
                    .children(nodes),
            )
    }
}

/// The renderer of an owner that gives none: each item's label.
fn label_only<Id: Eq + Hash + 'static>(
    labels: Rc<HashMap<Id, SharedString>>,
) -> Rc<RenderItem<Id>> {
    Rc::new(move |id: &Id, _: ItemState, _: &mut Window, _: &mut App| {
        div()
            .size_full()
            .child(labels.get(id).cloned().unwrap_or_default())
            .into_any_element()
    })
}

/// An empty box at `spot` plus `offset` rems, which its child overflows
/// evenly on every side, so the child is centred there.
fn anchor((spot, offset): (Spot, Point<f32>)) -> Div {
    div()
        .absolute()
        .size_0()
        .flex()
        .items_center()
        .justify_center()
        .left(relative(spot.x))
        .top(relative(spot.y))
        .ml(rems(offset.x))
        .mt(rems(offset.y))
}

impl<Id: Clone + Eq + Hash + Into<ElementId> + 'static> Scene<Id> {
    fn item_state(&self, item: &Item<Id>) -> ItemState {
        ItemState {
            selected: self.selected.as_ref() == Some(&item.selection()),
        }
    }

    /// The element every item is: its identity and label, shown selected
    /// or not, which a click selects.
    fn item(&self, item: &Item<Id>, label: SharedString, state: &ItemState) -> ItemElement {
        let behavior = Rc::clone(&self.behavior);
        let activated = item.clone();
        div()
            .id(item.element_id())
            .relative()
            .flex_none()
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(state.selected)
            .test_support()
            .on_click(move |_, window, cx| behavior.activate(&activated, window, cx))
    }

    fn satellite(
        &self,
        satellite: &Satellite<Id>,
        size: gpui_kit::Rems,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Div> {
        let item = Item::Satellite(satellite.id.clone());
        let at = self.behavior.frame.placement.locate(&item)?;
        let state = self.item_state(&item);
        let element = self.item(&item, satellite.label.clone(), &state);
        let content = (self.render_node)(&satellite.id, state, window, cx);
        Some(anchor(at).child(element.size(size).child(content)))
    }

    fn chip(
        &self,
        edge: &Edge<Id>,
        render_chip: &RenderChip<Id>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Div> {
        let item = Item::Edge(edge.a.clone(), edge.b.clone());
        let at = self.behavior.frame.placement.locate(&item)?;
        let state = self.item_state(&item);
        let element = self.item(&item, edge.label.clone(), &state);
        let content = render_chip(edge, state, window, cx);
        Some(anchor(at).child(element.child(content)))
    }

    fn node(
        &self,
        id: &Id,
        label: &SharedString,
        size: gpui_kit::Size<gpui_kit::Rems>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Div> {
        let item = Item::Node(id.clone());
        let at = self.behavior.frame.placement.locate(&item)?;
        let state = self.item_state(&item);
        let element = self
            .item(&item, label.clone(), &state)
            .w(size.width)
            .h(size.height);
        let content = (self.render_node)(id, state, window, cx);
        Some(anchor(at).child(element.child(content)))
    }

    /// The canvas: tethers, then edges.
    fn lines(&self, edges: Vec<Edge<Id>>, satellites: Vec<Satellite<Id>>) -> impl IntoElement {
        let selected = self.selected.clone();
        let palette = self.palette;
        let (measure, painter) = (Rc::clone(&self.behavior), Rc::clone(&self.behavior));
        canvas(
            move |bounds, _, _| measure.frame.bounds.set(Some(bounds)),
            move |_, (), window, _| {
                let rem = window.rem_size();
                let frame = &painter.frame;
                let node = |id: &Id| frame.center(&Item::Node(id.clone()), rem);
                for each in &satellites {
                    let satellite = frame.center(&Item::Satellite(each.id.clone()), rem);
                    if let (Some(from), Some(to)) = (node(&each.parent), satellite) {
                        paint::tether(from, to, palette, window);
                    }
                }
                for edge in &edges {
                    if let (Some(from), Some(to)) = (node(&edge.a), node(&edge.b)) {
                        let selection = Selection::Edge(edge.a.clone(), edge.b.clone());
                        let ink = if selected.as_ref() == Some(&selection) {
                            Ink::Selected
                        } else {
                            Ink::Tone(edge.tone)
                        };
                        paint::edge(from, to, edge.line, ink, palette, window);
                    }
                }
            },
        )
        .absolute()
        .size_full()
    }
}
