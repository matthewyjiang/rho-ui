//! A graph's retained state: its model, each item's focus, a move or
//! connect under way and what it last announced.

use std::{collections::HashMap, hash::Hash, rc::Rc};

use gpui_kit::{
    px, Context, ElementId, FocusHandle, Pixels, Point, SharedString, Subscription, Window,
};

use super::{
    canvas::{Canvas, Placing, View},
    GraphModel, Selection,
};

/// A graph's retained state, which its owner keeps as an entity and draws
/// with [`Graph`](super::Graph).
pub struct GraphState<Id> {
    pub(super) model: GraphModel<Id>,
    /// Every node's and satellite's label, by id.
    pub(super) labels: Rc<HashMap<Id, SharedString>>,
    /// Every drawn item's focus handle.
    pub(super) focus: HashMap<Item<Id>, FocusHandle>,
    /// The graph's own element's focus, which holds its items' focus.
    pub(super) root: FocusHandle,
    /// The item focused last, the graph's Tab stop.
    current: Option<Item<Id>>,
    connecting: Option<Connecting<Id>>,
    announcement: Announcement,
    /// How the view is placed.
    placing: Placing,
    /// Where a pan's or move's pointer last was, from the press that every
    /// pan or move drag follows.
    pointer: Option<Point<Pixels>>,
    moving: Option<Move<Id>>,
    _focus_out: Subscription,
}

/// A node being moved.
#[derive(Debug)]
struct Move<Id> {
    id: Id,
    /// How far it has gone, in the world's rems.
    by: Point<f32>,
    /// Where the press that started it was.
    from: Point<Pixels>,
    /// The canvas its last step was drawn on.
    canvas: Canvas,
}

/// What a cancelled connect or move says.
const CANCELLED: &str = "Cancelled";

/// How far from its press, across and down added up, the pointer is let
/// go for a move to be one: nearer is a press that wandered, which moves
/// nothing. GPUI starts a drag past 2 pixels
/// (`DRAG_THRESHOLD`); twice that.
#[expect(
    clippy::disallowed_methods,
    reason = "a pointer's travel on screen, which zoom doesn't scale"
)]
const CLICK_SLOP: Pixels = px(4.);

impl<Id: std::fmt::Debug> std::fmt::Debug for GraphState<Id> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphState")
            .field("model", &self.model)
            .field("current", &self.current)
            .field("connecting", &self.connecting)
            .field("announcement", &self.announcement)
            .finish_non_exhaustive()
    }
}

/// An item of a graph that takes focus.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Item<Id> {
    Node(Id),
    Satellite(Id),
    /// An edge's chip.
    Edge(Id, Id),
}

impl<Id: Clone> Item<Id> {
    /// What selecting the item selects.
    pub(super) fn selection(&self) -> Selection<Id> {
        match self {
            Self::Node(id) | Self::Satellite(id) => Selection::Node(id.clone()),
            Self::Edge(a, b) => Selection::Edge(a.clone(), b.clone()),
        }
    }
}

impl<Id: Clone + Into<ElementId>> Item<Id> {
    pub(super) fn element_id(&self) -> ElementId {
        self.selection().element_id()
    }
}

/// Whether a graph draws its edges' chips, the only part of an edge that
/// takes focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Chips {
    Drawn,
    Absent,
}

impl Chips {
    /// Whether `item` is drawn, so focus can reach it.
    pub(super) fn reach<Id>(self, item: &Item<Id>) -> bool {
        self == Self::Drawn || !matches!(item, Item::Edge(..))
    }
}

/// A connect under way.
#[derive(Debug, Clone)]
pub(super) struct Connecting<Id> {
    pub(super) from: Id,
    pub(super) by: By,
}

impl<Id> Connecting<Id> {
    pub(super) fn by_keyboard(&self) -> bool {
        self.by == By::Keyboard
    }
}

/// What drives a connect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum By {
    /// A drag, with the pointer where it last moved.
    Pointer(Option<Point<Pixels>>),
    /// Arrow keys, toward the focused node.
    Keyboard,
}

/// What the graph tells assistive technology, numbered so the same text
/// twice is announced twice.
#[derive(Debug, Clone, Default)]
pub(super) struct Announcement {
    pub(super) text: SharedString,
    pub(super) serial: u64,
}

impl<Id: Clone + Eq + Hash + 'static> GraphState<Id> {
    /// A graph showing `model`.
    pub fn new(model: GraphModel<Id>, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let root = cx.focus_handle();
        // A keyboard connect lasts while focus is in the graph; Escape
        // can't reach it once focus has gone.
        let focus_out = cx.on_focus_out(&root, window, |state, _, _, cx| {
            if state
                .connecting
                .as_ref()
                .is_some_and(Connecting::by_keyboard)
            {
                state.cancel_connect(cx);
            }
        });
        let mut state = Self {
            model: GraphModel::default(),
            labels: Rc::default(),
            focus: HashMap::new(),
            root,
            current: None,
            connecting: None,
            announcement: Announcement::default(),
            placing: Placing::Fitted,
            pointer: None,
            moving: None,
            _focus_out: focus_out,
        };
        state.set_model(model, cx);
        state
    }

    /// What the graph shows.
    pub fn model(&self) -> &GraphModel<Id> {
        &self.model
    }

    /// Shows `model` instead. Items that stay keep their focus; a connect
    /// from a node that went is cancelled, and a move of one ends with
    /// nothing reported.
    pub fn set_model(&mut self, model: GraphModel<Id>, cx: &mut Context<'_, Self>) {
        let mut focus = HashMap::new();
        for item in items(&model) {
            let handle = self
                .focus
                .remove(&item)
                .unwrap_or_else(|| cx.focus_handle());
            focus.insert(item, handle);
        }
        self.focus = focus;
        if self
            .current
            .as_ref()
            .is_some_and(|current| !self.focus.contains_key(current))
        {
            self.current = None;
        }
        let gone = |id: &Id| !self.focus.contains_key(&Item::Node(id.clone()));
        if self.connecting.as_ref().is_some_and(|c| gone(&c.from)) {
            self.connecting = None;
        }
        if self.moving.as_ref().is_some_and(|moving| gone(&moving.id)) {
            self.moving = None;
        }
        self.labels = Rc::new(
            model
                .nodes
                .iter()
                .map(|node| (node.id.clone(), node.label.clone()))
                .chain(
                    model
                        .satellites
                        .iter()
                        .map(|each| (each.id.clone(), each.label.clone())),
                )
                .collect(),
        );
        self.model = model;
        cx.notify();
    }

    /// What part of `canvas`'s world shows.
    pub fn view(&self, canvas: Canvas) -> View {
        self.placing.view(canvas)
    }

    /// Shows `view` of `canvas` from now on; a view that changes nothing
    /// leaves a fitted one fitting.
    pub(super) fn set_view(&mut self, view: View, canvas: Canvas, cx: &mut Context<'_, Self>) {
        if self.view(canvas) != view {
            self.placing = Placing::Placed(view);
            cx.notify();
        }
    }

    /// Fits the world in the view from now on.
    pub(super) fn fit(&mut self, cx: &mut Context<'_, Self>) {
        if self.placing != Placing::Fitted {
            self.placing = Placing::Fitted;
            cx.notify();
        }
    }

    /// Notes where the left button went down on empty canvas or a node,
    /// `at`, where a pan or move starts: the drag itself starts only once
    /// the pointer has moved, and every such drag follows a press.
    pub(super) fn press(&mut self, at: Point<Pixels>) {
        self.pointer = Some(at);
    }

    /// Follows a pan's pointer to `at`, `rem` pixels to the rem, moving
    /// `canvas`'s view as far as the pointer moved since last, so a zoom
    /// during the pan holds.
    pub(super) fn pan_to(
        &mut self,
        at: Point<Pixels>,
        rem: Pixels,
        canvas: Canvas,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(last) = self.pointer.replace(at) else {
            return;
        };
        let by = at - last;
        let view = self
            .view(canvas)
            .panned(gpui_kit::point(by.x / rem, by.y / rem));
        self.set_view(view, canvas, cx);
    }

    /// Starts moving node `id` on `canvas`, from the press every move drag
    /// follows.
    pub(super) fn start_move(&mut self, id: Id, canvas: Canvas) {
        let Some(from) = self.pointer else {
            return;
        };
        self.moving = Some(Move {
            id,
            by: gpui_kit::point(0., 0.),
            from,
            canvas,
        });
    }

    /// Follows a move's pointer to `at`, `rem` pixels to the rem, at
    /// `canvas`'s zoom now.
    pub(super) fn move_to(
        &mut self,
        at: Point<Pixels>,
        rem: Pixels,
        canvas: Canvas,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(last) = self.pointer.replace(at) else {
            return;
        };
        let scale = rem * self.view(canvas).zoom();
        if let Some(moving) = &mut self.moving {
            let step = at - last;
            moving.by = gpui_kit::point(moving.by.x + step.x / scale, moving.by.y + step.y / scale);
            moving.canvas = canvas;
            cx.notify();
        }
    }

    /// The node being moved and how far it has gone, in the world's rems.
    pub(super) fn moving(&self) -> Option<(Id, Point<f32>)> {
        let moving = self.moving.as_ref()?;
        Some((moving.id.clone(), moving.by))
    }

    /// Ends a move: the node, and how far it went, unless it was let go
    /// [`CLICK_SLOP`] or nearer its press. From then on the view stays as
    /// its last step showed it: the move may grow the world, and a fit
    /// would then shift every node.
    pub(super) fn end_move(&mut self, cx: &mut Context<'_, Self>) -> Option<(Id, Point<f32>)> {
        let moving = self.moving.take()?;
        cx.notify();
        let off = self.pointer? - moving.from;
        if off.x.abs() + off.y.abs() <= CLICK_SLOP {
            return None;
        }
        self.placing = Placing::Placed(self.view(moving.canvas));
        Some((moving.id, moving.by))
    }

    /// Fits the world in the view from now on, and says `text` to
    /// assistive technology, as when the owner lays the graph out afresh.
    pub fn refit(&mut self, text: impl Into<SharedString>, cx: &mut Context<'_, Self>) {
        self.fit(cx);
        self.announce(text, cx);
    }

    /// What the graph last told assistive technology.
    pub fn announcement(&self) -> &SharedString {
        &self.announcement.text
    }

    /// Tells assistive technology `text` through the graph's live region,
    /// as a connect's owner does to say what came of it. The graph itself
    /// announces a keyboard connect's start, a refusal's reason, and a
    /// cancel.
    pub fn announce(&mut self, text: impl Into<SharedString>, cx: &mut Context<'_, Self>) {
        self.announcement = Announcement {
            text: text.into(),
            serial: self.announcement.serial + 1,
        };
        cx.notify();
    }

    /// What the live region says now.
    pub(super) fn live(&self) -> &Announcement {
        &self.announcement
    }

    /// Clears the announcement once a person moves on to an item, so a
    /// later frame doesn't read it out again.
    pub(super) fn hush(&mut self) {
        self.announcement.text = SharedString::default();
    }

    /// The item whose element has keyboard focus.
    pub(super) fn focused(&self, window: &Window) -> Option<Item<Id>> {
        self.focus
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(item, _)| item.clone())
    }

    /// The item `selection` names.
    pub(super) fn item(&self, selection: &Selection<Id>) -> Option<Item<Id>> {
        let item = match selection {
            Selection::Node(id) if self.focus.contains_key(&Item::Node(id.clone())) => {
                Item::Node(id.clone())
            }
            Selection::Node(id) => Item::Satellite(id.clone()),
            Selection::Edge(a, b) => Item::Edge(a.clone(), b.clone()),
        };
        self.focus.contains_key(&item).then_some(item)
    }

    /// Makes one drawn item the graph's only Tab stop, and returns it: the
    /// one focused last, else `selected`, else the first node.
    pub(super) fn set_tab_stop(
        &self,
        selected: Option<&Selection<Id>>,
        chips: Chips,
    ) -> Option<Item<Id>> {
        let stop = self
            .current
            .clone()
            .into_iter()
            .chain(selected.and_then(|selected| self.item(selected)))
            .find(|item| chips.reach(item) && self.focus.contains_key(item))
            .or_else(|| Some(Item::Node(self.model.nodes.first()?.id.clone())));
        for (item, handle) in &self.focus {
            // Sets the stop on the handle's shared state, so the clone
            // dropped here is enough.
            let _ = handle.clone().tab_stop(Some(item) == stop.as_ref());
        }
        stop
    }

    /// Makes `item` the Tab stop, as a person reached it.
    pub(super) fn set_current(&mut self, item: Item<Id>, cx: &mut Context<'_, Self>) {
        self.current = Some(item);
        cx.notify();
    }

    /// The connect under way, if any.
    pub(super) fn connecting(&self) -> Option<&Connecting<Id>> {
        self.connecting.as_ref()
    }

    /// Starts a connect from `from`, by `by`.
    pub(super) fn start(&mut self, from: Id, by: By, cx: &mut Context<'_, Self>) {
        self.connecting = Some(Connecting { from, by });
        cx.notify();
    }

    /// Follows a drag's pointer to `at`.
    pub(super) fn pointer_moved(&mut self, at: Point<Pixels>, cx: &mut Context<'_, Self>) {
        if let Some(Connecting {
            by: By::Pointer(pointer),
            ..
        }) = &mut self.connecting
        {
            *pointer = Some(at);
            cx.notify();
        }
    }

    /// Ends the connect under way, returning where it started.
    pub(super) fn end(&mut self, cx: &mut Context<'_, Self>) -> Option<Id> {
        let connecting = self.connecting.take()?;
        cx.notify();
        Some(connecting.from)
    }

    /// Ends a drag's connect, as its drag ended. A keyboard connect stays.
    pub(super) fn end_pointer(&mut self, cx: &mut Context<'_, Self>) {
        if matches!(
            self.connecting,
            Some(Connecting {
                by: By::Pointer(_),
                ..
            })
        ) {
            self.end(cx);
        }
    }

    /// Cancels the connect or move under way and says so; `false` without
    /// one.
    pub(super) fn cancel(&mut self, cx: &mut Context<'_, Self>) -> bool {
        let moved = self.moving.take().is_some();
        let connect = self.cancel_connect(cx);
        if moved && !connect {
            self.announce(CANCELLED, cx);
        }
        connect || moved
    }

    /// Cancels the connect under way and says so; `false` without one.
    fn cancel_connect(&mut self, cx: &mut Context<'_, Self>) -> bool {
        let cancelled = self.end(cx).is_some();
        if cancelled {
            self.announce(CANCELLED, cx);
        }
        cancelled
    }
}

/// Every item of `model` that is drawn: nodes, satellites of a node, and
/// edges between two nodes, in the model's order: nodes first, then
/// satellites, then edges.
pub(super) fn items<Id: Clone + Eq>(model: &GraphModel<Id>) -> Vec<Item<Id>> {
    let is_node = |id: &Id| model.nodes.iter().any(|node| node.id == *id);
    let nodes = model.nodes.iter().map(|node| Item::Node(node.id.clone()));
    let satellites = model
        .satellites
        .iter()
        .filter(|each| is_node(&each.parent))
        .map(|each| Item::Satellite(each.id.clone()));
    let edges = model
        .edges
        .iter()
        .filter(|edge| is_node(&edge.a) && is_node(&edge.b))
        .map(|edge| Item::Edge(edge.a.clone(), edge.b.clone()));
    nodes.chain(satellites).chain(edges).collect()
}
