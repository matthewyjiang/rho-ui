//! What a graph does when a person acts on it: select, connect by drag or
//! by keyboard, and move focus by arrow keys, over one frame's geometry.

use std::{cell::Cell, hash::Hash, rc::Rc};

use gpui_kit::{point, rems, App, Bounds, ClickEvent, Entity, Pixels, Point, Window};

use super::{
    layout::{Placement, Spot},
    nav::{self, Direction},
    state::{items, By, Chips, Item},
    ConnectTarget, GraphState, Selection, Verdict,
};

pub(super) type OnSelect<Id> = dyn Fn(&Selection<Id>, &mut Window, &mut App);
pub(super) type CanConnect<Id> = dyn Fn(&Id, &Id, &App) -> Verdict;
pub(super) type OnConnect<Id> = dyn Fn(&Id, &ConnectTarget<Id>, &mut Window, &mut App);

/// Where one frame put things: the layout, and the canvas's bounds once it
/// is laid out, which the painter, the arrow keys and the drops share.
pub(super) struct Frame<Id> {
    pub(super) placement: Placement<Id>,
    pub(super) bounds: Cell<Option<Bounds<Pixels>>>,
}

impl<Id: Clone + Eq + Hash> Frame<Id> {
    /// Where a spot plus an offset in rems is in the window, with one rem
    /// of `rem`.
    fn at(&self, (spot, offset): (Spot, Point<f32>), rem: Pixels) -> Option<Point<Pixels>> {
        let bounds = self.bounds.get()?;
        let inset = self.placement.inset();
        let inset = point(inset.width.to_pixels(rem), inset.height.to_pixels(rem));
        let size = bounds.size - gpui_kit::size(inset.x * 2., inset.y * 2.);
        let offset = offset.map(|length| rems(length).to_pixels(rem));
        Some(bounds.origin + inset + point(size.width * spot.x, size.height * spot.y) + offset)
    }

    /// The centre of `item` in the window.
    pub(super) fn center(&self, item: &Item<Id>, rem: Pixels) -> Option<Point<Pixels>> {
        self.at(self.placement.locate(item)?, rem)
    }

    /// Where a connect's rubber band leaves node `id`.
    pub(super) fn handle(&self, id: &Id, rem: Pixels) -> Option<Point<Pixels>> {
        self.at(self.placement.handle(id)?, rem)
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
}

impl<Id: Clone + Eq + Hash + 'static> Behavior<Id> {
    /// Whether the owner turned connecting on.
    pub(super) fn connects(&self) -> bool {
        self.on_connect.is_some()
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
            self.connect(&from, &ConnectTarget::Node(to), window, cx);
        } else if let Some(on_select) = &self.on_select {
            on_select(&item.selection(), window, cx);
        }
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
    pub(super) fn land(
        &self,
        from: &Id,
        target: &ConnectTarget<Id>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let ended = self.state.update(cx, GraphState::end);
        if ended.as_ref() == Some(from) {
            self.connect(from, target, window, cx);
        }
    }

    /// A drag dropped on an item that takes no connect: it ends there,
    /// rather than on the canvas under the item.
    pub(super) fn drop_elsewhere(&self, cx: &mut App) {
        self.state.update(cx, GraphState::end);
    }

    /// Connects `from` to `target`: a node that refuses it announces why,
    /// the source itself does nothing, and the rest go to the owner.
    fn connect(&self, from: &Id, target: &ConnectTarget<Id>, window: &mut Window, cx: &mut App) {
        if let ConnectTarget::Node(to) = target {
            if to == from {
                return;
            }
            if let Verdict::Refuse(reason) = self.verdict(from, to, cx) {
                self.state
                    .update(cx, |state, cx| state.announce(reason, cx));
                return;
            }
        }
        if let Some(on_connect) = &self.on_connect {
            on_connect(from, target, window, cx);
        }
    }

    /// Moves focus from the focused item to the nearest one `direction`,
    /// among nodes alone during a connect; with the graph focused but no
    /// item, to the Tab stop. Ties go to the first in model order.
    pub(super) fn move_focus(&self, direction: Direction, window: &mut Window, cx: &mut App) {
        let rem = window.rem_size();
        let state = self.state.read(cx);
        let next = if let Some(from) = state.focused(window) {
            let Some(at) = self.frame.center(&from, rem) else {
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
                reachable.filter_map(|item| Some((item.clone(), self.frame.center(item, rem)?)));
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
            state.set_current(next, cx);
        });
        if let Some(handle) = handle {
            handle.focus(window, cx);
        }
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

    /// Cancels a connect under way; without one, Escape goes on to the
    /// graph's ancestors, as to close a dialog.
    pub(super) fn cancel(&self, window: &mut Window, cx: &mut App) {
        if self.state.update(cx, GraphState::cancel) {
            cx.stop_active_drag(window);
        } else {
            cx.propagate();
        }
    }
}
