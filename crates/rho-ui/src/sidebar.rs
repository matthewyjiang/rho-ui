//! The session list, drawn: one scrolling list of every machine's active
//! sessions, the leads first and then the others, each part under a header
//! that folds it when there are leads (remembered across runs; folded, it
//! counts those that want the user and keeps the row on screen), pinned
//! sessions first in each part and the rest ranked as an inbox (see
//! [`crate::session_list`]), then the Snoozed and Settled shelves, held at
//! the bottom until opened shelves fill the list. Drafts of new sessions
//! the user left with a message come before them all, saying Draft;
//! hovering one offers Discard. An active row says only what the user may act
//! on (see [`inbox`]), and its card the rest (see [`card`]); hovering it swaps
//! the state for Snooze and Settle, or a pinned one's pin for Unpin. A turn that finished off
//! screen, or on screen while the window was in the background, shows Done
//! until its session is seen.
//! Right-click a row for its menu, which also renames it in place. A shelf
//! opens from its header into one-line rows, its newest 25 at first, and
//! Show more under them adds 25 more at a time. The filter beside the
//! search hides machines or keeps to chosen projects, shown as chips under
//! the search while it does (see [`filter`]), and the footer says
//! which machines aren't connected, with what would fix it (Reconnect, a
//! restart of a development build, Start for one that stopped), why
//! any remote machine's repositories couldn't be read, and in one entry,
//! how rho-ui's and every Rho's updates are doing ([`crate::updates`]),
//! which also covers a Rho older than rho-ui needs.
//!
//! From the search, the arrows move a highlight through the rows, Enter
//! opens the highlighted one and Shift+F10 its menu; Tab goes to the list,
//! one stop, which takes the same keys (see [`crate::row_keys`]).
//!
//! Drag the open sidebar's right edge to resize it, and double-click the
//! edge for its default width. Drag a row to put it in an order of the
//! user's own; see [`moving`]. The sidebar collapses to a rail of buttons;
//! see [`rail`].
//!
//! The app draws this view as a cached view, so a hover or scroll here
//! redraws only the sidebar, and [`v_virtual_list`] builds only the rows on
//! screen.
//! The data lives in [`SessionList`] and [`Workspaces`], built when it
//! changes, never per frame.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use web_time::SystemTime;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{ContextMenu, PopupMenu, PopupMenuItem},
    resizable::{resize_handle, HandleEdge},
    v_flex, v_virtual_list, ActiveTheme as _, Icon, IconName, InteractiveElementExt as _,
    Sizable as _, Size, StyledExt as _, Theme, VirtualListScrollHandle,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, rems, size, AnyElement, App, AppContext as _, Axis, Bounds, ClipboardItem,
    Context, Div, Entity, EntityId, EventEmitter, FocusHandle, Focusable as _, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement,
    Pixels, Rems, Render, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Task, WeakEntity, Window,
};
use rho_ui_core::{
    server, Child, DaemonIdentity, Job, Kind, LastTurn, NewSessionMark, PullRequestId, RowPlace,
    RunEnd, SessionId, SessionListing, SessionMark, TurnInstant,
};

use crate::confirm::{Confirmation, Stakes};
use crate::{
    badge::{Badge, Mark},
    bot::{BotKey, Bots},
    bot_face::face,
    design::{space, Notice, Tone, CHROME, FIELD, PANE_INSET, TOOL},
    held_menu::{HeldMenu, HeldMenuExt as _},
    logos,
    machines::{
        self, fit, DaemonAction, Fit, KnownDaemons, Listings, MachineId, MachineStatus, Machines,
        Place, Presence, SessionKey, Unreached,
    },
    motion::{Heading, Openness, Pace},
    project_stack::{self, session_projects, session_workspaces, ProjectStack},
    projects::Projects,
    pull_requests::{Focus, PullRequests},
    rho_install::{render_install, Installs},
    row_keys::{self, MoveRow, RowCursor},
    session_list::{
        BotSeat, DraftRow, Family, Fold, Item, JobSession, LiveSession, Named, Part, PutOff,
        RemoteSession, Row, SavedSession, Section, SectionLine, SessionList, StartedBy, Status,
        SHELF_PAGE,
    },
    settings::{self, Settings},
    shelf::{self, Shelf},
    store::{Key, StateDb},
    time,
    title_bar::top_row_height,
    unsaved_files::UnsavedFiles,
    updates::{self, Updates},
    window_chrome::{self, MovesWindow as _},
    window_fit::{Push, Room, Side},
    words::counted,
    workspaces::{Workspace, Workspaces},
};

/// What stands for a lead.
pub(crate) const LEAD_ICON: Lucide = Lucide::Network;

// A row's parts, in rems so they follow the UI scale.
/// The workspace and branch lines.
const LINE_REMS: f32 = 1.;
/// The title line, a little taller for its larger text.
const TITLE_REMS: f32 = 1.375;
/// Outside the highlight, so neighbours' highlights don't touch.
const GUTTER_REMS: f32 = 0.0625;

/// Inside a one-line shelved row's highlight, above and below its title.
const SHELVED_PAD_REMS: f32 = 0.5;

/// A snoozed or settled row's height.
const SHELVED_ROW_REMS: f32 = TITLE_REMS + 2. * SHELVED_PAD_REMS + 2. * GUTTER_REMS;

/// The most a machine's label takes in a row, so a long one leaves the
/// title and branch room: about a quarter of the open sidebar's default
/// 18 rem.
const MACHINE_LABEL_REMS: f32 = 5.;

/// A shelf header's height.
const HEADER_REMS: f32 = 2.5;

mod card;
mod children;
mod clones;
pub(crate) use children::{child_marks, ends_mark, tally_words};
mod elsewhere;
mod faces;
pub(crate) use elsewhere::origin_tag;
mod filter;
mod inbox;
mod keys;
mod lead_card;
mod moving;
mod page_button;
mod press;
#[cfg(test)]
pub(crate) use children::Under;
pub(crate) use filter::filter_button;
pub(crate) use lead_card::says_shown;
pub(crate) use lead_card::{
    pr_state, progress_mark, question, rollup_line, rollup_text, stream_glyph,
};
mod rail;

use faces::Faces;
pub(crate) use filter::SavedFilter;
use inbox::Lines;
use keys::{KeyCard, RowId};
pub(crate) use rail::SidebarLayout;
use rail::{toggle_button, Layout};

impl SidebarView {
    /// `item`'s height, but for the gap's, which comes from the list's
    /// ([`Self::heights`]).
    fn item_rems(&self, item: Item, cx: &App) -> f32 {
        match item {
            Item::Draft(_) => self.draft_layout(cx).height().0,
            Item::Session(ix) | Item::Lead(ix) => {
                self.inbox_layout(self.list.row_at(ix), cx).height().0
            }
            Item::Shelved(_) | Item::More(_) => SHELVED_ROW_REMS,
            Item::Header(_) | Item::Section(_) => HEADER_REMS,
            Item::Gap => 0.,
        }
    }

    /// The height of each item listed, known, so the list never measures a
    /// row.
    fn heights(&self, window: &Window, cx: &App) -> Vec<Pixels> {
        let (rem, items) = (window.rem_size(), self.list.items());
        let mut heights: Vec<_> = (items.iter())
            .map(|&item| rem * self.item_rems(item, cx))
            .collect();
        // The gap takes whatever height the rows leave, pushing the shelves
        // to the bottom; once they overflow it is gone.
        if let Some(gap) = items.iter().position(|&item| item == Item::Gap) {
            let rows: Pixels = heights.iter().copied().sum();
            heights[gap] = (self.bounds.size.height - rows).max(Pixels::ZERO);
        }
        heights
    }
}

/// How often ages, timers and snooze wake-ups refresh. They show whole
/// minutes, so 30 s keeps them current.
const TICK: Duration = Duration::from_secs(30);

/// How long a session can be snoozed for.
#[derive(Debug, PartialEq, Eq)]
struct Snooze {
    /// The inline button's element ID and label.
    id: &'static str,
    short: &'static str,
    /// The label in the context menu's Snooze submenu.
    long: &'static str,
    seconds: u64,
}

const SNOOZES: [Snooze; 3] = [
    Snooze {
        id: "snooze-1h",
        short: "1h",
        long: "1 hour",
        seconds: 3600,
    },
    Snooze {
        id: "snooze-4h",
        short: "4h",
        long: "4 hours",
        seconds: 4 * 3600,
    },
    Snooze {
        id: "snooze-1d",
        short: "1d",
        long: "1 day",
        seconds: 24 * 3600,
    },
];

/// Moving a session between shelves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShelfAction {
    Settle,
    Snooze(&'static Snooze),
    Restore,
}

impl ShelfAction {
    const ON_ACTIVE: [ShelfAction; 4] = [
        ShelfAction::Settle,
        ShelfAction::Snooze(&SNOOZES[0]),
        ShelfAction::Snooze(&SNOOZES[1]),
        ShelfAction::Snooze(&SNOOZES[2]),
    ];

    /// What a row offers, inline and in its menu. A busy session offers
    /// nothing: it shows as active until its turn ends, as does a session
    /// whose family is busy. Nor does a pinned one, which stays active
    /// until unpinned, or one its daemon has saved nothing of, which it
    /// keeps no mark for, or a bot's that is over, which nothing continues.
    /// One a session started moves with that one, but
    /// in an active family it settles on its own. Not while
    /// its family rests settled, as one busy session keeps it active: that
    /// settle would leave it where it is.
    fn for_row(row: &Row) -> &'static [ShelfAction] {
        if row.bot.is_some()
            || row.pinned.is_some()
            || row.busy()
            || !row.movable()
            || row.left_channel()
        {
            return &[];
        }
        match row.family {
            Family::Top(_) => Self::offered(row.shelf),
            Family::Started { .. } if row.away() => &[ShelfAction::Restore],
            Family::Started { rest } if row.shelf == Shelf::Active && rest != Shelf::Settled => {
                &[ShelfAction::Settle]
            }
            Family::Started { .. } | Family::Hidden => &[],
        }
    }

    fn offered(shelf: Shelf) -> &'static [ShelfAction] {
        match shelf {
            Shelf::Active => &Self::ON_ACTIVE,
            Shelf::Snoozed => &[ShelfAction::Restore, ShelfAction::Settle],
            Shelf::Settled => &[ShelfAction::Restore],
        }
    }

    fn label(self) -> SharedString {
        match self {
            ShelfAction::Settle => "Settle".into(),
            ShelfAction::Snooze(snooze) => format!("Snooze {}", snooze.long).into(),
            ShelfAction::Restore => "Restore".into(),
        }
    }

    fn icon(self) -> Icon {
        match self {
            ShelfAction::Settle => Icon::new(IconName::Check),
            ShelfAction::Snooze(_) => Icon::new(Lucide::AlarmClock),
            ShelfAction::Restore => Icon::new(IconName::Undo2),
        }
    }

    /// The mark that makes the move at `now`, which the daemon is asked to
    /// save. A restore keeps the session rather than clearing its mark, so
    /// the daemon doesn't settle it again for a pull request that merged
    /// before.
    fn mark(self, now: u64) -> NewSessionMark {
        match self {
            ShelfAction::Settle => NewSessionMark::Done,
            ShelfAction::Snooze(snooze) => NewSessionMark::Snoozed {
                until: now.saturating_add(snooze.seconds),
            },
            ShelfAction::Restore => NewSessionMark::Kept,
        }
    }
}

/// What the sidebar asks of the app.
pub(crate) enum SidebarEvent {
    OpenLimits,
    /// Open a session. `title` is the saved one, if any.
    Open {
        id: SessionKey,
        cwd: PathBuf,
        title: Option<SharedString>,
        kind: Kind,
    },
    /// Open subagent `id`'s session, which `parent`'s turn runs, as its
    /// parent's view does.
    OpenSubagent {
        id: SessionKey,
        parent: SessionKey,
        title: SharedString,
    },
    /// Open the session that a custom panel names, on the machine it calls
    /// by its label, or else on this one.
    OpenNamed {
        session: SessionId,
        machine: Option<String>,
        /// The panel, by name, if it is to show there too.
        panel: Option<String>,
    },
    /// The user presses or types something in a custom panel.
    PanelUsed,
    /// Open the session in which a machine's bot speaks there.
    OpenBot(MachineId, BotSeat),
    /// Show the bot in Settings.
    BotSettings,
    /// Ask for another name for a machine's bot.
    EditBot(BotKey),
    /// Show the agents of the given session.
    Agents(SessionKey),
    /// Open a session with its pull request `pr` showing.
    PullRequest {
        id: SessionKey,
        pr: PullRequestId,
    },
    NewSession,
    /// Show a draft for a new lead.
    NewLead,
    /// Show a listed draft.
    OpenDraft(EntityId),
    /// Show the project window with the clone that this project picker
    /// started.
    OpenClone(EntityId),
    /// Drop a listed draft, message and all.
    DiscardDraft(EntityId),
    /// Delete a saved session; the user has confirmed.
    Delete {
        id: SessionKey,
    },
    /// Save `title` as the session's title. The row shows it already.
    Rename {
        id: SessionKey,
        title: SharedString,
    },
    /// Save each of `marks`, a session's mark, for sessions of one family,
    /// in their daemon, as one move. Their rows show them already when the
    /// machine is connected.
    Mark {
        marks: Vec<(SessionKey, Marking)>,
    },
    OpenSettings,
    /// Search every session's conversation for `query`, the sidebar
    /// search's text.
    SearchSessions {
        query: SharedString,
    },
    /// Collapse the sidebar to its rail, or open it again; see
    /// [`SidebarView::toggle_collapsed`].
    ToggleCollapsed,
    /// Give the keyboard to the main pane.
    Leave,
    /// The open sidebar went back to its default width; lay it out again.
    Resized,
    /// Tell the session's daemon the user saw it, whether or not it was
    /// Done. Its row says Done no more already.
    Seen(SessionKey, Sight),
}

/// How the user marks a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Marking {
    As(NewSessionMark),
    /// Pinned, here among the pinned ones. For a Rho that keeps an order.
    PinnedAt(RowPlace),
}

/// What the user seeing a session changed in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sight {
    /// It was Done, and no longer is.
    ClearedDone,
    /// Nothing: it wasn't Done.
    ChangedNothing,
}

/// Whether to tell a daemon again that the user saw a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Retry {
    /// Once it is back, as the connection was gone.
    Reconnected,
    /// It refused.
    No,
}

/// Why the session on screen may be seen now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// The user came to it: its daemon hears of it, Done or not.
    New,
    /// The daemon has yet to hear of the last such look, and just listed
    /// its jobs.
    Untold,
    /// The user was there already: it hears only of a Done, as when a turn
    /// ends in view.
    Same,
}

/// What a drag of the open sidebar's edge carries. The drag draws nothing:
/// the sidebar itself follows the pointer.
#[derive(Clone, Copy)]
pub(crate) struct ResizeSidebar;

impl Render for ResizeSidebar {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        gpui_kit::Empty
    }
}

/// The row under the mouse, which shows its actions instead of its status.
struct Hover {
    id: SessionKey,
    /// The snooze button was pressed: show the durations.
    snoozing: bool,
}

/// A row whose title is being edited in place. Enter or leaving the box
/// saves it; Escape doesn't.
struct Renaming {
    id: SessionKey,
    input: Entity<InputState>,
    /// Its title failed to save, so the box opened again, without the
    /// keyboard, and waits for the user to take it up.
    unsaved: bool,
    /// What had the keyboard before the menu that started it, which gets
    /// it back once the box is done with.
    back: FocusHandle,
    _subscription: Subscription,
}

/// What the sidebar remembers between runs, each part loaded from the
/// state database: whether it is collapsed, its filter, and which
/// sections are folded. Pinned, settled and snoozed sessions are their
/// daemons' to keep (see [`crate::shelf`]), as is which are Done.
pub(crate) struct SidebarState {
    pub(crate) layout: SidebarLayout,
    pub(crate) filter: SavedFilter,
    pub(crate) folds: SectionFolds,
}

impl SidebarState {
    pub(crate) fn load(db: &StateDb) -> Self {
        Self {
            layout: SidebarLayout::load(db),
            filter: SavedFilter::load(db),
            folds: SectionFolds::load(db),
        }
    }
}

/// Which sections of the active sessions their headers fold, remembered
/// across runs, each under a key of its own as `open` or `folded`: open
/// until the user folds it. The list holds them while the app runs.
pub(crate) struct SectionFolds {
    db: StateDb,
}

impl SectionFolds {
    fn load(db: &StateDb) -> Self {
        Self { db: db.clone() }
    }

    fn key(section: Section) -> Key {
        match section {
            Section::Leads => Key::LeadsFold,
            Section::Sessions => Key::SessionsFold,
        }
    }

    fn is_folded(&self, section: Section) -> bool {
        self.db.get(Self::key(section)).as_deref() == Some("folded")
    }

    /// Saves how `list` has `section`.
    fn save(&self, section: Section, list: &SessionList) {
        let value = if list.is_folded(section) {
            "folded"
        } else {
            "open"
        };
        self.db.set(Self::key(section), value);
    }
}

pub(crate) struct SidebarView {
    bots: Entity<Bots>,
    list: SessionList,
    workspaces: Entity<Workspaces>,
    machines: Entity<Machines>,
    /// Each machine's rho, which the footer offers to install.
    installs: Entity<Installs>,
    /// rho-ui's and every Rho's updates, which the footer sums up.
    updates: Entity<Updates>,
    projects: Entity<Projects>,
    /// Each active row's PR, which its branch line marks, and whether its
    /// agent watches one, which its status says.
    prs: Entity<PullRequests>,
    /// What a session's delete leaves in its folder.
    unsaved_files: Entity<UnsavedFiles>,
    layout: SidebarLayout,
    saved_filter: SavedFilter,
    folds: SectionFolds,
    /// Whether the window has the focus, as its last change said: the
    /// session on screen counts as seen only while it does.
    focus: Focus,
    /// An unloaded replay can acknowledge its displayed completion once,
    /// never a newer completion the job feed learns about afterwards.
    replay: Option<Replay>,
    /// The daemon of the session on screen has yet to hear of the last look
    /// at it: the connection was gone, as when a phone's page comes back, or
    /// its jobs weren't listed. It hears at its next listing, if the user
    /// still looks.
    untold: bool,
    /// The listed draft on screen.
    active_draft: Option<EntityId>,
    limits_open: bool,
    hover: Option<Hover>,
    /// The draft row under the mouse, which offers Discard.
    draft_hover: Option<EntityId>,
    /// The box with the keyboard, if any, and those whose titles failed to
    /// save.
    renames: Vec<Renaming>,
    /// The row or header the mouse is down on.
    pressed: Option<press::Pressed>,
    /// The row the user moves.
    moving: Option<moving::Moving>,
    search: Entity<InputState>,
    /// The row the keyboard is at, highlighted while the search or the list
    /// has the keyboard.
    cursor: RowCursor<RowId>,
    /// The menu open on a row, which stays put as the rows move.
    menu: Entity<HeldMenu>,
    faces: Faces,
    /// The row it was last opened on: see [`Self::menu_row`].
    menu_on: Option<RowId>,
    key_card: KeyCard,
    /// The row clicked last, until the pointer comes to another or leaves
    /// and returns: its card would lie on what the click opened.
    clicked: Option<RowId>,
    scroll: VirtualListScrollHandle,
    /// The rows in view while the list is scrolled, and how far down it
    /// each is: see [`Self::hold_view`].
    in_view: Vec<(RowId, Pixels)>,
    /// Where the list was in the last frame. The gap above the shelves
    /// fills up to its height.
    bounds: Bounds<Pixels>,
    _subscriptions: [Subscription; 8],
    _tick: Task<()>,
    /// Rebuilds once the next turn has run long enough to move its row.
    moves: Option<Task<()>>,
    /// Every second while a machine's link is down, counts it for the
    /// outage ([`Machines::count_outages`]) and redraws, for how long its
    /// line says it has been.
    _outage_tick: Task<()>,
}

/// How much of a daemon's list of its sessions a listing has.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Extent {
    Whole,
    /// The first of several pages, which alone has the sessions started
    /// elsewhere.
    FirstPage,
    /// One after it. It only adds its rows: what others make of the sessions
    /// comes with the whole list, once for all pages.
    LaterPage,
}

/// The app's models the sidebar reads.
pub(crate) struct SidebarModels {
    pub(crate) workspaces: Entity<Workspaces>,
    /// Labels each row's machine.
    pub(crate) machines: Entity<Machines>,
    /// Each machine's rho, which the footer offers to install.
    pub(crate) installs: Entity<Installs>,
    /// rho-ui's and every Rho's updates, which the footer sums up.
    pub(crate) updates: Entity<Updates>,
    /// What the filter offers.
    pub(crate) projects: Entity<Projects>,
    /// Each active row's PR.
    pub(crate) prs: Entity<PullRequests>,
    /// Each machine's bot, which heads the list.
    pub(crate) bots: Entity<Bots>,
    /// What a session's delete leaves in its folder.
    pub(crate) unsaved_files: Entity<UnsavedFiles>,
}

impl EventEmitter<SidebarEvent> for SidebarView {}

struct Replay {
    id: SessionKey,
    ended: Option<u64>,
    snapshot: bool,
}

impl SidebarView {
    /// The one project the list is filtered to, if it is filtered to one:
    /// where a new session starts.
    pub(crate) fn filtered_project(&self) -> Option<&Place> {
        match self.list.filter().projects() {
            projects if projects.len() == 1 => projects.first(),
            _ => None,
        }
    }

    /// The sidebar over `models`, as `state` last left it.
    pub(crate) fn new(
        models: SidebarModels,
        state: SidebarState,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let SidebarModels {
            workspaces,
            machines,
            installs,
            updates,
            projects,
            prs,
            bots,
            unsaved_files,
        } = models;
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter sessions"));
        let cursor = RowCursor::new(cx);
        let subscriptions = [
            cx.subscribe_in(&search, window, |this, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.list.set_query(state.read(cx).value().trim());
                    this.cursor.clear();
                    this.key_card = KeyCard::None;
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    this.rebuild(cx);
                }
            }),
            // Workspace names are searchable.
            cx.observe(&workspaces, |this, _, cx| this.rebuild(cx)),
            // Labels changed, or a machine came or went.
            cx.observe(&machines, |_, _, cx| cx.notify()),
            cx.observe(&projects, |this, projects, cx| {
                let projects = projects.read(cx);
                this.prune_filter(|filter| filter.keep_projects(|root| projects.may_list(root)));
                this.rebuild(cx);
            }),
            cx.observe(&installs, |_, _, cx| cx.notify()),
            cx.observe(&updates, |_, _, cx| cx.notify()),
            // A set of PRs answered or changed: the marks follow, and the
            // rows whose agents took up a watch or ended one move.
            cx.observe(&prs, |this, _, cx| this.rebuild(cx)),
            cx.observe(&bots, |this, bots, cx| this.sync_bots(&bots, cx)),
        ];
        let tick = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            if this.update(cx, Self::rebuild).is_err() {
                break;
            }
        });
        let outage_tick = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let tick = this.update_in(cx, |this, window, cx| {
                if this.machines.read(cx).any_outage() {
                    this.machines.update(cx, |machines, cx| {
                        if machines.count_outages(window.visibility()) {
                            cx.notify();
                        }
                    });
                    cx.notify();
                }
            });
            if tick.is_err() {
                break;
            }
        });
        let list = first_list(&state, cx);
        Self {
            bots,
            list,
            workspaces,
            machines,
            installs,
            updates,
            projects,
            prs,
            unsaved_files,
            layout: state.layout,
            saved_filter: state.filter,
            folds: state.folds,
            focus: Focus::Focused,
            replay: None,
            untold: false,
            active_draft: None,
            limits_open: false,
            hover: None,
            draft_hover: None,
            renames: Vec::new(),
            pressed: None,
            moving: None,
            search,
            cursor,
            menu: cx.new(|_| HeldMenu::default()),
            faces: Faces::default(),
            menu_on: None,
            key_card: KeyCard::default(),
            clicked: None,
            scroll: VirtualListScrollHandle::new(),
            in_view: Vec::new(),
            bounds: Bounds::default(),
            _subscriptions: subscriptions,
            _tick: tick,
            moves: None,
            _outage_tick: outage_tick,
        }
    }

    /// Replaces `machine`'s saved sessions, and the sessions they and its
    /// outside agents started on other machines, with a fresh
    /// `list_sessions` result, which may be from before the user renamed or
    /// marked those in `changed` and deleted those in `deleted`. Of a list's
    /// page, it only adds the sessions.
    pub(crate) fn set_saved(
        &mut self,
        machine: &MachineId,
        listing: SessionListing,
        extent: Extent,
        changed: &HashSet<SessionKey>,
        deleted: &HashSet<SessionKey>,
        cx: &mut Context<'_, Self>,
    ) {
        let bots = listing.sessions.iter().filter_map(|session| {
            let id = SessionKey::new(machine.clone(), session.id().clone());
            Some((id, session.bot_channel()?.to_owned()))
        });
        self.list.note_bot_channels(bots);
        if self.list.is_new(machine) {
            let turns = listing.sessions.iter().map(|session| {
                let id = SessionKey::new(machine.clone(), session.id().clone());
                (id, session.last_turn())
            });
            self.list.add_last_turns(turns);
            self.mark_active_seen(Look::Same, cx);
        }
        let list = &self.list;
        let (mut saved, remote) = self.workspaces.update(cx, |workspaces, cx| {
            let saved: Vec<SavedSession> = listing
                .sessions
                .into_iter()
                .map(|session| {
                    let id = SessionKey::new(machine.clone(), session.id().clone());
                    SavedSession {
                        added: workspaces.index_all(machine, session.added_dirs(), cx),
                        workspace: workspaces
                            .index(&Place::new(machine.clone(), session.cwd()), cx),
                        id,
                        cwd: session.cwd().to_path_buf(),
                        title: session.title().map(|title| title.to_owned().into()),
                        updated: i64::try_from(session.updated_at()).unwrap_or(i64::MAX),
                        parent: session
                            .parent()
                            .map(|parent| SessionKey::new(machine.clone(), parent.clone())),
                        parent_address: session.parent_address().cloned(),
                        started_by: session.started_by_machine().cloned(),
                        kind: session.agent().map_or(Kind::Session, Kind::of),
                        runtime: session.runtime(),
                        agent: session.agent().map(str::to_owned),
                        mark: session.mark(),
                        place: session.place().cloned(),
                    }
                })
                .collect();
            workspaces.set_history(
                machine,
                extent,
                saved
                    .iter()
                    .map(|session| (session.workspace, session.updated)),
                cx,
            );
            let unix = |seconds: u64| i64::try_from(seconds).unwrap_or(i64::MAX);
            let mut remote: Vec<RemoteSession> = listing
                .remote
                .into_iter()
                .map(|session| {
                    let there = list.machine_of(&session.address.machine);
                    RemoteSession {
                        workspace: workspaces.index(&Place::new(there, &session.cwd), cx),
                        by: StartedBy::Session(SessionKey::new(
                            machine.clone(),
                            session.parent.into(),
                        )),
                        machine: session.machine.into(),
                        title: session.title.map(Into::into),
                        updated: unix(session.updated_at),
                        detached_since: session.detached_since.map(unix),
                        address: session.address,
                        cwd: session.cwd,
                    }
                })
                .collect();
            remote.extend(listing.by_holder.into_iter().map(|session| {
                let there = list.machine_of(&session.address.machine);
                RemoteSession {
                    workspace: workspaces.index(&Place::new(there, &session.cwd), cx),
                    by: StartedBy::Holder(session.holder.into()),
                    machine: session.machine.into(),
                    title: session.title.map(Into::into),
                    updated: unix(session.updated_at),
                    detached_since: session.detached_since.map(unix),
                    address: session.address,
                    cwd: session.cwd,
                }
            }));
            (saved, remote)
        });
        self.list.keep_changed(changed, deleted, &mut saved);
        match extent {
            Extent::Whole => self.list.set_saved(machine, saved),
            Extent::FirstPage | Extent::LaterPage => self.list.add_saved(saved),
        }
        if matches!(extent, Extent::Whole) || !remote.is_empty() {
            self.list.set_remote(machine, remote);
        }
        match extent {
            Extent::Whole | Extent::FirstPage => self.rebuild(cx),
            Extent::LaterPage => self.lay_out(TurnInstant::now(), cx),
        }
    }

    /// Records that `machine`'s daemon is `daemon`, as its hello named it:
    /// the sessions other machines' sessions name by address are its, and
    /// a session it started for an outside agent names it as it named
    /// itself.
    pub(crate) fn set_daemon(
        &mut self,
        machine: &MachineId,
        daemon: Option<&DaemonIdentity>,
        cx: &mut Context<'_, Self>,
    ) {
        let named = daemon.is_some_and(|daemon| self.list.name_daemon(&daemon.id, &daemon.name));
        if self
            .list
            .set_daemon(machine, daemon.map(|daemon| &daemon.id))
            || named
        {
            self.rebuild(cx);
        }
    }

    /// Lists `drafts` above the sessions, in their order, with `active`
    /// on screen.
    pub(crate) fn set_drafts(
        &mut self,
        drafts: Vec<DraftRow>,
        active: Option<EntityId>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_draft != active {
            self.active_draft = active;
            cx.notify();
        }
        if self.list.set_drafts(drafts) {
            self.rebuild(cx);
        }
    }

    /// Drops everything of `machine`, gone from the settings.
    pub(crate) fn remove_machine(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.list.remove_machine(machine);
        (self.renames).retain(|renaming| renaming.id.machine != *machine);
        self.prune_filter(|filter| filter.forget_machine(machine));
        self.rebuild(cx);
    }

    /// Shows each machine's bot, as far as it is known. One whose machine is
    /// away stays.
    fn sync_bots(&mut self, bots: &Entity<Bots>, cx: &mut Context<'_, Self>) {
        let bots = bots.read(cx);
        let mut changed = self.list.await_bots(bots.asked().cloned().collect());
        for machine in bots.known() {
            let roster = bots
                .live(machine)
                .map(|(id, bot)| {
                    let mut bot = bot.clone();
                    bot.name = bots.label(machine, id.as_ref(), &bot.name);
                    if let Some(place) = bots.placing(machine, id.as_ref()) {
                        bot.place = Some(place.clone());
                    }
                    (id.clone(), bot)
                })
                .collect();
            changed |= self.list.set_bots(machine, roster);
        }
        if changed {
            self.rebuild(cx);
        }
    }

    /// Notes the Discord channel each of `machine`'s bot's sessions answers
    /// in, by id.
    pub(crate) fn note_bot_channels(
        &mut self,
        machine: &MachineId,
        channels: &HashMap<SessionId, String>,
        cx: &mut Context<'_, Self>,
    ) {
        let new: Vec<_> = channels
            .iter()
            .map(|(id, channel)| {
                (
                    SessionKey::new(machine.clone(), id.clone()),
                    channel.clone(),
                )
            })
            .filter(|(id, _)| self.list.bot_channel(id).is_none())
            .collect();
        if !new.is_empty() {
            self.list.note_bot_channels(new);
            self.rebuild(cx);
        }
    }

    /// Replaces the sessions with work under way in `machine`'s daemon,
    /// and what its child sessions, at work or at rest, are to their
    /// parents. Returns what [`SessionList::set_jobs`] does.
    pub(crate) fn set_jobs(
        &mut self,
        machine: &MachineId,
        jobs: &[Job],
        children: &HashMap<SessionId, Child>,
        cx: &mut Context<'_, Self>,
    ) -> Vec<SessionKey> {
        let children = children
            .iter()
            .map(|(id, child)| (SessionKey::new(machine.clone(), id.clone()), child.clone()))
            .collect();
        self.list.set_children(machine, children);
        let jobs = self.workspaces.update(cx, |workspaces, cx| {
            jobs.iter()
                .map(|job| JobSession {
                    workspace: workspaces.index(&Place::new(machine.clone(), job.cwd()), cx),
                    id: SessionKey::new(machine.clone(), job.session().clone()),
                    cwd: job.cwd().to_path_buf(),
                    title: job.title().map(|title| title.to_owned().into()),
                    activity: job.activity(),
                    turn_elapsed: job.turn_elapsed(),
                    waits_since: job.waits_since(),
                    parent: job
                        .parent()
                        .map(|parent| SessionKey::new(machine.clone(), parent.clone())),
                    parent_address: job.parent_address().cloned(),
                    started_by: job.started_by_machine().cloned(),
                    kind: job.kind(),
                    runtime: job.runtime(),
                    updated: job.updated(),
                    asks: job.person_requests().to_vec(),
                })
                .collect()
        });
        let ended = (self.list).set_jobs(machine, jobs, TurnInstant::now(), time::now_unix());
        self.rebuild(cx);
        ended
    }

    /// `machine`'s daemon refused to list its saved sessions: see
    /// [`SessionList::list_refused`].
    pub(crate) fn list_refused(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if self.list.list_refused(machine) {
            self.rebuild(cx);
        }
    }

    /// `machine` connects anew: see [`SessionList::jobs_unheard`].
    pub(crate) fn jobs_unheard(&mut self, machine: &MachineId) {
        self.list.jobs_unheard(machine);
    }

    /// `machine`'s daemon went away: see [`SessionList::jobs_lost`].
    pub(crate) fn jobs_lost(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.list.set_children(machine, HashMap::new());
        self.list
            .jobs_lost(machine, TurnInstant::now(), time::now_unix());
        self.rebuild(cx);
    }

    /// Replaces how the last turn of each of `machine`'s sessions stands,
    /// as its daemon's jobs say: which are Done, and which failed.
    /// The session on screen is seen, while the window has the focus.
    /// Returns whether they name a new session ([`SessionList::begins`]).
    pub(crate) fn set_last_turns(
        &mut self,
        machine: &MachineId,
        turns: &HashMap<SessionId, LastTurn>,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if let Some(replay) = self
            .replay
            .as_mut()
            .filter(|replay| &replay.id.machine == machine)
        {
            let ended = turns
                .get(&replay.id.id)
                .and_then(|turn| turn.seen.turn_ended_at_ms);
            if !replay.snapshot {
                replay.ended = ended;
            } else if replay.ended != ended {
                replay.ended = None;
            }
        }
        let turns = turns
            .iter()
            .map(|(id, turn)| (SessionKey::new(machine.clone(), id.clone()), *turn))
            .collect();
        let begins = self.list.begins(machine, &turns);
        let changed = self.list.set_last_turns(machine, turns);
        if changed {
            self.rebuild(cx);
        }
        let on_screen = self.list.on_screen();
        let look = if self.untold && on_screen.is_some_and(|id| id.machine == *machine) {
            Look::Untold
        } else {
            Look::Same
        };
        if self.mark_active_seen(look, cx) {
            self.rebuild(cx);
        }
        begins
    }

    /// Whether session `id` shows as an unloaded replay.
    fn is_snapshot(&self, id: &SessionKey) -> bool {
        (self.replay.as_ref()).is_some_and(|replay| replay.snapshot && replay.id == *id)
    }

    /// Telling session `id`'s daemon of a `sight` failed: its row shows
    /// Done again, if that cleared it.
    pub(crate) fn unheard_seen(
        &mut self,
        id: &SessionKey,
        sight: Sight,
        retry: Retry,
        cx: &mut Context<'_, Self>,
    ) {
        // Another session on screen has a look of its own, and this one's
        // next is new.
        if retry == Retry::Reconnected && self.list.on_screen() == Some(id) {
            self.untold = true;
        }
        if sight == Sight::ClearedDone {
            self.list.unheard_seen(id);
            self.rebuild(cx);
        }
    }

    /// Records an open session's title, activity and added directories.
    pub(crate) fn set_live(&mut self, live: LiveSession, cx: &mut Context<'_, Self>) {
        self.follow_again(&live.id);
        let place = Place::new(live.id.machine.clone(), live.cwd.clone());
        let (workspace, added) = self.workspaces.update(cx, |workspaces, cx| {
            let added = (live.added_dirs.as_deref())
                .map(|dirs| workspaces.index_all(&place.machine, dirs, cx));
            (workspaces.index(&place, cx), added)
        });
        if self.list.set_live(live, workspace, added, time::now_unix()) {
            self.rebuild(cx);
        }
    }

    pub(crate) fn watch_completion(&mut self, id: SessionKey) {
        self.replay = Some(Replay {
            id,
            ended: None,
            snapshot: false,
        });
    }

    pub(crate) fn follow_again(&mut self, id: &SessionKey) {
        if let Some(replay) = self.replay.as_mut().filter(|replay| &replay.id == id) {
            replay.snapshot = false;
        }
    }

    pub(crate) fn snapshot(&mut self, id: &SessionKey, cx: &mut Context<'_, Self>) {
        if let Some(replay) = self
            .replay
            .as_mut()
            .filter(|replay| &replay.id == id && !replay.snapshot)
        {
            replay.snapshot = true;
            if self.focus == Focus::Focused && self.list.on_screen() == Some(id) {
                replay.ended = None;
            }
            self.forget_live(id, cx);
        }
    }

    /// Forgets what an open session's view says of it, once the app stops
    /// following the session: its row follows the daemon's jobs again, until
    /// the view follows it again and catches up. Returns whether the next
    /// list may have it as none has yet ([`SessionList::forget_live`]).
    pub(crate) fn forget_live(&mut self, id: &SessionKey, cx: &mut Context<'_, Self>) -> bool {
        let ended = self.list.forget_live(id);
        self.rebuild(cx);
        ended
    }

    /// Session `id` waits for the person to open it
    /// ([`SessionList::set_put_off`]).
    pub(crate) fn put_off(&mut self, id: &SessionKey, put_off: PutOff, cx: &mut Context<'_, Self>) {
        self.list.set_put_off(id, put_off);
        self.rebuild(cx);
    }

    /// Drops a session that was deleted.
    pub(crate) fn remove(&mut self, id: &SessionKey, cx: &mut Context<'_, Self>) {
        self.list.remove(id);
        self.take_rename(id);
        self.rebuild(cx);
    }

    /// Forgets every open session and job of `machine`, once its
    /// connection is gone.
    pub(crate) fn clear_live(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.list.clear_live(machine);
        self.rebuild(cx);
    }

    pub(crate) fn show_limits(&mut self, cx: &mut Context<'_, Self>) {
        self.set_active(None, cx);
        self.limits_open = true;
        cx.notify();
    }

    /// Records which session the pane is showing.
    pub(crate) fn set_active(&mut self, id: Option<&SessionKey>, cx: &mut Context<'_, Self>) {
        self.show_session(id, Focus::Focused, cx);
    }

    pub(crate) fn set_visible(&mut self, id: Option<&SessionKey>, cx: &mut Context<'_, Self>) {
        self.show_session(id, self.focus, cx);
    }

    fn show_session(&mut self, id: Option<&SessionKey>, focus: Focus, cx: &mut Context<'_, Self>) {
        if self.limits_open {
            self.limits_open = false;
            cx.notify();
        }
        if self.list.on_screen() != id {
            self.list.set_on_screen(id);
            if focus == Focus::Focused {
                self.see_on_screen(Look::New, cx);
            }
            // Its PR is listed, whichever shelf it is on.
            self.rebuild(cx);
        }
    }

    /// Session `id`'s title, once it has one.
    pub(crate) fn session_title(&self, id: &SessionKey) -> Option<SharedString> {
        self.list.row(id)?.title.as_ref().map(SharedString::from)
    }

    /// Session `id`'s row, if it is listed.
    pub(crate) fn row(&self, id: &SessionKey) -> Option<&Row> {
        self.list.row(id)
    }

    /// Every listed session's row, for UI tests.
    #[cfg(test)]
    pub(crate) fn listed(&self) -> impl Iterator<Item = &Row> {
        self.list.rows()
    }

    /// While `row` asks the session that started it, that session's title,
    /// if the list holds it. rho gives a question only to the session that
    /// started the asking one, its parent here.
    fn asked(&self, row: &Row) -> Option<SharedString> {
        if row.status() != Some(Status::Asking) {
            return None;
        }
        let starter = self.list.row(row.parent_id()?)?;
        Some(starter.display_title().into())
    }

    /// The list the sidebar draws.
    pub(crate) fn list(&self) -> &SessionList {
        &self.list
    }

    /// The session on screen has no Done to show while the window has the
    /// focus: its turn ended in view. While it doesn't, the user may not
    /// have seen it, so its row says Done until the focus comes back
    /// ([`Self::set_focus`]). Returns whether it cleared a Done; the list
    /// needs a rebuild after one.
    fn mark_active_seen(&mut self, look: Look, cx: &mut Context<'_, Self>) -> bool {
        self.focus == Focus::Focused && self.see_on_screen(look, cx)
    }

    /// Clears the Done of the session on screen and asks the app to tell
    /// its daemon, which keeps Done for every client, of that and of each
    /// new `look`: the daemon also asks whether the user came back. Returns
    /// whether it was Done; the list needs a rebuild after it.
    fn see_on_screen(&mut self, look: Look, cx: &mut Context<'_, Self>) -> bool {
        let Some(id) = self.list.on_screen().cloned() else {
            return false;
        };
        let snapshot = self.is_snapshot(&id);
        let acknowledges =
            !snapshot || (self.replay.as_mut()).is_some_and(|replay| replay.ended.take().is_some());
        let sight = if acknowledges && self.list.mark_on_screen_seen().is_some() {
            Sight::ClearedDone
        } else {
            Sight::ChangedNothing
        };
        // Opened by itself in a window without the focus, nobody looks.
        let mut looks = look != Look::Same && self.focus == Focus::Focused;
        if looks && !acknowledges {
            // Telling the daemon would clear a Done this replay doesn't
            // show, so its jobs have to say first that there is none.
            let turn = self.list.row(&id).map_or_default(|row| row.last_turn);
            let listed = look == Look::Untold || turn != LastTurn::default();
            self.untold = !listed;
            looks = listed && !turn.seen.ended_unseen();
        }
        if looks || sight == Sight::ClearedDone {
            self.untold = false;
            cx.emit(SidebarEvent::Seen(id, sight));
        }
        sight == Sight::ClearedDone
    }

    /// The window gained the focus or lost it. Back in it, the user sees
    /// the session on screen.
    pub(crate) fn set_focus(&mut self, focus: Focus, cx: &mut Context<'_, Self>) {
        if self.focus != focus {
            self.focus = focus;
            self.mark_active_seen(Look::New, cx);
            self.rebuild(cx);
        }
    }

    /// Every listed session, whatever the search and the filter show, but
    /// the subagents it hides.
    pub(crate) fn rows(&self) -> impl Iterator<Item = &Row> {
        self.list.rows()
    }

    /// How wide the app lays the sidebar out: on macOS, never too narrow
    /// for the traffic lights over it.
    pub(crate) fn width(&self, cx: &App) -> Rems {
        let (open, rail) = self.widths(cx);
        match self.layout.current() {
            Layout::Open => open,
            Layout::Rail => rail,
        }
    }

    /// How wide the app lays the sidebar out open, and as its rail, as
    /// [`Self::width`] does: what its open and shut move between.
    pub(crate) fn widths(&self, cx: &App) -> (Rems, Rems) {
        let least = window_chrome::sidebar_least_rems(cx);
        let width = |layout| rems(self.layout.width_as(layout).max(least));
        (width(Layout::Open), width(Layout::Rail))
    }

    /// How far open the sidebar is drawn, as it opens or shuts, and where
    /// it is headed.
    pub(crate) fn openness(&self) -> (Openness, Heading) {
        self.layout.openness()
    }

    /// Makes the open sidebar `width` rems wide, held to the `room` the
    /// row leaves it, as a drag of its edge goes.
    pub(crate) fn resize(&mut self, width: f32, room: f32) {
        self.layout.resize(width, room);
    }

    /// Saves the width a drag of the edge left.
    pub(crate) fn save_width(&self) {
        self.layout.save_width();
    }

    /// The sidebar as [`crate::window_fit`] sees it.
    pub(crate) fn side(&self, cx: &App) -> Side {
        self.layout.side(window_chrome::sidebar_least_rems(cx))
    }

    /// Collapses it for a window too narrow for it, or lets it open again,
    /// at `pace`.
    pub(crate) fn push(&mut self, push: Push, pace: Pace, cx: &mut Context<'_, Self>) {
        if self.layout.push(push, pace) {
            self.leave_rows(cx);
        }
    }

    /// The window narrowed: it may collapse the sidebar the user opened.
    pub(crate) fn release(&mut self) {
        self.layout.release();
    }

    /// The window has `room` for it: see [`crate::window_fit`].
    pub(crate) fn set_room(&mut self, room: Room, cx: &mut Context<'_, Self>) {
        if self.layout.set_room(room) {
            self.leave_rows(cx);
        }
    }

    /// Whether it lies open over the page, in a narrow window.
    pub(crate) fn is_over(&self) -> bool {
        self.layout.squeeze().is_over()
    }

    /// Whether it is collapsed to its rail.
    pub(crate) fn is_collapsed(&self) -> bool {
        self.layout.current() == Layout::Rail
    }

    /// The search's, which the collapsed sidebar doesn't show.
    pub(crate) fn search_focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.read(cx).focus_handle(cx)
    }

    /// Whether the search or the list, which the collapsed sidebar doesn't
    /// show, has the keyboard.
    pub(crate) fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.search_focus_handle(cx).is_focused(window)
            || self.cursor.focus_handle().is_focused(window)
    }

    /// Collapses the sidebar to its rail, or opens it again, and remembers
    /// which for the next run. Returns whether it is collapsed now. The
    /// search and scroll stay as they were.
    pub(crate) fn toggle_collapsed(&mut self, cx: &mut Context<'_, Self>) -> bool {
        self.layout.toggle();
        self.leave_rows(cx);
        self.is_collapsed()
    }

    fn rebuild(&mut self, cx: &mut Context<'_, Self>) {
        self.rebuild_at(TurnInstant::now(), cx);
    }

    /// Lays the rows out as of `clock`, without following the pull requests
    /// of those new ([`Self::rebuild`]).
    fn lay_out(&mut self, clock: TurnInstant, cx: &mut Context<'_, Self>) {
        let watching = self.prs.read(cx).watching();
        let named = named(self.workspaces.read(cx), self.projects.read(cx));
        let in_use = self.in_use(cx);
        self.list.set_in_use(in_use);
        (self.list).rebuild(time::now_unix(), clock, &watching, named);
        self.moves = self.list.moves_in().map(|wait| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                // At least `wait` has gone by, whatever this clock says: one
                // behind the timer's, as a test's is, would find no row due.
                let _ = this.update(cx, |this, cx| this.rebuild_at(clock.after(wait), cx));
            })
        });
        self.follow_rows();
        self.faces.follow(&self.list, cx);
        if self.list.lifted().is_none() {
            // What the user moved is gone.
            self.moving = None;
        }
        cx.notify();
    }

    fn rebuild_at(&mut self, clock: TurnInstant, cx: &mut Context<'_, Self>) {
        self.lay_out(clock, cx);
        let active = self.list.on_active_shelf();
        // The panel of the session on screen lists those under it too.
        let panel = self
            .list
            .on_screen()
            .map_or_default(|id| self.list.pr_tree(id).members);
        let drawn = self.list.items().iter().flat_map(|&item| {
            let (ix, streams) = match item {
                Item::Session(ix) => (Some(ix), &[][..]),
                Item::Lead(ix) => (Some(ix), self.list.lead_streams(ix)),
                _ => (None, &[][..]),
            };
            let row = ix.map(|ix| self.list.row_at(ix));
            row.filter(|row| row.is_session())
                .map(|row| &row.id)
                .into_iter()
                .chain(
                    streams
                        .iter()
                        .flat_map(|stream| self.list.stream_pr_sessions(stream)),
                )
        });
        let leads = self.list.leads().map(|row| &row.id);
        let closely: HashSet<&SessionKey> = self
            .list
            .rows()
            .filter(|row| !row.is_idle_child())
            .map(|row| &row.id)
            .chain(self.list.on_screen())
            .collect();
        let mut seen = HashSet::new();
        let mut listed = Vec::new();
        let ids = active
            .iter()
            .chain(leads)
            .chain(drawn)
            .chain(panel.iter().map(|member| &member.id));
        for id in ids {
            if seen.insert(id) {
                listed.push(id.clone());
            }
        }
        self.prs
            .update(cx, |prs, cx| prs.set_listed(listed, &closely, cx));
    }

    fn toggle(&mut self, which: Part, cx: &mut Context<'_, Self>) {
        self.list.toggle(which);
        self.rebuild(cx);
    }

    fn toggle_section(&mut self, section: Section, cx: &mut Context<'_, Self>) {
        self.list.toggle_section(section);
        self.folds.save(section, &self.list);
        self.rebuild(cx);
    }

    fn show_more(&mut self, which: Part, cx: &mut Context<'_, Self>) {
        self.list.show_more(which);
        self.rebuild(cx);
    }

    /// Asks the app to open listed session `id`, as a click on its row
    /// does, and says whether it is listed: one that isn't can't open, nor
    /// one only another machine's daemon lists, which no daemon rho-ui
    /// reaches has.
    pub(crate) fn open(&mut self, id: &SessionKey, cx: &mut Context<'_, Self>) -> bool {
        let Some(row) = self.list.row(id).filter(|row| !row.only_heard()) else {
            return false;
        };
        if let Some(seat) = row.opens_through_bot() {
            cx.emit(SidebarEvent::OpenBot(row.id.machine.clone(), seat.clone()));
            return true;
        }
        if let Some(parent) = row.subagent_of() {
            // A subagent opens under its parent, which must be listed.
            if !self.list.row(parent).is_some_and(Row::listed) {
                return false;
            }
            cx.emit(SidebarEvent::OpenSubagent {
                id: row.id.clone(),
                parent: parent.clone(),
                title: row.title().into(),
            });
            return true;
        }
        cx.emit(SidebarEvent::Open {
            id: row.id.clone(),
            cwd: row.cwd.clone(),
            title: row.title.as_ref().map(SharedString::from),
            kind: row.kind,
        });
        true
    }

    fn shelve(
        &mut self,
        id: &SessionKey,
        from: Shelf,
        action: ShelfAction,
        cx: &mut Context<'_, Self>,
    ) {
        // A snooze may have expired since the last refresh. A holder's
        // shelf determines which children move, even for the same action.
        if self
            .list
            .shelf_row(id)
            .is_some_and(|row| row.holder().is_some())
        {
            self.rebuild(cx);
        }
        let Some(row) = self.list.shelf_row(id) else {
            return;
        };
        if row.shelf != from || !ShelfAction::for_row(row).contains(&action) {
            return;
        }
        // A family moves as one; a session under a starter, alone.
        let mark = action.mark(now());
        let family = self.list.family(id);
        let mark = Marking::As(mark);
        self.mark(
            family.into_iter().map(|id| (id, mark.clone())).collect(),
            cx,
        );
    }

    /// Pins session `id`, on top, or unpins it.
    fn set_pinned(&mut self, id: &SessionKey, pin: Pin, cx: &mut Context<'_, Self>) {
        match pin {
            Pin::Pin if self.cant_move(&id.machine, cx).is_none() => {
                let top = self.list.top_place(id, now());
                self.pin(id, Marking::PinnedAt(top), cx);
            }
            Pin::Pin => self.pin(id, Marking::As(NewSessionMark::Pinned), cx),
            Pin::Unpin => self.mark(vec![(id.clone(), Marking::As(NewSessionMark::Kept))], cx),
        }
    }

    /// Pins session `id` as `pin` says. Pinning a snoozed family also brings
    /// back the sessions snoozed with it, as Restore does
    /// ([`SessionList::pinned_with`]).
    fn pin(&mut self, id: &SessionKey, pin: Marking, cx: &mut Context<'_, Self>) {
        let kept = self.list.pinned_with(id).into_iter();
        let kept = kept.map(|id| (id, Marking::As(NewSessionMark::Kept)));
        let marks = std::iter::once((id.clone(), pin)).chain(kept).collect();
        self.mark(marks, cx);
    }

    /// Asks the app to save `marks`, each a session's mark, for sessions of
    /// one family, in their daemon; each is one it has saved, as a row
    /// offers no move otherwise and [`SessionList::family`] leaves the
    /// others out. They show at once, stamped with this machine's time
    /// until the daemon's own comes, only when the daemon can take them, as
    /// a rename is; the daemon's next list replaces them either way, so a
    /// mark it refused goes.
    fn mark(&mut self, marks: Vec<(SessionKey, Marking)>, cx: &mut Context<'_, Self>) {
        let machines = self.machines.read(cx);
        let connected = |id: &SessionKey| {
            matches!(
                machines.status(&id.machine),
                Some(MachineStatus::Ready { .. })
            )
        };
        let shown = marks.iter().filter(|(id, _)| connected(id));
        let mut moved = false;
        for (id, mark) in shown {
            moved |= match mark {
                Marking::As(mark) => SessionMark::stamped(mark, now())
                    .is_some_and(|mark| self.list.set_mark(id, mark)),
                Marking::PinnedAt(place) => self.list.pin_at(id, place.clone(), now()),
            };
        }
        if moved {
            // The row moves away from the pointer.
            self.hover = None;
            self.rebuild(cx);
        }
        cx.emit(SidebarEvent::Mark { marks });
    }

    /// Turns `id`'s title into a text box holding it, all selected, which
    /// gives the keyboard to `back` once done.
    fn start_rename(
        &mut self,
        id: &SessionKey,
        back: FocusHandle,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(row) = self.list.row(id) else {
            return;
        };
        let title = row.title.as_ref().map(SharedString::from);
        // One whose title failed to save goes on with that title.
        if let Some(waiting) = self.renaming_mut(id) {
            waiting.back = back;
        } else {
            self.add_rename(id, title.unwrap_or_default(), back, window, cx);
        }
        if let Some(input) = self.renaming_mut(id).map(|renaming| renaming.input.clone()) {
            input.update(cx, |input, cx| {
                input.select_all(window, cx);
                input.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// Keeps the row whose title is being typed in view as others move it in
    /// the list or a phone's keyboard shortens that, and returns the height
    /// the list needs for it. A row out of view isn't drawn, so its
    /// box would lose the keyboard, which ends the rename.
    fn reveal_rename(&self, sizes: &[gpui_kit::Size<Pixels>], window: &Window, cx: &App) -> Pixels {
        let typed_in = |renaming: &&Renaming| renaming.input.focus_handle(cx).is_focused(window);
        (self.renames.iter().find(typed_in))
            .and_then(|renaming| self.reveal(&RowId::Session(renaming.id.clone())))
            .and_then(|ix| sizes.get(ix))
            .map_or(Pixels::ZERO, |size| size.height)
    }

    /// Opens the box on session `id` again with `title`, which failed to
    /// save, unless the user has one open there. It takes no keyboard: the
    /// user may type elsewhere by now.
    pub(crate) fn rename_failed(
        &mut self,
        id: &SessionKey,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.list.row(id).is_none() {
            return;
        }
        if let Some(open) = self.renaming_mut(id) {
            // One the user hasn't taken up holds the last title typed.
            let input = open.input.clone();
            if open.unsaved && !input.focus_handle(cx).is_focused(window) {
                input.update(cx, |input, cx| input.set_value(title, window, cx));
            }
            return;
        }
        let list = self.cursor.focus_handle().clone();
        self.add_rename(id, title, list, window, cx).unsaved = true;
        cx.notify();
    }

    fn add_rename(
        &mut self,
        id: &SessionKey,
        title: SharedString,
        back: FocusHandle,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> &mut Renaming {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title));
        let renamed = id.clone();
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                move |this, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        this.leave_rename(&renamed, window, cx);
                        this.finish_rename(&renamed, cx);
                    }
                    InputEvent::Blur => this.finish_rename(&renamed, cx),
                    InputEvent::Change | InputEvent::Focus => {}
                },
            );
        self.renames.push_mut(Renaming {
            id: id.clone(),
            input,
            unsaved: false,
            back,
            _subscription: subscription,
        })
    }

    fn renaming_mut(&mut self, id: &SessionKey) -> Option<&mut Renaming> {
        self.renames.iter_mut().find(|renaming| renaming.id == *id)
    }

    /// Closes session `id`'s box, and hands it over.
    fn take_rename(&mut self, id: &SessionKey) -> Option<Renaming> {
        let ix = self
            .renames
            .iter()
            .position(|renaming| renaming.id == *id)?;
        Some(self.renames.remove(ix))
    }

    /// Gives the keyboard back to what had it before session `id`'s rename.
    fn leave_rename(&mut self, id: &SessionKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(renaming) = self.renaming_mut(id) {
            window.focus(&renaming.back, cx);
        }
    }

    /// Shows the title edited for session `id` and asks the app to save it,
    /// unless it is blank or unchanged.
    fn finish_rename(&mut self, id: &SessionKey, cx: &mut Context<'_, Self>) {
        let Some(renaming) = self.take_rename(id) else {
            return;
        };
        let title: SharedString = renaming.input.read(cx).value().trim().to_owned().into();
        // The row may still show the title that failed to save.
        let changed = renaming.unsaved
            || self
                .list
                .row(&renaming.id)
                .is_some_and(|row| row.title.as_deref() != Some(&*title));
        if !title.is_empty() && changed {
            // Shown at once only when the daemon can take it; otherwise the
            // app says the machine isn't connected and the title stays.
            let connected = matches!(
                self.machines.read(cx).status(&renaming.id.machine),
                Some(MachineStatus::Ready { .. })
            );
            if connected {
                self.list.rename(&renaming.id, title.as_str().into());
                self.rebuild(cx);
            }
            cx.emit(SidebarEvent::Rename {
                id: renaming.id,
                title,
            });
        }
        cx.notify();
    }

    fn cancel_rename(&mut self, id: &SessionKey, cx: &mut Context<'_, Self>) {
        if self.take_rename(id).is_some() {
            cx.notify();
        }
    }

    /// The text box in place of `row`'s title, while it is being renamed.
    fn rename_box(&self, row: &Row, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let renaming = (self.renames.iter()).find(|renaming| renaming.id == row.id)?;
        let (left, cancelled) = (row.id.clone(), row.id.clone());
        let input = renaming.input.downgrade();
        Some(
            div()
                .id(SharedString::from(format!("{}-rename", row.element_id)))
                .test_support()
                .flex_1()
                .min_w_0()
                // A click in the box must not also open the session.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // The buttons and the list take no focus from the box. One
                // that waits for the user has none to lose, and stays.
                .on_mouse_down_out(cx.listener(move |this, _, window, cx| {
                    let has_keyboard = input
                        .upgrade()
                        .is_some_and(|input| input.focus_handle(cx).is_focused(window));
                    if has_keyboard {
                        this.leave_rename(&left, window, cx);
                        this.finish_rename(&left, cx);
                    }
                }))
                .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.leave_rename(&cancelled, window, cx);
                        this.cancel_rename(&cancelled, cx);
                        cx.stop_propagation();
                    }
                }))
                // As heavy as the title it stands in for.
                .font_medium()
                .child(Input::new(&renaming.input).xsmall())
                .into_any_element(),
        )
    }

    fn hover(&mut self, id: &SessionKey, cx: &mut Context<'_, Self>) {
        // The pointer's own card follows.
        self.key_card = KeyCard::None;
        if self.moving.is_some() {
            return;
        }
        if self.hover.as_ref().is_none_or(|hover| hover.id != *id) {
            self.clicked = None;
            self.hover = Some(Hover {
                id: id.clone(),
                snoozing: false,
            });
            cx.notify();
        }
    }

    /// Clears the hover unless another row already took it.
    fn unhover(&mut self, id: &SessionKey, cx: &mut Context<'_, Self>) {
        if self.hover.as_ref().is_some_and(|hover| hover.id == *id) {
            self.hover = None;
            cx.notify();
        }
    }

    /// The pointer came to draft `id`'s row.
    fn hover_draft(&mut self, id: EntityId, cx: &mut Context<'_, Self>) {
        if self.draft_hover != Some(id) {
            self.draft_hover = Some(id);
            (self.key_card, self.clicked) = (KeyCard::None, None);
            cx.notify();
        }
    }

    /// Clears the hover unless another draft already took it.
    fn unhover_draft(&mut self, id: EntityId, cx: &mut Context<'_, Self>) {
        if self.draft_hover == Some(id) {
            self.draft_hover = None;
            cx.notify();
        }
    }

    fn start_snoozing(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(hover) = &mut self.hover {
            hover.snoozing = true;
            cx.notify();
        }
    }

    /// The pin at the end of a pinned `row`'s title line, which turns into
    /// Unpin in its place while the row is hovered. Not for a finger, which
    /// can leave a row hovered: its tap there opens the session.
    fn pin_mark(row: &Row, state: RowState, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        if !state.hovered || window.last_input_was_touch() {
            let id = SharedString::from(format!("{}-pinned", row.element_id));
            let pin = Icon::new(Lucide::Pin).with_size(TOOL);
            return h_flex()
                .id(id)
                .test_support()
                // As a `TOOL` icon button, whose place it holds.
                .size_6()
                .flex_shrink_0()
                .justify_center()
                .text_color(cx.theme().muted_foreground)
                .child(pin)
                .into_any_element();
        }
        let row_id = row.id.clone();
        Button::new("unpin")
            .ghost()
            .tab_stop(false)
            .with_size(TOOL)
            .icon(Icon::new(Lucide::PinOff))
            .accessibility_label("Unpin")
            .tooltip("Unpin")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_pinned(&row_id, Pin::Unpin, cx);
            }))
            .into_any_element()
    }

    /// The buttons a hovered row shows in place of its status: Snooze and
    /// Settle, or the snooze durations once Snooze is pressed.
    fn render_actions(&self, row: &Row, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let offered = ShelfAction::for_row(row);
        if offered.is_empty() {
            return None;
        }
        let snoozing = self.hover.as_ref().is_some_and(|hover| hover.snoozing);
        let button = |id: &'static str, action: ShelfAction| {
            let row_id = row.id.clone();
            let from = row.shelf;
            Button::new(id)
                .ghost()
                .tab_stop(false)
                .with_size(TOOL)
                .on_click(cx.listener(move |this, _, _, cx| this.shelve(&row_id, from, action, cx)))
        };
        let mut buttons = Vec::new();
        let mut snoozes = offered.iter().filter_map(|action| match action {
            ShelfAction::Snooze(snooze) => Some((*action, *snooze)),
            _ => None,
        });
        if snoozing {
            for (action, snooze) in snoozes {
                buttons.push(
                    button(snooze.id, action)
                        .label(snooze.short)
                        .tooltip(action.label())
                        .into_any_element(),
                );
            }
        } else {
            if snoozes.next().is_some() {
                buttons.push(
                    Button::new("snooze")
                        .ghost()
                        .tab_stop(false)
                        .with_size(TOOL)
                        .icon(Icon::new(Lucide::AlarmClock))
                        .accessibility_label("Snooze")
                        .tooltip("Snooze")
                        .on_click(cx.listener(|this, _, _, cx| this.start_snoozing(cx)))
                        .into_any_element(),
                );
            }
            for action in offered {
                let id = match action {
                    ShelfAction::Settle => "settle",
                    ShelfAction::Restore => "restore",
                    ShelfAction::Snooze(_) => continue,
                };
                buttons.push(
                    button(id, *action)
                        .icon(action.icon())
                        .label(action.label())
                        .into_any_element(),
                );
            }
        }
        Some(
            // As tall as the buttons, so a press anywhere on them stops at
            // this guard; the line around it keeps its own height.
            h_flex()
                .flex_shrink_0()
                .gap(space::PART)
                // The buttons act on the row; they must not also open it.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(buttons)
                .into_any_element(),
        )
    }

    /// The items in `range`. Called by [`v_virtual_list`] with only what is
    /// on screen.
    fn render_items(
        &self,
        range: Range<usize>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let clock = Clock::now();
        let cx: &Context<'_, Self> = cx;
        let age_width = age_width(window);
        let items = self.list.items();
        items[range]
            .iter()
            .map(|&item| match item {
                Item::Draft(ix) => self.render_draft(self.list.draft_at(ix), cx),
                Item::Session(ix) | Item::Lead(ix) => {
                    let row = self.list.row_at(ix);
                    (self.landing(row, cx))
                        .unwrap_or_else(|| self.render_row(row, clock, window, cx))
                }
                Item::Shelved(ix) => {
                    self.render_shelved(self.list.row_at(ix), age_width, clock, cx)
                }
                Item::Header(which) => self.render_part_header(which, cx),
                Item::Section(line) => self.render_section_header(line, cx),
                Item::More(which) => self.render_show_more(which, cx),
                Item::Gap => div().into_any_element(),
            })
            .collect()
    }

    /// The projects listed session `row` works in ([`Self::projects_of`]).
    fn row_projects<'a>(&self, row: &Row, cx: &'a App) -> Vec<&'a Workspace> {
        self.projects_of(row.kind, row.own_project(), &row.added, cx)
    }

    /// The projects a session of `kind` works in, with `own` and `added`
    /// its workspaces' indices; see [`session_projects`].
    fn projects_of<'a>(
        &self,
        kind: Kind,
        own: Option<usize>,
        added: &[usize],
        cx: &'a App,
    ) -> Vec<&'a Workspace> {
        let workspaces = self.workspaces.read(cx);
        let added = added.iter().map(|&ix| workspaces.get(ix));
        let own = own.map(|ix| workspaces.get(ix));
        session_projects(kind, own, added, Some(self.projects.read(cx)))
    }

    /// A draft, laid out as an active session ([`Self::render_row`]): the
    /// first line of its message, with Discard on hover, then its projects
    /// and its machine, with more than one, and Draft where a session's
    /// state is. A click shows it again; its menu discards it.
    fn render_draft(&self, draft: &DraftRow, cx: &Context<'_, Self>) -> AnyElement {
        let theme = cx.theme();
        // The draft's view, whose ID the app gave the row.
        let id = EntityId::from(draft.id);
        let state = RowState {
            active: self.is_draft_active(id),
            hovered: self
                .menu_row(cx)
                .map_or(self.draft_hover == Some(id), |on| {
                    *on == RowId::Draft(draft.id)
                }),
        };
        let discard = state.hovered.then(|| {
            Button::new("discard-draft")
                .ghost()
                .tab_stop(false)
                .with_size(TOOL)
                .icon(Icon::new(Lucide::Trash))
                .accessibility_label("Discard draft")
                .tooltip("Discard draft")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(SidebarEvent::DiscardDraft(id))))
        });
        let row = RowId::Draft(draft.id);
        let view = cx.weak_entity();
        let inner = v_flex()
            .id(SharedString::from(&draft.element_id))
            .test_support()
            .aria_label(self.draft_words(draft, cx))
            .gap(space::PART)
            .py(space::SIBLING)
            .child(
                title_line(&draft.element_id, draft.title().into())
                    .child(div().flex_1())
                    .children(discard),
            )
            .children(self.draft_place(draft, state, cx))
            .map(|this| self.cursor.mark(this, &RowId::Draft(draft.id), cx))
            .size_full()
            .px_2()
            .rounded(theme.radius_lg)
            .cursor_pointer()
            .map(|this| lit(this, state, theme))
            .map(|this| Self::pressable(this, RowId::Draft(draft.id), cx))
            .map(|this| {
                let on = row.clone();
                let discard = move |menu: PopupMenu, _: &mut Window, cx: &mut Context<'_, _>| {
                    let menu = with_card_head(menu, &view, &on, cx).separator();
                    menu.item(
                        PopupMenuItem::new("Discard draft")
                            .icon(Icon::new(Lucide::Trash))
                            .on_click(on_view(&view, move |_, _, cx| {
                                cx.emit(SidebarEvent::DiscardDraft(id));
                            })),
                    )
                };
                self.with_menu(this, row.clone(), discard, cx)
            });
        let height = self.draft_layout(cx).height();
        self.with_card(&draft.element_id, row, height, inner, cx)
    }

    /// The lines under `draft`'s title.
    fn draft_place(
        &self,
        draft: &DraftRow,
        state: RowState,
        cx: &App,
    ) -> impl IntoIterator<Item = Div> {
        let theme = cx.theme();
        let on = &draft.cwd.machine;
        let projects = &self.projects_of(draft.kind, draft.workspace, &draft.added, cx);
        let surface = surface(state, theme);
        let names = inbox::project_names(&draft.element_id, projects, self.naming(), surface);
        let place = inbox::meta_line(theme).child(names);
        let machine = self.place_machine(format!("{}-machine", draft.element_id).into(), on, cx);
        let says = div().flex_shrink_0().child("Draft");
        match self.draft_layout(cx) {
            Lines::Title | Lines::Compact => {
                vec![place.children(machine).child(div().flex_1()).child(says)]
            }
            Lines::Detail => vec![
                place.child(div().flex_1()).child(says),
                inbox::meta_line(theme).children(machine),
            ],
        }
    }

    /// What `draft`'s row says, as its accessible name.
    fn draft_words(&self, draft: &DraftRow, cx: &App) -> SharedString {
        let on = &draft.cwd.machine;
        let projects = self.projects_of(draft.kind, draft.workspace, &draft.added, cx);
        inbox::spoken([
            Some(draft.title().into()),
            Some(project_stack::names(&projects, self.naming())),
            Self::tag_of(self.machines.read(cx), on, cx).map(|tag| tag.spoken()),
            Some("Draft".into()),
        ])
    }

    /// Whether draft `id` is what the main pane shows.
    fn is_draft_active(&self, id: EntityId) -> bool {
        !self.limits_open && self.active_draft == Some(id)
    }

    fn row_state(&self, row: &Row, cx: &App) -> RowState {
        let hovered = self.hover.as_ref().is_some_and(|hover| hover.id == row.id);
        RowState {
            active: self.list.represents_on_screen(row),
            hovered: self.menu_row(cx).map_or(
                hovered,
                |on| matches!(on, RowId::Session(id) if *id == row.id),
            ),
        }
    }

    /// The sessions whose rows the user acts on: renames one, has its menu
    /// open or is at it with the arrow keys. One that moved meanwhile would
    /// cut that off, or take the next key press for another session.
    fn in_use(&self, cx: &App) -> HashSet<SessionKey> {
        let at = self.cursor.at().filter(|_| self.cursor.has_keyboard());
        let rows = self.menu_row(cx).into_iter().chain(at);
        rows.filter_map(|row| match row {
            RowId::Session(id) => Some(id),
            _ => None,
        })
        .chain(self.renames.iter().map(|renaming| &renaming.id))
        .cloned()
        .collect()
    }

    /// The row a menu is open on. It alone is lit meanwhile, as another may
    /// have moved under the pointer.
    fn menu_row(&self, cx: &App) -> Option<&RowId> {
        let open = self.menu.read(cx).is_open();
        self.menu_on.as_ref().filter(|_| open)
    }

    /// `row`, `height` tall, drawn as `inner`, which says `words`: its
    /// accessible name, highlight, opening, menu and card.
    fn row_frame<E>(
        &self,
        row: &Row,
        height: Rems,
        state: RowState,
        words: SharedString,
        inner: E,
        cx: &Context<'_, Self>,
    ) -> AnyElement
    where
        E: StatefulInteractiveElement + ParentElement + Styled + IntoElement + 'static,
    {
        let theme = cx.theme();
        let list = self.cursor.focus_handle().clone();
        let menu = (cx.weak_entity(), MenuRow::new(row), list);
        let inner = inner
            .aria_label(words)
            .aria_selected(state.active)
            .map(|this| {
                let id = RowId::Session(row.id.clone());
                self.cursor.mark(this, &id, cx)
            })
            .size_full()
            .px_2()
            .rounded(theme.radius_lg)
            .cursor_pointer()
            .map(|this| lit(this, state, theme))
            .map(|this| Self::pressable(this, RowId::Session(row.id.clone()), cx));
        // A row only another machine's daemon lists offers nothing: no
        // daemon rho-ui reaches has its session. In a narrow window its menu
        // is its card alone.
        let heard = row.only_heard();
        let inner = inner.when(heard, Styled::cursor_default);
        let inner = if heard && !self.layout.squeeze().is_page() {
            inner.into_any_element()
        } else {
            let id = RowId::Session(row.id.clone());
            let menu = move |popup: PopupMenu, window: &mut Window, cx: &mut Context<'_, _>| {
                let (view, row, list) = &menu;
                let popup = with_card_head(popup, view, &RowId::Session(row.id.clone()), cx);
                if heard {
                    return popup;
                }
                row_menu(popup.separator(), view, row, list, window, cx)
            };
            self.with_menu(inner, id, menu, cx).into_any_element()
        };
        let id = RowId::Session(row.id.clone());
        self.with_card(&row.element_id, id, height, inner, cx)
    }

    /// Has a right click on `element`, which draws `row`, or what does the
    /// same, open the menu `build` makes.
    fn with_menu<E>(
        &self,
        element: E,
        row: RowId,
        build: impl Fn(PopupMenu, &mut Window, &mut Context<'_, PopupMenu>) -> PopupMenu + 'static,
        cx: &Context<'_, Self>,
    ) -> ContextMenu<E>
    where
        E: InteractiveElement + ParentElement + Styled,
    {
        let view = cx.weak_entity();
        element.held_menu(&self.menu, move |menu, window, cx| {
            let _ = view.update(cx, |this, _| this.menu_on = Some(row.clone()));
            build(menu, window, cx)
        })
    }

    /// Closes the menu once the row it was opened on has left the list, or
    /// the list is gone for the rail: after this frame, as the keyboard
    /// moves then.
    fn close_stray_menu(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self
            .menu_row(cx)
            .is_some_and(|on| self.is_collapsed() || !self.has_row(on))
        {
            let menu = self.menu.clone();
            window.defer(cx, move |window, cx| {
                menu.update(cx, |menu, cx| menu.close(window, cx));
            });
        }
    }

    /// The moves a one-line row offers, Settle and Restore, as buttons with
    /// only their icons, which take the place of its status while it is
    /// hovered; `None` when it offers none.
    fn icon_actions(row: &Row, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let offered = ShelfAction::for_row(row);
        let buttons: Vec<Button> = offered
            .iter()
            .filter_map(|&action| {
                let id = match action {
                    ShelfAction::Restore => "restore",
                    ShelfAction::Settle => "settle",
                    ShelfAction::Snooze(_) => return None,
                };
                let row_id = row.id.clone();
                let from = row.shelf;
                Some(
                    Button::new(id)
                        .ghost()
                        .tab_stop(false)
                        .with_size(TOOL)
                        .icon(action.icon())
                        .accessibility_label(action.label())
                        .tooltip(action.label())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.shelve(&row_id, from, action, cx);
                        })),
                )
            })
            .collect();
        (!buttons.is_empty()).then(|| {
            h_flex()
                .gap(space::PART)
                // The buttons act on the row; they must not also open it.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(buttons)
                .into_any_element()
        })
    }

    /// A working, snoozed or settled session on one line: badge, title, and
    /// how long it has worked, when it wakes or how old it is, in a column at
    /// least `age_width` wide, so that most titles end together. Hovering it
    /// swaps that for Restore.
    fn render_shelved(
        &self,
        row: &Row,
        age_width: Pixels,
        clock: Clock,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let projects = &self.row_projects(row, cx);
        let state = self.row_state(row, cx);
        let wakes = clock.wakes(row);
        // How long its turn has run, so that a stuck one shows.
        let since = self.list.turn_since(row, clock.instant);
        let ran = since.map(|since| clock.ran(since).unwrap_or_else(|| "<1m".to_owned()));
        let says = match (&wakes, &ran) {
            (Some(wakes), _) => Some(format!("wakes in {wakes}").into()),
            (None, Some(ran)) => Some(format!("Working {ran}").into()),
            (None, None) => self.state_words(row, clock, cx),
        };
        let words = inbox::spoken([
            Some(row.title().into()),
            Some(project_stack::names(projects, self.naming())),
            says,
        ]);
        let actions = state.hovered.then(|| Self::icon_actions(row, cx)).flatten();
        let right = match (actions, wakes, ran) {
            (Some(actions), ..) => actions,
            (None, Some(wakes), _) => h_flex()
                .gap_1()
                .text_color(theme.blue)
                .child(Icon::new(Lucide::AlarmClock).xsmall())
                .child(wakes)
                .into_any_element(),
            (None, None, Some(ran)) => div()
                .id(SharedString::from(format!("{}-ran", row.element_id)))
                .test_support()
                .aria_label(ran.clone())
                .child(ran)
                .into_any_element(),
            (None, None, None) => self.state_mark(row, clock, cx),
        };
        let line = h_flex()
            .id(SharedString::from(&row.element_id))
            .test_support()
            .gap_2()
            .py(rems(SHELVED_PAD_REMS))
            .text_xs()
            .child(if row.in_channel {
                bot_mark(&row.element_id).into_any_element()
            } else {
                // Shelved badges recede until the row is hovered or open.
                ProjectStack::new(
                    format!("{}-projects", row.element_id),
                    projects,
                    rems(LINE_REMS),
                )
                .on(surface(state, theme))
                // The row's card lists them all.
                .untipped()
                .when(!(state.active || state.hovered), ProjectStack::receded)
                .into_any_element()
            })
            .child(self.rename_box(row, cx).unwrap_or_else(|| {
                let mark = logos::runtime_mark(&row.element_id, row.runtime, Size::XSmall, cx);
                title_line(&row.element_id, row.title().into())
                    .children(mark)
                    .flex_1()
                    .into_any_element()
            }))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .min_w(age_width)
                    .justify_end()
                    .text_color(theme.muted_foreground)
                    .child(right),
            );
        self.row_frame(row, rems(SHELVED_ROW_REMS), state, words, line, cx)
    }

    /// "Snoozed 1 ⌄": the part's name and how many families it holds, a
    /// session and those it started counting once; a click opens or folds
    /// it, unless a search holds it open.
    fn render_part_header(&self, which: Part, cx: &Context<'_, Self>) -> AnyElement {
        let id = match which {
            Part::Working => "toggle-working",
            Part::Snoozed => "toggle-snoozed",
            Part::Settled | Part::Active => "toggle-settled",
        };
        let fold = self.list.shelf_fold(which);
        let count = self.list.count(which);
        let label = which.label();
        let row = RowId::Part(which);
        let header = fold_header(id, label, count, Vec::new(), fold, row.clone(), cx)
            .aria_label(format!("{label} · {count}"));
        header_slot(self.cursor.mark(header, &row, cx))
    }

    /// "Leads · 3 ⌄" or "Sessions · 5 ⌄": how many rows the section has; a
    /// click folds them or opens them, unless a search holds them open,
    /// which leaves out the chevron. Folded, it says how many want the user,
    /// in their rows' colors, as a fold line does:
    /// "Leads · 3 · 2 need you · 1 done ›".
    fn render_section_header(&self, line: SectionLine, cx: &Context<'_, Self>) -> AnyElement {
        let theme = cx.theme();
        let section = line.section;
        let id = match section {
            Section::Leads => "leads-header",
            Section::Sessions => "sessions-header",
        };
        let parts = [
            (line.waiting, theme.warning, "needs you", "need you"),
            (line.failed, theme.danger, "failed", "failed"),
            (line.done, theme.success, "done", "done"),
        ];
        let parts: &[_] = match line.fold {
            Fold::Closed => &parts,
            Fold::Open | Fold::Showing => &[],
        };
        let head = format!("{} · {}", section.label(), line.count);
        let (label, words) = children::tally(head, parts);
        let parts = words.into_iter().skip(1).collect();
        let row = RowId::Section(section);
        let header = fold_header(
            id,
            section.label(),
            line.count,
            parts,
            line.fold,
            row.clone(),
            cx,
        )
        .aria_label(label);
        header_slot(self.cursor.mark(header, &row, cx))
    }

    /// "Show 25 more" under a part that holds back sessions, or as many as
    /// it holds back when fewer.
    fn render_show_more(&self, which: Part, cx: &Context<'_, Self>) -> AnyElement {
        let id = match which {
            Part::Working => "more-working",
            Part::Snoozed => "more-snoozed",
            Part::Settled | Part::Active => "more-settled",
        };
        let more = self.list.held_back(which).min(SHELF_PAGE);
        let label = SharedString::from(format!("Show {more} more"));
        let button = Button::new(id)
            .ghost()
            .with_size(TOOL)
            .tab_stop(false)
            .size_full()
            .text_color(cx.theme().muted_foreground)
            .label(label.clone())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    this.press(RowId::More(which), event.position);
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.click(&RowId::More(which), cx)));
        let row = div()
            .id("more-row")
            .aria_label(label)
            .size_full()
            .child(button);
        div()
            .h(rems(SHELVED_ROW_REMS))
            .px_2()
            .py(rems(GUTTER_REMS))
            .child(self.cursor.mark(row, &RowId::More(which), cx))
            .into_any_element()
    }

    /// The toggle, and New session at the far end; on macOS, the traffic
    /// lights first. The space between moves the window, as a title does.
    fn render_header(window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let row = h_flex()
            .flex_shrink_0()
            .h(top_row_height(window))
            .pr(PANE_INSET)
            .gap(space::SIBLING);
        match window_chrome::traffic_light_room(window, cx) {
            Some(room) => row.child(room),
            None => row.pl(PANE_INSET),
        }
        .child(toggle_button(Layout::Open, window, cx))
        .child(
            div()
                .id("sidebar-title")
                .flex_1()
                .min_w_0()
                .h_full()
                .moves_window(window, cx),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap(space::PART)
                .child(new_lead_button(cx))
                .child(new_session_button(cx)),
        )
    }

    /// Keeps the rows in view where they are as others come and go above
    /// them, which a list scrolled to its top shows instead. One in view may
    /// itself have moved, so it goes by the row that moved least.
    fn hold_view(&mut self, sizes: &[gpui_kit::Size<Pixels>]) {
        let last = std::mem::take(&mut self.in_view);
        // The rows make room for one the user moves, and nothing else does.
        if self.moving.is_some() {
            return;
        }
        let mut offset = self.scroll.offset();
        if offset.y >= Pixels::ZERO {
            return;
        }
        let mut below = Pixels::ZERO;
        let rows: Vec<_> = (self.list.items().iter().zip(sizes))
            .filter_map(|(&item, size)| {
                let top = below;
                below += size.height;
                Some((self.row_id(item)?, top, below))
            })
            .collect();
        let moved = last.iter().filter_map(|(row, was)| {
            let (_, top, _) = rows.iter().find(|(id, ..)| id == row)?;
            Some(*top - *was)
        });
        if let Some(moved) = moved.min_by_key(Pixels::abs) {
            offset.y -= moved;
            self.scroll.set_offset(offset);
        }
        let view = -offset.y..self.bounds.size.height - offset.y;
        self.in_view = rows
            .into_iter()
            .filter(|(_, top, bottom)| *bottom > view.start && *top < view.end)
            .map(|(row, top, _)| (row, top))
            .collect();
    }

    fn render_list(&mut self, window: &Window, cx: &mut Context<'_, Self>) -> AnyElement {
        if self.list.is_empty() {
            let message = if !self.list.query().is_empty() || !self.list.filter().is_empty() {
                "No matching sessions"
            } else {
                match self.machines.read(cx).listings() {
                    Listings::Connecting => "Connecting…",
                    Listings::Loading => "Loading sessions…",
                    Listings::In => "No sessions yet",
                    Listings::Missing => "",
                }
            };
            let message = div()
                .id("sessions-empty")
                .test_support()
                .aria_label(message)
                .child(message);
            return Empty::new()
                .header(EmptyHeader::new().description(EmptyDescription::new().child(message)))
                .into_any_element();
        }
        self.keep_moving(window, cx);
        let heights = self.heights(window, cx).into_iter();
        let sizes: Vec<_> = heights.map(|height| size(Pixels::ZERO, height)).collect();
        self.hold_view(&sizes);
        let row_height = self.reveal_rename(&sizes, window, cx);
        let view = cx.entity().downgrade();
        // Kit's list doesn't report where it is, so a canvas behind it
        // measures it and redraws the sidebar when its height changes.
        let measure = canvas(
            move |bounds, _, cx| {
                let changed = view.update(cx, |this, _| {
                    let last = std::mem::replace(&mut this.bounds, bounds);
                    last.size.height != bounds.size.height
                });
                // A notify while the window is drawn schedules no frame.
                if changed.unwrap_or_default() {
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            Self::listen_for_lifts(cx),
        )
        .absolute()
        .size_full();
        let lifted = self.render_lifted(window, cx);
        Self::movable(div(), cx)
            .id("session-list")
            .test_support()
            .aria_label("Sessions")
            .relative()
            .flex_1()
            .min_h(row_height)
            .child(measure)
            .child(
                v_virtual_list(
                    cx.entity(),
                    "sessions",
                    Rc::new(sizes),
                    |this, range, window, cx| this.render_items(range, window, cx),
                )
                .track_scroll(&self.scroll)
                .size_full(),
            )
            .children(lifted)
            .map(|list| self.cursor.list(list, Self::row_key, window, cx))
            .on_action(cx.listener(|this, by: &MoveRow, window, cx| {
                this.move_row(*by, window, cx);
            }))
            .into_any_element()
    }

    /// Rho to install on each machine that hasn't it. Without a session on
    /// screen, the main pane offers this machine's install itself. Updates
    /// are the Updates entry's.
    fn render_offers(&self, cx: &App) -> Vec<AnyElement> {
        let machines = self.machines.read(cx);
        let installs = self.installs.read(cx);
        machines
            .iter()
            .filter_map(|machine| {
                let offer = installs.offer(&machine.id, cx)?;
                if !self.limits_open
                    && machine.id.is_local()
                    && self.list.on_screen().is_none()
                    && offer.installs()
                {
                    return None;
                }
                let label = machines.tag(&machine.id).map(|tag| tag.label);
                let offer = render_install(
                    &self.installs,
                    &machine.id,
                    label.as_deref(),
                    &offer,
                    Size::XSmall,
                    cx,
                )?;
                Some(
                    div()
                        .px(PANE_INSET)
                        .text_xs()
                        .child(offer)
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// What isn't right with how `machine`'s connection is doing, `status`,
    /// with the buttons that would fix it; nothing for a daemon that works.
    /// `label` names the machine, and `on` is " on {label}" where machines
    /// need telling apart, else empty. `restart_runs` is the rho installed
    /// there when it isn't the version the daemon runs, which only then a
    /// restart would change.
    fn render_status(
        &self,
        machine: &MachineId,
        (label, on): (&str, &str),
        status: &MachineStatus,
        restart_runs: Option<&str>,
        cx: &App,
    ) -> Option<AnyElement> {
        let muted = cx.theme().muted_foreground;
        let reconnect = || self.reconnect_button(machine);
        let restart = || {
            let action = DaemonAction::Restart(machine.clone());
            self.daemon_button(
                machine,
                "restart-daemon",
                "Restart…",
                Lucide::RotateCw,
                action,
            )
        };
        let id = |kind: &str| SharedString::from(format!("{kind}-{machine}"));
        let shown = match status {
            // The Updates entry says what isn't right with the rest, and
            // its dialog what to do.
            MachineStatus::Ready {
                fit: Fit::Fits | Fit::Older,
                ..
            }
            | MachineStatus::OlderDaemon { .. }
            | MachineStatus::OlderRho
            | MachineStatus::NewerDaemon
            | MachineStatus::NotBack(_) => return None,
            MachineStatus::Connecting => {
                connecting_line(machine, format!("Connecting to {label}…"), None, muted)
            }
            MachineStatus::Ready {
                version,
                fit: Fit::Unordered,
                ..
            } => {
                let restart_runs = restart_runs.filter(|installed| fit::is_enough(installed));
                let why = skew_note(version, restart_runs);
                // Closing it turns the warning off for every machine, until
                // Settings → About turns it back on.
                let close = Button::new(id("skew-close")).on_click(|_, _, cx| {
                    settings::update(cx, |settings| settings.warn_other_builds = false);
                });
                footer_notice(
                    Notice::new(id("skew"), Tone::Warning, why)
                        .title(format!("Rho{on} is another build"))
                        .close(close)
                        .ways(restart_runs.map(|_| restart())),
                )
            }
            // Only an update of rho-ui helps, so it can't be closed.
            MachineStatus::Ready {
                fit: Fit::NewerMajor,
                ..
            } => {
                let text = "Requests may fail. Update Rho UI.";
                footer_notice(
                    Notice::new(id("newer"), Tone::Warning, text)
                        .title(format!("Rho{on} is newer than Rho UI")),
                )
            }
            // Only a new link or a reload helps, not another try.
            MachineStatus::Failed(crate::machines::Failure { why, .. })
                if server::refused_page(why) =>
            {
                footer_notice(Notice::new(id("unreachable"), Tone::Error, why.clone()))
            }
            MachineStatus::Offline(_) | MachineStatus::Failed(_) => {
                let why = self.machines.read(cx).unreached(machine, cx)?.why;
                let text = format!("Can't reach Rho on {label}.");
                let place = id("unreachable");
                let details = crate::design::details(&place, why.into(), Size::XSmall);
                footer_notice(
                    Notice::new(place, Tone::Error, text)
                        .ways([reconnect()])
                        .ways([details]),
                )
            }
            MachineStatus::Refused(_) => {
                let Unreached { title, why } = self.machines.read(cx).unreached(machine, cx)?;
                let notice = Notice::new(id("unreachable"), Tone::Error, why).title(title);
                footer_notice(notice.ways([reconnect()]))
            }
            MachineStatus::Stopped => h_flex()
                .px(PANE_INSET)
                .gap(space::SIBLING)
                .justify_between()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(format!("Rho{on} is stopped")),
                )
                .child(
                    self.daemon_button(
                        machine,
                        "start-daemon",
                        "Start",
                        Lucide::Play,
                        DaemonAction::Connect(machine.clone()),
                    )
                    .flex_shrink_0(),
                )
                .into_any_element(),
        };
        Some(shown)
    }

    /// The button asking for `action` on `machine`'s daemon, with element
    /// ID `{id}-{machine}`, `label` and `icon`.
    fn daemon_button(
        &self,
        machine: &MachineId,
        id: &str,
        label: &'static str,
        icon: Lucide,
        action: DaemonAction,
    ) -> Button {
        let entity = self.machines.clone();
        Button::new(SharedString::from(format!("{id}-{machine}")))
            .outline()
            .xsmall()
            .icon(icon)
            .label(label)
            .on_click(move |_, _, cx| machines::ask(&entity, action.clone(), cx))
    }

    /// Reconnect, which connects to `machine` again.
    fn reconnect_button(&self, machine: &MachineId) -> Button {
        let action = DaemonAction::Connect(machine.clone());
        self.daemon_button(machine, "retry", "Reconnect", Lucide::RotateCw, action)
    }

    /// "mac is asleep since 01:12", with Reconnect: in place of the error of a
    /// machine rho-ui can't reach that a machine linked with it says went
    /// to sleep at `at` ([`Presence::Asleep`]). Not an error: the machine
    /// is where it should be, and wakes.
    fn render_asleep(
        &self,
        machine: &MachineId,
        label: &str,
        at: SystemTime,
        muted: Hsla,
    ) -> AnyElement {
        let text = format!("{label} is asleep since {}", time::day_of(at));
        let id = format!("machine-asleep-{machine}");
        let reconnect = self.reconnect_button(machine);
        quiet_line(id, Lucide::Moon, text, Some(reconnect), muted)
    }

    /// How `machine`'s connection is doing, `status`, in the footer, when
    /// something isn't right: that it is asleep, as a machine linked with
    /// it says, where rho-ui can't reach it; else its link's outage; else
    /// [`Self::render_status`]'s line. `named` is as there.
    fn render_connection(
        &self,
        machine: &MachineId,
        named: (&str, &str),
        status: &MachineStatus,
        muted: Hsla,
        cx: &App,
    ) -> Option<AnyElement> {
        let machines = self.machines.read(cx);
        let installs = self.installs.read(cx);
        let offers_install = installs
            .offer(machine, cx)
            .is_some_and(|offer| offer.installs());
        // Without rho there is nothing to reach: its offer says so.
        let unwarned = !cx.global::<Settings>().warn_other_builds
            && matches!(
                status,
                MachineStatus::Ready {
                    fit: Fit::Unordered,
                    ..
                }
            );
        let outage = machines.said_outage(machine);
        // Where rho-ui couldn't get through: its link is down, or it
        // couldn't connect. Not a refusal, which is the user's to fix
        // however the machine is.
        let cant_reach = outage.is_some()
            || matches!(status, MachineStatus::Offline(_) | MachineStatus::Failed(_));
        match (elsewhere::presence(machines, machine, cx), outage) {
            (Presence::Asleep(at), _) if cant_reach => {
                Some(self.render_asleep(machine, named.0, at, muted))
            }
            (_, Some(outage)) => {
                let line = outage.line(named.0, cx.background_executor().now());
                // An icon leaves the line room for how long it has been.
                let entity = self.machines.clone();
                let action = DaemonAction::Connect(machine.clone());
                let reconnect = Button::new(SharedString::from(format!("retry-{machine}")))
                    .ghost()
                    .xsmall()
                    .icon(Lucide::RotateCw)
                    .accessibility_label("Reconnect")
                    .tooltip("Reconnect")
                    .on_click(move |_, _, cx| machines::ask(&entity, action.clone(), cx));
                Some(connecting_line(machine, line, Some(reconnect), muted))
            }
            _ if !offers_install && !unwarned => {
                let restart_runs = match status {
                    MachineStatus::Ready { version, .. } => installs.restart_runs(machine, version),
                    _ => None,
                };
                self.render_status(machine, named, status, restart_runs, cx)
            }
            _ => None,
        }
    }

    fn limits_button(&self, cx: &Context<'_, Self>) -> Button {
        use gpui_kit::component::Selectable as _;

        Button::new("open-limits")
            .ghost()
            .with_size(CHROME)
            .icon(Lucide::Gauge)
            .accessibility_label("Limits")
            .tooltip("Limits")
            .selected(self.limits_open)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::OpenLimits)))
    }

    /// What isn't right with each machine, then why any remote machine's
    /// repositories couldn't be read, then what each rho needs, then the
    /// clones that run, then Settings and Limits.
    fn render_footer(&self, window: &Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let machines = self.machines.read(cx);
        let offers = self.render_offers(cx);
        let mut troubles: Vec<AnyElement> = Vec::new();
        for (machine, status, refused) in machines.troubles() {
            let label = machines.label(machine);
            let on = machines
                .tag(machine)
                .map_or_default(|_| format!(" on {label}"));
            for (listing, error) in refused {
                troubles.push(footer_error(
                    format!("{}-error-{machine}", listing.name()),
                    format!("{}{on}", listing.failed()),
                    error.clone(),
                ));
            }
            let named = (label.as_ref(), on.as_str());
            troubles.extend(self.render_connection(machine, named, status, muted, cx));
        }
        let workspaces = self.workspaces.read(cx);
        for machine in machines.iter() {
            // While its link is down, its line above says why.
            if machines.outage(&machine.id).is_some() {
                continue;
            }
            let Some(why) = workspaces.repos_error(&machine.id) else {
                continue;
            };
            let on = machines
                .tag(&machine.id)
                .map_or_default(|tag| format!(" on {}", tag.label));
            troubles.push(footer_error(
                format!("repos-error-{}", machine.id),
                format!("Couldn't read repositories{on}"),
                why.clone(),
            ));
        }
        let entry = self.updates.read(cx).entry(cx).map(|entry| {
            let entry = updates::render_entry(&self.updates, &self.machines, &entry, window, cx);
            div().px(PANE_INSET).child(entry)
        });
        v_flex()
            .flex_shrink_0()
            .py_2()
            .gap(space::PART)
            .children(troubles)
            .children(offers)
            .children(entry)
            .children(self.render_clones(window, cx))
            .child(
                // The toggle's inset, so Settings stays put in the rail.
                h_flex()
                    .px(PANE_INSET)
                    .gap(space::SIBLING)
                    .child(settings_button(cx))
                    .child(commands_button())
                    .child(self.limits_button(cx)),
            )
    }
}

/// The footer's error `id`: `title`, and `why`.
fn footer_error(id: String, title: String, why: SharedString) -> AnyElement {
    let id = SharedString::from(id);
    footer_notice(Notice::new(id, Tone::Error, why).title(title))
}

/// `notice` in the footer, as wide as its rows.
fn footer_notice(notice: Notice) -> AnyElement {
    div().px(PANE_INSET).child(notice).into_any_element()
}

/// What the footer says of a daemon of another build than rho-ui's with no
/// order between them ([`Fit::Unordered`]), which runs rho `version`.
/// `restart_runs` is the rho installed there, if a restart would run
/// another version that is new enough.
fn skew_note(version: &str, restart_runs: Option<&str>) -> String {
    match restart_runs {
        Some(installed) => {
            format!("Requests may fail. Running Rho {version}; Rho {installed} is installed.")
        }
        None => "Rho or Rho UI is a development build, so requests may fail.".to_owned(),
    }
}

/// The footer's muted line for `machine` while it connects, saying `text`,
/// with `button` at its end, if any.
fn connecting_line(
    machine: &MachineId,
    text: String,
    button: Option<Button>,
    muted: Hsla,
) -> AnyElement {
    let id = format!("machine-connecting-{machine}");
    quiet_line(id, Lucide::CircleDashed, text, button, muted)
}

/// A footer line that isn't an error: `icon`, then `text`, muted, as
/// element `id`, with `button` at its end, if any.
fn quiet_line(
    id: String,
    icon: Lucide,
    text: String,
    button: Option<Button>,
    muted: Hsla,
) -> AnyElement {
    h_flex()
        .px(PANE_INSET)
        .gap(space::SIBLING)
        .justify_between()
        .child(
            h_flex()
                .id(SharedString::from(id))
                .test_support()
                .aria_label(text.clone())
                .min_w_0()
                .gap(space::PART)
                .text_xs()
                .text_color(muted)
                .child(Icon::new(icon).xsmall().flex_shrink_0())
                .child(div().min_w_0().truncate().child(text)),
        )
        .children(button.map(Styled::flex_shrink_0))
        .into_any_element()
}

impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.close_stray_menu(window, cx);
        let theme = cx.theme();
        let frame = v_flex()
            .id("sidebar")
            .test_support()
            .child(self.menu.clone())
            .relative()
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .border_r_1()
            .border_color(theme.sidebar_border);
        // Shutting, the open sidebar stays drawn while the app's column
        // narrows over it, its contents fading as the rail fades in over
        // them; opening, the other way. The frame's color stays whole, as
        // GPUI fades each layer apart: the faded parts show it, not
        // what is behind.
        let (openness, heading) = self.layout.openness();
        let shown = openness.shown(heading.toward, window);
        if !shown.is_drawn() {
            return frame.child(self.render_rail(window, cx));
        }
        let rail = self.widths(cx).1;
        // Drawn even while faded out, so a search focused as it opens
        // takes keys from its first frame.
        let contents = self
            .render_open(window, cx)
            .when_some(shown.fade(), Styled::opacity);
        // Over the page, which has a button of its own, it has no rail.
        let page = self.layout.squeeze().is_page();
        let stand_in = (shown.stand_in() > 0. && !page).then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .w(rail)
                .opacity(shown.stand_in())
                .child(self.render_rail(window, cx))
        });
        frame
            .child(contents)
            .children(stand_in)
            // [`crate::app::RhoApp`] follows the drag, as it lays out the
            // row the sidebar sits in. Over the page, its width is the
            // window's to say.
            .children((!page).then(|| {
                resize_handle::<ResizeSidebar, ResizeSidebar>("sidebar-edge", Axis::Horizontal)
                    .inside(HandleEdge::Trailing)
                    .on_drag(ResizeSidebar, |drag, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| *drag)
                    })
                    .on_double_click(cx.listener(|this, _, _, cx| {
                        this.layout.reset_width();
                        cx.emit(SidebarEvent::Resized);
                    }))
            }))
    }
}

/// The filter field shared by the sidebar and Agents. Its fill marks it at
/// rest; Kit's focus ring still draws over the transparent border.
pub(crate) fn search_field(state: &Entity<InputState>, cx: &App) -> Input {
    Input::new(state)
        .with_size(FIELD)
        .prefix(Icon::new(IconName::Search).text_color(cx.theme().muted_foreground))
        .border_color(cx.theme().transparent)
        .cleanable(true)
}

impl SidebarView {
    /// The open sidebar's contents: its header, search, filters, list and
    /// footer.
    fn render_open(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Div {
        self.follow_keyboard(window, cx);
        let search = search_field(&self.search, cx);
        // Tab goes in the order things are drawn. The search is drawn after
        // what is beside and under it, so that Tab goes from it to the list.
        // The header's inset, so the filter lines up under New session.
        let search_row = h_flex()
            .flex_row_reverse()
            .flex_shrink_0()
            .px(PANE_INSET)
            .pb_2()
            .gap(space::SIBLING)
            .child(filter::button(self, window, cx))
            .child(row_keys::listen(
                div().flex_1().min_w_0().child(search),
                Self::row_key,
                cx,
            ));
        let search_sessions = (!self.list.query().is_empty()).then(|| {
            div()
                .flex_shrink_0()
                .px(PANE_INSET)
                .pb_2()
                .child(search_sessions_button(self.list.query(), cx))
        });
        let searches = v_flex()
            .flex_col_reverse()
            .flex_shrink_0()
            .children(search_sessions)
            .children(filter::chips(self, cx))
            .child(search_row);
        Self::follow_presses(v_flex(), cx)
            .size_full()
            .child(Self::render_header(window, cx))
            .child(searches)
            .child(self.render_list(window, cx))
            .child(self.render_footer(window, cx))
    }
}

fn new_session_button(cx: &Context<'_, SidebarView>) -> Button {
    Button::new("new-session")
        .ghost()
        .with_size(CHROME)
        .icon(Lucide::SquarePen)
        .accessibility_label("New session")
        .tooltip_with_action("New session", &crate::NewSession, Some("RhoApp"))
        .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::NewSession)))
}

/// Hands the filter's `query` on to Search conversations, as the sidebar's
/// Filter sessions matches only titles and names.
fn search_sessions_button(query: &str, cx: &Context<'_, SidebarView>) -> Button {
    let query = SharedString::from(query.to_owned());
    Button::new("search-sessions")
        .ghost()
        .with_size(TOOL)
        .w_full()
        .icon(IconName::Search)
        .label("Search conversations")
        .tooltip_with_action(
            "Search conversations",
            &crate::SearchSessions,
            Some("RhoApp"),
        )
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(SidebarEvent::SearchSessions {
                query: query.clone(),
            });
        }))
}

/// A header that folds the part of the list under it: `label`, `count`,
/// any `parts` of that count, and a chevron that says which way `fold` has
/// it; a click does what `row`, the header's own ID, does. A search holding
/// it open ([`Fold::Showing`]) leaves out the chevron and the click, and
/// tells a screen reader nothing folds. Kit's `Accordion` owns its items,
/// which here are separate rows of the virtual list, so the header is laid
/// out by hand.
fn fold_header(
    id: &'static str,
    label: impl IntoElement,
    count: usize,
    parts: Vec<AnyElement>,
    fold: Fold,
    row: RowId,
    cx: &Context<'_, SidebarView>,
) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement {
    let theme = cx.theme();
    let hover = theme.sidebar_accent.opacity(0.5);
    let muted = theme.muted_foreground;
    let chevron = match fold {
        Fold::Open => Some(IconName::ChevronDown),
        Fold::Closed => Some(IconName::ChevronRight),
        Fold::Showing => None,
    };
    h_flex()
        .id(id)
        .test_support()
        .size_full()
        .px_2()
        .gap_1()
        .rounded(theme.radius)
        .text_sm()
        .text_color(muted)
        .child(
            // One line high, so in a narrow sidebar the last parts wrap out
            // of sight whole, and the chevron stays.
            h_flex()
                .flex_wrap()
                .min_w_0()
                .h(rems(TITLE_REMS))
                .line_height(rems(TITLE_REMS))
                .overflow_hidden()
                .gap_x_1()
                .child(label)
                .child(format!("· {count}"))
                .children(parts),
        )
        .when_some(chevron, |this, chevron| {
            this.aria_expanded(fold == Fold::Open)
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(Icon::new(chevron).xsmall().flex_shrink_0())
                .map(|this| SidebarView::pressable(this, row, cx))
        })
}

/// `header` in its slot of the list.
fn header_slot(header: impl IntoElement) -> AnyElement {
    div()
        .h(rems(HEADER_REMS))
        .px_2()
        .py(rems(GUTTER_REMS))
        .child(header)
        .into_any_element()
}

fn new_lead_button(cx: &Context<'_, SidebarView>) -> Button {
    Button::new("new-lead")
        .ghost()
        .with_size(CHROME)
        .icon(LEAD_ICON)
        .accessibility_label("New lead")
        .tooltip("New lead")
        .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::NewLead)))
}

fn commands_button() -> Button {
    Button::new("show-commands")
        .ghost()
        .with_size(CHROME)
        .icon(Lucide::Keyboard)
        .accessibility_label("Command palette")
        .tooltip_with_action("Command palette", &crate::ShowCommands, Some("RhoApp"))
        .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::ShowCommands), cx))
}

fn settings_button(cx: &Context<'_, SidebarView>) -> Button {
    Button::new("open-settings")
        .ghost()
        .with_size(CHROME)
        .icon(IconName::Settings)
        .accessibility_label("Settings")
        .tooltip_with_action("Settings", &crate::OpenSettings, Some("RhoApp"))
        .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::OpenSettings)))
}

/// The time, read once per frame for every row's age and timer.
#[derive(Clone, Copy)]
struct Clock {
    /// Unix seconds, for ages.
    now: i64,
    /// For Working and Waiting timers.
    instant: TurnInstant,
}

impl Clock {
    fn now() -> Self {
        Self {
            now: time::now_unix(),
            instant: TurnInstant::now(),
        }
    }

    /// How long until snoozed `row` wakes.
    fn wakes(self, row: &Row) -> Option<String> {
        let wakes = shelf::wakes(row.mark).filter(|_| row.shelf == Shelf::Snoozed)?;
        Some(time::relative_age(wakes - self.now))
    }

    /// How long ago `since` was, in whole minutes; `None` under one.
    fn ran(self, since: TurnInstant) -> Option<String> {
        time::elapsed(self.instant.saturating_duration_since(since).as_secs())
    }
}

/// The color under a row's content as `state` lights it: what a project
/// stack rings its badges with.
fn surface(state: RowState, theme: &Theme) -> Hsla {
    row_bg(state, theme).map_or(theme.sidebar, |bg| theme.sidebar.blend(bg))
}

/// The projects a session works in, as the filter and the search find
/// it: of its kind, its own workspace and those it added, given by index
/// into `workspaces`.
fn named<'a>(
    workspaces: &'a Workspaces,
    projects: &'a Projects,
) -> impl Fn(Kind, Option<usize>, &[usize]) -> Named<'a> + Copy {
    move |kind, own, added| {
        let added = added.iter().map(|&ix| workspaces.get(ix));
        let own = own.map(|ix| workspaces.get(ix));
        session_workspaces(kind, own, added, Some(projects))
            .into_iter()
            .map(|workspace| (workspace.name.as_ref(), workspace.root_path()))
            .collect()
    }
}

/// A workspace's badge, a line of the sidebar's text tall.
fn badge(mark: Mark) -> Badge {
    Badge::new(mark, rems(LINE_REMS))
}

/// The widest age [`time::relative_age`] gives below a year, in the rows'
/// font at `text_xs`: a shelved row's age column, so every title ends at
/// one place. Wider content, such as a snooze's alarm, widens its own row.
/// Measured, not a constant: the font is the user's choice.
fn age_width(window: &Window) -> Pixels {
    let style = window.text_style();
    let size = rems(0.75).to_pixels(window.rem_size());
    ["now", "00m", "00w"]
        .into_iter()
        .map(|age| {
            let run = style.to_run(age.len());
            window
                .text_system()
                .shape_line(SharedString::new_static(age), size, &[run], None)
                .width
                // Rounded up, so the widest age fits.
                .ceil()
        })
        .max()
        .unwrap_or_default()
}

/// How a row is lit: open in the pane, under the pointer, or both.
#[derive(Clone, Copy)]
struct RowState {
    active: bool,
    hovered: bool,
}

/// Lights a row as `state` says, by its background alone: brighter text
/// would read as bolder.
fn lit<E: Styled>(row: E, state: RowState, theme: &Theme) -> E {
    match row_bg(state, theme) {
        Some(bg) => row.bg(bg),
        None => row,
    }
}

/// The background `state` lights a row with, over the sidebar's; `None`
/// for a row at rest.
fn row_bg(state: RowState, theme: &Theme) -> Option<Hsla> {
    let accent = theme.sidebar_accent;
    match (state.active, state.hovered) {
        (true, _) => Some(accent),
        (false, true) => Some(accent.opacity(0.5)),
        (false, false) => None,
    }
}

/// The list before any machine connects, filtered and folded as `state` says.
fn first_list(state: &SidebarState, cx: &App) -> SessionList {
    let mut list = SessionList::default();
    list.set_filter(state.filter.filter().clone());
    // Each machine's daemon as it last named itself, so a session
    // another machine's sessions started folds under its starter
    // before that machine connects this run.
    for (machine, daemon) in KnownDaemons::all(cx) {
        list.set_daemon(&machine, Some(&daemon));
    }
    for section in Section::ALL {
        if state.folds.is_folded(section) {
            list.toggle_section(section);
        }
    }
    list
}

impl SidebarView {
    /// What leads `row`, for element `id` in a line of text, `side` square:
    /// its projects' badges, or its bot. `None` in no project.
    pub(crate) fn inline_mark(
        &self,
        id: String,
        row: &Row,
        side: Rems,
        cx: &App,
    ) -> Option<AnyElement> {
        if let Some(of) = row.bot {
            let of = crate::bot_face::Portrait::new(of, row.bot_look.as_ref());
            return Some(face(of, side).into_any_element());
        }
        if row.in_channel {
            let bot = Icon::new(Lucide::Bot).size(side).flex_shrink_0();
            return Some(bot.into_any_element());
        }
        let projects = self.row_projects(row, cx);
        let stack = ProjectStack::new(id, &projects, side).untipped().still();
        (!projects.is_empty()).then(|| stack.into_any_element())
    }
}

/// Marks row `element_id` as of a session that a bot answers in on Discord,
/// in place of its projects.
fn bot_mark(element_id: &str) -> impl IntoElement {
    h_flex()
        .id(SharedString::from(format!("{element_id}-bot")))
        .test_support()
        .aria_label("Discord bot")
        // As a project's badge.
        .size(rems(LINE_REMS))
        .flex_shrink_0()
        .justify_center()
        .child(Icon::new(Lucide::Bot).xsmall())
}

/// The title of the row `element_id`, cut with an ellipsis where the row has
/// no room for it.
fn title_line(element_id: &str, title: SharedString) -> gpui_kit::Div {
    h_flex()
        .h(rems(TITLE_REMS))
        .min_w_0()
        .gap(space::SIBLING)
        .child(
            div()
                .id(SharedString::from(format!("{element_id}-title")))
                .test_support()
                .aria_label(title.clone())
                .h(rems(TITLE_REMS))
                .min_w_0()
                .truncate()
                .text_sm()
                .font_medium()
                .child(title),
        )
}

/// What a child is doing, as element `id`'s `-status`: [`status_icon`]
/// and its word, as its card says it.
pub(crate) fn status_mark(id: &str, status: Status, theme: &Theme) -> AnyElement {
    let id = SharedString::from(format!("{id}-status"));
    let (icon, color) = status_icon(status, theme);
    says_mark(Some(icon), color, status.word().into())
        .id(id)
        .test_support()
        .aria_label(status.word())
        .text_xs()
        .into_any_element()
}

/// `words` in `color` after `icon`. A status's icons are static, as an
/// animated one would redraw the whole sidebar every frame: Working gets a
/// symmetric dashed circle, not a spinner frozen mid-turn.
fn says_mark(icon: Option<Lucide>, color: Hsla, words: SharedString) -> gpui_kit::Div {
    h_flex()
        .flex_shrink_0()
        .gap_1()
        .text_color(color)
        .children(icon.map(|icon| Icon::new(icon).xsmall()))
        .child(words)
}

/// The icon a session's row shows `status` with, and its color; a step
/// that links the session shows it the same way.
pub(crate) fn status_icon(status: Status, theme: &Theme) -> (Lucide, Hsla) {
    match status {
        Status::Working(_) => (Lucide::CircleDashed, theme.muted_foreground),
        Status::NeedsYou(_) => (Lucide::CircleAlert, theme.warning),
        Status::Asking => (Lucide::MessageCircleQuestionMark, theme.blue),
        Status::Background | Status::Queued(_) => (Lucide::Hourglass, theme.muted_foreground),
        Status::Watching => (Lucide::Eye, theme.muted_foreground),
        Status::Done => (Lucide::CircleCheck, theme.success),
        Status::CantRestore => (Lucide::TriangleAlert, theme.warning),
        Status::Ended(RunEnd::Done) => (Lucide::Check, theme.muted_foreground),
        Status::Failed | Status::Ended(RunEnd::Failed) => (Lucide::CircleX, theme.danger),
        Status::Ended(RunEnd::Stopped) => (Lucide::CircleSlash, theme.muted_foreground),
    }
}

/// Pinning a session, or unpinning it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pin {
    Pin,
    Unpin,
}

/// This machine's time, in Unix seconds: what a snooze counts from, and
/// what a mark made here is shown with until its daemon stamps its own.
fn now() -> u64 {
    u64::try_from(time::now_unix()).unwrap_or(0)
}

/// `menu`, on `row` of `view`, with what goes first in it
/// ([`SidebarView::card_head`]).
fn with_card_head(
    menu: PopupMenu,
    view: &WeakEntity<SidebarView>,
    row: &RowId,
    cx: &App,
) -> PopupMenu {
    match view.upgrade() {
        Some(view) => view.read(cx).card_head(menu, row, cx),
        None => menu,
    }
}

/// The right-click menu: Rename, Pin unless the session moves with the one
/// that started it, the moves the hover buttons offer, Copy, and Delete,
/// which a busy session can't do, nor one whose family is busy.
fn row_menu(
    menu: PopupMenu,
    view: &WeakEntity<SidebarView>,
    row: &MenuRow,
    list: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<'_, PopupMenu>,
) -> PopupMenu {
    if row.is_bot || row.is_channels {
        return bot_menu(menu, view, row, cx);
    }
    let id = row.id.clone();
    // The menu takes the keyboard once it is built. It goes back to the
    // list from a rename's box in it, which goes away.
    let back = window
        .focused(cx)
        .filter(|focused| !list.contains(focused, window))
        .unwrap_or_else(|| list.clone());
    let delete = delete_item(view, row, back.clone());
    let mut menu = menu.item(
        PopupMenuItem::new("Rename…")
            .icon(Icon::new(Lucide::Pencil))
            .on_click(on_view(view, move |this, window, cx| {
                this.start_rename(&id, back.clone(), window, cx);
            })),
    );
    if let Some(pin) = row.pin {
        let (pin_icon, pin_label) = match pin {
            Pin::Unpin => (Lucide::PinOff, "Unpin"),
            Pin::Pin => (Lucide::Pin, "Pin"),
        };
        let id = row.id.clone();
        menu = menu.item(
            PopupMenuItem::new(pin_label)
                .icon(Icon::new(pin_icon))
                .on_click(on_view(view, move |this, _, cx| {
                    this.set_pinned(&id, pin, cx);
                })),
        );
    }
    menu = agents_item(menu, view, row, cx);
    menu = move_menu(menu, view, row, window, cx);
    if let Some(group) = view.upgrade().and_then(|view| {
        let list = &view.read(cx).list;
        let parent = list.shelf_row(list.row(&row.id)?.parent_id()?)?;
        (parent.holder().is_some()
            && parent.shelf == row.shelf
            && !ShelfAction::for_row(parent).is_empty())
        .then(|| MenuRow::new(parent))
    }) {
        let target = view.clone();
        menu = menu.submenu_with_icon(
            Some(Icon::new(Lucide::Plug)),
            format!("All via {}", group.title),
            window,
            cx,
            move |menu, window, cx| move_menu(menu, &target, &group, window, cx),
        );
    }
    copy_menu(menu, row, window, cx).separator().item(delete)
}

/// The menu of a bot's row, which never moves and is deleted in Settings, as
/// are its channels: the session one has now takes that one's name.
fn bot_menu(menu: PopupMenu, view: &WeakEntity<SidebarView>, row: &MenuRow, cx: &App) -> PopupMenu {
    let machine = BotKey {
        machine: row.id.machine.clone(),
        id: row.bot_id.clone(),
    };
    let edit = view.upgrade().filter(|_| row.is_bot).map(|sidebar| {
        let bots = sidebar.read(cx).bots.read(cx);
        let revision = bots.revision(&machine);
        PopupMenuItem::new(bots.edit_label(&machine))
            .icon(Icon::new(Lucide::Pencil))
            .on_click(on_view(view, move |_, _, cx| {
                if revision.upgrade().is_some() {
                    cx.emit(SidebarEvent::EditBot(machine.clone()));
                }
            }))
    });
    let menu = edit.into_iter().fold(menu, PopupMenu::item).item(
        PopupMenuItem::new("Bot settings")
            .icon(Icon::new(Lucide::Settings))
            .on_click(on_view(view, |_, _, cx| cx.emit(SidebarEvent::BotSettings))),
    );
    agents_item(menu, view, row, cx)
}

/// Open Agents, for a session that has any.
fn agents_item(
    menu: PopupMenu,
    view: &WeakEntity<SidebarView>,
    row: &MenuRow,
    cx: &App,
) -> PopupMenu {
    if view.upgrade().is_some_and(|view| {
        let list = &view.read(cx).list;
        list.agent_counts(&row.id).is_some()
            || list.row(&row.id).is_some_and(|row| row.kind == Kind::Lead)
    }) {
        let id = row.id.clone();
        return menu.item(
            PopupMenuItem::new("Open Agents")
                .icon(Icon::new(Lucide::Network))
                .on_click(on_view(view, move |_, _, cx| {
                    cx.emit(SidebarEvent::Agents(id.clone()));
                })),
        );
    }
    menu
}

/// Only the moves, shared with a holder's menu.
fn move_menu(
    menu: PopupMenu,
    view: &WeakEntity<SidebarView>,
    row: &MenuRow,
    window: &mut Window,
    cx: &mut Context<'_, PopupMenu>,
) -> PopupMenu {
    let from = row.shelf;
    let mut menu = snooze_menu(menu, view, row, window, cx);
    for &action in row.offered {
        if !matches!(action, ShelfAction::Snooze(_)) {
            let id = row.id.clone();
            menu = menu.item(
                PopupMenuItem::new(action.label())
                    .icon(action.icon())
                    .on_click(on_view(view, move |this, _, cx| {
                        this.shelve(&id, from, action, cx);
                    })),
            );
        }
    }
    menu
}

/// A menu item's click handler that runs `f` on the sidebar.
fn on_view(
    view: &WeakEntity<SidebarView>,
    f: impl Fn(&mut SidebarView, &mut Window, &mut Context<'_, SidebarView>) + 'static,
) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
    let view = view.clone();
    move |_, window, cx| {
        let _ = view.update(cx, |this, cx| f(this, window, cx));
    }
}

/// The Snooze submenu, when the row offers snoozes.
fn snooze_menu(
    menu: PopupMenu,
    view: &WeakEntity<SidebarView>,
    row: &MenuRow,
    window: &mut Window,
    cx: &mut Context<'_, PopupMenu>,
) -> PopupMenu {
    let snoozes: Vec<(ShelfAction, &'static Snooze)> = row
        .offered
        .iter()
        .filter_map(|&action| match action {
            ShelfAction::Snooze(snooze) => Some((action, snooze)),
            ShelfAction::Settle | ShelfAction::Restore => None,
        })
        .collect();
    if snoozes.is_empty() {
        return menu;
    }
    let (view, id) = (view.clone(), row.id.clone());
    let from = row.shelf;
    menu.submenu_with_icon(
        Some(Icon::new(Lucide::AlarmClock)),
        "Snooze",
        window,
        cx,
        move |menu, _, _| {
            snoozes.iter().fold(menu, |menu, &(action, snooze)| {
                let id = id.clone();
                menu.item(PopupMenuItem::new(snooze.long).on_click(on_view(
                    &view,
                    move |this, _, cx| {
                        this.shelve(&id, from, action, cx);
                    },
                )))
            })
        },
    )
}

/// The Copy submenu: the session's ID, the command that resumes it, and
/// its folder's path.
fn copy_menu(
    menu: PopupMenu,
    row: &MenuRow,
    window: &mut Window,
    cx: &mut Context<'_, PopupMenu>,
) -> PopupMenu {
    let copies = [
        ("Session ID", row.id.id.to_string()),
        ("Resume command", format!("rho -R {}", row.id.id)),
        ("Folder path", row.cwd.display().to_string()),
    ];
    menu.submenu_with_icon(
        Some(Icon::new(Lucide::Copy)),
        "Copy",
        window,
        cx,
        move |menu, _, _| {
            copies.iter().fold(menu, |menu, (label, text)| {
                let text = text.clone();
                menu.item(PopupMenuItem::new(*label).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                }))
            })
        },
    )
}

/// Delete…, which asks first, and is greyed out while the session is busy,
/// or for a starter, while any of its family is. The question gives the
/// keyboard to `back` once answered.
fn delete_item(view: &WeakEntity<SidebarView>, row: &MenuRow, back: FocusHandle) -> PopupMenuItem {
    let (view, id, title) = (view.clone(), row.id.clone(), row.title.clone());
    let place = Place::new(id.machine.clone(), row.cwd.clone());
    PopupMenuItem::new("Delete…")
        .icon(Icon::new(Lucide::Trash))
        .disabled(row.busy)
        .on_click(move |_, window, cx| {
            let (view, id) = (view.clone(), id.clone());
            // A dialog gives it back to what has it now: the menu, which is
            // closing.
            window.focus(&back, cx);
            let unsaved = view.upgrade().map_or(0, |view| {
                let files = view.read(cx).unsaved_files.read(cx);
                files.listed_in(&place).len()
            });
            let consequence = if unsaved == 0 {
                "This can't be undone.".to_owned()
            } else {
                let files = counted(unsaved, "file");
                format!(
                    "This can't be undone. Unsaved edits in {files} stay, and show in any session \
                     in this folder."
                )
            };
            Confirmation {
                icon: Lucide::Trash,
                stakes: Stakes::Loss,
                title: format!("Delete “{title}”?").into(),
                consequence: consequence.into(),
                confirm: "Delete".into(),
            }
            .ask(window, cx, move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.emit(SidebarEvent::Delete { id }));
            });
        })
}

/// What a row's menu needs, captured when the row is drawn.
struct MenuRow {
    shelf: Shelf,
    id: SessionKey,
    title: SharedString,
    cwd: PathBuf,
    offered: &'static [ShelfAction],
    /// What the menu offers: a session a session started has no pin of its
    /// own, as it moves with that one, and one its daemon has saved nothing
    /// of can't be pinned, as the daemon keeps no mark for it.
    pin: Option<Pin>,
    /// Busy sessions can't be deleted, nor a starter while any of its
    /// family is busy: as with moves, it waits for them.
    busy: bool,
    is_bot: bool,
    bot_id: Option<rho_ui_core::BotId>,
    is_channels: bool,
}

impl MenuRow {
    fn new(row: &Row) -> Self {
        Self {
            id: row.id.clone(),
            title: row.title().into(),
            cwd: row.cwd.clone(),
            shelf: row.shelf,
            offered: ShelfAction::for_row(row),
            pin: match (row.family, &row.pinned) {
                (Family::Started { .. } | Family::Hidden, _) => None,
                (Family::Top(_), Some(_)) => Some(Pin::Unpin),
                (Family::Top(_), None) => row.can_pin().then_some(Pin::Pin),
            },
            busy: row.busy(),
            is_bot: row.bot.is_some(),
            bot_id: row.bot_id.clone(),
            is_channels: row.is_channels(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, path::Path};

    use super::*;
    use crate::session_list::Activity;

    /// A busy session offers no moves, a session another started included,
    /// nor a starter at rest while a session it started works, as its
    /// family stays active until then, nor an idle session under it when
    /// the family rests settled, which settling would leave where it is;
    /// nor does a session the daemon has saved nothing of, or a pin, as the
    /// daemon would refuse its mark. Shelves offer a way back.
    #[test]
    fn busy_and_unsaved_sessions_offer_no_moves_and_shelves_offer_a_way_back() {
        let session = |id: &str, parent: Option<&str>| SavedSession {
            id: SessionKey::local(id),
            cwd: PathBuf::from("/w"),
            title: None,
            updated: 1,
            place: None,
            mark: None,
            workspace: 0,
            added: Vec::new(),
            parent: parent.map(SessionKey::local),
            parent_address: None,
            started_by: None,
            kind: Kind::Session,
            runtime: None,
            agent: None,
        };
        let mut list = SessionList::default();
        let sessions = vec![
            session("busy", None),
            session("w1", Some("lead")),
            session("w2", Some("lead")),
            SavedSession {
                mark: Some(SessionMark::Done { at: 1 }),
                ..session("lead", None)
            },
            session("idle", None),
        ];
        list.set_saved(&MachineId::local(), sessions);
        let working = Activity::Working(Some(TurnInstant::now()));
        // "fresh" is a session of this run that has had no prompt.
        for (id, activity) in [
            ("busy", working),
            ("w1", working),
            ("fresh", Activity::Idle),
        ] {
            let live = LiveSession {
                id: SessionKey::local(id),
                cwd: PathBuf::from("/w"),
                title: None,
                placeholder: "",
                activity,
                typing: false,
                kind: Some(Kind::Session),
                added_dirs: None,
                runtime: None,
            };
            list.set_live(live, 0, None, 1);
        }
        list.rebuild(
            1,
            TurnInstant::now(),
            &HashSet::new(),
            |_, _, _: &[usize]| vec![("w", Path::new("/w"))],
        );
        for id in ["busy", "w1", "w2", "lead", "fresh"] {
            let row = list.row(&SessionKey::local(id)).expect("listed");
            assert_eq!(ShelfAction::for_row(row), [], "{id}");
        }
        let menu = |id: &str| MenuRow::new(list.row(&SessionKey::local(id)).expect("listed"));
        assert_eq!(menu("fresh").pin, None);
        assert_eq!(
            (menu("idle").offered, menu("idle").pin),
            (&ShelfAction::ON_ACTIVE[..], Some(Pin::Pin)),
            "a saved session at rest offers them all"
        );
        assert_eq!(ShelfAction::offered(Shelf::Settled), [ShelfAction::Restore]);
        assert!(ShelfAction::offered(Shelf::Snoozed).contains(&ShelfAction::Restore));
    }
}
