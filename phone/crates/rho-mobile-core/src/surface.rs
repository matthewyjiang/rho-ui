//! The A2UI surfaces a session's `ui` tool shows, as records the app draws:
//! what rho-ui's desktop draws of rho-ui-core's `SurfaceTree`
//! (`surface_view`), with the state its panel keeps, such as the tab that
//! shows and a number half typed, kept here for every app.
//!
//! The app gets a surface whole ([`crate::ClientEvent::SurfaceChanged`]),
//! and names a control back by its [`SurfaceTarget`] to edit it
//! ([`crate::Client::edit_surface`]) or press it
//! ([`crate::Client::press_surface`]): where the control's value is kept
//! and what a button runs never cross to the app.

mod forms;
pub(crate) use forms::Drafts;
use forms::{answered, Form};

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fmt,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Weak,
    },
};

use rho_ui_core::{
    surface::{
        answers::{AnswerTurn, Marked},
        Action, Align, Axis, Button, ButtonVariant, Child, ChoiceStyle, Choices, Failure, Field,
        FieldKind, ImageFit, ImageSize, Input, Justify, Label, Media, MediaKind, Moment, Node,
        Placeholder, Pointer, Problem, SliderRange, Stack, SurfaceAction, SurfaceStore,
        SurfaceTree, Tabs, Target, TextStyle,
    },
    Image, Session,
};
use serde_json::Value;

use crate::{
    event::ClientError,
    image::{digest, ImageError, ImageRef},
    timeline::index,
};

/// A surface can be interactive without asking for an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SurfaceState {
    /// Shown without a waiting call or marked section.
    Available,
    /// The call or at least one section wants an answer.
    Waiting,
    /// The call returned an answer, or a section was answered for this turn.
    Answered,
    /// Removed, refused, failed, or cancelled.
    Closed,
}

/// A marked section, even inside a hidden tab.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SurfacePart {
    /// The same target as the section in the tree.
    pub target: SurfaceTarget,
    /// Whether this part still needs an answer.
    pub state: SurfaceState,
}

/// A surface as it stands.
#[derive(Clone, PartialEq, uniffi::Record)]
pub struct Surface {
    /// Its ID, unique within its session.
    pub id: String,
    /// What this showing needs of the user.
    pub state: SurfaceState,
    /// Independently answered sections in reading order.
    pub parts: Vec<SurfacePart>,
    /// Grows with every change: of two readings, the greater is the newer.
    /// An edit returns its reading at once, ahead of events still queued,
    /// which are older.
    pub revision: u64,
    /// The call whose row draws it, the latest that showed it: a
    /// [`crate::TimelineRow::Surface`] of another call draws nothing. `None`
    /// once the surface is gone.
    pub call: Option<String>,
    /// What it shows; `None` while it has nothing to show.
    pub root: Option<SurfaceNode>,
    /// What the daemon said when it refused an action on it: the session no
    /// longer has it as shown, and it takes no more.
    pub stale: Option<String>,
    /// Why parts of it couldn't be read, as from an A2UI newer than this.
    pub refused: Vec<String>,
}

impl fmt::Debug for Surface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Surface").finish_non_exhaustive()
    }
}

/// A control of a surface: a component, and for one a template repeats, the
/// data path of the item it draws.
#[derive(Clone, Debug, PartialEq, Eq, Hash, uniffi::Record)]
pub struct SurfaceTarget {
    /// The component's ID.
    pub component: String,
    /// The item's path.
    pub item: Option<String>,
}

/// Something to draw.
#[derive(Clone, PartialEq, uniffi::Enum)]
pub enum SurfaceNode {
    /// Markdown.
    Text {
        /// The Markdown.
        text: String,
        /// Whether it is smaller and dimmer than a reply's text.
        caption: bool,
    },
    /// An icon.
    Icon {
        /// Its A2UI name; `None` for one drawn from an SVG path, which no
        /// client draws.
        name: Option<String>,
    },
    /// A picture the surface carries, to fetch with
    /// [`crate::Client::image`].
    Picture {
        /// The picture.
        image: ImageRef,
        /// What it shows, in words.
        description: String,
        /// How it fills its box.
        fit: ImageFit,
        /// How large it shows.
        size: ImageSize,
    },
    /// Media named, not drawn: loading it would be a request the model
    /// chose and nobody asked for.
    Media {
        /// What it is.
        kind: MediaKind,
        /// What it is called.
        name: String,
        /// The web link that opens it, if it has one.
        link: Option<String>,
    },
    /// A rule between its neighbors.
    Divider {
        /// Whether it stands upright, between the children of a row.
        vertical: bool,
    },
    /// Children side by side.
    Row {
        /// The children, in order.
        children: Vec<SurfaceChild>,
        /// Where they sit along the row.
        justify: Justify,
        /// Where they sit across it.
        align: Align,
    },
    /// Children one under another.
    Column {
        /// The children, in order.
        children: Vec<SurfaceNode>,
        /// Where they sit across the column.
        align: Align,
    },
    /// A framed group.
    Card {
        /// What it frames.
        child: Box<SurfaceNode>,
    },
    /// Tabs, of which one shows.
    Tabs {
        /// Which control this is.
        target: SurfaceTarget,
        /// What each tab's handle says.
        titles: Vec<String>,
        /// The tab that shows.
        selected: u32,
        /// What it shows.
        body: Option<Box<SurfaceNode>>,
    },
    /// A collapsible section with always-visible actions.
    Collapsible {
        /// Stable section and template item.
        target: SurfaceTarget,
        /// Inline Markdown heading.
        title: String,
        /// Optional status icon before the title.
        icon: Option<String>,
        /// Initially expanded, until the reader chooses otherwise.
        open: bool,
        /// Always visible beside the title.
        actions: Vec<SurfaceNode>,
        /// Shown below the title when open.
        content: Option<Box<SurfaceNode>>,
    },
    /// A dialog its trigger opens.
    Modal {
        /// What the trigger shows.
        label: SurfaceLabel,
        /// What assistive technology calls the trigger.
        accessible_name: String,
        /// What the dialog shows.
        content: Option<Box<SurfaceNode>>,
    },
    /// A button.
    Button(SurfaceButton),
    /// A checkbox.
    CheckBox {
        /// What it is.
        input: SurfaceInput,
        /// Whether it is checked.
        checked: bool,
    },
    /// A text field.
    Field(SurfaceField),
    /// A date, a time, or both.
    Moment {
        /// What it is.
        input: SurfaceInput,
        /// What it takes.
        kind: SurfaceMomentKind,
        /// Its value; `None` while it is empty.
        value: Option<SurfaceMoment>,
    },
    /// A choice among options.
    Choices {
        /// What it is.
        input: SurfaceInput,
        /// The options, in order.
        options: Vec<SurfaceOption>,
        /// How they are drawn, and how many can be chosen.
        style: ChoiceStyle,
    },
    /// A slider.
    Slider {
        /// What it is.
        input: SurfaceInput,
        /// Its value, within its range.
        value: f64,
        /// The least it can be.
        min: f64,
        /// The most it can be, never less than `min`.
        max: f64,
        /// How far one step moves it, more than zero. An edit between
        /// steps lands on the nearest.
        step: f64,
    },
    /// What stands where a component can't be drawn.
    Placeholder {
        /// What to say there.
        text: String,
    },
}

impl fmt::Debug for SurfaceNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SurfaceNode").finish_non_exhaustive()
    }
}

/// A child of a [`SurfaceNode::Row`].
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct SurfaceChild {
    /// The child.
    pub node: SurfaceNode,
    /// How wide it is.
    pub width: SurfaceWidth,
}

/// How wide a child of a [`SurfaceNode::Row`] is.
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Enum)]
pub enum SurfaceWidth {
    /// Its own.
    Own,
    /// It fills the row, beside others that do: one with a weight, an input,
    /// or what holds an input, whose own width would be its text's.
    Fills {
        /// Its share of the room left over in the row, as CSS `flex-grow`.
        share: f64,
        /// Whether it holds a [`SurfaceNode::Moment`], whose control needs
        /// more room than a text field.
        moment: bool,
    },
}

/// What a button or a modal's trigger shows.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SurfaceLabel {
    /// Its text, on one line.
    pub text: String,
    /// Its icon's A2UI name, if it has one.
    pub icon: Option<String>,
}

/// A button.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SurfaceButton {
    /// Which control this is.
    pub target: SurfaceTarget,
    /// What it shows.
    pub label: SurfaceLabel,
    /// What assistive technology calls it.
    pub accessible_name: String,
    /// How it looks.
    pub variant: ButtonVariant,
    /// Whether it can be pressed: not while a check blocks it, a number it
    /// would send isn't one, an action is on its way, or the surface is
    /// stale.
    pub enabled: bool,
    /// Whether pressing it sends the session something, which takes a
    /// connection. Otherwise it runs here, as one that opens a link does.
    pub sends: bool,
    /// Its checks that fail, but for those an input shows already.
    pub failures: Vec<SurfaceFailure>,
}

/// What every input has.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SurfaceInput {
    /// Which control this is.
    pub target: SurfaceTarget,
    /// What it asks for.
    pub label: String,
    /// What assistive technology calls it.
    pub accessible_name: String,
    /// Whether it can be edited: something keeps its value, and the surface
    /// isn't stale.
    pub editable: bool,
    /// Its checks that fail.
    pub failures: Vec<SurfaceFailure>,
}

/// A check that failed.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SurfaceFailure {
    /// What to show.
    pub message: String,
    /// Whether it makes its control invalid, not only a warning.
    pub blocks: bool,
}

/// A text field. `Debug` leaves out what it holds, and Swift
/// describes one by it.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
#[uniffi::export(Debug)]
pub struct SurfaceField {
    /// What it is.
    pub input: SurfaceInput,
    /// What it takes.
    pub kind: SurfaceFieldKind,
    /// Its text: what the person typed, also while a number field holds
    /// text that isn't one, which `input`'s failures then say.
    pub value: String,
    /// What it shows while empty.
    pub placeholder: String,
}

impl fmt::Debug for SurfaceField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SurfaceField")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// What a [`SurfaceField`] takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SurfaceFieldKind {
    /// One line of text.
    Short,
    /// Several lines of text.
    Long,
    /// A number.
    Number,
    /// One line that shows as dots, such as a password.
    Obscured,
}

/// What a [`SurfaceNode::Moment`] takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SurfaceMomentKind {
    /// A day.
    Date,
    /// A time of day.
    Time,
    /// A day and a time of day.
    DateTime,
}

/// A day and a time of day, in no time zone. The part its field doesn't
/// take means nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SurfaceMoment {
    /// The year.
    pub year: i16,
    /// The month, from 1.
    pub month: i8,
    /// The day of the month, from 1.
    pub day: i8,
    /// The hour, 0 to 23.
    pub hour: i8,
    /// The minute.
    pub minute: i8,
}

/// One option of a [`SurfaceNode::Choices`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SurfaceOption {
    /// What it says.
    pub label: String,
    /// Whether it is chosen.
    pub selected: bool,
}

/// What the person did in a control. `Debug` leaves out typed text, which
/// may be a secret, and Swift describes one by it.
#[derive(Clone, PartialEq, uniffi::Enum)]
#[uniffi::export(Debug)]
pub enum SurfaceEdit {
    /// Left `text` in a [`SurfaceNode::Field`].
    Text {
        /// The whole text.
        text: String,
    },
    /// Set a [`SurfaceNode::CheckBox`].
    Checked {
        /// Whether it is checked now.
        checked: bool,
    },
    /// Tapped option `option` of a [`SurfaceNode::Choices`]: it is chosen
    /// in place of the other where one can be, else it is chosen or not in
    /// turn.
    Option {
        /// Its index.
        option: u32,
    },
    /// Slid a [`SurfaceNode::Slider`].
    Slid {
        /// Where to.
        value: f64,
    },
    /// Picked a [`SurfaceNode::Moment`], or cleared it.
    Moment {
        /// The moment; `None` clears it.
        moment: Option<SurfaceMoment>,
    },
    /// Picked a tab of a [`SurfaceNode::Tabs`].
    Tab {
        /// Its index.
        tab: u32,
    },
}

impl fmt::Debug for SurfaceEdit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Text { .. } => "Text([redacted])",
            Self::Checked { .. } => "Checked",
            Self::Option { .. } => "Option",
            Self::Slid { .. } => "Slid",
            Self::Moment { .. } => "Moment",
            Self::Tab { .. } => "Tab",
        })
    }
}

// rho-ui-core's types that cross the FFI as themselves, restated for
// UniFFI as `event.rs` says. The docs are rho-ui-core's, word for word.

/// How an image fills its box, as CSS `object-fit` does.
#[uniffi::remote(Enum)]
pub enum ImageFit {
    /// All of it shows, in proportion.
    Contain,
    /// It covers the box, in proportion, cut at the edges.
    Cover,
    /// It is stretched to the box.
    Fill,
    /// Its own size.
    None,
    /// As [`Self::Contain`], never larger than its own size.
    ScaleDown,
}

/// How large an image is meant to show.
#[uniffi::remote(Enum)]
pub enum ImageSize {
    /// As small as an icon.
    Icon,
    /// A small round picture of a person.
    Avatar,
    /// A small picture.
    SmallFeature,
    /// A picture of ordinary size.
    MediumFeature,
    /// A large picture.
    LargeFeature,
    /// As wide as its container, at its top.
    Header,
}

/// What a media component plays or shows.
#[uniffi::remote(Enum)]
pub enum MediaKind {
    /// A picture.
    Image,
    /// A video.
    Video,
    /// A sound.
    Audio,
}

/// Where a layout puts its children along its direction.
#[uniffi::remote(Enum)]
pub enum Justify {
    /// At the start.
    Start,
    /// In the middle.
    Center,
    /// At the end.
    End,
    /// Spread out, the first and last at the edges.
    SpaceBetween,
    /// Spread out, with half a gap at the edges.
    SpaceAround,
    /// Spread out, with a whole gap at the edges.
    SpaceEvenly,
    /// Stretched to fill.
    Stretch,
}

/// Where a layout puts its children across its direction.
#[uniffi::remote(Enum)]
pub enum Align {
    /// At the start.
    Start,
    /// In the middle.
    Center,
    /// At the end.
    End,
    /// Stretched to fill.
    Stretch,
}

/// How a button looks.
#[uniffi::remote(Enum)]
pub enum ButtonVariant {
    /// An ordinary button.
    Default,
    /// The main action.
    Primary,
    /// Text alone, as a link.
    Borderless,
}

/// How a choice picker draws its options, and how many can be chosen.
#[uniffi::remote(Enum)]
pub enum ChoiceStyle {
    /// One of a list.
    Radios,
    /// Any of a list.
    Checkboxes,
    /// One of a row of chips.
    OneChip,
    /// Any of a row of chips.
    Chips,
}

// rho-ui-core: what rho-ui's panel keeps of a surface and says of its
// controls (`surface_view`), restated here for the phone, to share: which
// buttons wait (`has_problem`), what a tap on an option writes (`picked`),
// a slider's value on its step and as JSON (`snapped`, `number`), which
// children fill a row (`width`), what media is called and when it links
// (`media`), and the words for a placeholder and "Enter a number".
/// The surfaces of a followed session: rho-ui-core's store, and what
/// rho-ui's desktop keeps of each in its panel. Kept while the session is
/// followed again. Drafts survive a replay of the same questions.
#[derive(Default)]
pub(crate) struct Surfaces {
    store: SurfaceStore,
    revisions: HashMap<String, u64>,
    forms: HashMap<String, Form>,
    /// Bindings, never values: an edit can hide its own field from the tree.
    obscured: HashMap<String, HashSet<Pointer>>,
    /// What the number fields hold that isn't a number, kept out of the
    /// data model, by surface and control.
    drafts: HashMap<(String, SurfaceTarget), Draft>,
    /// The tab each `Tabs` shows, once the person picked one.
    tabs: HashMap<(String, SurfaceTarget), usize>,
    /// The surfaces with an action on its way, each while its press holds
    /// the other end, so a press given up leaves none sending: the app reads
    /// that with the surface's next change.
    sending: HashMap<String, Weak<()>>,
    /// The surfaces changed here since [`Self::take_changed`], besides those
    /// the store says.
    changed: BTreeSet<String>,
    /// Every surface the app was told of.
    told: BTreeSet<String>,
    /// The daemon replays the whole conversation: its surfaces go in a new
    /// store once the replay caught up.
    replaced: bool,
}

/// What a number field holds that isn't a number.
#[derive(Clone)]
struct Draft {
    call: String,
    text: String,
    /// The data model's value under it: once the model says otherwise, the
    /// draft goes and the field shows that.
    model: String,
}

/// Without what the person entered, which may be a secret.
impl fmt::Debug for Surfaces {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Surfaces")
            .field("told", &self.told)
            .finish_non_exhaustive()
    }
}

/// What pressing a button came to.
pub(crate) struct Pressed {
    /// What to send the session.
    pub(crate) send: Option<Sending>,
    /// Links to open.
    pub(crate) open: Vec<String>,
}

/// An action on its way: its surface takes no other until this drops.
pub(crate) struct Sending {
    pub(crate) action: SurfaceAction,
    held: Arc<()>,
    call: String,
    answers: Vec<Marked>,
    turn: AnswerTurn,
}

impl Surfaces {
    /// The daemon began to replay the whole conversation.
    pub(crate) fn replaced(&mut self) {
        self.replaced = true;
    }

    /// Takes the surfaces `session`, caught up, placed since the last call.
    /// A replay after a saved entry places again those after it. The store
    /// has those up to the call it draws a surface under already, with what
    /// the person entered since.
    // rho-ui-core: a call that changes a surface made before the replay's
    // window has nothing to change, and `prepend_history` drops the older
    // call once its page is in, so the surface stays refused. The desktop's
    // does too.
    pub(crate) fn sync(&mut self, session: &mut Session) {
        if self.replaced {
            // Those the conversation no longer shows are told as gone. An
            // action on its way still is.
            let drafts = self.drafts();
            *self = Self {
                changed: std::mem::take(&mut self.told),
                sending: std::mem::take(&mut self.sending),
                ..Self::default()
            };
            self.restore(drafts);
        }
        let placed = session.take_placed_surfaces();
        let mut had: HashMap<String, usize> = HashMap::new();
        for (ix, placed) in placed.iter().enumerate() {
            if self.store.draws(placed.shown()) {
                had.insert(placed.shown().surface().to_owned(), ix);
            }
        }
        for (ix, placed) in placed.into_iter().enumerate() {
            if had
                .get(placed.shown().surface())
                .is_none_or(|had| ix > *had)
            {
                self.show(placed);
            }
        }
        self.store.settle();
        self.update_forms(session);
    }

    /// The surfaces that changed since the last call, as they stand.
    pub(crate) fn take_changed(&mut self) -> Vec<Surface> {
        let mut changed = std::mem::take(&mut self.changed);
        changed.extend(self.store.take_changed());
        self.told.extend(changed.iter().cloned());
        for surface in &changed {
            self.prune(surface);
        }
        changed.iter().map(|surface| self.read(surface)).collect()
    }

    /// Drops what is kept of `surface`'s controls that went, and its drafts
    /// whose value was changed under them.
    fn prune(&mut self, surface: &str) {
        let kept = self.drafts.keys().chain(self.tabs.keys());
        if !kept.into_iter().any(|(of, _)| of == surface) {
            return;
        }
        let tree = self.store.tree(surface);
        let node = |target: &SurfaceTarget| tree.as_ref().and_then(|tree| find(&tree.root, target));
        self.drafts.retain(|(of, target), draft| {
            of != surface
                || matches!(node(target), Some(Node::Field(field))
                    if field.kind == FieldKind::Number && field.value == draft.model && self.store.drawn_under(surface) == Some(draft.call.as_str()))
        });
        self.tabs
            .retain(|(of, target), _| of != surface || matches!(node(target), Some(Node::Tabs(_))));
    }

    /// `surface` as it stands.
    fn read(&mut self, surface: &str) -> Surface {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let revision = NEXT.fetch_add(1, Ordering::Relaxed);
        self.revisions.insert(surface.to_owned(), revision);
        let tree = self.store.tree(surface);
        if let Some(tree) = &tree {
            for node in tree.root.descendants() {
                if let Node::Field(field) = node {
                    if !field.value.is_empty() {
                        self.remember_obscured(surface, field);
                    }
                }
            }
        }
        let parts = self.parts(surface, tree.as_ref());
        let state = if parts.is_empty() {
            self.state(surface)
        } else if parts.iter().any(|part| part.state == SurfaceState::Waiting) {
            SurfaceState::Waiting
        } else {
            parts[0].state
        };
        Surface {
            id: surface.to_owned(),
            state,
            parts,
            revision,
            call: self.store.drawn_under(surface).map(str::to_owned),
            root: tree.as_ref().map(|SurfaceTree { root }| {
                Reader {
                    surfaces: self,
                    surface,
                    blocked: self.blocked(surface, root),
                    said: self.said(surface, root),
                }
                .node(root)
            }),
            stale: self.store.stale(surface).map(str::to_owned),
            refused: self.store.refused(surface).to_vec(),
        }
    }

    /// What `field` of `surface` holds that isn't a number, if it does.
    fn draft(&self, surface: &str, field: &Field) -> Option<&Draft> {
        self.drafts.get(&key(surface, &field.input.target))
    }

    /// The tab `tabs` of `surface` shows: the first until the person picks
    /// another.
    fn tab(&self, surface: &str, tabs: &Tabs) -> usize {
        self.tabs
            .get(&key(surface, &tabs.target))
            .copied()
            .unwrap_or(0)
            .min(tabs.tabs.len().saturating_sub(1))
    }

    /// What keeps the buttons of `surface`, whose root is `root`, from
    /// being pressed.
    fn blocked(&self, surface: &str, root: &Node) -> Blocked {
        let sending = self.sending.get(surface);
        if self.state(surface).finished()
            || sending.is_some_and(|sending| sending.strong_count() > 0)
        {
            Blocked::All
        } else if root
            .descendants()
            .any(|node| matches!(node, Node::Field(field) if self.draft(surface, field).is_some()))
        {
            Blocked::Input
        } else {
            Blocked::None
        }
    }

    /// The messages the inputs that show with `node` say, which a button
    /// beside them needn't repeat: not those of a tab that doesn't show, nor
    /// of a dialog.
    fn said<'a>(&self, surface: &str, node: &'a Node) -> HashSet<&'a str> {
        match node {
            Node::Tabs(tabs) => tabs
                .tabs
                .get(self.tab(surface, tabs))
                .and_then(|tab| tab.body.as_ref())
                .map_or_else(HashSet::new, |body| self.said(surface, body)),
            Node::Modal(_) => HashSet::new(),
            _ => input(node)
                .into_iter()
                .flat_map(|input| &input.failures)
                .map(|failure| failure.message.as_str())
                .chain(
                    node.children()
                        .into_iter()
                        .flat_map(|child| self.said(surface, child)),
                )
                .collect(),
        }
    }

    fn remember_obscured(&mut self, surface: &str, field: &Field) {
        if field.kind == FieldKind::Obscured {
            if let Some(binding) = &field.input.binding {
                self.obscured
                    .entry(surface.to_owned())
                    .or_default()
                    .insert(binding.clone());
            }
        }
    }

    pub(crate) fn leave(&mut self, surface: &str, call: &str) {
        if self.store.drawn_under(surface) == Some(call) {
            self.clear_obscured(surface);
        }
    }

    fn clear_obscured(&mut self, surface: &str) {
        if let Some(places) = self.obscured.remove(surface) {
            for place in places {
                self.store
                    .write(surface, &place, Value::String(String::new()));
            }
        }
    }

    pub(crate) fn background(&mut self) {
        for surface in self.obscured.keys().cloned().collect::<Vec<_>>() {
            self.clear_obscured(&surface);
        }
    }

    /// Changes control `target` of `surface` as `edit` says. Nothing for a
    /// control that isn't there, takes no such edit or can't be edited, as
    /// when the surface changed under the tap.
    pub(crate) fn edit(&mut self, surface: &str, target: &SurfaceTarget, edit: SurfaceEdit) {
        let Some(tree) = self.store.tree(surface) else {
            return;
        };
        let node = find(&tree.root, target);
        let editable = !self.state(surface).finished()
            && !node
                .and_then(input)
                .is_some_and(|field| self.locked(surface, &field.target));
        let (binding, value) = match (node, edit) {
            (Some(Node::Tabs(_)), SurfaceEdit::Tab { tab }) => {
                let tab = usize::try_from(tab).unwrap_or(usize::MAX);
                self.tabs.insert((surface.to_owned(), target.clone()), tab);
                self.changed.insert(surface.to_owned());
                return;
            }
            (Some(Node::Field(field)), SurfaceEdit::Text { text })
                if editable && field.input.binding.is_some() =>
            {
                let at = (surface.to_owned(), target.clone());
                self.changed.insert(surface.to_owned());
                if field.kind.problem(&text).is_some() {
                    let model = field.value.clone();
                    let call = self
                        .store
                        .drawn_under(surface)
                        .unwrap_or_default()
                        .to_owned();
                    self.drafts.insert(at, Draft { call, text, model });
                    return;
                }
                self.remember_obscured(surface, field);
                self.drafts.remove(&at);
                (&field.input.binding, Value::String(text))
            }
            (Some(Node::Field(field)), SurfaceEdit::Moment { moment }) => {
                let Some(iso) =
                    moment.map_or_else(|| Some(String::new()), |moment| moment.to_iso(field.kind))
                else {
                    return;
                };
                (&field.input.binding, Value::String(iso))
            }
            (Some(Node::CheckBox(checkbox)), SurfaceEdit::Checked { checked }) => {
                (&checkbox.input.binding, Value::Bool(checked))
            }
            (Some(Node::Choices(choices)), SurfaceEdit::Option { option }) => {
                (&choices.input.binding, picked(choices, option))
            }
            (Some(Node::Slider(slider)), SurfaceEdit::Slid { value }) if value.is_finite() => {
                (&slider.input.binding, number(snapped(value, slider.range)))
            }
            _ => return,
        };
        if let Some(binding) = binding.as_ref().filter(|_| editable) {
            self.store.write(surface, binding, value);
        }
    }

    /// Runs what button `target` of `surface` does.
    ///
    /// # Errors
    ///
    /// [`ClientError::SurfaceRefused`] if it can't be pressed now, or its
    /// action can't run.
    pub(crate) fn press(
        &mut self,
        surface: &str,
        target: &SurfaceTarget,
        revision: u64,
        session: &Session,
    ) -> Result<Pressed, ClientError> {
        let refused = |message: String| ClientError::SurfaceRefused { message };
        if self.revisions.get(surface) != Some(&revision) {
            return Err(refused("the form changed; try again".to_owned()));
        }
        let tree = self.store.tree(surface);
        let pressed = tree.as_ref().and_then(|tree| {
            let Node::Button(button) = find(&tree.root, target)? else {
                return None;
            };
            if self.locked(surface, &button.target) {
                return None;
            }
            let action = self.blocked(surface, &tree.root).lets(button)?;
            Some((&button.target, action))
        });
        let Some((target, action)) = pressed else {
            return Err(refused("the form changed; try again".to_owned()));
        };
        let acted = self.store.act(surface, target, action);
        if acted.error.is_some() {
            return Err(refused("couldn't run the form's action".to_owned()));
        }
        let send = acted.send.map(|action| {
            let held = Arc::new(());
            self.sending
                .insert(surface.to_owned(), Arc::downgrade(&held));
            let answers = tree
                .as_ref()
                .map_or_else(Vec::new, |tree| answered(tree, target));
            let call = self
                .store
                .drawn_under(surface)
                .unwrap_or_default()
                .to_owned();
            Sending {
                action,
                held,
                call,
                answers,
                turn: AnswerTurn::new(session),
            }
        });
        Ok(Pressed {
            send,
            open: acted.open,
        })
    }

    /// A transport failure leaves the form open; a stale action closes it.
    pub(crate) fn sent(
        &mut self,
        sending: Sending,
        result: &Result<bool, ClientError>,
        session: &Session,
    ) {
        let Sending {
            action,
            held,
            call,
            answers,
            mut turn,
        } = sending;
        drop(held);
        let id = action.surface();
        self.changed.insert(id.to_owned());
        if self.store.drawn_under(id) != Some(&call) || self.state(id).finished() {
            return;
        }
        match result {
            Ok(true) => {
                self.store.taken(&action);
                self.store.forget_taken(|_, _| false);
                if let Some(form) = self.forms.get_mut(id).filter(|_| !turn.ended(session)) {
                    form.answers.extend(
                        answers
                            .into_iter()
                            .map(|part| (part.section, (part.controls, turn.clone()))),
                    );
                }
            }
            Ok(false) => {
                self.store.mark_stale(&action, "Form closed".to_owned());
                self.finish(id);
            }
            Err(_) => {}
        }
    }

    /// The picture `surface` carries whose address hashes to `hash`.
    ///
    /// # Errors
    ///
    /// [`ImageError::Unread`] if it carries none now, and
    /// [`ImageError::Refused`] for one no client shows.
    pub(crate) fn picture(&self, surface: &str, hash: u64) -> Result<Vec<u8>, ImageError> {
        let tree = self.store.tree(surface);
        let url = tree
            .iter()
            .flat_map(|tree| tree.root.descendants())
            .find_map(|node| match node {
                Node::Media(media) if carries(media) && digest(media.url.as_bytes()) == hash => {
                    Some(media.url.as_str())
                }
                _ => None,
            });
        let url = url.ok_or_else(|| ImageError::unread("It's no longer in the form."))?;
        Image::from_data_url(url)
            .map(|image| image.bytes().to_vec())
            .ok_or_else(|| ImageError::refused("It isn't an image this app shows."))
    }
}

/// What keeps a surface's buttons from being pressed.
#[derive(Clone, Copy, Debug)]
enum Blocked {
    /// Nothing.
    None,
    /// A field holds what it keeps out of the data model: a button that
    /// sends what the person entered waits, as it would send the value
    /// before it.
    Input,
    /// The surface is stale, or has an action on its way.
    All,
}

impl Blocked {
    /// What pressing `button` runs, if it can be pressed.
    fn lets(self, button: &Button) -> Option<&Action> {
        button.action.as_ref().filter(|_| match self {
            Self::None => true,
            Self::Input => !button.sends_input,
            Self::All => false,
        })
    }
}

/// Reads one surface's tree into what the app draws.
struct Reader<'a> {
    surfaces: &'a Surfaces,
    surface: &'a str,
    blocked: Blocked,
    /// [`Surfaces::said`] of what is read.
    said: HashSet<&'a str>,
}

impl Reader<'_> {
    fn node(&self, node: &Node) -> SurfaceNode {
        match node {
            Node::Text(text) => SurfaceNode::Text {
                text: text.text.clone(),
                caption: text.style == TextStyle::Caption,
            },
            Node::Icon(icon) => SurfaceNode::Icon {
                name: icon.name.clone(),
            },
            Node::Media(media) => self.media(media),
            Node::Divider(axis) => SurfaceNode::Divider {
                vertical: *axis == Axis::Vertical,
            },
            Node::Stack(stack) => self.stack(stack),
            Node::Card(card) => SurfaceNode::Card {
                child: Box::new(self.node(&card.child)),
            },
            Node::Tabs(tabs) => {
                let selected = self.surfaces.tab(self.surface, tabs);
                SurfaceNode::Tabs {
                    target: SurfaceTarget::of(&tabs.target),
                    titles: tabs.tabs.iter().map(|tab| tab.title.clone()).collect(),
                    selected: index(selected),
                    body: (tabs.tabs.get(selected))
                        .and_then(|tab| tab.body.as_ref())
                        .map(|body| Box::new(self.node(body))),
                }
            }
            Node::Collapsible(collapsible) => SurfaceNode::Collapsible {
                target: SurfaceTarget::of(&collapsible.target),
                title: collapsible.title.clone(),
                icon: collapsible.icon.clone(),
                open: collapsible.open,
                actions: collapsible
                    .actions
                    .iter()
                    .map(|child| self.node(&child.node))
                    .collect(),
                content: collapsible
                    .content
                    .as_deref()
                    .map(|content| Box::new(self.node(content))),
            },
            Node::Modal(modal) => SurfaceNode::Modal {
                label: label(&modal.trigger),
                accessible_name: modal.accessible_name.clone(),
                content: modal.content.as_deref().map(|content| {
                    let dialog = Reader {
                        said: self.surfaces.said(self.surface, content),
                        ..*self
                    };
                    Box::new(dialog.node(content))
                }),
            },
            Node::Button(button) => SurfaceNode::Button(SurfaceButton {
                target: SurfaceTarget::of(&button.target),
                label: label(&button.label),
                accessible_name: button.accessible_name.clone(),
                variant: button.variant,
                enabled: self.blocked.lets(button).is_some()
                    && !self.surfaces.locked(self.surface, &button.target),
                sends: matches!(button.action, Some(Action::Event(_))),
                failures: (button.failures.iter())
                    .filter(|failure| !self.said.contains(failure.message.as_str()))
                    .map(SurfaceFailure::of)
                    .collect(),
            }),
            Node::CheckBox(checkbox) => SurfaceNode::CheckBox {
                input: self.input(&checkbox.input),
                checked: checkbox.checked,
            },
            Node::Field(field) => self.field(field),
            Node::Choices(choices) => SurfaceNode::Choices {
                input: self.input(&choices.input),
                options: (choices.options.iter())
                    .map(|option| SurfaceOption {
                        label: option.label.clone(),
                        selected: option.selected,
                    })
                    .collect(),
                style: choices.style,
            },
            Node::Slider(slider) => SurfaceNode::Slider {
                input: self.input(&slider.input),
                value: slider.value,
                min: slider.range.min,
                max: slider.range.max,
                step: slider.range.step,
            },
            Node::Placeholder(placeholder) => SurfaceNode::Placeholder {
                text: match placeholder {
                    Placeholder::Unknown(name) | Placeholder::Missing(name) => format!("[{name}]"),
                    Placeholder::Truncated => "[The rest is too large to show]".to_owned(),
                },
            },
        }
    }

    fn stack(&self, stack: &Stack) -> SurfaceNode {
        match stack.axis {
            Axis::Vertical => SurfaceNode::Column {
                children: (stack.children.iter())
                    .map(|child| self.node(&child.node))
                    .collect(),
                align: stack.align,
            },
            Axis::Horizontal => SurfaceNode::Row {
                children: (stack.children.iter())
                    .map(|child| SurfaceChild {
                        node: self.node(&child.node),
                        width: width(child),
                    })
                    .collect(),
                justify: stack.justify,
                align: stack.align,
            },
        }
    }

    fn media(&self, media: &Media) -> SurfaceNode {
        if carries(media) {
            return SurfaceNode::Picture {
                image: ImageRef::Surface {
                    surface: self.surface.to_owned(),
                    hash: digest(media.url.as_bytes()),
                },
                description: media.description.clone(),
                fit: media.fit,
                size: media.size,
            };
        }
        let web = media.url.starts_with("https://") || media.url.starts_with("http://");
        let what = match media.kind {
            MediaKind::Image => "Image",
            MediaKind::Video => "Video",
            MediaKind::Audio => "Audio",
        };
        let name = Some(media.description.as_str())
            .filter(|description| !description.is_empty())
            .unwrap_or(what);
        SurfaceNode::Media {
            kind: media.kind,
            name: name.to_owned(),
            link: web.then(|| media.url.clone()),
        }
    }

    fn input(&self, input: &Input) -> SurfaceInput {
        SurfaceInput {
            target: SurfaceTarget::of(&input.target),
            label: input.label.clone(),
            accessible_name: input.accessible_name.clone(),
            editable: input.binding.is_some()
                && !self.surfaces.state(self.surface).finished()
                && !self.surfaces.locked(self.surface, &input.target),
            failures: input.failures.iter().map(SurfaceFailure::of).collect(),
        }
    }

    fn field(&self, field: &Field) -> SurfaceNode {
        let mut input = self.input(&field.input);
        let moment = |kind, input| SurfaceNode::Moment {
            input,
            kind,
            value: field.kind.moment(&field.value).map(SurfaceMoment::of),
        };
        let kind = match field.kind {
            FieldKind::Short => SurfaceFieldKind::Short,
            FieldKind::Long => SurfaceFieldKind::Long,
            FieldKind::Number => SurfaceFieldKind::Number,
            FieldKind::Obscured => SurfaceFieldKind::Obscured,
            FieldKind::Date => return moment(SurfaceMomentKind::Date, input),
            FieldKind::Time => return moment(SurfaceMomentKind::Time, input),
            FieldKind::DateTime => return moment(SurfaceMomentKind::DateTime, input),
        };
        let draft = self.surfaces.draft(self.surface, field);
        if let Some(problem) = draft.and_then(|draft| field.kind.problem(&draft.text)) {
            let says = match problem {
                Problem::NotANumber => "Enter a number",
            };
            input.failures.insert(
                0,
                SurfaceFailure {
                    message: says.to_owned(),
                    blocks: true,
                },
            );
        }
        SurfaceNode::Field(SurfaceField {
            input,
            kind,
            value: draft.map_or(&field.value, |draft| &draft.text).clone(),
            placeholder: field.placeholder.clone(),
        })
    }
}

impl SurfaceTarget {
    fn of(target: &Target) -> Self {
        Self {
            component: target.component().to_owned(),
            item: target.item().map(str::to_owned),
        }
    }
}

impl SurfaceFailure {
    fn of(failure: &Failure) -> Self {
        Self {
            message: failure.message.clone(),
            blocks: failure.blocks(),
        }
    }
}

impl SurfaceMoment {
    fn of(moment: Moment) -> Self {
        let mut read = Self {
            year: 1970,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
        };
        let (date, time) = match moment {
            Moment::Date(date) => (Some(date), None),
            Moment::Time(time) => (None, Some(time)),
            Moment::DateTime(moment) => (Some(moment.date()), Some(moment.time())),
        };
        if let Some(date) = date {
            (read.year, read.month, read.day) = (date.year(), date.month(), date.day());
        }
        if let Some(time) = time {
            (read.hour, read.minute) = (time.hour(), time.minute());
        }
        read
    }

    /// It as the data model holds it for a field of `kind`; `None` for one
    /// that is no moment, or a field that takes none.
    fn to_iso(self, kind: FieldKind) -> Option<String> {
        let Self {
            year,
            month,
            day,
            hour,
            minute,
        } = self;
        let text = match kind {
            FieldKind::Date => format!("{year:04}-{month:02}-{day:02}"),
            FieldKind::Time => format!("{hour:02}:{minute:02}"),
            _ => format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}"),
        };
        kind.moment(&text).map(Moment::to_iso)
    }
}

fn key(surface: &str, target: &Target) -> (String, SurfaceTarget) {
    (surface.to_owned(), SurfaceTarget::of(target))
}

fn label(label: &Label) -> SurfaceLabel {
    SurfaceLabel {
        text: label.text.clone(),
        icon: label.icon.clone(),
    }
}

/// Whether `media` is a picture the surface carries whole, in a `data:`
/// URL.
fn carries(media: &Media) -> bool {
    media.kind == MediaKind::Image && media.url.starts_with("data:")
}

/// What the person edits in `node`, if it is an input.
fn input(node: &Node) -> Option<&Input> {
    match node {
        Node::CheckBox(checkbox) => Some(&checkbox.input),
        Node::Field(field) => Some(&field.input),
        Node::Choices(choices) => Some(&choices.input),
        Node::Slider(slider) => Some(&slider.input),
        _ => None,
    }
}

/// How wide `child` of a row is.
fn width(child: &Child) -> SurfaceWidth {
    let moment = holds(&child.node, |node| {
        matches!(node, Node::Field(field)
            if matches!(field.kind, FieldKind::Date | FieldKind::Time | FieldKind::DateTime))
    });
    let input = holds(&child.node, |node| {
        matches!(node, Node::Field(_) | Node::Slider(_) | Node::Choices(_))
    });
    match child.weight.or_else(|| input.then_some(1.0)) {
        Some(share) => SurfaceWidth::Fills { share, moment },
        None => SurfaceWidth::Own,
    }
}

/// Whether `node`, or one that shows in it, is as `wanted` says: what a
/// modal holds shows in its dialog instead.
fn holds(node: &Node, wanted: fn(&Node) -> bool) -> bool {
    wanted(node)
        || !matches!(node, Node::Modal(_))
            && (node.children().into_iter()).any(|child| holds(child, wanted))
}

/// The control `target` names under `root`.
fn find<'a>(root: &'a Node, target: &SurfaceTarget) -> Option<&'a Node> {
    root.descendants().find(|node| {
        let at = match node {
            Node::Tabs(tabs) => Some(&tabs.target),
            Node::Button(button) => Some(&button.target),
            _ => input(node).map(|input| &input.target),
        };
        at.is_some_and(|at| {
            at.component() == target.component && at.item() == target.item.as_deref()
        })
    })
}

/// The value of `choices` once the person tapped option `option`: the
/// chosen options' values, in the options' order.
fn picked(choices: &Choices, option: u32) -> Value {
    let one = matches!(choices.style, ChoiceStyle::Radios | ChoiceStyle::OneChip);
    (choices.options.iter().enumerate())
        .filter(|(ix, choice)| {
            let tapped = index(*ix) == option;
            if one {
                tapped
            } else {
                choice.selected != tapped
            }
        })
        .map(|(_, choice)| Value::String(choice.value.clone()))
        .collect()
}

/// `value` on the nearest step of `range`, or at its end.
fn snapped(value: f64, range: SliderRange) -> f64 {
    let SliderRange { min, max, step } = range;
    let stepped = min + ((value - min) / step).round() * step;
    // Without rounding, 0.3 comes out as 0.30000000000000004.
    ((stepped * 1e6).round() / 1e6).clamp(min, max)
}

/// `value` as JSON: an integer when it is whole, so a model that asked for
/// 1 to 10 reads `7`, not `7.0`.
fn number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::as_conversions,
            reason = "whole and under 1e15, which i64 holds exactly"
        )]
        let whole = value as i64;
        Value::from(whole)
    } else {
        Value::from(value)
    }
}
