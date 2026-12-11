//! What a graph does when a person acts on it: select, connect by drag or
//! by keyboard, and move focus by arrow keys, over one frame's geometry.

use std::{cell::Cell, hash::Hash, rc::Rc};

use gpui_kit::{point, rems, App, Bounds, ClickEvent, Entity, Pixels, Point, Window};

use super::{
    canvas::Step,
    layout::{Placement, Spot},
    nav::{self, Direction},
    state::{items, By, Chips, Item},
    Canvas, GraphState, Selection, Verdict, View,
};

pub(super) type OnSelect<Id> = dyn Fn(&Selection<Id>, &mut Window, &mut App);
pub(super) type CanConnect<Id> = dyn Fn(&Id, &Id, &App) -> Verdict;
pub(super) type OnConnect<Id> = dyn Fn(&Id, &Id, &mut Window, &mut App);
pub(super) type OnMove<Id> = dyn Fn(&Id, Point<f32>, &mut App);

/// Where one frame put things: the layout, and where the canvas was
/// drawn once it is, which the painter, the arrow keys and the drops share.
pub(super) struct Frame<Id> {
    pub(super) placement: Placement<Id>,
    pub(super) drawn: Cell<Option<Drawn>>,
}

/// Where a frame's canvas was drawn: its bounds, and the rem it was drawn
/// at, which a zoom scales from the window's.
#[derive(Debug, Clone, Copy)]
pub(super) struct Drawn {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) rem: Pixels,
}

impl<Id: Clone + Eq + Hash> Frame<Id> {
    /// Where a spot plus an offset in rems is in the window.
    fn at(&self, (spot, offset): (Spot, Point<f32>)) -> Option<Point<Pixels>> {
        let Drawn { bounds, rem } = self.drawn.get()?;
        let inset = self.placement.inset();
        let inset = point(inset.width.to_pixels(rem), inset.height.to_pixels(rem));
        let size = bounds.size - gpui_kit::size(inset.x * 2., inset.y * 2.);
        let offset = offset.map(|length| rems(length).to_pixels(rem));
        Some(bounds.origin + inset + point(size.width * spot.x, size.height * spot.y) + offset)
    }

    /// The centre of `item` in the window.
    pub(super) fn center(&self, item: &Item<Id>) -> Option<Point<Pixels>> {
        self.at(self.placement.locate(item)?)
    }

    /// Where a connect's rubber band leaves node `id`.
    pub(super) fn handle(&self, id: &Id) -> Option<Point<Pixels>> {
        self.at(self.placement.handle(id)?)
    }
}

/// What a graph's handlers do, shared by every element of one frame.
pub(super) struct Behavior<Id> {
    pub(super) state: Entity<GraphState<Id>>,
    pub(super) frame: Frame<Id>,
    pub(super) chips: Chips,
    /// The graph's Tab stop this frame, which arrows focus when no item
    /// has focus.
    pub(super) stop: Option<Item<Id>>,
    pub(super) on_select: Option<Rc<OnSelect<Id>>>,
    pub(super) can_connect: Option<Rc<CanConnect<Id>>>,
    pub(super) on_connect: Option<Rc<OnConnect<Id>>>,
    pub(super) on_move: Option<Rc<OnMove<Id>>>,
    pub(super) canvas: Canvas,
    /// The view this frame showed the canvas in, which where the frame drew
    /// things is measured from.
    pub(super) shown: View,
}

impl<Id: Clone + Eq + Hash + 'static> Behavior<Id> {
    /// Whether the owner turned connecting on.
    pub(super) fn connects(&self) -> bool {
        self.on_connect.is_some()
    }

    /// Whether the owner turned moving nodes on.
    pub(super) fn moves(&self) -> bool {
        self.on_move.is_some()
    }

    /// Ends a pointer connect, as its drag ended off every drop target.
    pub(super) fn end_pointer(&self, cx: &mut App) {
        self.state.update(cx, GraphState::end_pointer);
    }

    /// Starts moving node `id`, from the press the drag follows, with the
    /// event that started the drag as its first step.
    pub(super) fn start_move(&self, id: &Id, window: &Window, cx: &mut App) {
        let (id, canvas) = (id.clone(), self.canvas);
        self.state
            .update(cx, |state, _| state.start_move(id, canvas));
        self.move_to(window.mouse_position(), window, cx);
    }

    /// Ends a move, as its drag ended, and tells the owner how far the
    /// node went, if it was moved at all.
    pub(super) fn end_move(&self, cx: &mut App) {
        let moved = self.state.update(cx, GraphState::end_move);
        if let (Some((id, by)), Some(on_move)) = (moved, &self.on_move) {
            on_move(&id, by, cx);
        }
    }

    pub(super) fn verdict(&self, from: &Id, to: &Id, cx: &App) -> Verdict {
        self.can_connect
            .as_ref()
            .map_or(Verdict::Allow, |can_connect| can_connect(from, to, cx))
    }

    /// A click on `item`, or Enter or Space on it. Enter on another node
    /// ends a keyboard connect there; anything else cancels one, then
    /// selects.
    pub(super) fn activate(
        &self,
        item: &Item<Id>,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut App,
    ) {
        let connect = self.state.update(cx, |state, cx| {
            state.hush();
            state.set_current(item.clone(), cx);
            let from = state.connecting().filter(|c| c.by_keyboard())?.from.clone();
            match item {
                Item::Node(to) if event.is_keyboard() && *to != from => {
                    state.end(cx);
                    Some((from, to.clone()))
                }
                _ => {
                    state.cancel(cx);
                    None
                }
            }
        });
        if let Some((from, to)) = connect {
            self.connect(&from, &to, window, cx);
        } else if let Some(on_select) = &self.on_select {
            on_select(&item.selection(), window, cx);
        }
    }

    /// Where the view's top-left corner is in the window, `rem` pixels to
    /// the window's rem: where this frame drew the world, less where in the
    /// view it drew it, which later events this frame may have changed.
    /// `None` before the frame is drawn.
    fn view_origin(&self, rem: Pixels) -> Option<Point<Pixels>> {
        let world = self.frame.drawn.get()?.bounds;
        let at = self.shown.shown(self.canvas.origin);
        Some(world.origin - point(rem * at.x, rem * at.y))
    }

    /// Zooms by `factor` about the window's point `at`.
    pub(super) fn zoom_at(&self, factor: f32, at: Point<Pixels>, window: &Window, cx: &mut App) {
        let canvas = self.canvas;
        let rem = window.rem_size();
        let Some(origin) = self.view_origin(rem) else {
            return;
        };
        let about = point((at.x - origin.x) / rem, (at.y - origin.y) / rem);
        self.state.update(cx, |state, cx| {
            state.set_view(state.view(canvas).zoomed(factor, about), canvas, cx);
        });
    }

    /// Zooms a `step` about the middle of the view above its controls, as
    /// a button or key does, then brings the focused item back into sight
    /// if the zoom took it out.
    pub(super) fn step(&self, step: Step, window: &Window, cx: &mut App) {
        let canvas = self.canvas;
        let focused = self.state.update(cx, |state, cx| {
            let view = state.view(canvas).stepped(step, canvas.middle());
            state.set_view(view, canvas, cx);
            state.focused(window)
        });
        if let Some(item) = focused {
            self.reveal(&item, cx);
        }
    }

    /// Follows a pan's pointer to the window's point `at`.
    pub(super) fn pan_to(&self, at: Point<Pixels>, window: &Window, cx: &mut App) {
        let (canvas, rem) = (self.canvas, window.rem_size());
        self.state
            .update(cx, |state, cx| state.pan_to(at, rem, canvas, cx));
    }

    /// Fits the world in the view, and keeps it fitted.
    pub(super) fn fit(&self, cx: &mut App) {
        self.state.update(cx, GraphState::fit);
    }

    /// Pans just far enough to show `item` whole, above the controls, as
    /// when an arrow focuses an item out of sight.
    fn reveal(&self, item: &Item<Id>, cx: &mut App) {
        let (canvas, placement) = (self.canvas, &self.frame.placement);
        let Some(center) = placement.center_in(item, canvas) else {
            return;
        };
        let box_size = placement.size_of(item);
        let half = gpui_kit::size(box_size.width / 2., box_size.height / 2.);
        self.state.update(cx, |state, cx| {
            let view = state.view(canvas).revealing(center, half, canvas);
            state.set_view(view, canvas, cx);
        });
    }

    /// Starts a drag's connect from `from`.
    pub(super) fn start_drag(&self, from: &Id, cx: &mut App) {
        self.state.update(cx, |state, cx| {
            state.start(from.clone(), By::Pointer(None), cx);
        });
    }

    /// Follows a drag's pointer to `at`.
    pub(super) fn drag_moved(&self, at: Point<Pixels>, cx: &mut App) {
        self.state
            .update(cx, |state, cx| state.pointer_moved(at, cx));
    }

    /// A drag from `from` dropped at `target`. It connects only while its
    /// connect is still under way: a model change may have cancelled it.
    pub(super) fn land(&self, from: &Id, to: &Id, window: &mut Window, cx: &mut App) {
        let ended = self.state.update(cx, GraphState::end);
        if ended.as_ref() == Some(from) {
            self.connect(from, to, window, cx);
        }
    }

    /// A drag dropped where no connect lands, on an item that takes none
    /// or on empty canvas: it ends there.
    pub(super) fn drop_elsewhere(&self, cx: &mut App) {
        self.state.update(cx, GraphState::end);
    }

    /// Connects `from` to `to`: a node that refuses it announces why, the
    /// source itself does nothing, and the rest go to the owner.
    fn connect(&self, from: &Id, to: &Id, window: &mut Window, cx: &mut App) {
        if to == from {
            return;
        }
        if let Verdict::Refuse(reason) = self.verdict(from, to, cx) {
            self.state
                .update(cx, |state, cx| state.announce(reason, cx));
            return;
        }
        if let Some(on_connect) = &self.on_connect {
            on_connect(from, to, window, cx);
        }
    }

    /// Follows a move's pointer to the window's point `at`.
    pub(super) fn move_to(&self, at: Point<Pixels>, window: &Window, cx: &mut App) {
        let (canvas, rem) = (self.canvas, window.rem_size());
        self.state
            .update(cx, |state, cx| state.move_to(at, rem, canvas, cx));
    }

    /// Moves focus from the focused item to the nearest one `direction`,
    /// among nodes alone during a connect; with the graph focused but no
    /// item, to the Tab stop. Ties go to the first in model order.
    pub(super) fn move_focus(&self, direction: Direction, window: &mut Window, cx: &mut App) {
        let state = self.state.read(cx);
        let next = if let Some(from) = state.focused(window) {
            let Some(at) = self.frame.center(&from) else {
                return;
            };
            let connecting = state.connecting().is_some();
            let model_order = items(&state.model);
            let reachable = model_order.iter().filter(|item| match item {
                Item::Node(_) => true,
                Item::Satellite(_) => !connecting,
                Item::Edge(..) => self.chips.reach(item) && !connecting,
            });
            let placed =
                reachable.filter_map(|item| Some((item.clone(), self.frame.center(item)?)));
            // At the graph's edge the arrow stops, rather than reaching
            // whatever holds the graph.
            let Some(next) = nav::nearest(at, direction, placed) else {
                return;
            };
            next
        } else if let Some(stop) = self.stop.clone().filter(|_| state.root.is_focused(window)) {
            stop
        } else {
            // Focus is in something an item draws, such as a button,
            // which keeps its keys.
            cx.propagate();
            return;
        };
        let handle = state.focus.get(&next).cloned();
        self.state.update(cx, |state, cx| {
            state.hush();
            state.set_current(next.clone(), cx);
        });
        if let Some(handle) = handle {
            handle.focus(window, cx);
        }
        self.reveal(&next, cx);
    }

    /// Starts a keyboard connect from the focused node.
    pub(super) fn start_connect(&self, window: &mut Window, cx: &mut App) {
        let from = match self.state.read(cx).focused(window) {
            Some(Item::Node(from)) if self.connects() => from,
            _ => {
                cx.propagate();
                return;
            }
        };
        self.state.update(cx, |state, cx| {
            let label = state.labels.get(&from).cloned().unwrap_or_default();
            state.start(from, By::Keyboard, cx);
            state.announce(
                format!("Connecting from {label}. Move to a node and press Enter."),
                cx,
            );
        });
    }

    /// Cancels a connect or move under way; without one, Escape goes on to
    /// the graph's ancestors, as to close a dialog.
    pub(super) fn cancel(&self, window: &mut Window, cx: &mut App) {
        if self.state.update(cx, GraphState::cancel) {
            cx.stop_active_drag(window);
        } else {
            cx.propagate();
        }
    }
}
