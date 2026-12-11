//! Drawing a graph: the canvas of lines, and above it an element for each
//! satellite, edge chip and node, each centred on where
//! [`Placement::locate`](super::layout::Placement::locate) puts it; all on
//! a canvas, panned and zoomed ([`pan_zoom`]).

mod pan_zoom;
mod zoom;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    hash::Hash,
    rc::Rc,
    sync::Arc,
};

use gpui_kit::{
    base::ObservedElement,
    canvas,
    component::{live_region::LiveRegion, ActiveTheme as _},
    div,
    prelude::*,
    relative, rems, App, Context, Div, DragMoveEvent, ElementId, Entity, EntityId, FocusHandle,
    Hsla, MouseButton, Pixels, Point, Rems, Role, SharedString, Size, Stateful,
    TestSupportExt as _, Window,
};

use super::{
    behavior::{Behavior, Drawn, Frame},
    layout::{Placement, Spot, HANDLE_HIT, HANDLE_SIZE},
    nav::Direction,
    paint::{self, Ink, Palette, FADED},
    state::{By, Chips, Connecting, Item},
    Cancel, Connect, ConnectRole, Edge, Emphasis, FocusDown, FocusLeft, FocusRight, FocusUp, Graph,
    ItemState, RenderChip, RenderItem, Satellite, Selection, Spotlight, Verdict, CONTEXT,
};

/// The group every node's element is in, for its handle's hover style.
const NODE_GROUP: &str = "graph-node";

/// The group of a node's handle, which shows while hovered itself, as half
/// of it is outside the node.
const HANDLE_GROUP: &str = "graph-handle";

/// What a drag on a node's body carries: the node, and the graph it is
/// in, so another graph ignores it.
#[derive(Debug, Clone)]
struct MoveDrag<Id> {
    id: Id,
    graph: EntityId,
}

impl<Id> MoveDrag<Id> {
    /// Whether the drag started in `graph`.
    fn is_from(&self, graph: EntityId) -> bool {
        self.graph == graph
    }
}

/// What a drag from a node's handle carries: the node, and the graph it
/// is in, so another graph ignores it.
#[derive(Debug, Clone)]
struct ConnectDrag<Id> {
    from: Id,
    graph: EntityId,
}

impl<Id> ConnectDrag<Id> {
    /// Whether the drag started in `graph`.
    fn is_from(&self, graph: EntityId) -> bool {
        self.graph == graph
    }
}

/// What a connect, move or pan drag shows under the pointer: nothing, as
/// the rubber band, the moving node or the moving canvas is the drag's
/// mark. A connect's or a move's lives as long as the drag, so its release
/// ends a connect whose drag ended off every drop target, or ends a move
/// and reports it.
#[derive(Debug)]
struct DragMark;

/// A drag's mark, which tells `behavior` the drag ended through `end` once
/// it is let go.
fn drag_mark<Id: Clone + Eq + Hash + 'static>(
    behavior: Rc<Behavior<Id>>,
    end: fn(&Behavior<Id>, &mut App),
    cx: &mut App,
) -> Entity<DragMark> {
    cx.new(|cx| {
        cx.on_release(move |_, cx| end(&behavior, cx)).detach();
        DragMark
    })
}

impl Render for DragMark {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        div()
    }
}

/// An item's element, which tests can find.
type ItemElement = ObservedElement<Stateful<Div>>;

/// One frame of a graph: what it draws and the owner's choices.
struct Scene<Id: 'static> {
    graph: EntityId,
    behavior: Rc<Behavior<Id>>,
    focus: HashMap<Item<Id>, FocusHandle>,
    focused: Option<Item<Id>>,
    selected: Option<Selection<Id>>,
    spotlight: Option<Spotlight<Id>>,
    connecting: Option<Connecting<Id>>,
    /// Whether a node is being moved, which hides every connect's handle.
    moving: bool,
    render_node: Rc<RenderItem<Id>>,
    /// The nodes that show a connect's handle; `None` for every node.
    connects_from: Option<HashSet<Id>>,
    theme: Theme,
    /// The canvas's zoom.
    zoom: f32,
}

/// The theme's colours the graph draws with, read once a frame.
#[derive(Clone, Copy)]
struct Theme {
    lines: Palette,
    drop_target: Hsla,
    background: Hsla,
    radius: Pixels,
}

impl Theme {
    fn read(cx: &App) -> Self {
        let theme = cx.theme();
        Self {
            lines: Palette {
                edge: theme.muted_foreground,
                tether: theme.border,
                danger: theme.danger,
                selected: theme.ring,
            },
            drop_target: theme.drop_target,
            background: theme.background,
            radius: theme.radius,
        }
    }

    /// A tint over a node that would take a connect's drop.
    fn drop_tint<S: Styled>(self, styled: S) -> S {
        styled
            .bg(self.drop_target)
            .border_1()
            .border_color(self.lines.selected)
    }
}

impl<Id: Clone + Eq + Hash + Into<ElementId> + 'static> RenderOnce for Graph<Id> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.state.read(cx);
        let (canvas, view) = (self.canvas, state.view(self.canvas));
        let chips = if self.render_chip.is_some() {
            Chips::Drawn
        } else {
            Chips::Absent
        };
        let stop = state.set_tab_stop(self.selected.as_ref(), chips);
        let placement = Placement::new(
            &state.model,
            &self.layout,
            self.node_size,
            self.satellite_size,
            &self.satellite_sides,
        )
        .moved(state.moving());
        let inset = placement.inset();
        let model = state.model.clone();
        let root = state.root.clone();
        let announcement = state.live().clone();
        let labels = Rc::clone(&state.labels);
        let scene = Scene {
            graph: self.state.entity_id(),
            behavior: Rc::new(Behavior {
                state: self.state.clone(),
                frame: Frame {
                    placement,
                    drawn: Cell::new(None),
                },
                chips,
                stop,
                on_select: self.on_select,
                can_connect: self.can_connect,
                on_connect: self.on_connect,
                on_move: self.on_move,
                canvas,
                shown: view,
            }),
            focus: state.focus.clone(),
            focused: state.focused(window),
            selected: self.selected,
            spotlight: self.spotlight,
            connecting: state.connecting().cloned(),
            moving: state.moving().is_some(),
            render_node: self.render_node.unwrap_or_else(|| label_only(labels)),
            connects_from: self.connects_from,
            theme: Theme::read(cx),
            zoom: view.zoom(),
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
        let world = div()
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
            );
        let content = pan_zoom::on_canvas(world, canvas, view);
        let controls = scene.controls(view.zoom(), self.tools);
        let graph = scene
            .root(&root, self.label)
            .child(scene.pinch_area())
            .child(content)
            .child(
                // A new ID each time, so the same text twice is announced
                // twice.
                LiveRegion::new(
                    ElementId::NamedChild(
                        Arc::new(("graph-announcement", scene.graph).into()),
                        announcement.serial.to_string().into(),
                    ),
                    announcement.text,
                )
                .absolute()
                .size_0()
                .overflow_hidden(),
            );
        // The controls beside the graph's list of items, over it, rather
        // than in it.
        div().relative().size_full().child(graph).child(controls)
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
    centring()
        .left(relative(spot.x))
        .top(relative(spot.y))
        .ml(rems(offset.x))
        .mt(rems(offset.y))
}

/// An empty absolutely placed box whose child is centred on it.
fn centring() -> Div {
    div()
        .absolute()
        .size_0()
        .flex()
        .items_center()
        .justify_center()
}

impl<Id: Clone + Eq + Hash + Into<ElementId> + 'static> Scene<Id> {
    fn item_state(&self, item: &Item<Id>, connect: Option<ConnectRole>) -> ItemState {
        let selection = item.selection();
        let side = match item {
            Item::Satellite(id) => self.behavior.frame.placement.side(id),
            Item::Node(_) | Item::Edge(..) => None,
        };
        ItemState {
            selected: self.selected.as_ref() == Some(&selection),
            focused: self.focused.as_ref() == Some(item),
            connect,
            emphasis: self.emphasis(&selection),
            side,
            zoom: self.zoom,
        }
    }

    /// How `selection`'s item stands under the spotlight.
    fn emphasis(&self, selection: &Selection<Id>) -> Emphasis {
        match &self.spotlight {
            None => Emphasis::Plain,
            Some(spotlight) if spotlight.lit.contains(selection) => Emphasis::Lit,
            Some(_) => Emphasis::Faded,
        }
    }

    /// The element every item is, centred where it sits: its identity,
    /// focus and label, shown selected or not, which a click or Enter
    /// activates; faded off a spotlight's path, and described as on it or
    /// off it. `None` for an item the frame doesn't place.
    fn item(&self, item: &Item<Id>, label: SharedString, state: &ItemState) -> Option<ItemElement> {
        let handle = self.focus.get(item)?;
        let behavior = Rc::clone(&self.behavior);
        let activated = item.clone();
        let description = self
            .spotlight
            .as_ref()
            .and_then(|spotlight| match state.emphasis {
                Emphasis::Plain => None,
                Emphasis::Lit => Some(spotlight.lit_description.clone()),
                Emphasis::Faded => Some(spotlight.faded_description.clone()),
            });
        let element = div()
            .id(item.element_id())
            .relative()
            .flex_none()
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(state.selected)
            .when_some(description, StatefulInteractiveElement::aria_description)
            .when(state.emphasis == Emphasis::Faded, |element| {
                element.opacity(FADED)
            })
            .test_support()
            .track_focus(handle)
            // A press on an item is the item's: a canvas under it doesn't
            // pan, so a click that wanders a pixel or two still clicks.
            .block_mouse_except_scroll()
            .on_click(move |event, window, cx| behavior.activate(&activated, event, window, cx));
        let element = if matches!(item, Item::Node(_)) {
            element
        } else {
            // Satellites and chips take no connect: a drop on one ends the
            // drag there, rather than on the canvas under it.
            let ending = Rc::clone(&self.behavior);
            let graph = self.graph;
            element.on_drop(move |drag: &ConnectDrag<Id>, _, cx| {
                if drag.is_from(graph) {
                    ending.drop_elsewhere(cx);
                }
            })
        };
        Some(element)
    }

    fn satellite(
        &self,
        satellite: &Satellite<Id>,
        size: Rems,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Div> {
        let item = Item::Satellite(satellite.id.clone());
        let at = self.behavior.frame.placement.locate(&item)?;
        let state = self.item_state(&item, None);
        let element = self.item(&item, satellite.label.clone(), &state)?;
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
        let state = self.item_state(&item, None);
        let element = self.item(&item, edge.label.clone(), &state)?;
        let content = render_chip(edge, state, window, cx);
        Some(anchor(at).child(element.child(content)))
    }

    fn node(
        &self,
        id: &Id,
        label: &SharedString,
        size: Size<Rems>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Div> {
        let item = Item::Node(id.clone());
        let at = self.behavior.frame.placement.locate(&item)?;
        let connect = self.connecting.as_ref().map(|connecting| {
            if connecting.from == *id {
                ConnectRole::Source
            } else {
                ConnectRole::Target(self.behavior.verdict(&connecting.from, id, cx))
            }
        });
        let state = self.item_state(&item, connect);
        let element = self
            .item(&item, label.clone(), &state)?
            .group(NODE_GROUP)
            .w(size.width)
            .h(size.height);
        let content = (self.render_node)(id, state.clone(), window, cx);
        let element = element.child(content);
        let element = if self.behavior.moves() {
            self.movable(element, id)
        } else {
            element
        };
        let element = if self.behavior.connects() {
            self.connectable(element, id, &state)
        } else {
            element
        };
        Some(anchor(at).child(element))
    }

    /// Makes a node's `element` move with a drag on it, and once let go,
    /// tells the owner how far it went.
    fn movable(&self, element: ItemElement, id: &Id) -> ItemElement {
        let (pressing, starting) = (Rc::clone(&self.behavior), Rc::clone(&self.behavior));
        let drag = MoveDrag {
            id: id.clone(),
            graph: self.graph,
        };
        element
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                pressing
                    .state
                    .update(cx, |state, _| state.press(event.position));
            })
            .on_drag(drag, move |drag: &MoveDrag<Id>, _, window, cx| {
                starting.start_move(&drag.id, window, cx);
                drag_mark(Rc::clone(&starting), Behavior::end_move, cx)
            })
    }

    /// Makes a node's `element` a connect's source and target: a drag from
    /// the handle on its right edge starts a connect, and a drop on it
    /// ends one.
    fn connectable(&self, element: ItemElement, id: &Id, state: &ItemState) -> ItemElement {
        let theme = self.theme;
        let allowed = matches!(state.connect, Some(ConnectRole::Target(Verdict::Allow)));
        let keyboard_target = state.focused
            && self
                .connecting
                .as_ref()
                .is_some_and(Connecting::by_keyboard);
        let graph = self.graph;
        let dropping = Rc::clone(&self.behavior);
        let target = id.clone();
        // During a connect only its source keeps its handle; during a move,
        // none.
        let handle = !self.moving
            && self
                .connects_from
                .as_ref()
                .is_none_or(|from| from.contains(id))
            && !matches!(state.connect, Some(ConnectRole::Target(_)));
        element
            .on_drop(move |drag: &ConnectDrag<Id>, window, cx| {
                if drag.is_from(graph) {
                    dropping.land(&drag.from, &target, window, cx);
                }
            })
            // Where a drop would land: under the pointer, or on the
            // focused node of a keyboard connect.
            .when(allowed, |element| {
                element.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(theme.radius)
                        .when(keyboard_target, |overlay| theme.drop_tint(overlay))
                        .drag_over::<ConnectDrag<Id>>(move |style, _, _, _| theme.drop_tint(style)),
                )
            })
            .when(handle, |element| element.child(self.handle(id, state)))
    }

    /// Node `id`'s connect handle: a ring centred on its right edge, shown
    /// while the node is hovered, focused or selected, or the handle itself
    /// is hovered; a drag from round it starts a connect. A style takes one
    /// group's hover, so a ring for each group stack there.
    fn handle(&self, id: &Id, state: &ItemState) -> Div {
        let theme = self.theme;
        let shown = state.selected || state.focused || state.connect == Some(ConnectRole::Source);
        let (starting, clicking) = (Rc::clone(&self.behavior), Rc::clone(&self.behavior));
        let clicked = Item::Node(id.clone());
        let focus = self.focus.get(&clicked).cloned();
        let drag = ConnectDrag {
            from: id.clone(),
            graph: self.graph,
        };
        let ring = |group: &'static str| {
            centring().size_full().child(
                div()
                    .flex_none()
                    .size(HANDLE_SIZE)
                    .rounded_full()
                    .border_1()
                    .border_color(theme.lines.selected)
                    .bg(theme.background)
                    .when(!shown, |ring| {
                        ring.opacity(0.)
                            .group_hover(group, |style| style.opacity(1.))
                    }),
            )
        };
        let hit = div()
            .id(Selection::handle_element_id(id.clone()))
            .test_support()
            .group(HANDLE_GROUP)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(HANDLE_HIT)
            .cursor_crosshair()
            // Its outer half is over the canvas, which doesn't pan from it;
            // a click on it is its node's, whose edge its inner half covers.
            .block_mouse_except_scroll()
            // A press here is its node's, which takes focus as a press on
            // it does, so Escape cancels the connect it may start.
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if let Some(focus) = &focus {
                    focus.focus(window, cx);
                }
            })
            .on_click(move |event, window, cx| clicking.activate(&clicked, event, window, cx))
            .on_drag(drag, move |drag: &ConnectDrag<Id>, _, _, cx| {
                starting.start_drag(&drag.from, cx);
                drag_mark(Rc::clone(&starting), Behavior::end_pointer, cx)
            })
            .child(ring(NODE_GROUP))
            .child(ring(HANDLE_GROUP));
        centring().left(relative(1.)).top(relative(0.5)).child(hit)
    }

    /// The canvas: tethers, then edges, then a connect's rubber band.
    fn lines(&self, edges: Vec<Edge<Id>>, satellites: Vec<Satellite<Id>>) -> impl IntoElement {
        let selected = self.selected.clone();
        // Each line's emphasis, read now: the canvas paints later.
        let tethers: Vec<Emphasis> = satellites
            .iter()
            .map(|each| self.emphasis(&Selection::Node(each.id.clone())))
            .collect();
        let edge_emphasis: Vec<Emphasis> = edges
            .iter()
            .map(|edge| self.emphasis(&Selection::Edge(edge.a.clone(), edge.b.clone())))
            .collect();
        let band = self.connecting.as_ref().and_then(|connecting| {
            let end = match connecting.by {
                By::Pointer(pointer) => BandEnd::Pointer(pointer?),
                By::Keyboard => BandEnd::Item(
                    self.focused
                        .clone()
                        .filter(|item| *item != Item::Node(connecting.from.clone()))?,
                ),
            };
            Some((connecting.from.clone(), end))
        });
        let palette = self.theme.lines;
        let (measure, painter) = (Rc::clone(&self.behavior), Rc::clone(&self.behavior));
        canvas(
            // Drawn inside the zoom, so at its rem.
            move |bounds, window, _| {
                let rem = window.rem_size();
                measure.frame.drawn.set(Some(Drawn { bounds, rem }));
            },
            move |_, (), window, _| {
                let frame = &painter.frame;
                let node = |id: &Id| frame.center(&Item::Node(id.clone()));
                for (each, emphasis) in satellites.iter().zip(&tethers) {
                    let satellite = frame.center(&Item::Satellite(each.id.clone()));
                    if let (Some(from), Some(to)) = (node(&each.parent), satellite) {
                        paint::tether(from, to, each.tether, *emphasis, palette, window);
                    }
                }
                for (edge, emphasis) in edges.iter().zip(&edge_emphasis) {
                    if let (Some(from), Some(to)) = (node(&edge.a), node(&edge.b)) {
                        let selection = Selection::Edge(edge.a.clone(), edge.b.clone());
                        let ink = match emphasis {
                            _ if selected.as_ref() == Some(&selection) => Ink::Selected,
                            Emphasis::Lit => Ink::Selected,
                            Emphasis::Plain => Ink::Tone(edge.tone),
                            Emphasis::Faded => Ink::Faded(edge.tone),
                        };
                        paint::edge(from, to, edge.line, ink, palette, window);
                    }
                }
                if let Some((from, end)) = &band {
                    let to = match end {
                        BandEnd::Pointer(at) => Some(*at),
                        BandEnd::Item(item) => frame.center(item),
                    };
                    if let (Some(from), Some(to)) = (frame.handle(from), to) {
                        paint::band(from, to, palette, window);
                    }
                }
            },
        )
        .absolute()
        .size_full()
    }

    /// The graph's own element: its keys, and the drop target and pointer
    /// tracking of a drag over its canvas.
    fn root(&self, focus: &FocusHandle, label: Option<SharedString>) -> Stateful<Div> {
        let graph = self.graph;
        let arrow = |direction: Direction| {
            let behavior = Rc::clone(&self.behavior);
            move |window: &mut Window, cx: &mut App| behavior.move_focus(direction, window, cx)
        };
        let (left, right, up, down) = (
            arrow(Direction::Left),
            arrow(Direction::Right),
            arrow(Direction::Up),
            arrow(Direction::Down),
        );
        let (connect, cancel) = (Rc::clone(&self.behavior), Rc::clone(&self.behavior));
        let (banding, dropping) = (Rc::clone(&self.behavior), Rc::clone(&self.behavior));
        let moving = Rc::clone(&self.behavior);
        div()
            .id(("graph", graph))
            .key_context(CONTEXT)
            .track_focus(focus)
            .role(Role::ListBox)
            .when_some(label, StatefulInteractiveElement::aria_label)
            .relative()
            .size_full()
            .on_action(move |_: &FocusLeft, window, cx| left(window, cx))
            .on_action(move |_: &FocusRight, window, cx| right(window, cx))
            .on_action(move |_: &FocusUp, window, cx| up(window, cx))
            .on_action(move |_: &FocusDown, window, cx| down(window, cx))
            .on_action(move |_: &Connect, window, cx| connect.start_connect(window, cx))
            .on_action(move |_: &Cancel, window, cx| cancel.cancel(window, cx))
            .map(|root| self.canvas_input(root.overflow_hidden()))
            .when(self.behavior.connects(), |root| {
                root.on_drag_move(move |event: &DragMoveEvent<ConnectDrag<Id>>, _, cx| {
                    if event.drag(cx).is_from(graph) {
                        banding.drag_moved(event.event.position, cx);
                    }
                })
                // Let go on empty canvas, a connect does nothing.
                .on_drop(move |drag: &ConnectDrag<Id>, _, cx| {
                    if drag.is_from(graph) {
                        dropping.drop_elsewhere(cx);
                    }
                })
            })
            .when(self.behavior.moves(), |root| {
                root.on_drag_move(move |event: &DragMoveEvent<MoveDrag<Id>>, window, cx| {
                    if event.drag(cx).is_from(graph) {
                        moving.move_to(event.event.position, window, cx);
                    }
                })
            })
    }
}

/// Where a connect's rubber band ends.
enum BandEnd<Id> {
    /// At the pointer of a drag.
    Pointer(Point<Pixels>),
    /// At the focused item of a keyboard connect.
    Item(Item<Id>),
}
