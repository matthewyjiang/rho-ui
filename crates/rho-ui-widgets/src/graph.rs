//! An interactive node-link graph: nodes, edges between them, and
//! satellites that sit around one node, with selection, drag to move and
//! to connect, and a keyboard path for selecting and connecting.
//!
//! A drag on a node's body moves it and its satellites, where its owner
//! keeps it ([`Graph::on_move`]); a drag from the handle on its right edge
//! connects it to the node it is let go on ([`Graph::on_connect`]).
//!
//! [`GraphState`] is the retained part, an entity its owner keeps: the
//! model, each item's focus, a move or connect under way and the last
//! announcement.
//! [`Graph`] draws it each frame with what the owner decides: how a node
//! looks, what is selected, what may connect and what a connect does.
//!
//! The canvas paints the lines; every node, satellite and edge chip is an
//! element above it, with an [`ElementId`] ([`Selection::element_id`]),
//! focus, an accessible label and test support.
//!
//! Keys, with focus on an item ([`crate::init`] binds them, in the `Graph`
//! key context): arrows move focus to the nearest item that way, Enter or
//! Space selects it, `c` starts a connect from a focused node (arrows pick
//! the node to connect to, Enter connects), and Escape cancels a connect.
//! Only one item at a time is a Tab stop, the one last focused, else the
//! selected one, else the first node, so Tab moves into and out of the graph
//! in one step.
//!
//! An owner can light a path through the graph ([`Graph::spotlight`]): its
//! items and lines take the ring colour, and everything else fades.
//!
//! A graph is a canvas ([`Canvas`]): a world of a fixed size, shown in a
//! view that a drag on empty canvas pans, and that Ctrl+wheel (Cmd on
//! macOS), a pinch, the zoom controls in its corner, or `=`/`+`, `-`, `1`
//! (actual size) and `0` (fit) zoom. A plain wheel is left to whatever
//! holds the graph. It fits the world until a person pans, zooms or moves
//! a node, and an arrow to an item out of sight pans to it.

mod behavior;
mod canvas;
mod layout;
mod nav;
mod paint;
mod render;
mod state;

use std::{
    collections::{HashMap, HashSet},
    fmt,
    hash::Hash,
    rc::Rc,
    sync::Arc,
};

use gpui_kit::{
    actions, rems, AnyElement, App, ElementId, Entity, IntoElement, KeyBinding, Point, Rems,
    SharedString, Size, Window,
};

use behavior::{CanConnect, OnConnect, OnMove, OnSelect};
pub use canvas::{Canvas, Detail, View, MOST_ZOOM};
use canvas::{BRIEF_BELOW, LEAST_TEXT};
pub use state::GraphState;

actions!(
    graph,
    [
        /// Moves focus to the nearest item to the left.
        FocusLeft,
        /// Moves focus to the nearest item to the right.
        FocusRight,
        /// Moves focus to the nearest item above.
        FocusUp,
        /// Moves focus to the nearest item below.
        FocusDown,
        /// Starts a connect from the focused node.
        Connect,
        /// Cancels a connect under way.
        Cancel,
        /// Zooms in a step.
        ZoomIn,
        /// Zooms out a step.
        ZoomOut,
        /// Zooms to 100%.
        ActualSize,
        /// Fits the world in the view.
        Fit,
    ]
);

/// The key context of a graph's items.
const CONTEXT: &str = "Graph";

/// Binds the graph's keys; [`crate::init`] calls it.
pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("left", FocusLeft, Some(CONTEXT)),
        KeyBinding::new("right", FocusRight, Some(CONTEXT)),
        KeyBinding::new("up", FocusUp, Some(CONTEXT)),
        KeyBinding::new("down", FocusDown, Some(CONTEXT)),
        KeyBinding::new("c", Connect, Some(CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
        KeyBinding::new("=", ZoomIn, Some(CONTEXT)),
        KeyBinding::new("+", ZoomIn, Some(CONTEXT)),
        KeyBinding::new("-", ZoomOut, Some(CONTEXT)),
        KeyBinding::new("1", ActualSize, Some(CONTEXT)),
        KeyBinding::new("0", Fit, Some(CONTEXT)),
    ]);
}

/// What a graph shows. Ids must be unique across nodes and satellites.
#[derive(Debug, Clone)]
pub struct GraphModel<Id> {
    /// The nodes, in the order a layout places them.
    pub nodes: Vec<Node<Id>>,
    /// Edges between nodes, at most one between any two. An edge naming an
    /// id that isn't a node isn't drawn.
    pub edges: Vec<Edge<Id>>,
    /// Small items that each sit around one node. One whose parent isn't a
    /// node isn't drawn.
    pub satellites: Vec<Satellite<Id>>,
}

impl<Id> Default for GraphModel<Id> {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            edges: Vec::new(),
            satellites: Vec::new(),
        }
    }
}

/// A node of the graph.
#[derive(Debug, Clone)]
pub struct Node<Id> {
    /// Its identity, which selection and connects report.
    pub id: Id,
    /// What assistive technology calls it.
    pub label: SharedString,
}

impl<Id> Node<Id> {
    /// A node `id`, named `label` to assistive technology.
    pub fn new(id: Id, label: impl Into<SharedString>) -> Self {
        Self {
            id,
            label: label.into(),
        }
    }
}

/// An edge between nodes `a` and `b`: a line, and a chip at its middle when
/// the graph draws chips ([`Graph::render_chip`]), which selects it.
#[derive(Debug, Clone)]
pub struct Edge<Id> {
    /// One end.
    pub a: Id,
    /// The other end.
    pub b: Id,
    /// What assistive technology calls its chip.
    pub label: SharedString,
    /// Solid or dashed.
    pub line: Line,
    /// The line's colour, unless the edge is selected.
    pub tone: Tone,
}

impl<Id> Edge<Id> {
    /// A solid, muted edge between `a` and `b`, its chip named `label`.
    pub fn new(a: Id, b: Id, label: impl Into<SharedString>) -> Self {
        Self {
            a,
            b,
            label: label.into(),
            line: Line::Solid,
            tone: Tone::Muted,
        }
    }

    /// Draws the edge dashed.
    #[must_use]
    pub fn dashed(mut self) -> Self {
        self.line = Line::Dashed;
        self
    }

    /// Draws the edge in `tone`.
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
}

/// A small item that sits around one node, tethered to it by a faint line.
#[derive(Debug, Clone)]
pub struct Satellite<Id> {
    /// Its identity, which selection reports as [`Selection::Node`].
    pub id: Id,
    /// The node it sits around.
    pub parent: Id,
    /// What assistive technology calls it.
    pub label: SharedString,
    /// How its tether is drawn: solid, or dashed to set one kind of
    /// satellite apart from another.
    pub tether: Line,
}

impl<Id> Satellite<Id> {
    /// A satellite `id` of node `parent`, on a solid tether, named `label`
    /// to assistive technology.
    pub fn new(id: Id, parent: Id, label: impl Into<SharedString>) -> Self {
        Self {
            id,
            parent,
            label: label.into(),
            tether: Line::Solid,
        }
    }

    /// Draws its tether dashed.
    #[must_use]
    pub fn dashed(mut self) -> Self {
        self.tether = Line::Dashed;
        self
    }
}

/// How an edge's line is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Line {
    /// A solid line.
    #[default]
    Solid,
    /// A dashed line.
    Dashed,
}

/// An edge's colour, from the theme. A selected edge takes the theme's ring
/// colour whatever its tone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    /// The theme's muted foreground.
    #[default]
    Muted,
    /// The theme's danger colour, for an edge that needs attention.
    Danger,
}

/// Where a graph puts its nodes. Satellites always sit around their node,
/// on the side away from its edges, unless the owner picks the side
/// ([`Graph::satellite_side`]).
#[derive(Debug, Clone)]
pub enum Layout<Id> {
    /// `center` in the middle, and the other nodes evenly around it on the
    /// largest ellipse that fits, in the model's order, starting at the
    /// right and going clockwise.
    Radial {
        /// The node in the middle.
        center: Id,
    },
    /// Each node at its spot: a point in the graph's area with each axis
    /// from 0 to 1, where (0, 0) puts a node's top-left corner at the
    /// canvas's and (1, 1) its bottom-right corner at the canvas's. A node
    /// the map leaves out sits in the middle.
    Fixed(HashMap<Id, Point<f32>>),
}

/// A side of a node, where its satellites sit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// To its left.
    Left,
    /// To its right.
    Right,
    /// Above it.
    Above,
    /// Below it.
    Below,
}

/// A path the owner lights through the graph, such as from a selection to
/// what it reaches: its items show lit, and every other item fades. Lines
/// follow: a lit edge, and the tether of a lit satellite, take the ring
/// colour, and the rest fade.
#[derive(Debug, Clone)]
pub struct Spotlight<Id> {
    /// The items lit: nodes and satellites as [`Selection::Node`], edges as
    /// [`Selection::Edge`] by their ends as the model lists them.
    pub lit: HashSet<Selection<Id>>,
    /// What assistive technology says of a lit item, after its label.
    pub lit_description: SharedString,
    /// What assistive technology says of a faded item, after its label.
    pub faded_description: SharedString,
}

/// How an item stands under a [`Spotlight`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Emphasis {
    /// No spotlight is on.
    #[default]
    Plain,
    /// On the lit path.
    Lit,
    /// Off it, faded.
    Faded,
}

/// What a person selects in a graph. A satellite is selected as a
/// [`Selection::Node`] of its id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Selection<Id> {
    /// A node or a satellite.
    Node(Id),
    /// An edge, by its ends as the model lists them.
    Edge(Id, Id),
}

impl<Id: Clone + Into<ElementId>> Selection<Id> {
    /// The element ID of this item's element, for tests and for anchoring
    /// a popover to it.
    pub fn element_id(&self) -> ElementId {
        match self {
            Self::Node(id) => {
                ElementId::NamedChild(Arc::new(id.clone().into()), "graph-node".into())
            }
            Self::Edge(a, b) => {
                let b: ElementId = b.clone().into();
                ElementId::NamedChild(Arc::new(a.clone().into()), format!("graph-edge-{b}").into())
            }
        }
    }

    /// The element ID of node `id`'s connect handle, for tests.
    pub fn handle_element_id(id: Id) -> ElementId {
        ElementId::NamedChild(Arc::new(Self::Node(id).element_id()), "graph-handle".into())
    }
}

/// Whether one node may connect to another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The connect goes ahead.
    Allow,
    /// The connect is refused, for this reason, which the graph announces
    /// when a person tries it.
    Refuse(SharedString),
}

/// A node's part in a connect under way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectRole {
    /// The connect starts here.
    Source,
    /// The connect may end here, or is refused here and why.
    Target(Verdict),
}

/// How an item is to look this frame, for the owner's renderer.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemState {
    /// The item is the selection.
    pub selected: bool,
    /// The item has keyboard focus.
    pub focused: bool,
    /// The node's part in a connect under way; `None` when none is, and
    /// always for satellites and chips.
    pub connect: Option<ConnectRole>,
    /// How the item stands under the spotlight. The graph fades a faded
    /// item itself; the owner may draw a lit one lit.
    pub emphasis: Emphasis,
    /// For a satellite, the side of its node it sits on, which a label
    /// beside it goes past; `None` for nodes and chips.
    pub side: Option<Side>,
    /// The canvas's zoom, 1 at 100%.
    pub zoom: f32,
}

impl ItemState {
    /// How much the item shows at its zoom.
    pub fn detail(&self) -> Detail {
        if self.zoom < BRIEF_BELOW {
            Detail::Brief
        } else {
            Detail::Full
        }
    }

    /// A text size of `size` that zooming out never shrinks below 60% of
    /// it, so text stays legible: larger in rems the further out.
    pub fn legible(&self, size: Rems) -> Rems {
        rems(size.0 * (LEAST_TEXT / self.zoom).max(1.))
    }
}

type RenderItem<Id> = dyn Fn(&Id, ItemState, &mut Window, &mut App) -> AnyElement;
type RenderChip<Id> = dyn Fn(&Edge<Id>, ItemState, &mut Window, &mut App) -> AnyElement;

/// Draws a [`GraphState`]. Build one each frame with the owner's current
/// selection and callbacks.
///
/// The graph fills its parent, which sizes it. Selection is the owner's:
/// [`Graph::on_select`] asks for a change and [`Graph::selected`] shows it.
/// Connecting is on once [`Graph::on_connect`] is given.
pub struct Graph<Id: 'static> {
    state: Entity<GraphState<Id>>,
    layout: Layout<Id>,
    selected: Option<Selection<Id>>,
    spotlight: Option<Spotlight<Id>>,
    label: Option<SharedString>,
    node_size: Size<Rems>,
    satellite_size: Rems,
    render_node: Option<Rc<RenderItem<Id>>>,
    render_chip: Option<Rc<RenderChip<Id>>>,
    satellite_sides: HashMap<Id, Side>,
    on_select: Option<Rc<OnSelect<Id>>>,
    can_connect: Option<Rc<CanConnect<Id>>>,
    on_connect: Option<Rc<OnConnect<Id>>>,
    connects_from: Option<HashSet<Id>>,
    on_move: Option<Rc<OnMove<Id>>>,
    tools: Vec<AnyElement>,
    canvas: Canvas,
}

impl<Id: fmt::Debug + 'static> fmt::Debug for Graph<Id> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Graph")
            .field("state", &self.state)
            .field("layout", &self.layout)
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

/// A node card with a title and one status line at the default text size,
/// 212 by 60 pixels.
const NODE_SIZE: Size<Rems> = Size {
    width: rems(13.25),
    height: rems(3.75),
};

/// A satellite's diameter, 30 pixels.
const SATELLITE_SIZE: Rems = rems(1.875);

impl<Id: Clone + Eq + Hash + Into<ElementId> + 'static> Graph<Id> {
    /// Draws `state` on `canvas`, its nodes placed by `layout` in its
    /// world, with zoom controls in its bottom-right corner, which a fit
    /// keeps clear ([`Canvas::room`]).
    pub fn new(state: &Entity<GraphState<Id>>, layout: Layout<Id>, canvas: Canvas) -> Self {
        Self {
            state: state.clone(),
            layout,
            selected: None,
            spotlight: None,
            label: None,
            node_size: NODE_SIZE,
            satellite_size: SATELLITE_SIZE,
            render_node: None,
            render_chip: None,
            satellite_sides: HashMap::new(),
            on_select: None,
            can_connect: None,
            on_connect: None,
            connects_from: None,
            on_move: None,
            tools: Vec::new(),
            canvas,
        }
    }

    /// Shows `selection` as selected.
    #[must_use]
    pub fn selected(mut self, selection: Option<Selection<Id>>) -> Self {
        self.selected = selection;
        self
    }

    /// Lights `spotlight`'s path, and fades the rest; `None` shows every
    /// item plain.
    #[must_use]
    pub fn spotlight(mut self, spotlight: Option<Spotlight<Id>>) -> Self {
        self.spotlight = spotlight;
        self
    }

    /// Names the whole graph to assistive technology.
    #[must_use]
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Gives every node this size; 13.25 by 3.75 rems by default.
    #[must_use]
    pub fn node_size(mut self, size: Size<Rems>) -> Self {
        self.node_size = size;
        self
    }

    /// Gives every satellite this width and height; 1.875 rems by default.
    #[must_use]
    pub fn satellite_size(mut self, size: Rems) -> Self {
        self.satellite_size = size;
        self
    }

    /// Draws each node and satellite, inside an element of its size. By
    /// default an item shows its label.
    #[must_use]
    pub fn render_node(
        mut self,
        render: impl Fn(&Id, ItemState, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.render_node = Some(Rc::new(render));
        self
    }

    /// Draws a chip at the middle of each edge, which selects the edge and
    /// takes focus. Without it edges have no chips, and can't be selected.
    #[must_use]
    pub fn render_chip(
        mut self,
        render: impl Fn(&Edge<Id>, ItemState, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.render_chip = Some(Rc::new(render));
        self
    }

    /// Puts `node`'s satellites on its `side`, as an owner whose
    /// [`Layout::Fixed`] leaves room there does.
    #[must_use]
    pub fn satellite_side(mut self, node: Id, side: Side) -> Self {
        self.satellite_sides.insert(node, side);
        self
    }

    /// Asks the owner to select an item, which a click or Enter on it does.
    #[must_use]
    pub fn on_select(
        mut self,
        on_select: impl Fn(&Selection<Id>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(on_select));
        self
    }

    /// Decides whether a node may connect to another, which a connect's
    /// drop and the nodes' looks follow. Everything may by default.
    #[must_use]
    pub fn can_connect(
        mut self,
        can_connect: impl Fn(&Id, &Id, &App) -> Verdict + 'static,
    ) -> Self {
        self.can_connect = Some(Rc::new(can_connect));
        self
    }

    /// Turns connecting on, and says what a connect from a node to a node
    /// [`Graph::can_connect`] allowed does. A pointer connect starts from
    /// the handle on a node's right edge; one let go off every node does
    /// nothing.
    #[must_use]
    pub fn on_connect(
        mut self,
        on_connect: impl Fn(&Id, &Id, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_connect = Some(Rc::new(on_connect));
        self
    }

    /// The nodes that show a connect's handle; every node by default. The
    /// keyboard connect is the same from any node.
    #[must_use]
    pub fn connects_from(mut self, nodes: HashSet<Id>) -> Self {
        self.connects_from = Some(nodes);
        self
    }

    /// Turns moving nodes on: a drag on a node moves it and what sits
    /// around it, and once let go, `on_move` gets the node and how far it
    /// went, in the world's rems. The owner keeps where it is.
    #[must_use]
    pub fn on_move(mut self, on_move: impl Fn(&Id, Point<f32>, &mut App) + 'static) -> Self {
        self.on_move = Some(Rc::new(on_move));
        self
    }

    /// Adds `tool` after the zoom controls, which are small ghost Kit
    /// buttons, as it should be too.
    #[must_use]
    pub fn tool(mut self, tool: impl IntoElement) -> Self {
        self.tools.push(tool.into_any_element());
        self
    }
}

impl<Id: Clone + Eq + Hash + Into<ElementId> + 'static> IntoElement for Graph<Id> {
    type Element = gpui_kit::ViewElement<Self>;

    #[track_caller]
    fn into_element(self) -> Self::Element {
        gpui_kit::ViewElement::new(self)
    }
}
