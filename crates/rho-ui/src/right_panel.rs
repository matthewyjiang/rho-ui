//! The panel at the right of the window: a home for surfaces, the tools
//! that sit beside a session, such as its background work. Ctrl+Alt+B or
//! the toggle at the right of the title bar shows and hides it. Drag its
//! left edge to resize it, and double-click the edge for its default width.
//! The state database remembers both ([`PanelLayout`]).
//!
//! Each surface opens as a tab in the panel's header; hovering a tab swaps
//! its icon for × to close it, and dragging one onto another moves it
//! there. Terminal opens as many tabs as asked, each named for the program
//! it runs. Side chat opens one for each fork of the session the app makes
//! and follows (see [`crate::session_view`]); closing its tab deletes the
//! fork. Closing a tab asks first when that would cut something short
//! ([`RightPanel::ask_to_close`]). Pull request opens one, named for the
//! number of the PR it shows, and switches between the session's PRs in
//! place; the others open one.
//! Agents lists the session's children, the subagents it runs and the
//! sessions it started, and a lead's pull requests below them. Brief is a
//! lead's alone ([`rho_ui_core::Kind`]): its `BRIEF.md`, and Memory a bot's:
//! its `MEMORY.md`. Context shows how full the session's
//! context window is and what fills it, and opens from the context ring in
//! its composer ([`RightPanel::show_context`]). Browser shows the
//! session's browser as its agent drives it, and opens by itself the first
//! time the browser runs ([`RightPanel::offer_browser`]). Hooks shows the hooks
//! the session runs and reloads them. History shows the session's
//! conversation tree, and moves along it. With none open, the panel lists the
//! work surfaces under the owner's defaults. The + menu offers closed tabs;
//! the title bar's ⋯ menu opens the rest but Context ([`Surface::in_menu`]).
//! Each session has its own tabs ([`TabSet`]). A lead starts with Agents
//! and Brief, a bot with Memory and Agents. Other sessions get Agents with
//! their first child ([`TabSet::agents_offered`]). The
//! tab that shows comes back in the next run ([`last_tab`]).
//!
//! Ghostty's shortcuts for tabs and splits ([`TerminalShortcut`]) act on
//! the terminal with the keyboard, or else the one under the pointer.
//!
//! The user's own panels ([`crate::panels`]) come after the surfaces, and open
//! one tab each, which goes with the panel's folder.
//!
//! To add a surface: add a [`Surface`] variant with its name and icon, and
//! draw it in [`RightPanel::render_surface`]. A surface that keeps state,
//! such as [`diff::DiffSurface`], is a view of its own, made when its tab
//! opens ([`Tab`]) for the session the tab belongs to.

mod agents;
mod browser;
mod changed_files;
mod context;
mod diff;
mod files;
mod follow;
mod history;
mod hooks;
mod last_tab;
mod links;
mod note;
mod panel;
mod pull_request;
mod quoted_lines;
mod report_read;
mod tab_mark;
mod tabs;
mod terminal;

use std::{cmp::Ordering, collections::HashMap, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia},
    h_flex,
    list::ListItem,
    menu::{PopupMenu, PopupMenuItem},
    resizable::{resize_handle, HandleEdge},
    separator::Separator,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, ElementExt as _, Icon, IconName,
    InteractiveElementExt as _, Placement, Selectable as _, Sizable as _, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Axis, BorrowAppContext as _, Context, Entity,
    EntityId, FocusHandle, Global, InteractiveElement as _, IntoElement, ParentElement as _, Rems,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity,
    Window,
};
use rho_ui_core::{BrowserState, Capability, Daemon, Kind, SessionId};

use self::agents::AgentsSurface;
#[cfg(test)]
pub(crate) use self::browser::BrowserSurface;
#[cfg(not(test))]
use self::browser::BrowserSurface;
pub(crate) use self::browser::KEY_CONTEXT as BROWSER_KEY_CONTEXT;
use self::context::ContextSurface;
use self::diff::DiffSurface;
pub(crate) use self::files::keys::init as bind_files_keys;
use self::files::FilesSurface;
use self::history::HistorySurface;
#[cfg(test)]
pub(crate) use self::hooks::HooksRead;
use self::hooks::{HooksSurface, Why};
use self::last_tab::LastTab;
use self::links::TabLinks;
use self::note::{Note, NoteSurface};
use self::panel::panel_icon;
pub(crate) use self::pull_request::bind_pull_request_keys;
use self::pull_request::PullRequestSurface;
#[cfg(test)]
pub(crate) use self::pull_request::SeenChanges;
use self::tabs::{Tab, TabKey, TabSet};
#[cfg(not(target_family = "wasm"))]
pub(crate) use self::terminal::add_symbols_font;
use self::terminal::{Closed, Closing, OpenLink, TerminalTab};
pub(crate) use self::terminal::{Direction, PaneCommand};
#[cfg(test)]
pub(crate) use self::terminal::{TerminalView, SYMBOLS_FONT};
use crate::{
    bot::Seat,
    composer::{self, Quotes as _},
    confirm::{Confirmation, Stakes},
    design::{space, Touch as _, CHROME, PANE_INSET, TOOL},
    failure,
    machines::{Place, SessionKey},
    menus::DropdownMenu as _,
    motion::{Heading, Openness, Pace, Shown, Toward},
    panels::{Panel, Panels},
    path_links::Located,
    pull_requests::{PrLink, PullRequests},
    rho_settings::RhoSettings,
    row_keys::RowKey,
    session_view::{under_live, SessionEvent, SessionView},
    sidebar::SidebarView,
    status_mark::{Mark, StatusMark},
    store::{Key, StateDb},
    title_bar::top_row_height,
    unsaved_files::{Saved, UnsavedFiles},
    window_chrome::{self, MovesWindow as _},
    window_fit::{Choice, Push, Room, Side, Squeeze},
    workspaces::Workspaces,
};

/// The panel's default width, in rems so it follows the UI scale: at the
/// default scale, 384px, which leaves a 1200px window's transcript 528px
/// beside the open sidebar.
const DEFAULT_WIDTH_REMS: f32 = 24.;

/// The narrowest the panel goes: 256px at the default scale, room for a
/// tab, + and the toggle in its header.
const MIN_WIDTH_REMS: f32 = 16.;

/// The narrowest the panel leaves the main pane: 480px at the default
/// scale. In the UI tests' screenshots the composer's footer lays out its
/// buttons in about 400px, and the composer sits 40px in from the pane's
/// edges.
pub(crate) const MIN_PANE_REMS: f32 = 30.;

/// A tab's size in the header, and its +. Tabs carry labels, so they stay a
/// size under the header's controls, to fit more of them.
const TAB: Size = Size::Small;

/// The widest the tooltip of a greyed-out surface gets before it wraps: 320
/// px at the default scale, inside a phone's screen.
const REFUSED_TIP_REMS: f32 = 20.;

/// What the panel can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Surface {
    /// The session's background work, running and ended.
    Background,
    /// The uncommitted changes where the session works.
    Diff,
    /// The files where the session works, and one opened to read.
    Files,
    /// The pull request of the branch the session works on.
    PullRequest,
    /// A shell in the session's folder.
    Terminal,
    /// The browser rho's daemon runs for the session's browser tools.
    Browser,
    /// A side conversation: a fork of the session.
    SideChat,
    /// The session's agents: the subagents it runs and the sessions it
    /// started, and a lead's PRs.
    Agents,
    /// A lead's `BRIEF.md`, which it keeps current and rereads after compaction.
    Brief,
    /// The `MEMORY.md` the machine's bot keeps for all its chats.
    Memory,
    /// How full the session's context window is, and what fills it.
    Context,
    /// The hooks the session runs, and their latest runs.
    Hooks,
    /// The session's conversation tree: each prompt, the branches left
    /// behind, and the moves along it.
    History,
    /// One of the user's own panels, each a tab of its own: its title and icon
    /// are the panel's ([`Tab::label`]).
    Custom,
}

impl Surface {
    /// Every surface of Rho UI's, in the order the panel and the ⋯ menu list
    /// them: the owner's defaults, then the work surfaces, then the rest.
    const ALL: [Surface; 13] = [
        Surface::Memory,
        Surface::Agents,
        Surface::Brief,
        Surface::Files,
        Surface::Browser,
        Surface::Diff,
        Surface::PullRequest,
        Surface::Terminal,
        Surface::SideChat,
        Surface::Background,
        Surface::Context,
        Surface::History,
        Surface::Hooks,
    ];

    /// Where a session of `owner`'s offers the surface: `None` where
    /// neither the panel nor the ⋯ menu does, as Brief for any session but
    /// a lead, and Context, which the composer's context ring opens. A bot's
    /// session has few surfaces, and lists that one too.
    fn home(self, owner: Owner) -> Option<Home> {
        match (self, owner) {
            (Surface::Agents | Surface::Brief, Owner::Session(Kind::Lead))
            | (Surface::Memory | Surface::Agents, Owner::Bot { .. }) => Some(Home::Own),
            (Surface::Context, Owner::Bot { .. }) => Some(Home::Work),
            (Surface::Diff | Surface::PullRequest, Owner::Bot { versioned: false })
            | (Surface::SideChat | Surface::History | Surface::Hooks, Owner::Bot { .. })
            | (Surface::Brief | Surface::Memory | Surface::Context | Surface::Custom, _) => None,
            (
                Surface::Files
                | Surface::Browser
                | Surface::Diff
                | Surface::PullRequest
                | Surface::Terminal
                | Surface::SideChat,
                _,
            ) => Some(Home::Work),
            (Surface::Agents | Surface::Background | Surface::History | Surface::Hooks, _) => {
                Some(Home::Menu)
            }
        }
    }

    /// The surfaces the title bar's ⋯ menu may open for a session of
    /// `owner`'s ([`Home::Menu`]), as far as the session has them.
    pub(crate) fn in_menu(owner: Owner) -> impl Iterator<Item = Surface> {
        Self::ALL
            .into_iter()
            .filter(move |surface| surface.home(owner) == Some(Home::Menu))
    }

    /// The surface's part of its elements' IDs.
    fn id(self) -> &'static str {
        match self {
            Surface::Background => "background",
            Surface::Diff => "diff",
            Surface::Files => "files",
            Surface::PullRequest => "pull-request",
            Surface::Terminal => "terminal",
            Surface::Browser => "browser",
            Surface::SideChat => "side-chat",
            Surface::Agents => "agents",
            Surface::Brief => "brief",
            Surface::Memory => "memory",
            Surface::Context => "context",
            Surface::Hooks => "hooks",
            Surface::History => "history",
            Surface::Custom => "custom",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Surface::Background => "Background work",
            Surface::Diff => "Changes",
            Surface::Files => "Files",
            Surface::PullRequest => "Pull requests",
            Surface::Terminal => "Terminal",
            Surface::Browser => "Browser",
            Surface::SideChat => "Side chat",
            Surface::Agents => "Agents",
            Surface::Brief => "Brief",
            Surface::Memory => "Memory",
            Surface::Context => "Context",
            Surface::Hooks => "Hooks",
            Surface::History => "History",
            Surface::Custom => "Panel",
        }
    }

    pub(crate) fn icon(self) -> Lucide {
        match self {
            Surface::Background => Lucide::ListChecks,
            Surface::Diff => Lucide::FileDiff,
            Surface::Files => Lucide::Folder,
            Surface::PullRequest => Lucide::GitPullRequest,
            Surface::Terminal => Lucide::SquareTerminal,
            Surface::Browser => Lucide::Globe,
            Surface::SideChat => Lucide::MessagesSquare,
            Surface::Agents => Lucide::Bot,
            Surface::Brief => Lucide::NotebookText,
            Surface::Memory => Lucide::Brain,
            Surface::Context => Lucide::Gauge,
            Surface::Hooks => Lucide::Webhook,
            Surface::History => Lucide::ListTree,
            Surface::Custom => Lucide::LayoutDashboard,
        }
    }

    /// Whether the surface opens a tab each time it is asked: each terminal
    /// runs shells of its own, where another tab of the others would show
    /// the same thing twice.
    fn opens_many(self) -> bool {
        matches!(self, Surface::Terminal)
    }

    /// What the session's runtime must do for the surface to show anything:
    /// one whose runtime can't is left out of + and the surface list
    /// ([`TabSet::openable`]) and refused if asked for directly
    /// ([`TabSet::refused`]).
    pub(crate) fn needs(self) -> Option<Capability> {
        match self {
            Surface::SideChat => Some(Capability::SideChat),
            Surface::History => Some(Capability::Rewind),
            Surface::Context => Some(Capability::ContextReports),
            Surface::Hooks => Some(Capability::Hooks),
            Surface::Background
            | Surface::Diff
            | Surface::Files
            | Surface::PullRequest
            | Surface::Terminal
            | Surface::Agents
            | Surface::Browser
            | Surface::Brief
            | Surface::Memory
            | Surface::Custom => None,
        }
    }
}

/// Whose session it is, for what it offers ([`Surface::home`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    /// The person's own, of this kind.
    Session(Kind),
    /// The machine's bot's: whether its folder is of a repository.
    Bot { versioned: bool },
}

/// The family Agents lists. A bot runs as an ordinary agent, but owns
/// channels and has the same controls as a lead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Session,
    Lead,
    Bot,
}

impl Family {
    fn controls(self) -> bool {
        matches!(self, Self::Lead | Self::Bot)
    }
}

/// Where a session offers a surface ([`Surface::home`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Home {
    /// The owner's defaults, listed above the work surfaces.
    Own,
    /// Listed in the panel, and offered by + while it has no tab.
    Work,
    /// Opened from the title bar's ⋯ menu.
    Menu,
}

/// A shortcut for terminal tabs and splits, after Ghostty's, and the action
/// its keys are bound to (`TERMINAL_KEYS` in `main.rs`). It acts on the terminal with the
/// keyboard, or else the one under the pointer; with neither, the key goes
/// on as if unbound.
#[derive(Clone, Copy, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = rho_ui, no_json)]
pub(crate) enum TerminalShortcut {
    /// A terminal tab, next to the others.
    NewTab,
    /// The next terminal tab, round to the first.
    NextTab,
    /// The previous terminal tab, round to the last.
    PreviousTab,
    /// What a pane of the terminal does ([`PaneCommand`]).
    Pane(PaneCommand),
}

/// Opens a surface in the right panel, as its row in the empty panel does:
/// the command palette's action.
#[derive(Clone, Copy, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = rho_ui, no_json)]
pub(crate) struct OpenSurface(pub(crate) Surface);

/// Opens the user's panel of this folder name, as [`OpenSurface`] does.
#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = rho_ui, no_json)]
pub(crate) struct OpenPanel(pub(crate) SharedString);

/// What a session asks the panel to show ([`RightPanel::show_request`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PanelRequest {
    /// A link to a pull request.
    PullRequest(PrLink),
    /// A tab of the session's browser, as a browser call's Show asks.
    BrowserTab(String),
    /// A page, in a new tab of the session's browser, from a link.
    Page(String),
    /// A file of the session's folder or added directories, from a link.
    File(Located),
    /// A surface: from the title bar's ⋯ menu; Background for the
    /// output of the process a row opened; Context from the context ring
    /// in the composer, which reads it again if it was open.
    Surface(Surface),
}

/// Whether a surface is on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Visibility {
    Shown,
    Hidden,
}

impl From<bool> for Visibility {
    fn from(on_screen: bool) -> Self {
        if on_screen {
            Self::Shown
        } else {
            Self::Hidden
        }
    }
}

/// Whether the panel shows, and how wide, remembered across runs under
/// [`Key::RightPanel`] and [`Key::RightPanelWidth`]. A global, as the title
/// bar of every pane offers the toggle while it is hidden. A window too
/// narrow for it hides it for as long as it stays so, unsaved
/// ([`crate::window_fit`]).
#[derive(Debug)]
pub(crate) struct PanelLayout {
    /// As the user left it.
    shown: bool,
    /// In rems, as the user last left it; [`Self::width`] fits it to the
    /// window.
    width: f32,
    squeeze: Squeeze,
    /// How far open it is drawn, as it shows or hides.
    openness: Openness,
    db: StateDb,
}

impl Global for PanelLayout {}

impl PanelLayout {
    /// Loads the saved layout: hidden unless it was shown, at the default
    /// width unless it was resized.
    pub(crate) fn load(db: &StateDb) -> Self {
        let width = db
            .get(Key::RightPanelWidth)
            .and_then(|width| width.parse::<f32>().ok())
            .filter(|width| width.is_finite())
            .unwrap_or(DEFAULT_WIDTH_REMS);
        Self {
            shown: db.get(Key::RightPanel).as_deref() == Some("shown"),
            width,
            squeeze: Squeeze::default(),
            openness: Openness::default(),
            db: db.clone(),
        }
    }

    /// As the user left it.
    fn left(&self) -> Toward {
        if self.shown {
            Toward::Open
        } else {
            Toward::Shut
        }
    }

    /// Whether the panel shows.
    pub(crate) fn get(cx: &App) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|this| this.squeeze.shows(this.left()))
    }

    /// Whether the panel lies open over the page, in a narrow window.
    pub(crate) fn is_over(cx: &App) -> bool {
        cx.global::<Self>().squeeze.is_over()
    }

    /// See [`Squeeze::set_room`].
    pub(crate) fn set_room(room: Room, cx: &mut App) {
        Self::squeeze(cx, |squeeze| squeeze.set_room(room));
    }

    /// How far open the panel is drawn, as it shows or hides, and where it
    /// is headed.
    pub(crate) fn openness(cx: &App) -> (Openness, Heading) {
        let (openness, pace) = cx
            .try_global::<Self>()
            .map_or_default(|this| (this.openness.clone(), this.squeeze.pace()));
        let toward = if Self::get(cx) {
            Toward::Open
        } else {
            Toward::Shut
        };
        (openness, Heading { toward, pace })
    }

    /// How far open the panel is drawn this frame ([`Openness::shown`]).
    pub(crate) fn shown(window: &Window, cx: &App) -> Shown {
        let (openness, heading) = Self::openness(cx);
        openness.shown(heading.toward, window)
    }

    /// The panel as [`crate::window_fit`] sees it: at its narrowest, as the
    /// window shrinks it before it hides it.
    pub(crate) fn side(cx: &App) -> Side {
        let this = cx.global::<Self>();
        Side {
            open: least(cx),
            collapsed: 0.,
            choice: if this.shown {
                this.squeeze.choice()
            } else {
                Choice::Closed
            },
        }
    }

    /// Hides the panel for the window, or lets it show again, at `pace`.
    pub(crate) fn push(push: Push, pace: Pace, cx: &mut App) {
        Self::squeeze(cx, |squeeze| squeeze.set(push, pace));
    }

    /// The window narrowed: it may hide the panel the user showed.
    pub(crate) fn release(cx: &mut App) {
        Self::squeeze(cx, Squeeze::release);
    }

    /// Changes the panel's [`Squeeze`] with `change`, which says whether it
    /// did; the global, and so its observers, hear of it only then, as this
    /// runs on every frame.
    fn squeeze(cx: &mut App, change: impl FnOnce(&mut Squeeze) -> bool) {
        let mut squeeze = cx.global::<Self>().squeeze;
        if change(&mut squeeze) {
            cx.update_global(|this: &mut Self, _| this.squeeze = squeeze);
        }
    }

    /// The panel's width in a row `row` wide that also holds a sidebar
    /// `sidebar` wide, both in rems: as the user left it, but leaving the
    /// main pane [`MIN_PANE_REMS`], and never under [`least`].
    pub(crate) fn width(row: f32, sidebar: f32, cx: &App) -> Rems {
        let width = cx
            .try_global::<Self>()
            .map_or(DEFAULT_WIDTH_REMS, |this| this.width);
        rems(fit(width, row - sidebar - MIN_PANE_REMS, cx))
    }

    /// Shows the panel if it is hidden, and saves that.
    pub(crate) fn show(cx: &mut App) {
        if !Self::get(cx) {
            Self::toggle(cx);
        }
    }

    /// Shows the panel, held against a narrow window, or hides it, and saves
    /// which. Over the page, it saves nothing.
    pub(crate) fn toggle(cx: &mut App) {
        let shown = !Self::get(cx);
        let toward = if shown { Toward::Open } else { Toward::Shut };
        cx.update_global(|this: &mut Self, _| {
            if this.squeeze.turn_over(toward) {
                return;
            }
            this.shown = shown;
            if shown {
                this.squeeze.opened();
            } else {
                this.squeeze.closed();
            }
            let value = if this.shown { "shown" } else { "hidden" };
            this.db.set(Key::RightPanel, value);
        });
    }

    /// Makes the panel `width` rems wide, fitted to a row `row` wide beside
    /// a sidebar `sidebar` wide, as a drag of its edge goes. Saved by
    /// [`Self::save_width`] when the drag ends.
    pub(crate) fn resize(width: f32, row: f32, sidebar: f32, cx: &mut App) {
        let width = fit(width, row - sidebar - MIN_PANE_REMS, cx);
        cx.update_global(|this: &mut Self, _| this.width = width);
    }

    /// Saves the width a drag left.
    pub(crate) fn save_width(cx: &App) {
        let this = cx.global::<Self>();
        this.db.set(Key::RightPanelWidth, &this.width.to_string());
    }

    /// Puts the panel back to its default width, and saves it.
    fn reset_width(cx: &mut App) {
        cx.update_global(|this: &mut Self, _| this.width = DEFAULT_WIDTH_REMS);
        Self::save_width(cx);
    }
}

/// `width`, held to the `room` there is, but at least [`least`]: a window
/// too narrow for both hides the panel ([`crate::window_fit`]), unless the
/// user holds it open, and then squeezes the pane.
fn fit(width: f32, room: f32, cx: &App) -> f32 {
    width.min(room).max(least(cx))
}

/// The narrowest the panel goes, in rems: [`MIN_WIDTH_REMS`], and on
/// Windows the room the window buttons take of its header besides.
fn least(cx: &App) -> f32 {
    MIN_WIDTH_REMS + window_chrome::caption_room_rems(cx)
}

/// What a drag of the panel's edge carries. The drag draws nothing: the
/// panel itself follows the pointer.
#[derive(Clone, Copy)]
pub(crate) struct ResizeRightPanel;

impl Render for ResizeRightPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        gpui_kit::Empty
    }
}

/// Why [`RightPanel::reload`] reads a session's surfaces again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reload {
    /// The session came back on screen.
    Shown,
    /// Its turn ended.
    TurnEnded,
    /// Its view caught up after missing some of it, maybe a turn's end.
    CaughtUp,
}

/// Which way [`RightPanel::cycle_terminals`] goes.
#[derive(Clone, Copy)]
enum Step {
    Next,
    Previous,
}

/// What a drag of a tab carries: the tab, what it says, and where it sat
/// when the drag began. It draws the tab under the pointer.
#[derive(Clone)]
struct DragTab {
    key: TabKey,
    label: SharedString,
    icon: Icon,
    index: usize,
}

impl DragTab {
    fn of(tab: &Tab, index: usize, cx: &App) -> Self {
        Self {
            key: tab.key(),
            label: tab.label(cx),
            icon: tab.icon(cx),
            index,
        }
    }
}

impl Render for DragTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .gap_1()
            .px_2()
            .py_1()
            .text_sm()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .opacity(0.85)
            .child(self.icon.clone().small())
            .child(self.label.clone())
    }
}

/// Keeps `button`'s tooltip beside it in a page, whose custom panels are drawn
/// over what the canvas has under the header.
fn tip_in_header(button: Button) -> Button {
    if cfg!(target_family = "wasm") {
        button.tooltip_placement(Placement::Left)
    } else {
        button
    }
}

/// Shows the panel, or hides it. Where it sits, at the window's right edge
/// in the title bar or in the panel's header, it stays put, so a second
/// click undoes the first. It sends `ToggleRightPanel` from what has the
/// keyboard, so `RhoApp` can take the keyboard out of the panel first; with
/// nothing focused, which only an open dialog leaves, it toggles itself.
pub(crate) fn toggle_button(window: &Window, cx: &App) -> Button {
    let (icon, label) = if PanelLayout::get(cx) {
        (IconName::PanelRightClose, "Hide panel")
    } else {
        (IconName::PanelRightOpen, "Show panel")
    };
    Button::new("toggle-right-panel")
        .ghost()
        .map(tip_in_header)
        .with_size(CHROME)
        .touch_area(window)
        .icon(icon)
        .accessibility_label(label)
        .tooltip_with_action(label, &crate::ToggleRightPanel, Some("RhoApp"))
        .on_click(|_, window, cx| {
            if window.focused(cx).is_some() {
                window.dispatch_action(Box::new(crate::ToggleRightPanel), cx);
            } else {
                PanelLayout::toggle(cx);
            }
        })
}

/// A new Browser tab of the session `view` shows.
fn browser_tab(view: &WeakEntity<SessionView>, cx: &mut Context<'_, RightPanel>) -> Tab {
    Tab::Browser(cx.new(|cx| BrowserSurface::new(view, cx)))
}

/// The panel's tabs and what it shows. [`crate::app::RhoApp`] lays it out
/// while [`PanelLayout`], and tells it which session is on screen. Each
/// session has tabs of its own ([`TabSet`]), which show while it does.
pub(crate) struct RightPanel {
    /// Where surfaces read the session's machine.
    workspaces: Entity<Workspaces>,
    unsaved: Entity<UnsavedFiles>,
    /// Each session's tabs, from the first time it is on screen. They live
    /// on while others show, a terminal's shells too.
    sets: HashMap<SessionKey, TabSet>,
    /// The session on screen, if any, with the subscription that redraws
    /// the panel as it changes.
    session: Option<(SessionKey, Subscription)>,
    /// The message box whose offer shows at the panel's foot, and what redraws
    /// the panel as that changes.
    offers: Option<(EntityId, Subscription)>,
    /// The tab under the pointer, which shows × in place of its icon.
    hovered: Option<TabKey>,
    /// What the Pull request and Agents surfaces read PRs through.
    prs: Entity<PullRequests>,
    /// What the Agents surface reads a session's children through, and
    /// opens them with.
    sidebar: Entity<SidebarView>,
    /// Whether each machine trusts projects' hooks, for the Hooks surface.
    rho_settings: Entity<RhoSettings>,
    last_tab: LastTab,
    /// The panel's, around every surface: whether it holds the keyboard
    /// says whether something in the panel does.
    focus: FocusHandle,
    /// Tells the Pull request surface when the panel shows or hides.
    _layout: Subscription,
    /// Redraws the Agents tab's count, and opens a session's Agents as it
    /// starts its first agent.
    _children: Subscription,
}

impl RightPanel {
    pub(crate) fn new(
        workspaces: Entity<Workspaces>,
        unsaved: Entity<UnsavedFiles>,
        prs: Entity<PullRequests>,
        sidebar: Entity<SidebarView>,
        rho_settings: Entity<RhoSettings>,
        own: StateDb,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let layout = cx.observe_global::<PanelLayout>(|this, cx| this.sync_shown(cx));
        let children = cx.observe(&sidebar, |this, _, cx| {
            this.offer_agents(cx);
            cx.notify();
        });
        // Its tabs' dots.
        cx.observe(&unsaved, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&unsaved, |this, _, _: &Saved, cx| this.read_changes(cx))
            .detach();
        cx.observe_global::<Panels>(Self::panels_changed).detach();
        cx.on_app_quit(|this, _| {
            this.leave_tab();
            async {}
        })
        .detach();
        cx.on_release(|this, _| {
            // Its window closed.
            this.leave_tab();
        })
        .detach();
        Self {
            workspaces,
            unsaved,
            sets: HashMap::new(),
            session: None,
            offers: None,
            hovered: None,
            prs,
            sidebar,
            rho_settings,
            last_tab: LastTab::take(own),
            focus: cx.focus_handle(),
            _layout: layout,
            _children: children,
        }
    }

    /// Whether a terminal is open, in any session.
    pub(crate) fn has_terminal(&self) -> bool {
        let mut tabs = self.sets.values().flat_map(|set| &set.tabs);
        tabs.any(|tab| matches!(tab, Tab::Terminal { .. }))
    }

    /// Whether something in the panel has the keyboard. Asked before the
    /// panel changes, while the last frame still shows what had it.
    pub(crate) fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    /// Gives the keyboard to the session's composer.
    fn leave(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(view) = self.set().and_then(|set| set.view.upgrade()) {
            window.focus(&view.read(cx).focus_target(window, cx), cx);
        }
    }

    /// Makes the user's `change` to the tabs, which returns the tab they
    /// picked, if they picked one. When the tab on screen changes, the
    /// keyboard follows: into the new tab's own field, a terminal's or a
    /// side chat's composer, if they picked it or the panel had the
    /// keyboard; else, if the panel had it, into the session's composer, or
    /// over the page, the panel itself.
    /// A change that leaves the tab on screen, as closing another, leaves
    /// the keyboard where it is.
    fn change_tabs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
        change: impl FnOnce(&mut Self, &mut Window, &mut Context<'_, Self>) -> Option<TabKey>,
    ) {
        let Some((was, view)) = self.set().map(|set| (set.active, set.view.clone())) else {
            return;
        };
        let had_keyboard = self.has_keyboard(window, cx);
        let picked = change(self, window, cx);
        let active = self.set().and_then(|set| set.active);
        if active == was {
            return;
        }
        let took = active
            .filter(|&key| had_keyboard || picked == Some(key))
            .is_some_and(|key| self.focus_own_field(key, window, cx));
        if !had_keyboard || took {
            return;
        }
        if PanelLayout::is_over(cx) {
            // The composer is under the panel.
            window.focus(&self.focus, cx);
        } else if let Some(view) = view.upgrade() {
            window.focus(&view.read(cx).focus_target(window, cx), cx);
        }
    }

    /// Gives the keyboard to tab `key`'s own field, if it has one: a
    /// running terminal's, or a side chat's composer. Says whether it did.
    fn focus_own_field(
        &self,
        key: TabKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        match self.tab(key) {
            Some(Tab::Terminal { .. }) => self.focus_terminal(key, window, cx),
            Some(Tab::SideChat { view, .. }) => {
                window.focus(&view.read(cx).focus_target(window, cx), cx);
                true
            }
            _ => false,
        }
    }

    /// The session on screen.
    fn on_screen(&self) -> Option<&SessionKey> {
        self.session.as_ref().map(|(key, _)| key)
    }

    /// The tabs of the session on screen.
    fn set(&self) -> Option<&TabSet> {
        self.sets.get(self.on_screen()?)
    }

    fn set_mut(&mut self) -> Option<&mut TabSet> {
        self.sets.get_mut(&self.session.as_ref()?.0)
    }

    /// Tells each Pull request, Browser, Brief and Memory surface, and each
    /// session of a Background surface, whether it is on screen: its tab
    /// shown, for the session on screen, in a panel that shows. A PR,
    /// followed process output, or a browser tab is read only then.
    fn sync_shown(&self, cx: &mut Context<'_, Self>) {
        let panel = PanelLayout::get(cx);
        for (key, set) in &self.sets {
            let shown = |active: TabKey| {
                Visibility::from(
                    panel && self.on_screen() == Some(key) && set.active == Some(active),
                )
            };
            for tab in &set.tabs {
                let visibility = shown(tab.key());
                match tab {
                    Tab::PullRequest { view, .. } => {
                        view.update(cx, |view, cx| view.set_visibility(visibility, cx));
                    }
                    Tab::Browser(browser) => {
                        browser.update(cx, |browser, cx| browser.set_visibility(visibility, cx));
                    }
                    Tab::Brief(note) | Tab::Memory(note) => {
                        note.update(cx, |note, cx| note.set_visibility(visibility, cx));
                    }
                    _ => {}
                }
            }
        }
        let custom = match self.active_tab() {
            Some(Tab::Custom { view, .. }) if panel => Some(view.read(cx).panel().clone()),
            _ => None,
        };
        for panel in Panels::all(cx) {
            let visibility = Visibility::from(custom.as_ref() == Some(&panel));
            panel.update(cx, |panel, cx| panel.set_visibility(visibility, cx));
        }
    }

    /// Shows the tabs of `session`, the one on screen, or none. Its first
    /// time on screen, it has none open but a lead's own; coming back, its
    /// Diff, Files and Brief read again.
    pub(crate) fn set_session(
        &mut self,
        session: Option<Entity<SessionView>>,
        cx: &mut Context<'_, Self>,
    ) {
        let key = session.as_ref().map(|view| view.read(cx).live().id);
        let unchanged = self.on_screen() == key.as_ref()
            && self.set().map(|set| set.view.entity_id())
                == session.as_ref().map(Entity::entity_id);
        if unchanged {
            return;
        }
        if let Some(set) = self.set() {
            set.spots.forget();
        }
        self.session = None;
        self.hovered = None;
        if let (Some(view), Some(key)) = (session, key) {
            let stale = self
                .sets
                .get(&key)
                .map(|set| set.view.entity_id() != view.entity_id());
            if stale != Some(false) {
                let turns = Self::follow_turns(&key, &view, cx);
                if let Some(set) = self.sets.get_mut(&key) {
                    // A view made again for the session.
                    set.view = view.downgrade();
                    set.turns = turns;
                } else {
                    let set = TabSet::new(&view, turns, cx);
                    self.sets.insert(key.clone(), set);
                }
            }
            if stale.is_some() {
                // What changed while it was away shows.
                self.reload(&key, Reload::Shown, cx);
            }
            self.decide_kind(&key, cx);
            self.offer_browser(&key, cx);
            let redraw = cx.observe(&view, {
                let key = key.clone();
                move |this, _, cx| {
                    this.decide_kind(&key, cx);
                    this.offer_browser(&key, cx);
                    cx.notify();
                }
            });
            self.session = Some((key, redraw));
        }
        self.sync_shown(cx);
        cx.notify();
    }

    /// The agent and the bot's chats can become known in either order. Offer
    /// the owner's tabs once, even if the user later closes one.
    fn decide_kind(&mut self, session: &SessionKey, cx: &mut Context<'_, Self>) {
        let Some(set) = self.sets.get_mut(session) else {
            return;
        };
        let Some(kind) = set.known_kind(cx) else {
            return;
        };
        if set.kind == Some(kind) {
            return;
        }
        set.kind = Some(kind);
        if let Some(Tab::Agents(agents)) = set.tab(TabKey::of(Surface::Agents)) {
            agents.update(cx, |agents, cx| agents.set_kind(kind, cx));
        }
        if kind == Family::Bot && set.tab(TabKey::of(Surface::Memory)).is_none() {
            let place = set.place.clone();
            let memory = self.note_tab(session, Note::Memory, place, cx);
            if let Some(set) = self.sets.get_mut(session) {
                if set.active.is_none() || set.agents_offered == tabs::AgentsOffer::Automatic {
                    set.active = Some(memory.key());
                }
                set.tabs.insert(0, memory);
            }
        }
        self.offer_agents(cx);
        let Some(set) = self.sets.get_mut(session) else {
            return;
        };
        if kind == Family::Lead && set.tab(TabKey::of(Surface::Brief)).is_none() {
            let place = set.place.clone();
            let brief = self.note_tab(session, Note::Brief, place, cx);
            let Some(set) = self.sets.get_mut(session) else {
                return;
            };
            set.active = set.active.or(Some(brief.key()));
            set.push(brief);
        }
        self.sync_shown(cx);
        cx.notify();
    }

    /// Leads and bots start with Agents. Other sessions get it once the
    /// sidebar lists their first child, even before their agent is known.
    fn offer_agents(&mut self, cx: &mut Context<'_, Self>) {
        let sidebar = self.sidebar.read(cx);
        let due: Vec<_> = self
            .sets
            .iter()
            .filter(|(_, set)| set.agents_offered == tabs::AgentsOffer::Pending)
            .map(|(key, set)| (key, set.kind.unwrap_or(Family::Session)))
            .filter(|(key, kind)| *kind != Family::Session || sidebar.list().has_children(key))
            .map(|(key, kind)| (key.clone(), kind))
            .collect();
        if due.is_empty() {
            return;
        }
        for (key, kind) in due {
            let tab = self.agents_tab(&key, kind, cx);
            if let Some(set) = self.sets.get_mut(&key) {
                set.active = set.active.or(Some(tab.key()));
                set.push(tab);
                if set.active == Some(TabKey::of(Surface::Agents)) {
                    set.agents_offered = tabs::AgentsOffer::Automatic;
                }
            }
        }
        self.sync_shown(cx);
        cx.notify();
    }

    /// Opens Browser for `session` the first time its browser runs,
    /// showing unless another tab is. Once opened, a tab the user closes
    /// stays closed.
    fn offer_browser(&mut self, session: &SessionKey, cx: &mut Context<'_, Self>) {
        let Some(set) = self.sets.get_mut(session) else {
            return;
        };
        let runs = set.view.upgrade().is_some_and(|view| {
            view.read(cx)
                .browser()
                .is_some_and(|browser| browser.state == BrowserState::Running)
        });
        if set.browser_offered || !runs || set.is_bots(cx) {
            return;
        }
        let tab = browser_tab(&set.view, cx);
        set.active = set.active.or(Some(tab.key()));
        set.push(tab);
        self.sync_shown(cx);
    }

    /// Reads `session`'s surfaces again whenever `view`'s turn ends or it
    /// catches up after its connection dropped, and its Context and Hooks
    /// again on any change to `view`'s live state while their latest read
    /// may predate the session's load (see
    /// [`ContextSurface::may_predate_load`]). Coming back to a session the
    /// app let go reads before the session is followed again, and that
    /// read's answer, that the session isn't loaded, can land after the
    /// view has caught up; the change that catching up makes replaces it.
    /// At a turn's end the live change comes in the same flush as `Saved`,
    /// so the read it replaces hasn't started.
    fn follow_turns(
        session: &SessionKey,
        view: &Entity<SessionView>,
        cx: &mut Context<'_, Self>,
    ) -> Subscription {
        let session = session.clone();
        cx.subscribe(view, move |this, _, event: &SessionEvent, cx| match event {
            SessionEvent::Saved => this.reload(&session, Reload::TurnEnded, cx),
            SessionEvent::CaughtUp => this.reload(&session, Reload::CaughtUp, cx),
            // What the model can't be sent changes with it.
            SessionEvent::ModelChanged => {
                let Some(set) = this.sets.get(&session) else {
                    return;
                };
                for tab in &set.tabs {
                    if let Tab::Context(context) = tab {
                        read_context(&set.view, context, cx);
                    }
                }
            }
            SessionEvent::LiveChanged => {
                let Some(set) = this.sets.get(&session) else {
                    return;
                };
                for tab in &set.tabs {
                    match tab {
                        Tab::Context(context) if context.read(cx).may_predate_load() => {
                            read_context(&set.view, context, cx);
                        }
                        Tab::Hooks(hooks) if hooks.read(cx).may_predate_load() => {
                            read_hooks(&set.view, hooks, Why::CatchUp, cx);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        })
    }

    /// Reads what `session`'s Diff, Files, Brief, Memory, Context and Hooks show again,
    /// and when its turn ended, its PR on screen (which is asked for again
    /// as it comes back).
    fn reload(&self, session: &SessionKey, why: Reload, cx: &mut Context<'_, Self>) {
        let Some(set) = self.sets.get(session) else {
            return;
        };
        for tab in &set.tabs {
            match tab {
                Tab::Diff(diff) => diff.update(cx, DiffSurface::reload),
                Tab::Files(files) => files.update(cx, FilesSurface::reload),
                Tab::Brief(note) | Tab::Memory(note) => note.update(cx, NoteSurface::reload),
                Tab::Context(context) => read_context(&set.view, context, cx),
                Tab::Hooks(hooks) => read_hooks(&set.view, hooks, Why::Again, cx),
                Tab::PullRequest { view, .. } if why == Reload::TurnEnded => {
                    view.update(cx, PullRequestSurface::turn_ended);
                }
                // They follow the view the set follows now.
                Tab::History(history) => {
                    history.update(cx, |history, cx| history.follow(&set.view, cx));
                }
                Tab::Browser(browser) => {
                    browser.update(cx, |browser, cx| browser.follow(&set.view, cx));
                }
                Tab::Background
                | Tab::Custom { .. }
                | Tab::Agents(_)
                | Tab::PullRequest { .. }
                | Tab::Terminal { .. }
                | Tab::SideChat { .. } => {}
            }
        }
    }

    /// Reads what Changes shows again, as a file was saved. Those of the
    /// sessions not on screen are read as they show.
    fn read_changes(&self, cx: &mut Context<'_, Self>) {
        for tab in self.set().into_iter().flat_map(|set| &set.tabs) {
            if let Tab::Diff(diff) = tab {
                diff.update(cx, DiffSurface::reload);
            }
        }
    }

    /// The surfaces the session on screen can open here, with a tab or
    /// without ([`TabSet::tools`]).
    pub(crate) fn tools(&self, cx: &App) -> Vec<Surface> {
        self.set()
            .map_or_default(|set| set.tools(self.workspaces.read(cx), cx))
    }

    /// Shows `surface`, as the user picked it: [`Self::open`], with the
    /// keyboard following ([`Self::change_tabs`]).
    pub(crate) fn pick(
        &mut self,
        surface: Surface,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.change_tabs(window, cx, |this, window, cx| {
            this.open(surface, window, cx)
        });
    }

    /// Shows `surface` for the session on screen: a new tab of a surface
    /// that opens many, else its tab, opened if it has none. Returns the
    /// tab shown, or `None` with no session on screen. Side chat asks the
    /// session for a fork instead, whose tab opens once the fork does
    /// ([`Self::open_side_chat`]).
    fn open(
        &mut self,
        surface: Surface,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<TabKey> {
        if surface == Surface::SideChat {
            let view = self.set()?.view.upgrade()?;
            view.update(cx, SessionView::start_side_chat);
            return None;
        }
        let key = self.tab_for(surface, window, cx)?;
        if let Some(Tab::PullRequest { view, .. }) = self.tab(key) {
            view.update(cx, PullRequestSurface::back);
        }
        self.show(key, cx);
        Some(key)
    }

    /// The tab of `surface` that [`Self::open`] shows, of the session on
    /// screen: a new one of a surface that opens many, else its tab, made
    /// if it has none. Not for Side chat, whose tab the session's fork
    /// opens.
    fn tab_for(
        &mut self,
        surface: Surface,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<TabKey> {
        let session = self.on_screen()?.clone();
        let set = self.sets.get_mut(&session)?;
        if set.refused(surface, self.workspaces.read(cx), cx).is_some() {
            return None;
        }
        let open = set
            .tabs
            .iter()
            .map(Tab::key)
            .find(|key| key.surface == surface);
        let key = match open {
            Some(key) if !surface.opens_many() => key,
            _ => {
                let key = set.next_key(surface);
                let place = set.place.clone();
                // Made apart from the set, as the tab takes the panel's
                // own entities.
                let tab = self.new_tab(&session, &place, key, window, cx);
                self.sets.get_mut(&session)?.push(tab);
                key
            }
        };
        Some(key)
    }

    /// Shows PR `link` for the session on screen, as its title bar or a
    /// link asks: its Pull request tab opens if it wasn't, showing it. It
    /// picks it before it shows, so the daemon is asked for it alone, not
    /// first for the PR the tab showed.
    pub(crate) fn show_pull_request(
        &mut self,
        link: &PrLink,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(key) = self.tab_for(Surface::PullRequest, window, cx) else {
            return;
        };
        if let Some(Tab::PullRequest { view, .. }) = self.tab(key) {
            view.clone().update(cx, |view, cx| view.pick(link, cx));
        }
        self.show(key, cx);
    }

    /// Shows what the session on screen asks for, opening its tab if it
    /// wasn't.
    pub(crate) fn show_request(
        &mut self,
        request: &PanelRequest,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match request {
            PanelRequest::PullRequest(link) => self.show_pull_request(link, window, cx),
            PanelRequest::BrowserTab(tab) => {
                let tab = tab.clone();
                // Until the agent moves to another tab.
                self.in_browser(window, cx, |browser, cx| browser.view_tab(tab, cx));
            }
            PanelRequest::Page(url) => {
                let url = url.clone();
                self.in_browser(window, cx, |browser, cx| browser.open_page(url, cx));
            }
            PanelRequest::File(located) => self.show_file(located, window, cx),
            PanelRequest::Surface(Surface::Context) => self.show_context(window, cx),
            &PanelRequest::Surface(surface) => {
                self.open(surface, window, cx);
            }
        }
    }

    /// Has the session's browser `act`, and shows it: its Browser tab opens
    /// if it wasn't.
    fn in_browser(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
        act: impl FnOnce(&mut BrowserSurface, &mut Context<'_, BrowserSurface>),
    ) {
        let Some(key) = self.tab_for(Surface::Browser, window, cx) else {
            return;
        };
        if let Some(Tab::Browser(browser)) = self.tab(key) {
            browser.clone().update(cx, act);
        }
        self.show(key, cx);
    }

    /// Shows the Context surface of the session on screen, as its
    /// composer's context ring asks: its tab opens if it wasn't, and reads
    /// the context again if it was, as the ring is the way to ask.
    fn show_context(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        // A new tab reads as it opens.
        let opened = self
            .set()
            .is_some_and(|set| set.tabs.iter().any(|tab| matches!(tab, Tab::Context(_))));
        let Some(key) = self.tab_for(Surface::Context, window, cx) else {
            return;
        };
        if let (Some(set), Some(Tab::Context(context))) = (self.set(), self.tab(key)) {
            if opened {
                read_context(&set.view, context, cx);
            }
        }
        self.show(key, cx);
    }

    /// Shows `located`, a file of the session on screen, in its Files
    /// surface, opening its tab if it wasn't: the file, at its line, and
    /// its row in the tree behind it.
    fn show_file(&mut self, located: &Located, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(key) = self.tab_for(Surface::Files, window, cx) else {
            return;
        };
        if let Some(Tab::Files(files)) = self.tab(key) {
            files
                .clone()
                .update(cx, |files, cx| files.reveal(located, cx));
        }
        self.show(key, cx);
    }

    /// A new tab `key` of `session`, which works in `place`.
    fn new_tab(
        &self,
        session: &SessionKey,
        place: &Place,
        key: TabKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Tab {
        let workspaces = self.workspaces.clone();
        let place = place.clone();
        let links = TabLinks::new(cx.weak_entity(), session.clone());
        match key.surface {
            Surface::Background => Tab::Background,
            Surface::Diff => {
                Tab::Diff(cx.new(|cx| DiffSurface::new(workspaces, place, links, window, cx)))
            }
            Surface::Files => {
                let unsaved = self.unsaved.clone();
                Tab::Files(cx.new(|cx| FilesSurface::new(workspaces, unsaved, place, links, cx)))
            }
            Surface::PullRequest => {
                let (prs, session) = (self.prs.clone(), session.clone());
                let sidebar = self.sidebar.clone();
                let view = cx.new(|cx| {
                    PullRequestSurface::new(prs, workspaces, sidebar, session, links, cx)
                });
                Tab::PullRequest {
                    // Its label, the PR's number, comes once the PR is found.
                    _redraw: cx.observe(&view, |_, _, cx| cx.notify()),
                    view,
                }
            }
            Surface::Terminal => {
                let open_link: OpenLink = {
                    let (panel, session) = (cx.weak_entity(), session.clone());
                    Rc::new(move |url, cx| {
                        let _ = panel.update(cx, |this, cx| this.open_link(&session, url, cx));
                    })
                };
                let tab = cx.new(|cx| TerminalTab::new(workspaces, place, open_link, window, cx));
                let session = session.clone();
                let subscriptions = [
                    cx.observe(&tab, |_, _, cx| cx.notify()),
                    cx.subscribe_in(&tab, window, move |this, _, _: &Closed, window, cx| {
                        this.close_tab(&session, key, window, cx);
                    }),
                ];
                Tab::Terminal {
                    number: key.number,
                    view: tab,
                    _subscriptions: subscriptions,
                }
            }
            Surface::Browser => {
                // A tab opens only in a session's set; past one, it shows
                // nothing.
                let view = self
                    .sets
                    .get(session)
                    .map_or_else(WeakEntity::new_invalid, |set| set.view.clone());
                browser_tab(&view, cx)
            }
            Surface::SideChat => unreachable!("open() asks the session for a fork"),
            Surface::Custom => unreachable!("pick_panel() opens it"),
            Surface::Context => {
                let context = cx.new(|_| ContextSurface::new(place.machine.clone(), links));
                if let Some(set) = self.sets.get(session) {
                    read_context(&set.view, &context, cx);
                }
                Tab::Context(context)
            }
            Surface::Hooks => {
                let settings = self.rho_settings.clone();
                let hooks = cx.new(|cx| HooksSurface::new(place.machine.clone(), settings, cx));
                if let Some(set) = self.sets.get(session) {
                    read_hooks(&set.view, &hooks, Why::Again, cx);
                }
                // The notice over the composer says what is missing too.
                let session = session.clone();
                cx.subscribe(&hooks, move |this, _, _: &hooks::Reloaded, cx| {
                    if let Some(set) = this.sets.get(&session) {
                        let _ = set.view.update(cx, SessionView::read_hooks);
                    }
                })
                .detach();
                Tab::Hooks(hooks)
            }
            Surface::History => {
                // A tab opens only in a session's set; past one, it shows
                // nothing.
                let view = self
                    .sets
                    .get(session)
                    .map_or_else(WeakEntity::new_invalid, |set| set.view.clone());
                let sidebar = &self.sidebar;
                Tab::History(cx.new(|cx| HistorySurface::new(&view, sidebar, cx)))
            }
            Surface::Agents => {
                // A session's kind until it is decided, which corrects it.
                let kind = self.sets.get(session).and_then(|set| set.kind);
                self.agents_tab(session, kind.unwrap_or(Family::Session), cx)
            }
            Surface::Brief => self.note_tab(session, Note::Brief, place, cx),
            Surface::Memory => self.note_tab(session, Note::Memory, place, cx),
        }
    }

    fn note_tab(
        &self,
        session: &SessionKey,
        note: Note,
        place: Place,
        cx: &mut Context<'_, Self>,
    ) -> Tab {
        let workspaces = self.workspaces.clone();
        let links = TabLinks::new(cx.weak_entity(), session.clone());
        let place = match note {
            Note::Brief => place,
            Note::Memory => self.bots_folder(session, place, cx),
        };
        let view = cx.new(|cx| NoteSurface::new(note, workspaces, place, links, cx));
        match note {
            Note::Brief => Tab::Brief(view),
            Note::Memory => Tab::Memory(view),
        }
    }

    /// The folder of the machine's bot, `session`, one of its chats, being in
    /// `place`: a channel's has a folder of its own in it.
    fn bots_folder(&self, session: &SessionKey, place: Place, cx: &App) -> Place {
        let view = self.sets.get(session).and_then(|set| set.view.upgrade());
        let bot = view.as_ref().and_then(|view| view.read(cx).bot_session());
        if !bot.is_some_and(|bot| matches!(bot.seat, Seat::Channel { .. })) {
            return place;
        }
        let style = self.workspaces.read(cx).path_style(&place.machine);
        match style.parent(&place.path) {
            Some(folder) => Place::new(place.machine, folder),
            None => place,
        }
    }

    /// A new Agents tab of `session`, of `kind`. It needs no window: it
    /// opens as the session's kind is decided, or as it starts an agent,
    /// where there is none.
    fn agents_tab(&self, session: &SessionKey, kind: Family, cx: &mut Context<'_, Self>) -> Tab {
        let (sidebar, prs) = (self.sidebar.clone(), self.prs.clone());
        let session = session.clone();
        Tab::Agents(cx.new(|cx| AgentsSurface::new(session, kind, sidebar, prs, cx)))
    }

    /// Opens a tab for `view`, a side chat of `session`, the app made, and
    /// shows it with the keyboard in its composer if `session` is on
    /// screen.
    pub(crate) fn open_side_chat(
        &mut self,
        session: &SessionKey,
        view: Entity<SessionView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(set) = self.sets.get_mut(session) else {
            return;
        };
        let key = set.next_key(Surface::SideChat);
        let composer = view.read(cx).focus_target(window, cx);
        set.push(Tab::SideChat {
            number: key.number,
            view,
        });
        if self.on_screen() == Some(session) {
            self.show(key, cx);
            window.focus(&composer, cx);
        } else {
            cx.notify();
        }
    }

    /// Select an existing chat without asking the session for another fork.
    pub(crate) fn select_side_chat(
        &mut self,
        child: &Entity<SessionView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.change_tabs(window, cx, |panel, _, cx| {
            let tab = panel
                .set()?
                .tabs
                .iter()
                .find(|tab| matches!(tab, Tab::SideChat { view, .. } if view == child))?;
            let key = tab.key();
            panel.show(key, cx);
            Some(key)
        });
    }

    /// A replacement daemon may reuse a session key for a different checkout.
    pub(crate) fn retire(&mut self, family: &[Entity<SessionView>]) {
        self.sets.retain(|_, set| {
            !family
                .iter()
                .any(|view| view.entity_id() == set.view.entity_id())
        });
    }

    /// Closes the side-chat tabs of `dropped`, views the app let go of.
    pub(crate) fn close_side_chats(
        &mut self,
        dropped: &[Entity<SessionView>],
        cx: &mut Context<'_, Self>,
    ) {
        self.close_tabs(
            |tab, _| matches!(tab, Tab::SideChat { view, .. } if dropped.contains(view)),
            cx,
        );
    }

    /// Closes the tabs that are `gone`, in every session.
    fn close_tabs(&mut self, gone: impl Fn(&Tab, &App) -> bool, cx: &mut Context<'_, Self>) {
        for set in self.sets.values_mut() {
            let tabs = set.tabs.iter().filter(|tab| gone(tab, cx));
            let keys: Vec<TabKey> = tabs.map(Tab::key).collect();
            set.remove(|key| keys.contains(&key));
        }
        self.forget_closed_hover();
        // Another tab may show in a closed one's place.
        self.sync_shown(cx);
        cx.notify();
    }

    /// Opens web page `url` as a click on it in `session`'s messages does.
    fn open_link(&self, session: &SessionKey, url: String, cx: &mut Context<'_, Self>) {
        if let Some(view) = self.sets.get(session).and_then(|set| set.view.upgrade()) {
            view.update(cx, |view, cx| view.open_url(url, cx));
        }
    }

    /// Shows the tab `key` of the session on screen, in place of the one the
    /// last run may have left it.
    fn show(&mut self, key: TabKey, cx: &mut Context<'_, Self>) {
        if let Some((session, _)) = &self.session {
            self.last_tab.done(session);
        }
        if let Some(set) = self.set_mut() {
            set.show(key);
        }
        self.sync_shown(cx);
        cx.notify();
    }

    /// Closes `session`'s tab `key` as its × asks: a side chat with
    /// something under way, or a terminal running a program, only once the
    /// user confirms.
    fn ask_to_close(
        &mut self,
        session: &SessionKey,
        key: TabKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let unfinished = match self.sets.get(session).and_then(|set| set.tab(key)) {
            Some(Tab::Terminal { view, .. }) => {
                view.clone()
                    .update(cx, |tab, cx| tab.ask_to_close(Closing::Tab, window, cx));
                return;
            }
            Some(Tab::SideChat { view, .. }) => view.read(cx).unfinished(cx),
            _ => None,
        };
        let Some(unfinished) = unfinished else {
            self.close_tab(session, key, window, cx);
            return;
        };
        let (panel, session) = (cx.weak_entity(), session.clone());
        Confirmation {
            icon: Lucide::Trash,
            stakes: Stakes::Loss,
            title: "Delete this side chat?".into(),
            consequence: format!("{unfinished} This can't be undone.").into(),
            confirm: "Delete".into(),
        }
        .ask(window, cx, move |window, cx| {
            let _ = panel.update(cx, |this, cx| this.close_tab(&session, key, window, cx));
        });
    }

    /// [`Self::close`], with the keyboard following as
    /// [`Self::change_tabs`] says while `session` is on screen.
    fn close_tab(
        &mut self,
        session: &SessionKey,
        key: TabKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.on_screen() == Some(session) {
            self.change_tabs(window, cx, |this, _, cx| {
                this.close(session, key, cx);
                None
            });
        } else {
            self.close(session, key, cx);
        }
    }

    /// Closes `session`'s tab `key`. A side chat's view is discarded, which
    /// deletes the fork; the Background surface lets go of the process
    /// output it showed, so it opens on its lists again.
    fn close(&mut self, session: &SessionKey, key: TabKey, cx: &mut Context<'_, Self>) {
        let Some(set) = self.sets.get_mut(session) else {
            return;
        };
        match set.tab(key) {
            Some(Tab::SideChat { view, .. }) => view.clone().update(cx, SessionView::discard),
            Some(Tab::Background) => {
                if let Some(view) = set.view.upgrade() {
                    view.update(cx, SessionView::unfollow_output);
                }
            }
            _ => {}
        }
        set.remove(|removed| removed == key);
        self.last_tab.done(session);
        self.forget_closed_hover();
        self.sync_shown(cx);
        cx.notify();
    }

    /// Forgets the tab under the pointer if it closed.
    fn forget_closed_hover(&mut self) {
        if self.hovered.and_then(|key| self.tab(key)).is_none() {
            self.hovered = None;
        }
    }

    /// The tab `key` of the session on screen.
    fn tab(&self, key: TabKey) -> Option<&Tab> {
        self.set()?.tab(key)
    }

    /// The tab on screen.
    fn active_tab(&self) -> Option<&Tab> {
        self.set()?.active_tab()
    }

    /// The Files tab on screen, if it shows a file.
    fn shown_file(&self, cx: &App) -> Option<&Entity<FilesSurface>> {
        match self.active_tab()? {
            Tab::Files(files) => files.read(cx).has_file().then_some(files),
            _ => None,
        }
    }

    /// Whether it shows a file, for the key that saves.
    pub(crate) fn shows_file(&self, cx: &App) -> bool {
        self.shown_file(cx).is_some()
    }

    /// Saves the file it shows, if that has unsaved text.
    pub(crate) fn save_file(&self, cx: &mut App) {
        if let Some(files) = self.shown_file(cx).cloned() {
            files.update(cx, FilesSurface::save_edits);
        }
    }

    /// Runs `shortcut` on the terminal with the keyboard, or else the one
    /// under the pointer, in the tab on screen. Returns whether there was
    /// one, so the key otherwise goes on as if unbound.
    pub(crate) fn terminal_shortcut(
        &mut self,
        shortcut: TerminalShortcut,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(Tab::Terminal { view, .. }) = self.active_tab() else {
            return false;
        };
        let view = view.clone();
        let Some(pane) = view.read(cx).target(window, cx) else {
            return false;
        };
        match shortcut {
            TerminalShortcut::NewTab => {
                if let Some(key) = self.open(Surface::Terminal, window, cx) {
                    self.focus_terminal(key, window, cx);
                }
            }
            TerminalShortcut::NextTab => self.cycle_terminals(Step::Next, window, cx),
            TerminalShortcut::PreviousTab => self.cycle_terminals(Step::Previous, window, cx),
            TerminalShortcut::Pane(command) => {
                view.update(cx, |tab, cx| tab.run(command, pane, window, cx));
            }
        }
        true
    }

    /// Tells the terminal tab on screen that modifiers were pressed or let go
    /// of, wherever the keyboard is.
    pub(crate) fn follow_modifiers(&self, cx: &mut App) {
        if let Some(Tab::Terminal { view, .. }) = self.active_tab() {
            view.clone().update(cx, |tab, cx| tab.follow_modifiers(cx));
        }
    }

    /// Shows the terminal tab after or before the one on screen, counting
    /// terminal tabs alone and going round, and puts the keyboard in it.
    fn cycle_terminals(&mut self, step: Step, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(set) = self.set() else {
            return;
        };
        let terminals: Vec<TabKey> = set
            .tabs
            .iter()
            .map(Tab::key)
            .filter(|key| key.surface == Surface::Terminal)
            .collect();
        let Some(at) = terminals.iter().position(|&key| Some(key) == set.active) else {
            return;
        };
        let count = terminals.len();
        let next = match step {
            Step::Next => (at + 1) % count,
            Step::Previous => (at + count - 1) % count,
        };
        let key = terminals[next];
        self.show(key, cx);
        self.focus_terminal(key, window, cx);
    }

    /// Puts the keyboard in the pane that last had it in terminal tab `key`.
    /// Says whether it took it.
    fn focus_terminal(&self, key: TabKey, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let Some(Tab::Terminal { view, .. }) = self.tab(key) else {
            return false;
        };
        let view = view.clone();
        view.update(cx, |tab, cx| tab.focus(window, cx))
    }

    /// The files the Diff surface shows, for UI tests.
    #[cfg(test)]
    pub(crate) fn diff_paths(&self, cx: &App) -> Option<Vec<String>> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Diff(diff) => Some(diff.read(cx).paths(cx)),
            _ => None,
        })
    }

    /// Where the Files surface's caret is, from 0, and the file its tree
    /// selects, for UI tests.
    #[cfg(test)]
    pub(crate) fn file_caret(&self, cx: &App) -> Option<(u32, u32, Option<String>)> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Files(files) => files.read(cx).caret(cx),
            _ => None,
        })
    }

    /// The file the Files surface has open, and the text it shows, for UI
    /// tests.
    #[cfg(test)]
    pub(crate) fn open_file(&self, cx: &App) -> Option<(String, String)> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Files(files) => files.read(cx).open_file_text(cx),
            _ => None,
        })
    }

    /// The editor of that file, for UI tests.
    #[cfg(test)]
    pub(crate) fn file_editor(
        &self,
        cx: &App,
    ) -> Option<Entity<gpui_kit::component::input::EditorState>> {
        self.shown_file(cx)?.read(cx).file_editor()
    }

    /// What the Diff surface draws at the top of its view, a line or a
    /// file's path, and the files it shows folded, for UI tests.
    #[cfg(test)]
    pub(crate) fn diff_place(&self, cx: &App) -> Option<(Option<String>, Vec<String>)> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Diff(diff) => Some(diff.read(cx).place(cx)),
            _ => None,
        })
    }

    /// The file the Diff surface marks in its list, for UI tests.
    #[cfg(test)]
    pub(crate) fn diff_marked(&self, cx: &App) -> Option<String> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Diff(diff) => diff.read(cx).marked(cx),
            _ => None,
        })
    }

    /// What the Changes tab of the pull request on screen shows, for UI
    /// tests.
    #[cfg(test)]
    pub(crate) fn pr_changes(&self, cx: &App) -> Option<SeenChanges> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::PullRequest { view, .. } => view.read(cx).seen_changes(cx),
            _ => None,
        })
    }

    /// The first line the Files surface's preview draws whole, for UI tests.
    #[cfg(test)]
    pub(crate) fn file_top_line(&self, cx: &App) -> Option<String> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Files(files) => files.read(cx).top_line(cx),
            _ => None,
        })
    }

    /// Why the Files surface's last listing failed, if it did, for UI
    /// tests.
    #[cfg(test)]
    pub(crate) fn files_failure(&self, cx: &App) -> Option<crate::folders::ReadError> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Files(files) => files.read(cx).failure(),
            _ => None,
        })
    }

    /// The frame the Browser surface shows, for UI tests.
    #[cfg(test)]
    pub(crate) fn browser_frame(&self, cx: &App) -> Option<std::sync::Arc<gpui_kit::RenderImage>> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Browser(browser) => browser.read(cx).frame(),
            _ => None,
        })
    }

    /// The Browser surface, for UI tests.
    #[cfg(test)]
    pub(crate) fn browser(&self) -> Option<Entity<BrowserSurface>> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Browser(browser) => Some(browser.clone()),
            _ => None,
        })
    }

    /// The text the Brief or Memory surface shows, for UI tests.
    #[cfg(test)]
    pub(crate) fn note_text(&self, cx: &App) -> Option<String> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Brief(note) | Tab::Memory(note) => note.read(cx).text(),
            _ => None,
        })
    }

    /// Why the Context surface's latest read found nothing, the context's
    /// tokens it last found, and how many reads have landed, for UI tests.
    #[cfg(test)]
    pub(crate) fn context_read(
        &self,
        cx: &App,
    ) -> Option<(Option<rho_ui_core::ReportError>, Option<u64>, usize)> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Context(context) => Some(context.read(cx).state()),
            _ => None,
        })
    }

    /// What the Hooks surface last read, for UI tests.
    #[cfg(test)]
    pub(crate) fn hooks_read(&self, cx: &App) -> Option<HooksRead> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Hooks(hooks) => Some(hooks.read(cx).state()),
            _ => None,
        })
    }

    /// The session's terminal in the pane that last had the keyboard in
    /// the terminal tab on screen, once its shell runs, for UI tests.
    #[cfg(test)]
    pub(crate) fn terminal(&self, cx: &App) -> Option<Entity<TerminalView>> {
        match self.active_tab()? {
            Tab::Terminal { view, .. } => view.read(cx).current(cx),
            _ => None,
        }
    }

    /// The active side chat, even while the panel is hidden.
    pub(crate) fn side_chat(&self) -> Option<Entity<SessionView>> {
        match self.active_tab()? {
            Tab::SideChat { view, .. } => Some(view.clone()),
            _ => None,
        }
    }

    /// The terminal tab on screen's panes, for UI tests.
    #[cfg(test)]
    pub(crate) fn terminal_panes(&self, cx: &App) -> usize {
        match self.active_tab() {
            Some(Tab::Terminal { view, .. }) => view.read(cx).pane_count(),
            _ => 0,
        }
    }

    /// Moves the on-screen session's tab `key` to `index`, where a drag
    /// dropped it.
    fn move_tab(&mut self, key: TabKey, index: usize, cx: &mut Context<'_, Self>) {
        if let Some(set) = self.set_mut() {
            set.move_to(key, index);
            cx.notify();
        }
    }

    /// The on-screen session's tabs' surfaces, in order, for UI tests.
    #[cfg(test)]
    pub(crate) fn tab_order(&self) -> Vec<Surface> {
        self.set()
            .map_or_default(|set| set.tabs.iter().map(|tab| tab.key().surface).collect())
    }

    /// Notes the pointer over `key`'s tab.
    fn hover(&mut self, key: TabKey, cx: &mut Context<'_, Self>) {
        self.hovered = Some(key);
        cx.notify();
    }

    /// Notes the pointer leaving `key`'s tab, unless another took it.
    fn unhover(&mut self, key: TabKey, cx: &mut Context<'_, Self>) {
        if self.hovered == Some(key) {
            self.hovered = None;
            cx.notify();
        }
    }

    /// +'s menu: the surfaces it can open, and the user's `panels`.
    fn surface_menu(
        mut menu: PopupMenu,
        view: &WeakEntity<Self>,
        openable: &[(Surface, Option<SharedString>)],
        panels: &[Entity<Panel>],
        owner: Owner,
        cx: &App,
    ) -> PopupMenu {
        for (ix, (surface, refused)) in openable.iter().enumerate() {
            if starts_work(openable, ix, owner) {
                menu = menu.separator();
            }
            let (surface, view) = (*surface, view.clone());
            menu = menu.item(
                PopupMenuItem::new(surface.label())
                    .icon(Icon::new(surface.icon()))
                    .disabled(refused.is_some())
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| this.pick(surface, window, cx));
                    }),
            );
        }
        for panel in panels {
            let (panel, view) = (panel.read(cx), view.clone());
            let name = panel.name().to_owned();
            menu = menu.item(
                PopupMenuItem::new(panel.title())
                    .icon(panel_icon(panel, cx))
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| this.pick_panel(&name, window, cx));
                    }),
            );
        }
        menu
    }

    /// `tab`'s tab, at `index` in the header: its icon, or × while hovered,
    /// and its label. Dragged onto another tab, it moves there. Selected, it
    /// shows its look once the mark on its way to it is there: `mark`, which
    /// the first tab lays out, carries the selection to `carried`.
    fn render_tab(
        &self,
        (set, index, tab): (&TabSet, usize, &Tab),
        mark: Option<AnyElement>,
        carried: Option<TabKey>,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement {
        let key = tab.key();
        let (surface, id) = (key.surface, key.id());
        let label = tab.label(cx);
        let status = tab.status(cx);
        let said = match status {
            Some((_, state)) => format!("{label}, {state}").into(),
            None => label.clone(),
        };
        // × replaces the icon while hovered, so the tab keeps its width.
        let close = self.session.as_ref().filter(|_| self.hovered == Some(key));
        let lead = if let Some((session, _)) = close {
            let session = session.clone();
            let does = match surface {
                Surface::SideChat => "Close and delete",
                _ => "Close",
            };
            Button::new(SharedString::from(format!("close-panel-tab-{id}")))
                .ghost()
                .with_size(TAB.smaller())
                .icon(IconName::Close)
                .accessibility_label(does)
                .tooltip(does)
                .map(tip_in_header)
                .on_click(cx.listener(move |this, _, window, cx| {
                    // Kit's Button passes the click on, and the tab's own
                    // click would open the surface again.
                    cx.stop_propagation();
                    this.ask_to_close(&session, key, window, cx);
                }))
                .into_any_element()
        } else {
            let icon = tab.icon(cx).small();
            if let Some((color, _)) = status {
                StatusMark::new(icon, Mark::Dot(color)).into_any_element()
            } else {
                icon.into_any_element()
            }
        };
        let view = cx.entity().downgrade();
        let selected = set.active == Some(key);
        let button = Button::new(SharedString::from(format!("panel-tab-{id}")))
            .ghost()
            .with_size(TAB)
            .selected(selected)
            .when(carried == Some(key), |button| {
                button.bg(gpui_kit::transparent_black())
            })
            .accessibility_label(said)
            .child(
                // As big as the close button it holds: Kit's xsmall icon
                // button, 1.25 rem (`button.rs`, `Size::XSmall => size_5`).
                h_flex()
                    .size_5()
                    .items_center()
                    .justify_center()
                    .child(lead),
            )
            // Match the icon slot: truncation clips descenders on Kit's shorter line.
            .line_height(rems(1.25))
            .child(div().max_w(rems(10.)).truncate().child(label))
            .on_hover(move |&hovered, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    if hovered {
                        this.hover(key, cx);
                    } else {
                        this.unhover(key, cx);
                    }
                });
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.change_tabs(window, cx, |this, _, cx| {
                    this.show(key, cx);
                    Some(key)
                });
            }));
        // Kit's Button takes no drag, so a div around it carries one.
        let spots = set.spots.clone();
        let panel = selected.then(|| cx.entity_id());
        div()
            .id(SharedString::from(format!("panel-tab-slot-{id}")))
            .relative()
            .flex_shrink_0()
            .border_x_2()
            .border_color(gpui_kit::transparent_black())
            // Under the button, and the tabs after it.
            .children(mark)
            .child(button)
            .on_prepaint(move |bounds, window, _| {
                spots.tab_drawn((key, index), bounds, panel, window);
            })
            .on_drag(DragTab::of(tab, index, cx), |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| drag.clone())
            })
            // The border marks the side the dragged tab lands on.
            .drag_over::<DragTab>(move |style, drag, _, cx| {
                let color = cx.theme().drag_border;
                match drag.index.cmp(&index) {
                    Ordering::Greater => style.border_l_2().border_color(color),
                    Ordering::Less => style.border_r_2().border_color(color),
                    Ordering::Equal => style,
                }
            })
            .on_drop(cx.listener(move |this, drag: &DragTab, _, cx| {
                this.move_tab(drag.key, index, cx);
            }))
    }

    /// The tabs, +, and the toggle at the right edge, in a row as tall as
    /// the title bar beside it. Tabs that don't fit scroll, + staying put.
    /// The room between + and the toggle moves the window, where the app
    /// draws the title bar.
    fn render_header(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let menu_view = cx.entity().downgrade();
        let set = self.set();
        let mut tabs = Vec::new();
        if let Some(set) = set {
            let selected = set.active;
            let mut mark = selected.and_then(|key| tab_mark::mark(&set.spots, key, window, cx));
            let carried = selected.filter(|_| mark.is_some());
            for (index, tab) in set.tabs.iter().enumerate() {
                let tab = self.render_tab((set, index, tab), mark.take(), carried, cx);
                tabs.push(tab);
            }
        }
        let cx = &*cx;
        let openable = set.map_or_default(|set| set.openable(self.workspaces.read(cx), cx));
        let owner = set.map_or(Owner::Session(Kind::Session), |set| set.owner(cx));
        let panels = set.map_or_default(|set| Self::unopened(set, cx));
        let offers_more = set.is_some_and(|set| set.active.is_some())
            && !(openable.is_empty() && panels.is_empty());
        // Greyed when it offers nothing it can open, as at the terminals'
        // limit with every other surface open, saying why.
        let refused = (panels.is_empty() && openable.iter().all(|(_, refused)| refused.is_some()))
            .then(|| {
                openable
                    .iter()
                    .find(|(surface, _)| *surface == Surface::Terminal)
                    .and_then(|(_, refused)| refused.clone())
            })
            .flatten();
        h_flex()
            .flex_shrink_0()
            .h(top_row_height(window))
            .gap(space::SIBLING)
            .pl_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_1()
                    .children(set.map(|set| set.scroller(tabs, cx)))
                    // A surface shows, so the list doesn't, and there is
                    // a surface to open.
                    .children(offers_more.then(|| {
                        Button::new("panel-surfaces")
                            .ghost()
                            .with_size(TAB)
                            .icon(IconName::Plus)
                            .accessibility_label("Open a surface")
                            .disabled(refused.is_some())
                            .tooltip(refused.unwrap_or_else(|| "Open a surface".into()))
                            .map(tip_in_header)
                            .dropdown_menu(move |menu, _, cx| {
                                Self::surface_menu(menu, &menu_view, &openable, &panels, owner, cx)
                            })
                    }))
                    .child(div().flex_1().h_full().moves_window(window, cx)),
            )
            .child(toggle_button(window, cx))
            // The title bar's inset, so the toggle doesn't move.
            .map(|row| match window_chrome::caption_room(window, cx) {
                Some(room) => row.child(room),
                None => row.pr(PANE_INSET),
            })
    }

    /// The surfaces `set` can open, centered: a lead's own over the work
    /// surfaces, and the user's panels under them.
    fn render_list(&self, set: &TabSet, cx: &Context<'_, Self>) -> impl IntoElement {
        let theme = cx.theme();
        let openable = set.openable(self.workspaces.read(cx), cx);
        let row = |id: String, label: SharedString, icon: Icon| {
            ListItem::new(SharedString::from(id))
                .accessibility_label(label.clone())
                .px_2()
                .py_1()
                .text_sm()
                .rounded(theme.radius)
                .child(
                    h_flex()
                        .gap(space::SIBLING)
                        .child(icon.small().flex_shrink_0())
                        .child(div().flex_1().min_w_0().truncate().child(label)),
                )
        };
        let mut rows = Vec::new();
        for (ix, &(surface, ref refused)) in openable.iter().enumerate() {
            if starts_work(&openable, ix, set.owner(cx)) {
                rows.push(Separator::horizontal().my_1().into_any_element());
            }
            let id = format!("open-surface-{}", surface.id());
            let row = row(id, surface.label().into(), Icon::new(surface.icon()));
            rows.push(match refused.clone() {
                Some(why) => {
                    let said = why.clone();
                    let row = row.disabled(true).tooltip(move |window, cx| {
                        Tooltip::new(why.clone())
                            .max_w(rems(REFUSED_TIP_REMS))
                            .build(window, cx)
                    });
                    // Kit's disabled row takes no click. A finger can't rest
                    // on it for the tooltip, so a tap says why.
                    div()
                        .id(SharedString::from(format!("refused-{}", surface.id())))
                        .on_click(move |_, window, cx| {
                            if window.last_input_was_touch() {
                                failure::explain(said.clone(), window, cx);
                            }
                        })
                        .child(row)
                        .into_any_element()
                }
                None => row
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick(surface, window, cx);
                    }))
                    .into_any_element(),
            });
        }
        for panel in Self::unopened(set, cx) {
            let panel = panel.read(cx);
            let name = panel.name().to_owned();
            rows.push(
                row(
                    format!("open-panel-{name}"),
                    panel.title(),
                    panel_icon(panel, cx),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick_panel(&name, window, cx);
                }))
                .into_any_element(),
            );
        }
        v_flex()
            .id("panel-surface-list")
            .test_support()
            .size_full()
            .items_center()
            .justify_center()
            .px_4()
            .child(v_flex().w_full().max_w(rems(18.)).gap_0p5().children(rows))
    }

    /// What `tab`'s surface shows of `set`'s session.
    fn render_surface(set: &TabSet, tab: &Tab, window: &Window, cx: &App) -> AnyElement {
        match tab {
            // The session on screen is open.
            Tab::Background => set.view.upgrade().map_or_else(
                || div().into_any_element(),
                |view| SessionView::background_surface(&view, cx).into_any_element(),
            ),
            Tab::Diff(diff) => diff.clone().into_any_element(),
            Tab::Files(files) => files.clone().into_any_element(),
            Tab::Agents(agents) => agents.clone().into_any_element(),
            Tab::Brief(note) | Tab::Memory(note) => note.clone().into_any_element(),
            Tab::Browser(browser) => browser.clone().into_any_element(),
            Tab::Context(context) => context.clone().into_any_element(),
            Tab::Hooks(hooks) => hooks.clone().into_any_element(),
            Tab::History(history) => history.clone().into_any_element(),
            Tab::Custom { view, .. } => view.clone().into_any_element(),
            Tab::PullRequest { view, .. } => view.clone().into_any_element(),
            Tab::Terminal { view, .. } => view.clone().into_any_element(),
            Tab::SideChat { view, .. } => {
                under_live(view, window, cx).size_full().into_any_element()
            }
        }
    }
}

/// Whether the work surfaces start at `ix` of `openable`, a session of
/// `owner`'s, after the owner's defaults, where a line parts the two.
fn starts_work(openable: &[(Surface, Option<SharedString>)], ix: usize, owner: Owner) -> bool {
    let own = |ix: usize| openable[ix].0.home(owner) == Some(Home::Own);
    ix > 0 && own(ix - 1) && !own(ix)
}

/// The daemon `view` follows its session on now, and the session: one view
/// can take another's place for the session, and a view's daemon changes
/// as it follows again, so a surface asks each time it reads.
fn followed(view: &WeakEntity<SessionView>, cx: &App) -> Option<(Daemon, SessionId)> {
    let view = view.upgrade()?;
    let view = view.read(cx);
    Some((view.daemon().clone(), view.key().id))
}

/// Has `context` read the reports of the session `view` shows.
fn read_context(view: &WeakEntity<SessionView>, context: &Entity<ContextSurface>, cx: &mut App) {
    if let Some((daemon, session)) = followed(view, cx) {
        context.update(cx, |context, cx| context.reload(daemon, session, cx));
    }
}

/// Has `hooks` read the hooks report of the session `view` shows.
fn read_hooks(
    view: &WeakEntity<SessionView>,
    hooks: &Entity<HooksSurface>,
    why: Why,
    cx: &mut App,
) {
    if let Some((daemon, session)) = followed(view, cx) {
        hooks.update(cx, |hooks, cx| hooks.read(daemon, session, why, cx));
    }
}

/// A message in place of a surface's content, such as why it has none,
/// over `media` such as a spinner.
fn message(text: impl Into<SharedString>, media: Option<AnyElement>) -> AnyElement {
    message_with_action(text, media, None)
}

/// A message in place of a surface's content, with an optional action
/// button directly beneath the description.
fn message_with_action(
    text: impl Into<SharedString>,
    media: Option<AnyElement>,
    action: Option<AnyElement>,
) -> AnyElement {
    let mut header = EmptyHeader::new().description(EmptyDescription::new().child(text.into()));
    if let Some(media) = media {
        header = header.media(EmptyMedia::new().child(media));
    }
    Empty::new()
        .h_full()
        .header(header)
        .when_some(action, |this, action| {
            this.content(EmptyContent::new().child(action))
        })
        .into_any_element()
}

/// Where a surface's Refresh sits.
#[derive(Clone, Copy)]
enum RefreshAt {
    /// In its toolbar, an icon among icons.
    Toolbar,
    /// Labelled, under the message in place of what it couldn't show.
    Message,
}

/// A surface's Refresh button, `id`, as it looks `at` its place.
fn refresh_button(id: &'static str, at: RefreshAt) -> Button {
    let button = Button::new(id).with_size(TOOL).icon(IconName::RotateCw);
    match at {
        RefreshAt::Toolbar => button
            .ghost()
            .accessibility_label("Refresh")
            .tooltip("Refresh"),
        RefreshAt::Message => button.outline().label("Refresh"),
    }
}

/// Why the last read of surface `id` failed, over what an earlier one
/// found, and Retry, as `retry` sets it up.
fn failed_read(
    id: &'static str,
    why: SharedString,
    retry: impl FnOnce(Button) -> Button,
) -> AnyElement {
    let part = |part: &str| SharedString::from(format!("{id}-{part}"));
    v_flex()
        .flex_shrink_0()
        .px_4()
        .py_2()
        .gap(space::PART)
        .child(
            div()
                .id(part("failed-notice"))
                .test_support()
                .child(Alert::warning(part("failed"), why).small()),
        )
        .child(
            h_flex().justify_end().child(retry(
                Button::new(part("retry"))
                    .outline()
                    .with_size(TOOL)
                    .icon(IconName::RotateCw)
                    .label("Retry"),
            )),
        )
        .into_any_element()
}

impl RightPanel {
    /// What is selected in the tab on screen, to add to the message that is
    /// under the panel. A side chat has its own in sight.
    fn render_offer(
        &mut self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<impl IntoElement> {
        if !PanelLayout::is_over(cx) || self.side_chat().is_some() {
            self.offers = None;
            return None;
        }
        let view = self.set()?.view.upgrade()?;
        let composer = view.read(cx).composer(cx)?;
        let id = composer.entity_id();
        if self.offers.as_ref().is_none_or(|(of, _)| *of != id) {
            let redraws = cx.observe(&composer, |_, _, cx| cx.notify());
            self.offers = Some((id, redraws));
        }
        Some(composer::render_bar(&composer, window, cx))
    }
}

impl Render for RightPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        cx.defer_in(window, Self::sync_tab);
        let body = match self.set() {
            None => message("No session open", None),
            Some(set) => match set.active.and_then(|key| set.tab(key)) {
                Some(tab) => Self::render_surface(set, tab, window, cx),
                None => self.render_list(set, cx).into_any_element(),
            },
        };
        v_flex()
            .id("right-panel")
            .test_support()
            .track_focus(&self.focus)
            // A list in a surface hands on the key that leaves it. Over the
            // page, Escape goes on to shut the panel.
            .on_action(cx.listener(|this, key: &RowKey, window, cx| match key {
                RowKey::Leave if !PanelLayout::is_over(cx) => this.leave(window, cx),
                _ => cx.propagate(),
            }))
            .relative()
            .size_full()
            .border_l_1()
            .border_color(cx.theme().border)
            // Its contents fade as it hides, and come in as it shows. The
            // whole panel fades, as it has no color of its own: what shows
            // through is the window's.
            .when_some(PanelLayout::shown(window, cx).fade(), |panel, fade| {
                panel.opacity(fade)
            })
            .child(self.render_header(window, cx))
            .child(div().flex_1().min_h_0().child(body))
            .children(self.render_offer(window, cx))
            // [`crate::app::RhoApp`] follows the drag, as it lays out the
            // row the panel sits in. Over the page, its width is the
            // window's to say.
            .children((!cx.global::<PanelLayout>().squeeze.is_page()).then(|| {
                resize_handle::<ResizeRightPanel, ResizeRightPanel>(
                    "right-panel-edge",
                    Axis::Horizontal,
                )
                .inside(HandleEdge::Leading)
                .on_drag(ResizeRightPanel, |drag, _, _, cx| {
                    cx.stop_propagation();
                    cx.new(|_| *drag)
                })
                .on_double_click(|_, _, cx| PanelLayout::reset_width(cx))
            }))
    }
}
