//! The transcript: a session's entries as rows in a scroller. Messages are
//! drawn here; runs of tool calls and thoughts by [`crate::work`]; and what
//! Rho and other sessions told this one by [`told`]. When a turn finishes,
//! its working folds behind a line under its prompt that sums it up ([`finished`]);
//! what a running one does stands at the end ([`crate::live`]). This owns
//! what the user opened and folded, the turns' lengths, and the user
//! messages' attachments, ready to draw.
//!
//! A message shows when it arrived on hover, if this client saw it arrive,
//! faint and small: a reply in its top right corner, and a user message or
//! a bot's beside its bubble. Its ⋯ menu shows with it ([`more`]). On a
//! phone's page ([`Room::Page`]) that column would take a fifth of the
//! text's width for what a finger can't hover, so what a message shows when
//! reached for is on a line under it ([`reach_line`]).
//!
//! The menu copies the message. A prompt's also offers what the session's
//! tree lets it do, to ask it again or rewind to before it, and the last
//! reply of a turn the conversation went past offers to continue from it
//! ([`moves`]). They wait while a turn runs.
//!
//! A row is one of the scroller's items, but a long reply's row is one for
//! each of its parts ([`crate::parts`]), so the scroller draws only the
//! parts near the window.

mod ahead;
mod answered;
pub(crate) mod chat;
mod emoji_picker;
mod message_actions;
pub(crate) use message_actions::ChatAction;
type MessageHandler = Rc<dyn Fn(ChatAction, &mut Window, &mut App)>;
mod child_card;
pub(crate) mod find;
mod finished;
mod handoff;
mod heights;
mod ix;
mod keys;
pub(crate) mod messaged;
pub(crate) mod moves;
mod older;
mod outputs;
mod reason;
mod scroll;
mod scrollbar;
pub(crate) mod session_links;
pub(crate) mod streaming;
pub(crate) mod tail;
mod texts;
mod told;
pub(crate) mod turn_rail;
mod video;
mod video_block;
pub(crate) use scroll::Foot;
use scroll::Scroll;
use streaming::Release;
mod viewport;
mod web_icons;

pub(crate) use chat::Chat;
use finished::Working;
pub(crate) use handoff::{latest as latest_handoff, HandoffRetry, Label, ModelLabels};
pub(crate) use keys::Keys;
pub(crate) use turn_rail::{draws_surface, surface_entry, Beside, Goal, RailSource, Way};
pub(crate) use viewport::Viewport;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{text::CodeBlock, TestSupportExt as _};
use gpui_kit::component::{
    attachment::Attachment,
    bubble::{Bubble, BubbleReactions, BubbleVariant},
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    message::{Message, MessageAlignment, MessageContent},
    message_scroller::MessageScrollerState,
    separator::Separator,
    text::{MarkdownExtensions, TextView, TextViewMotion, TextViewState, TextViewStyle},
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, rems, AnyElement, App, AppContext as _, ClipboardItem, ElementId, Entity,
    Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rems, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled, Subscription, Window,
};
use rho_ui_core::{
    surface::SurfaceRef, AnswerText, ChildCall, Compaction, CutShort, DaemonId, Entry, Handoff,
    HandoffState, ModelChoice, ModelOptions, ModelRef, ProviderEntry, Row, SessionId, Timeline,
    ToolContent, TurnChange, TurnClock, TurnInstant, TurnState, UserMessage,
};

use crate::design::{space, CONTENT_WIDTH, PROSE_WIDTH};
use crate::previews;
use crate::session_settings::Availability;
use crate::{
    attachments::Preview,
    decoded, figures,
    fold::Folding,
    lightbox, link, link_menu,
    menus::DropdownMenu as _,
    motion,
    on_reach::{OnReach, Reach},
    parts::{self, Edit, Items, Place},
    path_links::{self, PathLinks},
    pictures::{self, PictureRead, Pictures},
    settings::Settings,
    surface_view::Surfaces,
    time, usage, wide_tables,
    window_fit::Room,
    words::counted,
    work::{
        self,
        deferred::{Fetches, OutputRetry, Outputs},
        BodyView, Browsing, DiffView, Disclosure, Fold, FoldHandler, Lines, Step, WorkRow,
    },
    workspaces::Workspaces,
};
pub(crate) use ahead::BuildItem;
pub(crate) use child_card::Linked;
pub(crate) use scroll::{pad_row, WheelTurn};

use find::Find;
pub(crate) use ix::Ix;
use ix::Names;
pub(crate) use moves::{Marks, Move, MoveHandler, MoveKind, TreeRead};
use moves::{MenuMoves, Moves, Offer};
pub(crate) use older::{Older, Reader, RetryHandler};

/// [`figures::extensions`] and the plugins for images by path and links
/// to files, for a `TextView` showing message `entry` of a session whose
/// images `pictures` reads and whose paths `links` checks.
fn message_extensions(
    pictures: &Entity<Pictures>,
    links: &Entity<PathLinks>,
    entry: usize,
    search: &Find,
) -> MarkdownExtensions {
    let extensions = figures::extensions()
        .plugin(pictures::Plugin {
            pictures: pictures.clone(),
            entry,
            on_link: Arc::new(crate::link_menu::on_url_click(links)),
            data: pictures::DataImages::Drawn,
        })
        .plugin(path_links::Plugin {
            links: links.clone(),
        });
    // Kit excludes inline objects from range highlights. Keep matches as text.
    if search.open {
        extensions
    } else {
        extensions
            .plugin(web_icons::Plugin {
                links: links.clone(),
            })
            .plugin(session_links::Plugin {
                links: links.clone(),
            })
    }
}

/// The Markdown `text` of message `entry`: a prompt's, a reply's or a bot's,
/// which all draw the same things, each in a style of its own
/// ([`wide_tables::draw`]). `videos` plays its videos.
fn message_text(
    text: &Entity<TextViewState>,
    entry: usize,
    videos: Option<&video::Source>,
    pictures: &Entity<Pictures>,
    links: &Entity<PathLinks>,
    search: &Find,
) -> TextView {
    let extensions = message_extensions(pictures, links, entry, search);
    let extensions = match videos {
        Some(source) => extensions.plugin(source.plugin(entry, text, pictures)),
        None => extensions,
    };
    decoded::text_view(text)
        .code_block_actions(code_actions)
        .markdown_extensions(extensions)
        .on_link_click(link_menu::on_url_click(links))
        .selectable(true)
}

/// How tall an image attached to a user message or made by a tool is, in
/// rems: a screenshot's layout reads at this size, and two side by side
/// fit the transcript's measure.
pub(crate) const IMAGE_HEIGHT: f32 = 10.;

/// Give Discord one forge request deadline before the single retry. A
/// missing picture and a temporary outage both arrive as failed fetches.
pub(crate) const AVATAR_RETRY: Duration = Duration::from_secs(60);

/// A code block's padding above its code. Kit puts [`code_actions`] in the
/// top corner, 8px down; its copy button is 20px tall, its icon 12px to 24px
/// down. This starts the code's letters about 4px under the icon, so the
/// corner sits in the padding rather than over the first line.
#[expect(
    clippy::disallowed_methods,
    reason = "it fits Kit's code-block corner, which is placed in pixels"
)]
const CODE_BLOCK_PAD_TOP: Pixels = px(26.);

/// A code block's padding below its code, as far from its last line's
/// letters as Kit's corner leaves the first line's under the icon.
#[expect(
    clippy::disallowed_methods,
    reason = "it fits Kit's code-block corner, which is placed in pixels"
)]
const CODE_BLOCK_PAD_BOTTOM: Pixels = px(21.);

/// Kit measures 12 px per side but paints 0.75 rem.
#[expect(
    clippy::disallowed_methods,
    reason = "match Kit's table column measurement in pixels"
)]
const TABLE_CELL_PAD: Pixels = px(12.);

/// The group a message's hover shows its time through.
const MESSAGE_GROUP: &str = "message";

/// A Markdown heading's size relative to the body text, by level. Kit 1.1.0
/// steps down from 1.8 and sets `####` at body size, so the `##` and `###`
/// headings replies use came out barely bigger than their text; these follow
/// GitHub's 2 / 1.5 / 1.25, a step larger below `#`, and keep `####` above
/// the body.
fn heading_scale(level: u8) -> f32 {
    match level {
        1 => 2.,
        2 => 1.6,
        3 => 1.3,
        4 => 1.15,
        5 => 1.,
        _ => 0.9,
    }
}

/// How messages and cards draw their Markdown, around body text of size
/// `body`. Kit's heading sizes are pixels, so they come from `body` to follow
/// the UI scale.
pub(crate) fn message_style(body: Pixels, cx: &App) -> TextViewStyle {
    let table_cell = if cx.global::<Settings>().ui_scale.percent() >= 100 {
        StyleRefinement::default().px(TABLE_CELL_PAD)
    } else {
        StyleRefinement::default()
    };
    TextViewStyle {
        heading_base_font_size: body,
        // Kit's least width, 4 rem, would cut off the last columns of a wide
        // table that doesn't scroll.
        table_cell: table_cell.min_w_0(),
        code_block: StyleRefinement::default()
            .pt(CODE_BLOCK_PAD_TOP)
            .pb(CODE_BLOCK_PAD_BOTTOM),
        ..TextViewStyle::default()
    }
    .heading_font_size(|level, body| body * heading_scale(level))
}

/// The share of a reply's column its prose takes: [`PROSE_WIDTH`] of what
/// [`TIME_LANE_REMS`] leaves of [`CONTENT_WIDTH`]. A share, not a cap, so
/// [`reply_style`] can undo it for code and tables at any pane width.
const PROSE_SHARE: f32 = PROSE_WIDTH.0 / (CONTENT_WIDTH.0 - TIME_LANE_REMS);

/// How much of a reply's column its prose takes in `room`: all of it on a
/// phone's page, which has no time lane.
fn prose_share(room: Room) -> f32 {
    match room {
        Room::Sides => PROSE_SHARE,
        Room::Page => 1.,
    }
}

/// [`message_style`] for a reply, whose text is [`prose_share`] of its
/// column: code blocks and tables run past it, to the whole column.
fn reply_style(room: Room, cx: &App) -> TextViewStyle {
    let mut style = message_style(cx.theme().font_size, cx);
    let column = relative(1. / prose_share(room));
    style.code_block = style.code_block.w(column);
    style.table = style.table.w(column);
    if room == Room::Page {
        style.table_cell = style.table_cell.px_1p5();
    }
    style
}

/// The body size of text in a user's bubble: Kit's `BubbleContent` sets it
/// `text_sm`, 0.875 rem.
pub(crate) fn small_text(cx: &App) -> Pixels {
    cx.theme().font_size * 0.875
}

/// Kit 1.1's `BubbleContent` uses relative(1.625) for its line height.
pub(crate) fn bubble_line(cx: &App) -> Pixels {
    small_text(cx) * 1.625
}

/// How long a copy button shows a check after it copies, as Kit's own
/// `Clipboard` does.
pub(crate) const COPIED_FOR: Duration = Duration::from_secs(2);

/// A code block's corner in a message or card: its language, and a button
/// that copies its code. Kit drops its own language name once a block has
/// actions, so this sets it, as Kit does.
pub(crate) fn code_actions(
    block: &CodeBlock,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let copied = window.use_keyed_state("copy-code-copied", cx, |_, _| false);
    let shows_check = *copied.read(cx);
    let code = block.code();
    // Not Kit's `Clipboard`: that is a ghost button, whose hover is the
    // theme's accent, the color Kit fills a code block with, so hovering it
    // showed nothing. This is its button and behavior, with a hover the
    // block shows.
    let hover = cx.theme().secondary_active;
    let copy = Button::new("copy-code")
        .custom(
            ButtonCustomVariant::new(cx)
                .foreground(cx.theme().secondary_foreground)
                .hover(hover)
                .active(hover),
        )
        .xsmall()
        .icon(if shows_check {
            Lucide::Check
        } else {
            Lucide::Copy
        })
        .tooltip("Copy code")
        .accessibility_label("Copy code")
        .when(!shows_check, |button| {
            button.on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
                copied.update(cx, |copied, cx| {
                    *copied = true;
                    cx.notify();
                });
                let copied = copied.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(COPIED_FOR).await;
                    copied.update(cx, |copied, cx| {
                        *copied = false;
                        cx.notify();
                    });
                })
                .detach();
            })
        });
    h_flex()
        .gap_1()
        .children(block.lang().filter(|lang| !lang.is_empty()).map(|lang| {
            div()
                .font_family(cx.theme().font_family.clone())
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(lang)
        }))
        .child(copy)
}

/// The ⋯ button of `kind` message `ix`, whose menu holds Copy and its `moves`,
/// and the time it `arrived`. Both show once `reach`'s row is reached for, and
/// while the menu is open, as it has the keyboard then.
fn more(
    (kind, controls): (&str, Option<message_actions::Controls>),
    ix: Ix,
    reach: &Reach,
    copy_text: &CopyText,
    moves: Option<MenuMoves>,
    arrived: Option<chrono::DateTime<chrono::Utc>>,
    cx: &App,
) -> OnReach {
    let copy_text = Rc::clone(copy_text);
    let page = controls.as_ref().is_some_and(|c| c.room == Room::Page);
    let newest = controls.as_ref().is_some_and(|c| c.newest);
    let (id, buttons) = controls.map(|c| (c.id, c.buttons)).unzip();
    let button = Button::new(SharedString::from(format!("{kind}-{ix}-menu")))
        .ghost()
        .xsmall()
        .when(page, |b| {
            b.min_w(crate::design::FINGER)
                .min_h(crate::design::FINGER)
                .rounded(crate::design::FINGER / 2.)
        })
        .icon(Icon::new(Lucide::Ellipsis).text_color(cx.theme().muted_foreground))
        .accessibility_label("More")
        .tooltip("More")
        .dropdown_menu(move |menu, _, _| {
            let copy_text = Rc::clone(&copy_text);
            let copy = crate::menus::action(
                if id.is_some() { "Copy text" } else { "Copy" },
                Lucide::Copy,
            )
            .on_click(move |_, _, cx| {
                let text = copy_text(ix, cx);
                cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
            });
            let menu = menu.item(copy).when_some(id.clone(), |menu, id| {
                menu.item(
                    crate::menus::action("Copy message ID", Lucide::Hash).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                        },
                    ),
                )
            });
            match &moves {
                Some(moves) => moves.add_to(menu),
                None => menu,
            }
        });
    let time = arrived.map(|at| time_label(format!("{kind}-{ix}-time"), at, cx));
    let shown = h_flex()
        .children(buttons)
        .child(button)
        .children(time.map(|t| div().ml(space::SIBLING).child(t)));
    OnReach::new(format!("{kind}-{ix}-more"), reach, shown).when(newest, OnReach::newest)
}

/// A time as the messages show it, small and faint; it says it in full on its
/// own hover, and to a screen reader. `id` is the element's, which its tooltip
/// needs.
fn time_label(id: String, at: chrono::DateTime<chrono::Utc>, cx: &App) -> impl IntoElement {
    let stamp = SharedString::from(time::stamp(at));
    div()
        .id(SharedString::from(id))
        .test_support()
        .flex_none()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(time::clock(at))
        .aria_label(stamp.clone())
        .tooltip(move |window, cx| Tooltip::new(stamp.clone()).build(window, cx))
}

/// What a click in the transcript asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Open or fold part of work row `row`.
    Fold { row: usize, fold: Fold },
    /// Open or fold a finished turn's working.
    Worked { turn: usize },
    /// Open or close handoff `entry`'s summary under its notice, or the
    /// earlier messages from Discord that entry `entry` has.
    Card { entry: usize },
}

/// Carries out an [`Action`]; the session view owns the transcript.
pub(crate) type ActionHandler = Rc<dyn Fn(Action, &mut Window, &mut App)>;

/// What the Copy of the message at an entry takes ([`Transcript::copied`]).
pub(crate) type CopyText = Rc<dyn Fn(Ix, &App) -> SharedString>;

/// What a click in the transcript calls: `act` for what changes the
/// transcript, `open` for what a line, a card or a step links, which the
/// session view opens, and `moves` for a message's moves along the
/// session's tree.
pub(crate) struct Handlers {
    pub(crate) bot_name: Option<SharedString>,
    pub(crate) session: rho_ui_core::SessionId,
    pub(crate) chat: rho_ui_core::chat::Chat,
    pub(crate) message: MessageHandler,
    pub(crate) act: ActionHandler,
    pub(crate) open: link::OpenHandler,
    pub(crate) copy_text: CopyText,
    pub(crate) moves: MoveHandler,
    /// The older-history row's Retry.
    pub(crate) retry_older: RetryHandler,
    /// Reads a cut output whole, for its Copy all.
    pub(crate) whole: work::WholeText,
    /// A deferred item's Retry, for every failed one.
    pub(crate) retry_outputs: OutputRetry,
    /// The latest handoff's Retry, once it failed.
    pub(crate) retry_handoff: HandoffRetry,
}

/// Builds the content of the scroller's item at a [`Place`]:
/// [`Transcript::render_content`], reached through the session view, because
/// a fold builds its content only while it shows, after
/// [`Transcript::render_item`] returned.
pub(crate) type ItemContent = Rc<dyn Fn(Place, &mut Window, &mut App) -> AnyElement>;

/// How a turn of the transcript stands to the rows of the session's tree,
/// by what opens it. A steer starts a row of its own, as a prompt does,
/// under the same message ID live and replayed; the tree keeps a turn a
/// wake opens in the row before it, though the transcript times it on its
/// own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opens {
    /// A prompt or steer the tree has: it starts a row.
    Row,
    /// A wake: it goes on in the row before.
    Within,
    /// A prompt or steer the tree doesn't have, as one sent since it was
    /// read: no row can be told.
    Unknown,
}

/// An entry's Markdown, or one part of a reply's, parsed once and kept
/// while the transcript lives.
///
/// Kit's `TextView::markdown` keeps its parse only while it is drawn in
/// consecutive frames. A message the list scrolled out of its drawn range
/// was parsed anew when it came back, in the background for one over 4 KiB,
/// so it drew empty for a frame, then at its height: a 2,884px reply drew
/// 15px, then 2,884px, and the transcript jumped as it scrolled up.
struct Markdown {
    text: Entity<TextViewState>,
    /// Its entry's row, which moves as older history loads before it.
    row: Rc<Cell<usize>>,
    /// The Markdown the text was last given: the part's, with its
    /// confirmed paths written as links ([`path_links::mention::mark`]).
    shown: String,
    /// The sessions it may link to, by ID.
    sessions: Vec<String>,
    /// Remeasures the text's item when it lays out anew: its parse arrived.
    _relayout: Subscription,
}

/// A session's transcript state. Flat arrays indexed by row, entry or turn.
pub(crate) struct Transcript {
    scroller: Entity<MessageScrollerState>,
    scroll: Scroll,
    rail: turn_rail::TurnRail,
    /// The keyboard's place in what folds.
    keys: Keys,
    timeline: Timeline,
    release: Option<Release>,
    /// Received bytes per entry. The daemon can resume an earlier message
    /// by ID even after another row has released its prefix.
    message_bytes: Vec<usize>,
    /// Which of the scroller's items each row takes. Shared with each
    /// [`Markdown`], which finds its item as the rows before it change.
    items: Rc<RefCell<Items>>,
    /// Per row: whether a work row lists its steps.
    steps: Vec<Disclosure>,
    /// Per entry: whether a step shows its details, or a handoff its
    /// summary.
    details: Vec<Disclosure>,
    /// The lines of what the session was told, by the rows they depend on.
    scopes: RefCell<told::Scopes>,
    /// Whether each turn says how it ended, once it did: a Rho from before
    /// 3.33 says so only of those that end while this is open.
    pub(crate) tells_ends: bool,
    /// Per child's card drawn since its result came: the result's gist,
    /// read once rather than each frame.
    excerpts: RefCell<HashMap<usize, Option<SharedString>>>,
    /// Per turn: how its working shows once it finished.
    worked: Vec<Working>,
    /// How the turn was cut short that the box over the composer is about.
    boxed: Option<CutShort>,
    /// The running turn, and since when. A finished turn's time is the
    /// daemon's ([`Timeline::worked`]).
    clock: TurnClock,
    /// While the session is followed again and has yet to catch up: how long
    /// the attach says its turn had run, and when it said so. Until then the
    /// clock runs the turn from before.
    followed_again: Option<(Option<Duration>, TurnInstant)>,
    /// What the session's running browser calls do.
    browsing: Browsing,
    /// Diff viewers, made when a step with patches first opens.
    diffs: Vec<DiffView>,
    /// Text views of steps' Markdown details, made when they first open.
    bodies: Vec<BodyView>,
    /// Where the deferred items of the open steps stand.
    outputs: Outputs,
    /// What the find bar found.
    find: Find,
    /// Per entry: a user message's attachments, or a tool's images, ready
    /// to draw.
    attachments: Vec<Vec<Preview>>,
    videos: video::Source,
    /// The images the session's messages show by path.
    pictures: Entity<Pictures>,
    /// The paths the session mentions, and which are files.
    links: Entity<PathLinks>,
    /// The sessions its steps and children's cards link to, as the
    /// sidebar says or last said them ([`Self::set_sessions`]).
    sessions: HashMap<SessionId, Linked>,
    /// The titles of the sessions its messages link to, by ID, of those the
    /// sidebar lists ([`Self::sync_session_links`]).
    linked_titles: HashMap<String, Arc<str>>,
    /// Titles for messages sent without one from a linked machine, by message id.
    senders: HashMap<String, SharedString>,
    /// Per entry: a message's text, with one for each part of a reply; none
    /// for anything else.
    markdown: Vec<Vec<Markdown>>,
    /// What the session's tree lets each prompt's message do, by the
    /// message's ID ([`Self::set_marks`]).
    marks: HashMap<String, Marks>,
    /// Why the session has no tree to move along, as when its runtime
    /// keeps its own conversation: its prompts' moves show greyed out.
    refused: Option<SharedString>,
    /// Whether the marks are the tree as it is, so the moves take clicks.
    read: TreeRead,
    /// The session's older history, which the row above the first shows.
    older: Older,
    /// What element IDs call its entries, turns and runs of work.
    names: Names,
    /// A flight that began before the prompt joined the transcript.
    entered: HashMap<String, motion::Departure>,
    /// The messages the conversation doesn't have yet.
    tail: tail::Tail,
    /// The user messages that stood in the tail as they came, by ID.
    stood: HashMap<String, tail::Stood>,
    /// How the entries of the last [`Self::sync`] came, or `Replay` since a
    /// rebuild ([`Self::truncate`]).
    feed: Feed,
    /// The session's models, and those the daemon lists for each runtime,
    /// which its handoffs name the models they move between by
    /// ([`Self::set_handoffs`]).
    models: Option<ModelOptions>,
    listed: Rc<[ModelChoice]>,
    /// The providers the session's machine lists, which mark those models.
    providers: Rc<[ProviderEntry]>,
    /// The session's latest handoff, by its entry's index.
    latest_handoff: Option<usize>,
    /// The failed handoff that offers Retry, by its entry's index, and the
    /// model Retry hands off to.
    retry: Option<(usize, ModelRef)>,
    /// How a bot's session looks; none for any other.
    pub(crate) reactions: rho_ui_core::chat::Marks,
    reacting: HashMap<usize, chat::Badge>,
    reaction_images: crate::emoji::ReactionImages,
    chat: Option<Chat>,
    /// Live posts still sending, and whether their text started streaming.
    sending: HashMap<String, bool>,
    arrivals: HashMap<String, chat::Delivery>,
    avatars: Rc<chat::Avatars>,
    /// The machines' bots, by name; see [`Self::set_bots`].
    bots: Vec<(SharedString, crate::bot_face::Portrait)>,
    /// Discord channels and accounts, by id; see [`Self::name_discord`].
    discord: HashMap<String, String>,
    /// The machines whose sessions open here; see [`Self::set_reached`].
    reached: Vec<DaemonId>,
}

/// How a [`Transcript::sync`]'s entries come: in a replay of the session's
/// past, or live once it caught up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Feed {
    Replay,
    Live,
}

impl Transcript {
    /// The transcript of a session in folder `cwd`, whose pictures and
    /// paths are read and checked there.
    pub(crate) fn new(
        cwd: &crate::machines::Place,
        workspaces: &Entity<Workspaces>,
        cx: &mut App,
    ) -> Self {
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx));
        let scroll = Scroll::new(scroller.clone());
        let links = cx.new(|_| PathLinks::new(cwd.clone(), workspaces.clone()));
        Self {
            videos: video::Source::new(cwd, workspaces, &links, scroll.clone(), cx),
            pictures: cx.new(|_| Pictures::files(cwd.clone(), workspaces.clone())),
            links,
            sessions: HashMap::new(),
            linked_titles: HashMap::new(),
            senders: HashMap::new(),
            keys: Keys::new(scroll.clone(), cx),
            scroll,
            rail: turn_rail::TurnRail::new(cx),
            scroller,
            timeline: Timeline::default(),
            release: None,
            message_bytes: Vec::new(),
            items: Rc::default(),
            steps: Vec::new(),
            details: Vec::new(),
            names: Names::default(),
            scopes: RefCell::default(),
            tells_ends: true,
            excerpts: RefCell::default(),
            worked: Vec::new(),
            boxed: None,
            clock: TurnClock::default(),
            followed_again: None,
            browsing: Browsing::default(),
            diffs: Vec::new(),
            bodies: Vec::new(),
            outputs: Outputs::new(),
            find: Find::default(),
            attachments: Vec::new(),
            markdown: Vec::new(),
            marks: HashMap::new(),
            refused: None,
            read: TreeRead::Stale,
            older: Older::None,
            entered: HashMap::new(),
            tail: tail::Tail::default(),
            stood: HashMap::new(),
            feed: Feed::Replay,
            models: None,
            listed: Rc::from([]),
            providers: Rc::from([]),
            latest_handoff: None,
            retry: None,
            reactions: rho_ui_core::chat::Marks::default(),
            reacting: HashMap::new(),
            reaction_images: crate::emoji::ReactionImages::default(),
            chat: None,
            sending: HashMap::new(),
            arrivals: HashMap::new(),
            avatars: Rc::new(chat::Avatars::new(&cwd.machine, workspaces)),
            bots: Vec::new(),
            discord: HashMap::new(),
            reached: Vec::new(),
        }
    }

    /// Takes what the session's handoff notices show: its `models`, as its
    /// options list them, and the models the daemon `listed` for each
    /// runtime, which name a handoff's sides and the model it stays on,
    /// the `providers` its machine lists, which mark them, and whether its
    /// `settings` may change, which a failed one's Retry does. A notice
    /// whose names, marks or Retry change is measured again.
    pub(crate) fn set_handoffs(
        &mut self,
        models: Option<&ModelOptions>,
        listed: Rc<[ModelChoice]>,
        providers: Rc<[ProviderEntry]>,
        settings: Availability,
        entries: &[Entry],
        cx: &mut App,
    ) {
        let retry = (settings == Availability::Enabled)
            .then(|| handoff::retry(entries, models.map(ModelOptions::current)))
            .flatten();
        let latest = handoff::latest(entries).map(|(ix, _)| ix);
        let named = self.models.as_ref() == models
            && Rc::ptr_eq(&self.listed, &listed)
            && self.providers == providers;
        if named && self.retry == retry && self.latest_handoff == latest {
            return;
        }
        if !named {
            self.models = models.cloned();
            self.listed = listed;
            self.providers = providers;
        }
        self.latest_handoff = latest;
        self.retry = retry;
        for (ix, entry) in entries.iter().enumerate() {
            if let (Entry::Handoff(_), Some(row)) = (entry, self.timeline.row_of(ix)) {
                self.remeasure(row..row + 1, cx);
            }
        }
    }

    /// Takes what the session's tree lets each prompt's message do, by
    /// the message's ID, and whether that is the tree as it is: marks of a
    /// tree that may have changed wait. A message whose switcher shows or
    /// goes is measured again.
    pub(crate) fn set_marks(
        &mut self,
        marks: HashMap<String, Marks>,
        read: TreeRead,
        entries: &[Entry],
        cx: &mut App,
    ) {
        self.read = read;
        if self.marks == marks {
            return;
        }
        let before = self.marked_rows(entries);
        self.marks = marks;
        let after = self.marked_rows(entries);
        for &row in before.symmetric_difference(&after) {
            self.remeasure(row..row + 1, cx);
        }
    }

    /// Says why the session has no tree to move along, so its prompts'
    /// moves show greyed out with it; `None` once it may have one.
    pub(crate) fn set_refused(&mut self, refused: Option<SharedString>) {
        self.refused = refused;
    }

    /// The rows the marks give a line of their own: a prompt's switcher.
    fn marked_rows(&self, entries: &[Entry]) -> HashSet<usize> {
        (0..entries.len())
            .filter(|&ix| {
                matches!(entries[ix], Entry::User(_))
                    && self
                        .offered(ix, entries)
                        .is_some_and(|(marks, _)| marks.version.is_some())
            })
            .filter_map(|ix| self.timeline.row_of(ix))
            .collect()
    }

    /// What message `ix` offers to do along the session's tree, and the ID
    /// of the prompt it is of: a prompt's marks, or for the last reply of
    /// the prompt's row of the tree, the marks that let it continue from
    /// there.
    fn offered(&self, ix: usize, entries: &[Entry]) -> Option<(Marks, SharedString)> {
        if let (Some(_), Entry::User(message)) = (&self.refused, entries.get(ix)?) {
            let marks = Marks {
                rewinds: true,
                ..Marks::default()
            };
            return Some((marks, SharedString::from(message.id().to_owned())));
        }
        if self.marks.is_empty() {
            return None;
        }
        match entries.get(ix)? {
            Entry::User(message) => {
                let marks = *self.marks.get(message.id())?;
                Some((marks, SharedString::from(message.id().to_owned())))
            }
            Entry::Agent(_) => {
                let turn = self.timeline.turn_of(self.timeline.row_of(ix)?)?;
                let (first, prompt) = self.row_prompt(turn, entries)?;
                let marks = *self.marks.get(prompt.id())?;
                // Only the row's last reply: continuing from it keeps the
                // whole row.
                (marks.continues && self.row_last_reply(first, entries) == Some(ix))
                    .then(|| (marks, SharedString::from(prompt.id().to_owned())))
            }
            _ => None,
        }
    }

    /// What message `ix` offers along the session's tree, as drawn now.
    fn offer<'a>(
        &'a self,
        ix: usize,
        entries: &[Entry],
        on_move: &'a MoveHandler,
    ) -> Option<Offer<'a>> {
        self.offered(ix, entries).map(|(marks, prompt)| Offer {
            marks,
            prompt,
            moves: self.moves(),
            on_move,
        })
    }

    /// Whether the messages' moves can be chosen now.
    fn moves(&self) -> Moves<'_> {
        match &self.refused {
            Some(why) => Moves::Refused(why),
            None if self.read == TreeRead::Current && self.clock.running_turn().is_none() => {
                Moves::Live
            }
            None => Moves::Waiting,
        }
    }

    /// How `turn` stands to the rows of the session's tree, by what opens
    /// it.
    fn opens(&self, turn: usize, entries: &[Entry]) -> Opens {
        match self.timeline.opener(turn, entries) {
            Some(Entry::User(message)) if self.marks.contains_key(message.id()) => Opens::Row,
            Some(Entry::Wake(_)) => Opens::Within,
            _ => Opens::Unknown,
        }
    }

    /// The turn that opens the row of the tree `turn` is in, and its
    /// prompt; `None` past a turn the tree can't place.
    fn row_prompt<'a>(
        &self,
        turn: usize,
        entries: &'a [Entry],
    ) -> Option<(usize, &'a UserMessage)> {
        for at in (0..=turn).rev() {
            match self.opens(at, entries) {
                Opens::Row => return Some((at, self.prompt(at, entries)?)),
                Opens::Within => {}
                Opens::Unknown => return None,
            }
        }
        None
    }

    /// The last reply of the row of the tree turn `first` opens: its own
    /// turn's, or a later one's up to the next row; `None` when a turn
    /// before that is one the tree can't place.
    fn row_last_reply(&self, first: usize, entries: &[Entry]) -> Option<usize> {
        let turns = self.timeline.turns().len();
        let mut end = turns;
        for at in first + 1..turns {
            match self.opens(at, entries) {
                Opens::Row => {
                    end = at;
                    break;
                }
                Opens::Within => {}
                Opens::Unknown => return None,
            }
        }
        (first..end)
            .rev()
            .flat_map(|turn| self.timeline.turn_rows(turn).rev())
            .find_map(|row| match self.timeline.rows().get(row)? {
                Row::Message(entry) if matches!(entries[*entry], Entry::Agent(_)) => Some(*entry),
                _ => None,
            })
    }

    /// Scrolls to entry `ix`'s row.
    pub(crate) fn scroll_to_entry(&self, ix: usize, cx: &mut App) {
        self.let_scroll();
        if let Some(row) = self.timeline.row_of(ix) {
            let item = self.items.borrow().of(row..row + 1).start;
            self.scroll.to_item(item, cx);
        }
    }

    pub(crate) fn scroller(&self) -> &Entity<MessageScrollerState> {
        &self.scroller
    }

    /// What reads the images the session's messages show by path: it
    /// says when each read ends ([`PictureRead`]).
    pub(crate) fn pictures(&self) -> &Entity<Pictures> {
        &self.pictures
    }

    /// What checks the paths the session's messages and tool calls
    /// mention: it says when some turn out to be files, and when a link
    /// is clicked.
    pub(crate) fn links(&self) -> &Entity<PathLinks> {
        &self.links
    }

    /// The sessions the steps and children's cards link to are as
    /// `sessions` says; whether that changed what they show. One it no
    /// longer lists, as rho stops listing a subagent's run a while after it
    /// ended, keeps the title it last had, at rest. A child's card is
    /// measured again, as what it says can change its height.
    pub(crate) fn set_sessions(
        &mut self,
        mut sessions: HashMap<SessionId, Linked>,
        senders: HashMap<String, SharedString>,
        entries: &[Entry],
        cx: &mut App,
    ) -> bool {
        for (id, gone) in &self.sessions {
            sessions.entry(id.clone()).or_insert_with(|| Linked {
                status: None,
                listed: false,
                ..gone.clone()
            });
        }
        if self.sessions == sessions && self.senders == senders {
            return false;
        }
        self.sessions = sessions;
        self.senders = senders;
        self.scopes.get_mut().clear();
        self.remeasure_children(entries, cx);
        true
    }

    /// Draws and measures again the messages whose links to sessions show
    /// another title than when this last ran, as it can take another line. For
    /// when the sidebar changes: a new message draws with the titles of then.
    pub(crate) fn sync_session_links(&mut self, cx: &mut App) {
        let messages = || self.markdown.iter().flatten();
        let ids: HashSet<&str> = messages()
            .flat_map(|markdown| markdown.sessions.iter().map(String::as_str))
            .collect();
        let titles = self.links.read(cx).session_titles(&ids, cx);
        for markdown in messages() {
            let mut ids = markdown.sessions.iter();
            if ids.any(|id| titles.get(id) != self.linked_titles.get(id)) {
                (markdown.text).update(cx, TextViewState::invalidate_inline_layout);
            }
        }
        self.linked_titles = titles;
    }

    /// Measures the children's cards again, as what one says changed.
    fn remeasure_children(&self, entries: &[Entry], cx: &mut App) {
        for (ix, entry) in entries.iter().enumerate() {
            if matches!(entry, Entry::Child(_)) {
                if let Some(row) = self.timeline.row_of(ix) {
                    self.remeasure(row..row + 1, cx);
                }
            }
        }
    }

    /// What the sidebar says or last said of the session `call` links, if
    /// it ever listed it.
    fn linked(&self, call: &ChildCall) -> Option<&Linked> {
        self.sessions.get(call.link().session()?)
    }

    /// Messages `found` mention paths now known to be files: they link
    /// them.
    pub(crate) fn links_found(&mut self, found: &[usize], entries: &[Entry], cx: &mut App) {
        self.set_markdowns(found, entries, cx);
    }

    /// Shows the messages' paths as links, or as written while find
    /// searches ([`Self::shown_parts`]), as it starts or stops.
    fn relink(&mut self, entries: &[Entry], cx: &mut App) {
        let mentioning = self.links.read(cx).mentioning(|_| true);
        self.set_markdowns(&mentioning, entries, cx);
    }

    fn set_markdowns(&mut self, ixs: &[usize], entries: &[Entry], cx: &mut App) {
        for &ix in ixs {
            if let Some(entry) = entries.get(ix) {
                self.set_markdown(ix, entry, cx);
            }
        }
    }

    /// Whether entry `ix`'s text is final: not the newest entry of a turn
    /// that runs, which may still be written.
    fn is_settled(&self, ix: usize, entries: &[Entry]) -> bool {
        self.clock.running_turn().is_none() || ix + 1 < entries.len()
    }

    /// Finds the paths entry `ix` mentions and has them checked: a tool
    /// call's in its line, a message's, a bot's too, in its text once final.
    fn scan(&self, ix: usize, entries: &[Entry], cx: &mut App) {
        match entries.get(ix) {
            Some(Entry::Tool(tool)) if tool.post().is_none() => {
                self.links.update(cx, |links, cx| {
                    if let Some((_, target)) = path_links::card_target(tool) {
                        links.want([target.path.as_str()], cx);
                    }
                });
            }
            Some(
                entry @ (Entry::User(_) | Entry::Agent(_) | Entry::Handoff(_) | Entry::Tool(_)),
            ) if self.is_settled(ix, entries) => {
                let parts = markdown_parts(entry, ix, self.release.as_ref(), &[]);
                self.links
                    .update(cx, |links, cx| links.scan(ix, &parts, cx));
            }
            _ => {}
        }
    }

    /// Entry `ix`'s Markdown parts as its text views are given them: with
    /// the paths found to be files written as links, but as written while
    /// find searches, which can't mark text in a link, as Kit draws a link
    /// whole.
    fn shown_parts(&self, ix: usize, entry: &Entry, cx: &App) -> Vec<String> {
        let previous = self.markdown.get(ix).map_or(&[][..], Vec::as_slice);
        let sources = markdown_parts(entry, ix, self.release.as_ref(), previous);
        if self.find_count() != find::Count::NoQuery {
            return sources.into_iter().map(str::to_owned).collect();
        }
        self.links.read(cx).shown(ix, &sources)
    }

    pub(crate) fn surface_motion(&self, cx: &App) -> Option<motion::Arrival> {
        if self.feed != Feed::Live || !self.scroll.follows(cx) {
            return None;
        }
        let at = motion::Arrival::now(cx)?;
        self.scroll.shift_rows(at, scroll::Rows::Together, cx);
        Some(at)
    }

    /// Surface `surface` changed: what it shows, or which of its entries
    /// draws it. Its rows are measured again.
    pub(crate) fn surface_changed(&self, surface: &str, entries: &[Entry], cx: &mut App) {
        for (ix, entry) in entries.iter().enumerate() {
            if matches!(entry, Entry::Surface(shown) if shown.surface() == surface) {
                if let Some(row) = self.timeline.row_of(ix) {
                    self.remeasure(row..row + 1, cx);
                }
            }
        }
    }

    /// The surface row `row` is for, if it is a surface's row.
    fn surface_row<'a>(&self, row: usize, entries: &'a [Entry]) -> Option<&'a SurfaceRef> {
        let Row::Message(entry) = self.timeline.rows().get(row)? else {
            return None;
        };
        match entries.get(*entry)? {
            Entry::Surface(shown) => Some(shown),
            _ => None,
        }
    }

    /// A picture of message `entry` was read, or is read again, which
    /// changes the message's height.
    pub(crate) fn picture_read(&self, read: &PictureRead, cx: &mut App) {
        if let Some(row) = self.timeline.row_of(read.entry) {
            let items = self.items.borrow().of(row..row + 1);
            self.scroll.picture_read(items, cx);
        }
    }

    fn prompt_arrived(&mut self, message: &UserMessage, cx: &App) {
        let departure = if let Some((stood, departure)) = self.tail.stands(message.text(), cx) {
            self.stood.insert(message.id().to_owned(), stood);
            departure
        } else if message.origin().is_none() && self.scroll.follows(cx) {
            motion::Arrival::now(cx).map(|at| motion::Departure { at, origin: None })
        } else {
            None
        };
        if let Some(sent) = departure {
            self.scroll.shift(sent, cx);
            self.entered
                .retain(|_, flight| flight.at.sample(cx).is_some());
            self.entered.insert(message.id().to_owned(), sent);
        }
    }

    /// Places entries added since the last call in rows, which came as
    /// `feed` says. A user message among them is one this client saw arrive
    /// only if the last call's came live too: the entries of the call that
    /// ends a replay, and of the first after a rebuild, are history.
    pub(crate) fn sync(&mut self, entries: &[Entry], feed: Feed, cx: &mut App) -> Feed {
        let live = self.feed == Feed::Live && feed == Feed::Live;
        self.feed = feed;
        let synced = self.timeline.sync(entries);
        if let Some(row) = synced.grew {
            self.remeasure(row..row + 1, cx);
        }
        let seen_entries = self.markdown.len();
        // The entry that was newest may be final now that more follow.
        if let Some(last) = seen_entries
            .checked_sub(1)
            .filter(|_| entries.len() > seen_entries)
        {
            self.scan(last, entries, cx);
            self.set_markdown(last, &entries[last], cx);
        }
        for (ix, entry) in entries.iter().enumerate().skip(seen_entries) {
            match entry {
                Entry::User(message) if live => {
                    self.prompt_arrived(message, cx);
                }
                _ => {}
            }
            self.scan(ix, entries, cx);
            let markdown = self.markdown(ix, entry, cx);
            self.markdown.push(markdown);
            self.message_bytes.push(streaming::bytes(entry));
        }
        let rows = self.timeline.rows().len();
        let counts: Vec<usize> = (rows - synced.added..rows)
            .map(|row| self.item_count(row, entries))
            .collect();
        let added = self.items.borrow_mut().extend(counts);
        self.splice(added, cx);
        let known = self.clock.turns();
        let turns = self.timeline.turns().len();
        if turns > known {
            self.rail.turns_changed();
        }
        let seen = self.attachments.len();
        self.attachments
            .extend(entries.iter().skip(seen).map(previews));
        self.steps.resize(rows, Disclosure::Folded);
        self.details.resize(entries.len(), Disclosure::Folded);
        self.worked.resize(turns, Working::Folded);
        self.clock.extend(turns.saturating_sub(known));
        for turn in known..turns {
            let opener = self.timeline.opener(turn, entries);
            let steer = matches!(opener, Some(Entry::User(prompt)) if prompt.is_steer());
            if steer || matches!(opener, Some(Entry::Wake(_))) {
                self.split(turn, steer.then_some(Working::Joined), entries, cx);
            }
        }
        // A finished turn that grows, as history replays, folds more rows.
        if let Some(newest) = turns.checked_sub(1) {
            if (synced.added > 0 || synced.grew.is_some()) && self.clock.is_finished(newest) {
                self.remeasure(self.timeline.turn_rows(newest), cx);
            }
        }
        // A child's card added under another joins its box: the box's
        // first card counts it, and the one above loses its gap.
        let first_new = rows - synced.added;
        if synced.added > 0 && self.child_at(first_new, entries).is_some() {
            if let Some(above) = self.box_above(first_new, entries) {
                self.remeasure(self.box_start(above, entries)..first_new, cx);
            }
        }
        self.find_changed(seen_entries..entries.len(), entries, cx);
        if !live && feed == Feed::Live {
            // Turns that ended as history replayed were never told so here.
            self.retell(0..rows, entries, cx);
        } else if synced.added > 0 {
            self.retell(first_new..rows, entries, cx);
        }
        if live {
            Feed::Live
        } else {
            Feed::Replay
        }
    }

    /// Whether `row` keeps a gap below it: every row but a child's card above
    /// another in its box.
    fn keeps_gap_below(&self, row: usize, entries: &[Entry]) -> bool {
        self.child_at(row, entries).is_none() || self.box_below(row, entries).is_none()
    }

    pub(crate) fn stop_arrivals(&mut self, cx: &mut App) {
        self.finish_reactions(cx);
        self.arrivals.clear();
        self.entered.clear();
        self.tail.stop_arrivals();
        self.scroll.stop_shift();
    }

    /// Drops the rows from entry `from` on, for a replay to build them again.
    pub(crate) fn rebuild_from(&mut self, from: usize, entries: &[Entry], cx: &mut App) {
        self.scroll.rebuilds();
        self.truncate(from, entries, cx);
    }

    /// Forgets what it built for entries from `from` on, which went or
    /// moved, as a discarded response's do; [`Self::sync`] builds what is
    /// there now.
    pub(crate) fn truncate(&mut self, from: usize, entries: &[Entry], cx: &mut App) {
        self.leave_videos(cx);
        self.release = self.release.take().filter(|hold| hold.entry < from);
        let rows = self.timeline.truncate(from);
        self.rail.turns_changed();
        // What comes in its place is the daemon's account again, not news.
        self.feed = Feed::Replay;
        self.stop_arrivals(cx);
        let turns = self.timeline.turns().len();
        self.steps.truncate(rows);
        self.details.truncate(from);
        self.names.truncate(from);
        self.excerpts.get_mut().retain(|&entry, _| entry < from);
        self.attachments.truncate(from);
        self.markdown.truncate(from);
        self.message_bytes.truncate(from);
        self.links.update(cx, |links, _| links.forget_from(from));
        self.pictures
            .update(cx, |pictures, _| pictures.forget_from(from));
        self.diffs.retain(|diff| diff.entry < from);
        self.bodies.retain(|body| body.entry < from);
        self.find_truncate(from);
        self.worked.truncate(turns);
        self.clock.truncate(turns);
        let gone = self.items.borrow_mut().truncate(rows);
        self.splice(gone, cx);
        self.retell(rows.saturating_sub(1)..rows, entries, cx);
        // A run of work may have lost steps.
        if let Some(last) = rows.checked_sub(1) {
            self.remeasure(last..rows, cx);
            // A box of children's cards may have lost its last ones.
            if let Some(child) = self.shown_above(rows, entries) {
                if self.child_at(child, entries).is_some() {
                    self.remeasure(self.box_start(child, entries)..rows, cx);
                }
            }
        }
    }

    /// Entry `ix` was added or changed. A new entry gets its row in
    /// [`Self::sync`].
    pub(crate) fn changed(&mut self, entries: &[Entry], ix: usize, cx: &mut App) {
        self.excerpts.get_mut().remove(&ix);
        // A new entry gets its attachments in `sync`. A tool call's status
        // or text changes far more often than its images, and a preview
        // copies and hashes the whole image, so it is made again only for
        // images that changed.
        if let (Some(attachments), Some(entry)) = (self.attachments.get_mut(ix), entries.get(ix)) {
            if !shows_images_of(attachments, entry) {
                *attachments = previews(entry);
            }
        }
        if let Some(entry) = entries.get(ix) {
            self.scan(ix, entries, cx);
            self.set_markdown(ix, entry, cx);
        }
        if let Some(Entry::Tool(tool)) = entries.get(ix) {
            if let Some(diff) = self.diffs.iter_mut().find(|diff| diff.entry == ix) {
                diff.update(tool, cx);
            }
        }
        if let Some(step) = entries
            .get(ix)
            .and_then(|entry| Step::shown(entry, ix, self.release.as_ref()))
        {
            if let Some(body) = self.bodies.iter_mut().find(|body| body.entry == ix) {
                body.update(step, cx);
            }
        }
        self.find_changed(ix..ix + 1, entries, cx);
        // Open before its patch or body came: their views are made now.
        if self.details.get(ix).is_some_and(|open| open.is_open()) {
            self.open_views(ix, entries, cx);
        }
        if let Some(row) = self.timeline.row_of(ix) {
            self.remeasure(row..row + 1, cx);
            // One that grows moves no line.
            if !matches!(entries[ix], Entry::Agent(_) | Entry::Thought(_)) {
                self.retell(row..row + 1, entries, cx);
            }
        }
    }

    /// Makes step `ix`'s diff viewer and the text view of its Markdown
    /// details, those it has and lacks, as its details open.
    fn open_views(&mut self, ix: usize, entries: &[Entry], cx: &mut App) {
        let (Some(step), Some(row)) = (
            entries
                .get(ix)
                .and_then(|entry| Step::shown(entry, ix, self.release.as_ref())),
            self.timeline.row_of(ix),
        ) else {
            return;
        };
        if let Step::Tool(tool) = step {
            if !self.diffs.iter().any(|diff| diff.entry == ix) {
                let scroll = self.scroll.clone();
                let on_fold = move |cx: &mut App| scroll.hold_until_settled(cx);
                self.diffs.extend(DiffView::new(ix, tool, on_fold, cx));
            }
        }
        if self.bodies.iter().any(|body| body.entry == ix) {
            return;
        }
        let scroll = self.scroll.clone();
        let items = Rc::clone(&self.items);
        let relayout = move |row: usize, cx: &mut App| {
            let items = items.borrow().of(row..row + 1);
            scroll.remeasure(items, cx);
        };
        if let Some(body) = BodyView::new((ix, row), step, relayout, cx) {
            if body.state().read(cx).is_parsing() {
                self.scroll.parses(body.state());
            }
            self.bodies.push(body);
            self.find_opened(ix, entries, cx);
        }
    }

    /// Entry `ix`'s Markdown, parsing from now, if it has any.
    fn markdown(&self, ix: usize, entry: &Entry, cx: &mut App) -> Vec<Markdown> {
        let Some(row) = self.timeline.row_of(ix) else {
            return Vec::new();
        };
        let sources = self.shown_parts(ix, entry, cx);
        let parts = sources.into_iter().enumerate();
        parts
            .map(|(part, source)| {
                // One that stood in the tail is parsed already.
                let parsed = match entry {
                    Entry::User(message) if source == message.text() => {
                        (self.stood.get(message.id())).and_then(|stood| stood.text.clone())
                    }
                    _ => None,
                };
                self.part(row, part, source, parsed, cx)
            })
            .collect()
    }

    /// Part `part` of the Markdown of `row`'s entry: `parsed`, or `source`,
    /// parsing from now.
    fn part(
        &self,
        row: usize,
        part: usize,
        source: String,
        parsed: Option<Entity<TextViewState>>,
        cx: &mut App,
    ) -> Markdown {
        let text = parsed.unwrap_or_else(|| cx.new(|cx| TextViewState::markdown(&source, cx)));
        let scroll = self.scroll.clone();
        let items = Rc::clone(&self.items);
        let row = Rc::new(Cell::new(row));
        let at = Rc::clone(&row);
        // One over 4 KiB is parsed in the background, and empty until then.
        let mut empty = text.read(cx).is_parsing();
        if empty {
            scroll.parses(&text);
        }
        let relayout = cx.observe(&text, move |text, cx| {
            let row = at.get();
            let Some(item) = items.borrow().of(row..row + 1).nth(part) else {
                return;
            };
            if empty && !text.read(cx).is_parsing() {
                empty = false;
                scroll.filled(item, cx);
            } else {
                scroll.remeasure(item..item + 1, cx);
            }
        });
        Markdown {
            text,
            row,
            sessions: session_links::linked_ids(&source),
            shown: source,
            _relayout: relayout,
        }
    }

    /// Shows entry `ix`'s Markdown as it is now. A reply that streams in
    /// grows its last part, and its row takes an item more for each part
    /// more.
    fn set_markdown(&mut self, ix: usize, entry: &Entry, cx: &mut App) {
        let (Some(row), Some(shown)) = (
            self.timeline.row_of(ix),
            self.markdown.get(ix).map(Vec::len),
        ) else {
            return;
        };
        let sources = self.shown_parts(ix, entry, cx);
        let count = sources.len();
        let mut sources = sources.into_iter();
        for (markdown, source) in self.markdown[ix].iter_mut().zip(sources.by_ref()) {
            if markdown.shown != source {
                markdown
                    .text
                    .update(cx, |state, cx| state.set_text(&source, cx));
                markdown.sessions = session_links::linked_ids(&source);
                markdown.shown = source;
            }
        }
        for (part, source) in (shown..).zip(sources) {
            let markdown = self.part(row, part, source, None, cx);
            self.markdown[ix].push(markdown);
        }
        self.markdown[ix].truncate(count);

        // One that a chat leaves out stays so ([`Self::retell`]).
        if !self.items.borrow().of(row..row + 1).is_empty() {
            let resized = self.items.borrow_mut().resize(row, count.max(1));
            self.splice(resized, cx);
        }
    }

    /// Changes the scroller's items as [`Items`] changed.
    fn splice(&self, edit: Edit, cx: &mut App) {
        self.scroll.spliced(&edit);
        self.rail.spliced(&edit);
        let Edit { old, count } = edit;
        if !old.is_empty() || count > 0 {
            self.scroller
                .update(cx, |scroller, cx| scroller.splice(old, count, cx));
        }
        debug_assert_eq!(
            self.scroller.read(cx).item_count(),
            self.items.borrow().len(),
            "the scroller has an item for each of the rows' items"
        );
    }

    /// How many of the scroller's items `row` takes: one, but one for each
    /// part of a reply, and none if a chat leaves it out. The scroller lays
    /// out all it has in view at each frame, and any number of rows of no
    /// height are in view.
    fn item_count(&self, row: usize, entries: &[Entry]) -> usize {
        if self.is_left_out(row, entries) {
            return 0;
        }
        match self.timeline.rows().get(row) {
            Some(Row::Message(entry)) => self.markdown.get(*entry).map_or(1, Vec::len).max(1),
            Some(Row::Work(_)) | None => 1,
        }
    }

    /// Part `part` of entry `ix`'s Markdown, if it has that part, to draw
    /// with [`decoded::text_view`]. Only a reply has more than one.
    fn text(&self, ix: usize, part: usize) -> Option<&Entity<TextViewState>> {
        Some(&self.markdown.get(ix)?.get(part)?.text)
    }

    /// What plays the videos of part `part` of entry `ix`, if it shows
    /// them: once its turn ended.
    fn shown_videos(&self, ix: usize, part: usize) -> Option<&video::Source> {
        let row = self.timeline.row_of(ix);
        let turn = row.and_then(|row| self.timeline.turn_of(row));
        let running = self.clock.running_turn();
        let shows = self.feed == Feed::Live
            // A long running turn can start on a page we haven't loaded.
            && (running.is_none() || (turn.is_some() && turn != running))
            && self.has_video(ix, part);
        shows.then_some(&self.videos)
    }

    /// Whether part `part` of entry `ix` may show a video. Kit parses a text
    /// again when its plugins change, which drops a selection in it, so only
    /// a part with a video gets the video plugin as its turn ends.
    fn has_video(&self, ix: usize, part: usize) -> bool {
        let part = self.markdown.get(ix).and_then(|parts| parts.get(part));
        part.is_some_and(|part| part.shown.contains("```video"))
    }

    /// What the session's browser says for its browser calls: while a
    /// person drives it they wait, and their steps say so; a call's Show
    /// shows its tab while the browser lists it.
    pub(crate) fn set_browsing(&mut self, browsing: Browsing) {
        self.browsing = browsing;
    }

    /// A turn began `since`, here or in another client: it is the next
    /// one, though its prompt row comes only when the daemon echoes the
    /// prompt. The turns before it stay folded.
    pub(crate) fn expect_turn(&mut self, since: TurnInstant) {
        self.clock.expect(since);
    }

    /// The session was attached at `now`, with a turn that had run for
    /// `elapsed` if one was under way ([`TurnClock::attached`]).
    pub(crate) fn attached(&mut self, elapsed: Option<Duration>, now: TurnInstant, cx: &mut App) {
        // Keep known previews until resume_posts reconciles the replayed turn.
        self.stop_arrivals(cx);
        match &mut self.followed_again {
            Some(attach) => *attach = (elapsed, now),
            None => self.clock.attached(elapsed, now),
        }
    }

    /// The session is followed again at `now`. The turn that ran shows as
    /// running until it has caught up ([`Self::caught_up`]): the attach says
    /// whether a turn runs, and since when.
    pub(crate) fn follow_again(&mut self, now: TurnInstant) {
        self.followed_again = Some((None, now));
    }

    /// Whether the session is followed again and has yet to catch up.
    pub(crate) fn is_followed_again(&self) -> bool {
        self.followed_again.is_some()
    }

    /// The session caught up with its daemon at `now`, in `state`
    /// ([`TurnClock::caught_up`]). A turn the attach found under way is the
    /// newest one, which unfolds; a long one may have opened before the
    /// rows loaded. A turn that ended folds, unless the person reads there
    /// ([`Self::finish`]).
    pub(crate) fn caught_up(
        &mut self,
        state: TurnState,
        now: TurnInstant,
        entries: &[Entry],
        cx: &mut App,
    ) -> Option<TurnChange> {
        let ran = self.followed_again.take().and_then(|(elapsed, at)| {
            let ran = self.clock.forget();
            self.clock.attached(elapsed, at);
            ran
        });
        let change = self.clock.caught_up(state, now);
        // It ended meanwhile, and so did those between it and the one that
        // runs now.
        let running = self.clock.running_turn();
        if let Some(ran) = ran.filter(|ran| running != Some(*ran)) {
            self.turns_ended(ran..running.unwrap_or(self.worked.len()), entries, cx);
        }
        let change = change?;
        match change {
            TurnChange::Began => {}
            TurnChange::Resumed(newest) => self.remeasure(self.timeline.turn_rows(newest), cx),
            TurnChange::Ended(timed) => self.turns_ended(timed, entries, cx),
        }
        Some(change)
    }

    /// Those of `entries` that are the running turn's, its opener first; none
    /// before that came. One so long that its opener isn't loaded yet has all.
    pub(crate) fn running<'a>(&self, entries: &'a [Entry]) -> &'a [Entry] {
        if self.timeline.turns().is_empty() {
            return entries;
        }
        let opener = (self.clock.running_turn())
            .and_then(|turn| self.timeline.turns().get(turn))
            .and_then(|&row| self.timeline.rows().get(row));
        match opener {
            Some(&Row::Message(entry)) => entries.get(entry..).unwrap_or_default(),
            _ => &[],
        }
    }

    /// Whether the running turn's prompt is in older history
    /// ([`TurnClock::began_in_older_history`]).
    pub(crate) fn began_in_older_history(&self) -> bool {
        self.clock.began_in_older_history()
    }

    /// When the running turn began.
    pub(crate) fn running_since(&self) -> Option<TurnInstant> {
        self.clock.running_since()
    }

    /// Forgets the running turn without ending it, as when the session can't
    /// be followed again. The newest entry's paths are found now, as no end
    /// of the turn may come to find them; if it is still written, they show
    /// as written until it ends ([`PathLinks::shown`]).
    pub(crate) fn forget_turn(&mut self, entries: &[Entry], cx: &mut App) {
        self.followed_again = None;
        if let Some(turn) = self.clock.forget() {
            // It may have ended meanwhile, which nothing says then.
            self.finish(turn, entries, cx);
        }
        if let Some(last) = entries.len().checked_sub(1) {
            self.scan(last, entries, cx);
        }
    }

    /// The running turn finished: `turns` has it, unless its opening row never
    /// came, and those that began and finished unseen since.
    fn turns_ended(
        &mut self,
        turns: impl IntoIterator<Item = usize>,
        entries: &[Entry],
        cx: &mut App,
    ) {
        // The turn may have written files its messages showed before
        // they were there.
        self.pictures.update(cx, Pictures::retry);
        for turn in turns {
            self.finish(turn, entries, cx);
        }
        // It may have written files its messages and calls named before:
        // the paths that weren't are checked again, and the newest
        // entry's, final now, at last.
        self.links.update(cx, PathLinks::retry);
        if let Some(last) = entries.len().checked_sub(1) {
            self.scan(last, entries, cx);
            self.set_markdown(last, &entries[last], cx);
        }
    }

    /// A steer or a wake opened `turn` while another ran: the turn it
    /// joined finishes, and the new one runs ([`TurnClock::split`]).
    ///
    /// A steer that came while the session was first attached arrives
    /// before it caught up ([`Self::caught_up`]), so it ends no turn here:
    /// once caught up, the steer's runs, counted from the turn's start. So
    /// does an earlier steer's once the session is attached again.
    ///
    /// The daemon's turn goes on past a steer, so what came before it shows
    /// as `shows` says until that ends, rather than fold as the agent reads
    /// the message.
    fn split(&mut self, turn: usize, shows: Option<Working>, entries: &[Entry], cx: &mut App) {
        if let Some(joined) = self.clock.split(turn, TurnInstant::now()) {
            // With those that came and went since, as a replay may bring.
            for ended in joined..turn {
                match shows {
                    Some(shows) => self.worked[ended] = shows,
                    None => self.finish(ended, entries, cx),
                }
            }
        }
    }

    /// `turn`'s prompt, or steer.
    fn prompt<'a>(&self, turn: usize, entries: &'a [Entry]) -> Option<&'a UserMessage> {
        match self.timeline.opener(turn, entries)? {
            Entry::User(prompt) => Some(prompt),
            _ => None,
        }
    }

    /// Does what a click asked for. `action` names rows, entries and turns
    /// as last drawn; one the transcript has lost since is ignored. The line
    /// that was clicked stays where it is.
    pub(crate) fn act(&mut self, action: Action, entries: &[Entry], cx: &mut App) {
        self.let_scroll();
        self.scroll.hold_until_settled(cx);
        let was = self.line_ix(action, entries);
        let Some(rows) = self.fold(action, entries, cx) else {
            return;
        };
        self.go_on_from(action, was, entries);
        self.remeasure(rows, cx);
    }

    /// Opens or folds what `action` names, and gives the rows it changes.
    fn fold(&mut self, action: Action, entries: &[Entry], cx: &mut App) -> Option<Range<usize>> {
        Some(match action {
            Action::Fold {
                row,
                fold: Fold::Steps,
            } => {
                let steps = self.steps.get_mut(row)?;
                steps.toggle();
                row..row + 1
            }
            Action::Fold {
                row,
                fold: Fold::Details(ix),
            } => {
                self.details.get_mut(ix)?.toggle();
                self.open_views(ix, entries, cx);
                row..row + 1
            }
            Action::Worked { turn } => {
                // Steps kept open as the turn failed don't say yet why.
                let says_less = *self.worked.get(turn)? == Working::Kept
                    && self.reason(turn, entries).is_some();
                if self.is_unfolded(turn) && !says_less {
                    self.worked[turn] = Working::Folded;
                } else {
                    self.open_working(turn);
                }
                self.timeline.turn_rows(turn)
            }
            Action::Card { entry } => {
                let shows = self.details.get_mut(entry)?;
                shows.toggle();
                let row = self.timeline.row_of(entry)?;
                row..row + 1
            }
        })
    }

    /// Whether the messages' menus show their moves greyed out.
    #[cfg(test)]
    pub(crate) fn refuses_moves(&self) -> bool {
        matches!(self.moves(), Moves::Refused(_))
    }

    /// Whether the messages' menus offer their moves now.
    #[cfg(test)]
    pub(crate) fn takes_moves(&self) -> bool {
        !self.marks.is_empty() && self.moves() == Moves::Live
    }

    #[cfg(test)]
    pub(crate) fn reply_text(&self, ix: usize, cx: &App) -> String {
        self.text(ix, 0).map_or_else(String::new, |text| {
            text.read(cx).rendered_text().as_str().to_owned()
        })
    }

    /// How long `turn` worked, as its line says once it finishes.
    #[cfg(test)]
    pub(crate) fn took(&self, turn: usize, entries: &[Entry]) -> Option<Duration> {
        self.clock
            .is_finished(turn)
            .then(|| self.timeline.worked(turn, entries))
            .flatten()
    }

    /// Entry `entry`, as element IDs name it.
    pub(crate) fn ix(&self, entry: usize) -> Ix {
        self.names.entry(entry)
    }

    /// Turn `turn`, as element IDs name it.
    pub(crate) fn turn_ix(&self, turn: usize) -> Ix {
        self.names.turn(turn)
    }

    /// What everything part `part` of `row` draws is under.
    fn item_id(&self, row: &Row, part: usize) -> ElementId {
        let ix = match row {
            Row::Work(run) => self.names.run(run),
            Row::Message(entry) => self.ix(*entry),
        };
        ElementId::Name(format!("item-{ix}-{part}").into())
    }

    /// Measures `rows` again.
    fn remeasure(&self, rows: Range<usize>, cx: &mut App) {
        let items = self.items.borrow().of(rows);
        self.scroll.remeasure(items, cx);
    }

    /// The scroller's item `item`: a row, or a part of a long reply's, at a
    /// readable measure on wide windows. A turn's working is open while the
    /// turn runs and folds once it finishes, so its rows are built through
    /// `content`; a folded row takes no space. The gap below each row is
    /// here, inside any fold, not in the scroller's row style (which the
    /// session view zeroes).
    pub(crate) fn render_item(
        &self,
        item: usize,
        entries: &[Entry],
        surfaces: &Surfaces,
        handlers: &Handlers,
        content: &ItemContent,
        cx: &App,
    ) -> AnyElement {
        if item < self.items.borrow().lead() {
            return self.render_older(&handlers.retry_older, cx);
        }
        let measure = find::keeps_clear(div().w_full().max_w(CONTENT_WIDTH).mx_auto());
        let place = self.items.borrow().locate(item);
        let Some((place, drawn)) =
            place.and_then(|place| Some((place, self.timeline.rows().get(place.row)?)))
        else {
            return measure.into_any_element();
        };
        let Place {
            row,
            part,
            ends_row,
        } = place;
        let turn = self.timeline.turn_of(row);
        let ending = turn
            .filter(|&turn| ends_row && self.ending_row(turn, entries) == Some(row))
            .and_then(|turn| self.render_ending(turn, entries, cx))
            .map(|ending| div().pb_3().child(ending));
        // A surface stays usable after its turn: its row lies within the
        // turn's working, and does not fold with it. A surface that moved
        // under a later call, or was deleted, takes no room here.
        if let Some(shown) = self.surface_row(row, entries) {
            let panel = surfaces.panel(shown).map(|panel| {
                self.carry_card(item, shown.surface(), entries);
                panel.read(cx).limit_entrance(|at| self.scroll.animates(at));
                div().pb_3().child(panel.clone())
            });
            return measure.children(panel).children(ending).into_any_element();
        }
        let hidden = self.is_hidden(row, entries);
        let has_ending = ending.is_some();
        let gap_below = ends_row && !hidden && self.keeps_gap_below(row, entries);
        let folds = self.folds(row, entries);
        let shows = match folds {
            Some(turn) if self.clock.is_finished(turn) => self.worked[turn].disclosure(),
            _ => Disclosure::Open,
        };
        // Every row is in a fold, also one that stays open: a turn's working
        // is known as that only once the page with its prompt lands, and what
        // its rows hold is kept under the fold ([`Ix`]).
        let set_back = self.is_set_back(row, entries);
        let row_content = (!hidden).then(|| {
            let content = Rc::clone(content);
            let fold = Folding::new(self.item_id(drawn, part), shows, move |window, cx| {
                let content = content(place, window, cx);
                div()
                    .when(gap_below && folds.is_some(), Styled::pb_3)
                    // A box's line ([`reach_line`]) lies in the gap below it,
                    // which comes after the ending.
                    .when(
                        has_ending && !set_back && Room::of(window) == Room::Page,
                        |row| row.pb(REACH_LINE_IN_GAP),
                    )
                    .map(|row| {
                        if set_back {
                            row.child(chat::aside(content))
                        } else {
                            row.child(content)
                        }
                    })
                    .into_any_element()
            });
            self.scroll
                .folds(fold)
                // Growing, it is so short that the list takes a scroll to a
                // match in it as one to the end, and stays there.
                .when(
                    self.find.open || folds.is_none_or(|turn| self.worked[turn] == Working::Past),
                    Folding::at_once,
                )
        });
        let opened = turn.filter(|&turn| self.timeline.turns().get(turn) == Some(&row));
        measure
            // Sets its turn apart from the last. The first has it too, as
            // older turns may come above it.
            .when(opened.is_some() && row_content.is_some(), |this| {
                this.pt(self.prompt_gap(item, row, entries))
            })
            .when(gap_below && folds.is_none(), Styled::pb_3)
            .children(row_content)
            .children(opened.map(|turn| {
                let line = self.render_finished(turn, entries, &handlers.act, cx);
                match self.chat {
                    Some(_) => chat::aside(line),
                    None => div().child(line),
                }
            }))
            .children(ending)
            .into_any_element()
    }

    /// How far the prompt or wake at `row` is from what is above it.
    fn prompt_gap(&self, item: usize, row: usize, entries: &[Entry]) -> Rems {
        if self.is_plain_chat() && (self.is_told(row, entries) || self.after_told(item, entries)) {
            return Rems(0.);
        }
        let stood = match self.timeline.rows().get(row) {
            Some(Row::Message(entry)) => match &entries[*entry] {
                Entry::User(message) => self.stood.get(message.id()),
                _ => None,
            },
            _ => None,
        };
        stood.map_or(PROMPT_GAP, |stood| stood.gap)
    }

    /// The card of the child `call` started, entry `entry`, at `row`.
    fn render_child(
        &self,
        row: usize,
        entry: usize,
        call: &ChildCall,
        entries: &[Entry],
        handlers: &Handlers,
        cx: &App,
    ) -> AnyElement {
        let excerpt = self
            .excerpts
            .borrow_mut()
            .entry(entry)
            .or_insert_with(|| child_card::excerpt(call))
            .clone();
        let linked = self.linked(call);
        let stretch = self.stretch(row, entries);
        let ix = self.ix(entry);
        child_card::render(ix, call, linked, excerpt, stretch, &handlers.open, cx)
    }

    /// Whether the last item of `row` is what a turn does now.
    fn phase(&self, row: usize) -> Phase {
        let turn = self.timeline.turn_of(row);
        let running = turn.is_some() && turn == self.clock.running_turn();
        // The last steps before a steer stay as they were too.
        let joined = turn.filter(|&turn| self.worked[turn] == Working::Joined);
        let last = match joined {
            Some(turn) => self.timeline.turn_rows(turn).end,
            None => self.timeline.rows().len(),
        };
        if (running || joined.is_some()) && row + 1 == last {
            Phase::Live
        } else {
            Phase::Settled
        }
    }

    fn departure(&self, entry: &Entry) -> Option<motion::Departure> {
        match entry {
            Entry::User(user) => self
                .entered
                .get(user.id())
                .filter(|sent| self.scroll.animates(sent.at))
                .copied(),
            _ => None,
        }
    }

    /// The content of the scroller's item at `place`: a message, a part of
    /// a long reply, or a run of work.
    pub(crate) fn render_content(
        &self,
        place: Place,
        entries: &[Entry],
        handlers: &Handlers,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let Place {
            row,
            part,
            ends_row,
        } = place;
        let Some(drawn) = self.timeline.rows().get(row) else {
            return div().into_any_element();
        };
        if let Some(said) = self.render_said(place, entries, handlers, window, cx) {
            return said;
        }
        if let Row::Message(ix) = drawn {
            if let Some(told) = self.render_told(row, *ix, entries, &handlers.open, cx) {
                return told;
            }
        }
        let room = Room::of(window);
        let phase = if ends_row {
            self.phase(row)
        } else {
            Phase::Settled
        };
        match drawn {
            Row::Message(entry) => match &entries[*entry] {
                Entry::Handoff(handoff) => self.render_handoff(*entry, handoff, handlers, room, cx),
                Entry::Child(call) => self.render_child(row, *entry, call, entries, handlers, cx),
                Entry::Agent(message)
                    if Release::shown(self.release.as_ref(), *entry, message.text())
                        .trim_start()
                        .is_empty() =>
                {
                    div().into_any_element()
                }
                message => {
                    let offer = self.offer(*entry, entries, &handlers.moves);
                    let shown = Shown {
                        departure: self.departure(message),
                        offer: offer.as_ref(),
                        videos: self.shown_videos(*entry, part),
                        text: self.text(*entry, part),
                        part,
                        ends_message: ends_row,
                        attachments: self.attachments.get(*entry).map_or(&[][..], Vec::as_slice),
                        search: &self.find,
                        pictures: &self.pictures,
                        links: &self.links,
                        phase,
                        room,
                        gap: self.button_gap(),
                    };
                    let reactions =
                        self.render_reaction(*entry, window, MessageAlignment::Start, cx);
                    let ix = self.ix(*entry);
                    render_message(
                        message,
                        ix,
                        &shown,
                        reactions,
                        self.controls(ix, entries, handlers, room),
                        handlers,
                        cx,
                    )
                }
            },
            Row::Work(run) => {
                let act = Rc::clone(&handlers.act);
                let on_fold: FoldHandler = Rc::new(move |fold, window, cx| {
                    act(Action::Fold { row, fold }, window, cx);
                });
                work::render(
                    WorkRow {
                        entries: &entries[run.clone()],
                        release: self.release.as_ref(),
                        start: self.ix(run.start),
                        name: self.names.run(run),
                        steps: self.steps[row],
                        details: &self.details[run.clone()],
                        images: &self.attachments[run.clone()],
                        diffs: &self.diffs,
                        bodies: &self.bodies,
                        find: &self.find,
                        links: &self.links,
                        sessions: &self.sessions,
                        open: &handlers.open,
                        phase,
                        browsing: &self.browsing,
                        fetches: Fetches {
                            outputs: &self.outputs,
                            retry: &handlers.retry_outputs,
                            changing: &self.scroll.changed,
                        },
                        whole: &handlers.whole,
                        lines: Lines::new(&self.keys, row),
                        said_above: self.is_said_above(row),
                        on_fold,
                    },
                    cx,
                )
            }
        }
    }
}

impl Transcript {
    /// What the Copy of the message named `ix` takes: it as it was written,
    /// Markdown.
    pub(crate) fn copied(&self, ix: Ix, entries: &[Entry]) -> Option<String> {
        match entries.get(self.names.now(ix)?)? {
            Entry::User(message) => Some(message.words().to_owned()),
            Entry::Agent(message) => Some(message.text().to_owned()),
            Entry::Notice(notice) => answered::copied(notice),
            entry => chat::post(entry).map(|post| self.posted(post)),
        }
    }

    /// The names and marks its handoffs give the models they move between.
    pub(crate) fn model_labels(&self, cx: &App) -> ModelLabels<'_> {
        ModelLabels::new(
            self.models.as_ref(),
            &self.listed,
            &self.providers,
            previews::previews(cx),
        )
    }

    /// `text`, said between this session and another as entry `ix` has it.
    pub(crate) fn said_text(&self, text: &Entity<TextViewState>, ix: usize, cx: &App) -> TextView {
        let style = message_style(small_text(cx), cx);
        let view = message_text(text, ix, None, &self.pictures, &self.links, &self.find);
        wide_tables::draw_in_bubble(view, text, style, cx)
    }

    /// Handoff `ix`'s notice, `handoff`.
    fn render_handoff(
        &self,
        ix: usize,
        handoff: &Handoff,
        handlers: &Handlers,
        room: Room,
        cx: &App,
    ) -> AnyElement {
        handoff::Notice {
            ix: self.ix(ix),
            handoff,
            labels: self.model_labels(cx),
            summary: self.text(ix, 0),
            summary_color: self.find.text_color(ix, cx),
            shows: self.details.get(ix).copied().unwrap_or(Disclosure::Folded),
            latest: self.latest_handoff == Some(ix),
            again: (self.retry.as_ref())
                .filter(|(at, _)| *at == ix)
                .map(|(_, model)| model),
            links: &self.links,
            room,
            act: &handlers.act,
            retry: &handlers.retry_handoff,
        }
        .render(cx)
    }
}

/// Whether a row is still being written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// The newest row of a running turn.
    Live,
    Settled,
}

/// The previews of `entry`'s attachments, if it is a user message, or of
/// its images, if it is a tool call; an image whose header doesn't read is
/// left out.
fn previews(entry: &Entry) -> Vec<Preview> {
    match entry {
        Entry::User(message) => message
            .attachments()
            .iter()
            .filter_map(Preview::new)
            .collect(),
        Entry::Tool(tool) => tool
            .content()
            .iter()
            .filter_map(|content| match content {
                ToolContent::Image(image) => Preview::of_image(image),
                ToolContent::Text(_) | ToolContent::Diff { .. } | ToolContent::Deferred(_) => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether `previews` are of tool call `entry`'s images, each still the
/// one it was made from. Only a tool call's are checked: a user message's
/// attachments are made again whenever it changes, which is seldom.
fn shows_images_of(previews: &[Preview], entry: &Entry) -> bool {
    let Entry::Tool(tool) = entry else {
        return false;
    };
    let images = || {
        tool.content().iter().filter_map(|content| match content {
            ToolContent::Image(image) => Some(image),
            ToolContent::Text(_) | ToolContent::Diff { .. } | ToolContent::Deferred(_) => None,
        })
    };
    previews.len() == images().count()
        && previews
            .iter()
            .zip(images())
            .all(|(preview, image)| preview.shows(image))
}

/// One row of a user message's attachments, against the message's edge;
/// `None` when there are none.
fn attachment_row(cells: impl Iterator<Item = AnyElement>) -> Option<gpui_kit::Div> {
    let cells: Vec<_> = cells.collect();
    (!cells.is_empty()).then(|| {
        h_flex()
            .w_full()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .children(cells)
    })
}

/// Attachment `n` of user message `ix`, drawn as `card`; an image opens in
/// the lightbox when clicked. Wrapped so UI tests can find it: Kit's
/// Attachment does not register its ID with them.
fn attachment_cell(ix: Ix, n: usize, preview: &Preview, card: Attachment) -> AnyElement {
    let id = SharedString::from(format!("user-{ix}-attachment-{n}"));
    let card = card.id((ElementId::from(id.clone()), "card"));
    match preview.image() {
        Some(image) => lightbox::opens(id, image, SharedString::default(), card).into_any_element(),
        None => div()
            .id(id)
            .aria_label(preview.label())
            .test_support()
            .child(card)
            .into_any_element(),
    }
}

/// What a message row draws besides its entry.
struct Shown<'a> {
    departure: Option<motion::Departure>,
    /// The moves it offers, if any.
    offer: Option<&'a Offer<'a>>,
    videos: Option<&'a video::Source>,
    /// The message's text, if it has any: for a reply, its part `part`.
    text: Option<&'a Entity<TextViewState>>,
    part: usize,
    /// Whether no part of the message follows this one.
    ends_message: bool,
    /// A user message's attachments.
    attachments: &'a [Preview],
    search: &'a Find,
    pictures: &'a Entity<Pictures>,
    links: &'a Entity<PathLinks>,
    phase: Phase,
    room: Room,
    gap: Rems,
}

/// The Markdown `entry` shows, each part to draw as an item of its own: a
/// reply's text in the parts [`parts::split`] gives, a user message's text
/// whole, in its bubble; none for what another session or Rho wrote, which
/// has a line ([`told`]).
fn markdown_parts<'a>(
    entry: &'a Entry,
    ix: usize,
    release: Option<&Release>,
    previous: &[Markdown],
) -> Vec<&'a str> {
    let whole = match entry {
        Entry::Agent(message) => {
            let text = Release::shown(release, ix, message.text());
            // A view with projected links does not hold a raw Markdown part.
            if previous.len() <= 2
                || previous
                    .iter()
                    .any(|part| part.shown.contains(path_links::mention::SCHEME))
            {
                return parts::split(text);
            }
            return parts::resplit(text, previous.iter().map(|part| part.shown.as_str()));
        }
        // Only the bot's own words are Markdown, never other people's.
        Entry::User(message) if message.asked().is_some() => {
            chat::task(entry).filter(|text| !text.is_empty())
        }
        Entry::User(message) => {
            Some(message.text()).filter(|text| message.origin().is_none() && !text.is_empty())
        }
        // A line, which opens it.
        Entry::Tool(_) if chat::posted_to(entry).is_some() => None,
        Entry::Tool(tool) => {
            (tool.post().map(|post| post.text.as_str())).filter(|text| !text.is_empty())
        }
        // Only a handoff that completed shows its summary.
        Entry::Handoff(Handoff {
            moves,
            state: HandoffState::Done(_),
            ..
        }) => moves.summary.as_deref(),
        Entry::Notice(notice) => match notice.answered() {
            Some(AnswerText::Whole(text)) => Some(text),
            Some(AnswerText::Each(_)) | None => None,
        },
        Entry::Handoff(_)
        | Entry::Thought(_)
        | Entry::Compaction(_)
        | Entry::Surface(_)
        | Entry::Child(_)
        | Entry::Wake(_) => None,
    };
    whole.into_iter().collect()
}

/// Compaction `ix`: a dashed rule across the transcript, since the model
/// now sees what came before it only as a summary, with how far the context
/// shrank. The counts are rho's: messages, and tokens it estimates locally.
fn compaction_divider(ix: Ix, compaction: Compaction, room: Room, cx: &App) -> AnyElement {
    let Compaction { before, after } = compaction;
    let label = if before == after {
        "Context unchanged by compaction".to_owned()
    } else {
        format!(
            "Context compacted · {} → {} · {} → {} tokens",
            before.messages,
            counted(after.messages, "message"),
            usage::tokens(before.tokens),
            usage::tokens(after.tokens),
        )
    };
    let mark = Icon::new(Lucide::FoldVertical)
        .xsmall()
        .flex_shrink_0()
        .into_any_element();
    let text = centered_line(room).child(label.clone());
    let color = cx.theme().muted_foreground;
    div()
        .id(SharedString::from(format!("compaction-{ix}")))
        .test_support()
        .aria_label(label)
        .w_full()
        .child(rule_line(mark, text, None, color))
        .into_any_element()
}

/// A line of text in the middle of the transcript: cut off where it doesn't
/// fit, or on a phone's page, where few do, going on below.
fn centered_line(room: Room) -> gpui_kit::Div {
    let line = div().min_w_0();
    match room {
        Room::Sides => line.truncate(),
        Room::Page => line.text_center(),
    }
}

/// A dashed rule across the transcript in `color`, with `mark`, `text`
/// and maybe a `button` in its middle: a compaction's divider, and a
/// handoff's.
fn rule_line(
    mark: AnyElement,
    text: impl IntoElement,
    button: Option<AnyElement>,
    color: Hsla,
) -> AnyElement {
    let rule = || Separator::horizontal_dashed().flex_1().min_w_4();
    h_flex()
        .w_full()
        .gap_2()
        .text_xs()
        .text_color(color)
        .child(rule())
        .child(mark)
        .child(text)
        .children(button)
        .child(rule())
        .into_any_element()
}

/// The height of a reply's first line, which its time centers on: GPUI's
/// default line height, φ, which Kit's text view keeps.
fn first_line(cx: &App) -> Pixels {
    cx.theme().font_size * 1.618
}

/// The least width of a reply's time lane: its ⋯ button, the time and the gaps
/// before them. The widest of the 1,440 times, "00:00", measured 30px (1.9
/// rem) at `text_xs` in the UI tests' Ubuntu, and the gap before it is 0.5
/// rem; the button takes 1.25 rem and a gap of 0.25; other fonts are
/// unmeasured, so this leaves about 6px spare, and a font with wider digits
/// widens the lane rather than letting the time cover the text. Sized from the
/// time's text, so no spacing token fits it.
const TIME_LANE_REMS: f32 = 4.25;

/// Part `shown.part` of reply `ix`, which arrived at `arrived`: its text,
/// and a lane at its end holding its ⋯ button and the time on the first part,
/// centered on the first line and ending on one column of times. Every
/// part keeps the lane, time or not, so a reply's text and code blocks end on
/// one edge while the time fits it, and the time never covers them. On a
/// phone's page there is no lane: the last part has a [`reach_line`].
fn reply_part(
    ix: Ix,
    arrived: Option<chrono::DateTime<chrono::Utc>>,
    shown: &Shown<'_>,
    copy_text: &CopyText,
    cx: &App,
) -> AnyElement {
    let Shown {
        offer,
        text,
        part,
        ends_message,
        videos,
        attachments: _,
        gap: _,
        departure: _,
        search,
        pictures,
        links,
        phase,
        room,
    } = *shown;
    let style = reply_style(room, cx);
    // The gap Kit would leave after the part's last block, were the reply
    // one text.
    let gap = style.paragraph_gap;
    let id = match part {
        0 => format!("reply-{ix}"),
        part => format!("reply-{ix}-{part}"),
    };
    let reach = Reach::new(MESSAGE_GROUP);
    let text = text.map(|text| {
        let view = message_text(text, ix.now, videos, pictures, links, search);
        wide_tables::draw(view, text, style, cx).motion(match phase {
            Phase::Live => motion::stream_fade(cx),
            Phase::Settled => TextViewMotion::default(),
        })
    });
    let text = div()
        .id(SharedString::from(format!("{id}-text")))
        .test_support()
        .min_w_0()
        .children(text.map(|text| div().w(relative(prose_share(room))).child(text)));
    // The part they are on: the first, beside its first line, or on a phone's
    // page the last, under its text.
    let holds = match room {
        Room::Sides => part == 0,
        Room::Page => ends_message,
    };
    let more = holds.then(|| {
        let moves = offer.and_then(MenuMoves::of_reply);
        more(("reply", None), ix, &reach, copy_text, moves, arrived, cx)
    });
    if room == Room::Page {
        let row = v_flex()
            .id(SharedString::from(&id))
            .test_support()
            .w_full()
            .when(!ends_message, |this| this.pb(gap))
            .child(text)
            .when_some(more, |this, more| {
                this.mb(-REACH_LINE_IN_GAP).child(reach_line(more))
            });
        return reach.row(id, row).into_any_element();
    }
    // Only the first part's lane takes a line's height, so a blank part
    // stays as short as its text.
    let lane = h_flex()
        .flex_none()
        .min_w(rems(TIME_LANE_REMS))
        .justify_end()
        .pl_1()
        .when(part == 0, |lane| lane.h(first_line(cx)))
        .children(more);
    let row = h_flex()
        .id(SharedString::from(&id))
        .test_support()
        .w_full()
        .items_start()
        .when(!ends_message, |this| this.pb(gap))
        .child(text.flex_1())
        .child(lane);
    reach.row(id, row).into_any_element()
}

/// From a prompt's or a wake's row to what is above it.
const PROMPT_GAP: Rems = Rems(1.);

/// The least height of a [`reach_line`]: its buttons', and a little more to
/// set them off from the text above.
const REACH_LINE: Rems = Rems(1.5);

/// How much of a [`reach_line`] lies in the gap below its row, all of it:
/// `pb_3`. The row's own margin, so a tap on the line is one on the row.
const REACH_LINE_IN_GAP: Rems = space::GROUP;

/// On a phone's page, a message's `more`, on a line under its text, whose
/// width it leaves alone. It keeps its place while it is hidden, so a tap
/// moves nothing.
fn reach_line(more: OnReach) -> gpui_kit::Div {
    h_flex().min_h(REACH_LINE).child(more)
}

/// User message `ix`'s `bubble`, with what shows once it is reached for: its
/// ⋯ menu and its time ([`more`]). They sit left of the bubble, where the row
/// is empty: a bubble is at most 80% of it wide. (`MessageContent::bubble` only
/// marks a ghost bubble; this one is muted.) On a phone's page, where that
/// leaves them no room, they are on a [`reach_line`], under the `switcher`.
fn user_bubble(
    ix: Ix,
    message: &UserMessage,
    (bubble, switcher): (AnyElement, Option<AnyElement>),
    controls: Option<message_actions::Controls>,
    copy_text: &CopyText,
    shown: &Shown<'_>,
    cx: &App,
) -> AnyElement {
    let reach = Reach::new(MESSAGE_GROUP);
    let moves = shown.offer.and_then(MenuMoves::of_prompt);
    let more = more(
        ("user", controls),
        ix,
        &reach,
        copy_text,
        moves,
        message.arrived(),
        cx,
    );
    let more = more.when_some(shown.departure, |more, sent| more.after(sent.at));
    let said = (bubble, switcher);
    own_row(
        format!("user-{ix}").into(),
        reach,
        said,
        more,
        shown.room,
        shown.gap,
    )
}

/// The row of something the person said, on their side, with the `more` that
/// shows once it is reached for: left of it, or on a phone's page on a
/// [`reach_line`], under the `switcher`.
fn own_row(
    id: SharedString,
    reach: Reach,
    (said, switcher): (AnyElement, Option<AnyElement>),
    more: OnReach,
    room: Room,
    gap: Rems,
) -> AnyElement {
    let row = match room {
        Room::Sides => h_flex()
            .justify_end()
            .items_center()
            .gap(gap)
            .child(more)
            .child(said),
        Room::Page => v_flex()
            .items_end()
            .child(said)
            .children(switcher)
            .mb(-REACH_LINE_IN_GAP)
            .child(reach_line(more)),
    };
    reach.row(id, row.w_full()).into_any_element()
}

fn message_attachments(
    ix: Ix,
    attachments: &[Preview],
    reactions: &mut Option<BubbleReactions>,
) -> (Option<gpui_kit::Div>, Option<gpui_kit::Div>) {
    let mut cell = |n, preview: &Preview, card| {
        let tile = attachment_cell(ix, n, preview, card);
        match reactions.take() {
            Some(mark) => div().relative().child(tile).child(mark).into_any_element(),
            None => tile,
        }
    };
    let numbered = || attachments.iter().enumerate();
    let images = attachment_row(numbered().filter_map(|(n, preview)| {
        let tile = preview.image()?.tile(IMAGE_HEIGHT);
        Some(cell(n, preview, tile))
    }));
    let files = attachment_row(
        numbered()
            .filter(|(_, preview)| preview.image().is_none())
            .map(|(n, preview)| cell(n, preview, preview.card())),
    );
    (images, files)
}

/// Builds the row for a user message, a reply, or a compaction:
/// entry `ix`, with what `shown` holds, and the moves `offer` holds along the
/// session's tree; `copy_text` is what its Copy takes. Tool calls and thoughts
/// are drawn by [`crate::work`].
fn render_message(
    entry: &Entry,
    ix: Ix,
    shown: &Shown<'_>,
    reaction: Option<chat::Reaction>,
    controls: Option<message_actions::Controls>,
    handlers: &Handlers,
    cx: &App,
) -> AnyElement {
    let Shown {
        offer,
        text,
        part: _,
        ends_message: _,
        attachments,
        search,
        pictures,
        links,
        room,
        ..
    } = *shown;
    let copy_text = &handlers.copy_text;
    let key = ElementId::Name(format!("row-{ix}").into());
    match entry {
        Entry::User(message) => {
            // Above the text, the images in their own proportions on one
            // row, then the file chips on the next: one height to a row.
            // IDs number the attachments in the order they were sent.
            let (mut reactions, above) = chat::badge(reaction);
            let (images, files) = message_attachments(ix, attachments, &mut reactions);
            let quote = rho_ui_core::chat::quote(message.about())
                .map(|a| message_actions::quote(ix, a, handlers, cx));
            let text = (text.is_some() || quote.is_some()).then(|| {
                Bubble::new().children(quote).children(text.map(|text| {
                    div()
                        .id(SharedString::from(format!("user-{ix}")))
                        .test_support()
                        .child(wide_tables::draw_in_bubble(
                            message_text(text, ix.now, None, pictures, links, search),
                            text,
                            message_style(small_text(cx), cx),
                            cx,
                        ))
                }))
            });
            let mut switcher = offer.and_then(|offer| {
                offer
                    .marks
                    .version
                    .map(|version| moves::switcher(ix, version, offer, cx))
            });
            let mut images = images;
            let mut files = files;
            let body = text
                .map(|bubble| {
                    let bubble = bubble.when_some(reactions.take(), Bubble::reactions);
                    motion::bubble(bubble, BubbleVariant::Muted, shown.departure, cx)
                })
                .or_else(|| {
                    controls.as_ref()?;
                    Some(
                        v_flex()
                            .items_end()
                            .children(images.take())
                            .children(files.take())
                            .into_any_element(),
                    )
                });
            let text = body.map(|bubble| {
                let under = (room == Room::Page).then(|| switcher.take()).flatten();
                user_bubble(ix, message, (bubble, under), controls, copy_text, shown, cx)
            });
            let content = MessageContent::new()
                .children(images)
                .children(files)
                .children(text)
                .children(switcher);
            Message::new()
                .id(key)
                .mt(above)
                .alignment(MessageAlignment::End)
                .content(content)
                .into_any_element()
        }
        Entry::Agent(message) => reply_part(ix, message.arrived(), shown, copy_text, cx),
        Entry::Compaction(compaction) => compaction_divider(ix, *compaction, room, cx),
        // The timeline puts thoughts and tools in work rows, never message
        // rows, and the transcript draws a bot's posts, notices, handoffs,
        // surfaces, children and wakes itself.
        Entry::Thought(_)
        | Entry::Tool(_)
        | Entry::Notice(_)
        | Entry::Handoff(_)
        | Entry::Surface(_)
        | Entry::Child(_)
        | Entry::Wake(_) => div().into_any_element(),
    }
}
