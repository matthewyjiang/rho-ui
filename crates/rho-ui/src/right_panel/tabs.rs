//! A session's tabs in [`super::RightPanel`]: which surfaces it has open,
//! in what order, which one shows, and the numbers new ones get. Each
//! session has a [`TabSet`] of its own.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{attachment::AttachmentGroup, ActiveTheme as _, ElementExt as _, Icon};
use gpui_kit::{
    div, point, App, Context, Entity, Hsla, IntoElement, ParentElement as _, Pixels, ScrollHandle,
    SharedString, Styled as _, Subscription, WeakEntity,
};

use super::{
    agents::AgentsSurface,
    browser::BrowserSurface,
    context::ContextSurface,
    diff::DiffSurface,
    files::FilesSurface,
    history::HistorySurface,
    note::NoteSurface,
    panel::{panel_icon, PanelSurface},
    pull_request::PullRequestSurface,
    shared::SharedSurface,
    tab_mark::TabSpots,
    terminal::TerminalTab,
    Family, Group, Owner, RightPanel, Surface,
};
use rho_ui_core::Kind;

use crate::{machines::Place, session_view::SessionView, workspaces::Workspaces};

/// Why Browser is greyed in + for a daemon whose hello names no browser.
const NO_BROWSER: &str =
    "This Rho can't run a browser: it needs Rho 3.10 or later, built with the browser feature";

/// Which tab of a session's: its surface, and its number among that
/// surface's tabs there, from 1 and never reused. Terminal opens as many as
/// asked ([`Surface::opens_many`]), and Side chat one per fork; the others
/// are always 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TabKey {
    pub(super) surface: Surface,
    pub(super) number: u32,
}

impl TabKey {
    /// The one tab of `surface`, which opens one.
    pub(super) fn of(surface: Surface) -> Self {
        Self { surface, number: 1 }
    }

    /// The tab's part of its elements' IDs: its surface's, and its number
    /// after the first, as in `terminal-2`.
    pub(super) fn id(self) -> String {
        match self.number {
            1 => self.surface.id().to_owned(),
            number => format!("{}-{number}", self.surface.id()),
        }
    }
}

/// An open surface, with its view if it keeps state.
pub(super) enum Tab {
    Background,
    Diff(Entity<DiffSurface>),
    Files(Entity<FilesSurface>),
    /// The session's agents, and a lead's PRs.
    Agents(Entity<AgentsSurface>),
    /// A lead's `BRIEF.md`.
    Brief(Entity<NoteSurface>),
    /// What the machine's bot remembers.
    Memory(Entity<NoteSurface>),
    /// What was shared in the session's messages.
    Shared(Entity<SharedSurface>),
    /// The session's browser.
    Browser(Entity<BrowserSurface>),
    /// How full the session's context window is, and what fills it.
    Context(Entity<ContextSurface>),
    /// The session's conversation tree, and the moves along it.
    History(Entity<HistorySurface>),
    /// The session's PRs, one at a time, with the subscription that
    /// redraws the panel as its label changes.
    PullRequest {
        view: Entity<PullRequestSurface>,
        _redraw: Subscription,
    },
    /// One of any number of terminal tabs, by its number, with the
    /// subscriptions that redraw the panel as its program changes and close
    /// the tab when its last pane closes.
    Terminal {
        number: u32,
        view: Entity<TerminalTab>,
        _subscriptions: [Subscription; 2],
    },
    /// One of any number of side chats, by its number: the view of a fork
    /// of the session, which the app follows as an open session.
    SideChat {
        number: u32,
        view: Entity<SessionView>,
    },
    /// One of the user's panels, with the subscription that redraws the right
    /// panel as its label changes.
    Custom {
        number: u32,
        view: Entity<PanelSurface>,
        _redraw: Subscription,
    },
}

impl Tab {
    pub(super) fn key(&self) -> TabKey {
        let (surface, number) = match self {
            Tab::Background => (Surface::Background, 1),
            Tab::Diff(_) => (Surface::Diff, 1),
            Tab::Files(_) => (Surface::Files, 1),
            Tab::Agents(_) => (Surface::Agents, 1),
            Tab::Brief(_) => (Surface::Brief, 1),
            Tab::Memory(_) => (Surface::Memory, 1),
            Tab::Shared(_) => (Surface::Shared, 1),
            Tab::Browser(_) => (Surface::Browser, 1),
            Tab::Context(_) => (Surface::Context, 1),
            Tab::History(_) => (Surface::History, 1),
            Tab::PullRequest { .. } => (Surface::PullRequest, 1),
            Tab::Terminal { number, .. } => (Surface::Terminal, *number),
            Tab::SideChat { number, .. } => (Surface::SideChat, *number),
            Tab::Custom { number, .. } => (Surface::Custom, *number),
        };
        TabKey { surface, number }
    }

    /// What the tab says: a terminal's names the program it runs, as `vim`,
    /// a PR's its number, as `#12`, a side chat after the first its own, as
    /// `Side chat 2`.
    pub(super) fn label(&self, cx: &App) -> SharedString {
        match self {
            Tab::Terminal { view, .. } => view
                .read(cx)
                .program(cx)
                .unwrap_or_else(|| Surface::Terminal.label().into()),
            Tab::PullRequest { view, .. } => view.read(cx).label(),
            Tab::Custom { view, .. } => view.read(cx).panel().read(cx).title(),
            Tab::SideChat { number: 1, .. } => Surface::SideChat.label().into(),
            Tab::SideChat { number, .. } => {
                format!("{} {number}", Surface::SideChat.label()).into()
            }
            Tab::Background
            | Tab::Agents(_)
            | Tab::Diff(_)
            | Tab::Files(_)
            | Tab::Brief(_)
            | Tab::Memory(_)
            | Tab::Shared(_)
            | Tab::Browser(_)
            | Tab::Context(_)
            | Tab::History(_) => self.key().surface.label().into(),
        }
    }

    /// The tab's status dot and what it says to a screen reader.
    pub(super) fn status(&self, cx: &App) -> Option<(Hsla, &'static str)> {
        match self {
            Tab::Files(files) if files.read(cx).holds_unsaved(cx) => {
                Some((cx.theme().primary, "unsaved changes"))
            }
            Tab::Agents(agents) if agents.read(cx).needs_you(cx) => {
                Some((cx.theme().warning, "needs you"))
            }
            _ => None,
        }
    }

    pub(super) fn icon(&self, cx: &App) -> Icon {
        match self {
            Tab::Custom { view, .. } => panel_icon(view.read(cx).panel().read(cx), cx),
            _ => Icon::new(self.key().surface.icon()),
        }
    }
}

/// Until the bot is identified, its channels can open Agents like any
/// children. Only that automatic choice gives way to Memory.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AgentsOffer {
    Pending,
    Automatic,
    Chosen,
}

/// One session's open surfaces, which show while it is on screen.
pub(super) struct TabSet {
    /// The session's view while it is open: one made again for the same
    /// session, as after the app let it go, takes its place.
    pub(super) view: WeakEntity<SessionView>,
    /// The session's folder, where its surfaces read.
    pub(super) place: Place,
    /// Tells the surfaces when the view's turn ends; held, not read.
    pub(super) turns: Subscription,
    /// In the order opened, or as dragged.
    pub(super) tabs: Vec<Tab>,
    /// One of `tabs`, or `None` for the list of surfaces when none is open.
    pub(super) active: Option<TabKey>,
    /// Scrolls the header's tabs when more are open than fit.
    scroll: ScrollHandle,
    /// Where the selected tab was last scrolled into view.
    in_view: Rc<Cell<Option<InView>>>,
    /// How far the row can scroll, as last drawn.
    overflow: Rc<Cell<Pixels>>,
    /// Where the header drew its tabs, which the selected tab's mark slides
    /// between.
    pub(super) spots: TabSpots,
    /// The number the next terminal tab gets.
    next_terminal: u32,
    /// The number the next side chat's tab gets.
    next_side_chat: u32,
    /// The number the next custom panel's tab gets.
    next_custom: u32,
    /// The family for which we already offered the default tabs.
    pub(super) kind: Option<Family>,
    /// Whether Agents has had a tab: it opens by itself only before
    /// ([`super::RightPanel::offer_agents`]), so one the user closed stays
    /// closed.
    pub(super) agents_offered: AgentsOffer,
    /// Whether Browser has had a tab: it opens by itself only before
    /// ([`super::RightPanel::offer_browser`]), so one the user closed stays
    /// closed.
    pub(super) browser_offered: bool,
}

/// How wide Kit's fade over a cut edge is, in rems (its private
/// `AttachmentGroup` one, `w(rems(1.5))`).
const EDGE_FADE_REMS: f32 = 1.5;

/// Where the selected tab is in the header's row, and how wide the row
/// shows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct InView {
    key: TabKey,
    /// From the row's start, however far it is scrolled.
    left: Pixels,
    right: Pixels,
    room: Pixels,
}

impl InView {
    /// Tab `key`, `index` in the row `scroll` scrolls, as last laid out.
    fn of(key: TabKey, index: usize, scroll: &ScrollHandle) -> Option<Self> {
        let (tab, row) = (scroll.bounds_for_item(index)?, scroll.bounds());
        Some(Self {
            key,
            left: tab.left() - row.left(),
            right: tab.right() - row.left(),
            room: row.size.width,
        })
    }

    /// The offset nearest the one `scroll` has that shows the tab whole,
    /// clear of the edges' fades, `fade` wide; its start, if it is wider
    /// than that leaves.
    fn offset(&self, scroll: &ScrollHandle, fade: Pixels) -> Pixels {
        let scrolled = -scroll.offset().x;
        let last = scroll.max_offset().x;
        let scrolled = scrolled
            .max(self.right + fade - self.room)
            .min(self.left - fade);
        -scrolled.min(last).max(Pixels::ZERO)
    }
}

impl TabSet {
    pub(super) fn new(view: &Entity<SessionView>, turns: Subscription, cx: &App) -> Self {
        let live = view.read(cx).live();
        let mark = format!("panel-tab-mark-{}-{}", live.id.machine, live.id.id);
        Self {
            place: Place::new(live.id.machine, live.cwd),
            view: view.downgrade(),
            turns,
            tabs: Vec::new(),
            active: None,
            scroll: ScrollHandle::new(),
            in_view: Rc::default(),
            overflow: Rc::default(),
            spots: TabSpots::new(SharedString::from(mark)),
            next_terminal: 1,
            next_side_chat: 1,
            next_custom: 1,
            kind: None,
            agents_offered: AgentsOffer::Pending,
            browser_offered: false,
        }
    }

    pub(super) fn tab(&self, key: TabKey) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.key() == key)
    }

    /// The tab on screen.
    pub(super) fn active_tab(&self) -> Option<&Tab> {
        self.tab(self.active?)
    }

    pub(super) fn position(&self, key: TabKey) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.key() == key)
    }

    /// The session's kind as its view knows it now, for [`Self::kind`]
    /// ([`SessionView::own_kind`]).
    pub(super) fn known_kind(&self, cx: &App) -> Option<Family> {
        let view = self.view.upgrade()?;
        let view = view.read(cx);
        if view.bot_session().is_some() {
            return Some(Family::Bot);
        }
        Some(match view.own_kind()? {
            Kind::Lead => Family::Lead,
            Kind::Session => Family::Session,
        })
    }

    /// Whose session the panel lists surfaces for: a plain one's until its
    /// kind is decided.
    pub(super) fn owner(&self, cx: &App) -> Owner {
        let kind = if self.kind == Some(Family::Lead) {
            Kind::Lead
        } else {
            Kind::Session
        };
        self.view
            .upgrade()
            .map_or(Owner::Session(kind), |view| view.read(cx).owner(kind, cx))
    }

    /// The surfaces an empty panel lists ([`Surface::group`]), in their
    /// groups' order: those the session has something of ([`Self::has`]),
    /// none whose capability its runtime lacks ([`SessionView::lacks`]).
    fn offered(&self, cx: &App) -> Vec<Surface> {
        let owner = self.owner(cx);
        let mut grouped: Vec<_> = Surface::ALL
            .into_iter()
            .filter_map(|surface| Some((surface.group(owner)?, surface)))
            .filter(|&(group, surface)| group == Group::Own || self.has(surface, cx))
            .filter(|&(_, surface)| self.lacks(surface, cx).is_none())
            .collect();
        grouped.sort_by_key(|&(group, _)| group);
        grouped.into_iter().map(|(_, surface)| surface).collect()
    }

    /// Whether the session has something for `surface` to show: agents,
    /// background work, or a side chat it can start
    /// ([`SessionView::side_chat_refusal`]). The others always do.
    fn has(&self, surface: Surface, cx: &App) -> bool {
        let Some(view) = self.view.upgrade() else {
            return false;
        };
        let view = view.read(cx);
        match surface {
            Surface::SideChat => view.side_chat_refusal().is_none(),
            Surface::Agents => view.has_agents(),
            Surface::Background => view.has_background_work(),
            _ => true,
        }
    }

    /// Whether it is a session of the machine's bot.
    pub(super) fn is_bots(&self, cx: &App) -> bool {
        matches!(self.owner(cx), Owner::Bot { .. })
    }

    /// What the command palette offers: the surfaces an empty panel lists
    /// that the session can show right now, with a tab or without, and its
    /// background work while it has some, as once that ended only its
    /// message in the chat leads there.
    pub(super) fn tools(&self, workspaces: &Workspaces, cx: &App) -> Vec<Surface> {
        let mut tools = self.offered(cx);
        if !tools.contains(&Surface::Background) && self.has(Surface::Background, cx) {
            tools.push(Surface::Background);
        }
        tools.retain(|&surface| self.unavailable_now(surface, workspaces, cx).is_none());
        tools
    }

    /// The surfaces + and the list offer, each with why the session can't
    /// show it right now if it can't ([`Self::unavailable_now`]): those of
    /// [`Self::offered`] that open many, and those without a tab.
    pub(super) fn openable(
        &self,
        workspaces: &Workspaces,
        cx: &App,
    ) -> Vec<(Surface, Option<SharedString>)> {
        self.offered(cx)
            .into_iter()
            .filter(|&surface| {
                // Each side chat is a new one, as each terminal is.
                surface == Surface::SideChat
                    || surface.opens_many()
                    || !self.tabs.iter().any(|tab| tab.key().surface == surface)
            })
            .map(|surface| (surface, self.unavailable_now(surface, workspaces, cx)))
            .collect()
    }

    /// Why the session can't show `surface`: a temporary or daemon limit
    /// ([`Self::unavailable_now`]), or a capability its runtime lacks
    /// ([`Self::lacks`]); `None` when it can.
    pub(super) fn refused(
        &self,
        surface: Surface,
        workspaces: &Workspaces,
        cx: &App,
    ) -> Option<SharedString> {
        self.unavailable_now(surface, workspaces, cx)
            .or_else(|| self.lacks(surface, cx))
    }

    /// Why `surface` can't open right now even though the runtime supports
    /// it: its machine runs as many terminals as rho-ui allows
    /// ([`rho_ui_core::Shells::refusal`]), or its daemon has no browser
    /// ([`rho_ui_core::DaemonInfo::has_browser`]).
    fn unavailable_now(
        &self,
        surface: Surface,
        workspaces: &Workspaces,
        cx: &App,
    ) -> Option<SharedString> {
        if surface == Surface::Terminal {
            return workspaces.terminal_refusal(&self.place.machine);
        }
        let view = self.view.upgrade()?;
        if surface == Surface::Browser && !view.read(cx).daemon().info().has_browser() {
            return Some(NO_BROWSER.into());
        }
        None
    }

    /// Why the session's runtime can't serve `surface`
    /// ([`SessionView::lacks`]).
    fn lacks(&self, surface: Surface, cx: &App) -> Option<SharedString> {
        self.view.upgrade()?.read(cx).lacks(surface)
    }

    /// The key a new tab of `surface` gets.
    pub(super) fn next_key(&mut self, surface: Surface) -> TabKey {
        let number = match surface {
            Surface::Terminal => {
                self.next_terminal += 1;
                self.next_terminal - 1
            }
            Surface::SideChat => {
                self.next_side_chat += 1;
                self.next_side_chat - 1
            }
            Surface::Custom => {
                self.next_custom += 1;
                self.next_custom - 1
            }
            Surface::PullRequest
            | Surface::Background
            | Surface::Diff
            | Surface::Files
            | Surface::Agents
            | Surface::Brief
            | Surface::Memory
            | Surface::Shared
            | Surface::Browser
            | Surface::Context
            | Surface::History => 1,
        };
        TabKey { surface, number }
    }

    /// Shows tab `key`, scrolled into view even if it showed already, as
    /// the user may have scrolled it away.
    pub(super) fn show(&mut self, key: TabKey) {
        self.active = Some(key);
        if self.agents_offered == AgentsOffer::Automatic {
            self.agents_offered = AgentsOffer::Chosen;
        }
        self.in_view.set(None);
    }

    /// Adds `tab` at the end.
    pub(super) fn push(&mut self, tab: Tab) {
        if tab.key().surface == Surface::Agents {
            self.agents_offered = AgentsOffer::Chosen;
        }
        self.browser_offered |= tab.key().surface == Surface::Browser;
        self.tabs.push(tab);
    }

    /// The header's `tabs`, one for each of [`Self::tabs`], in a row that
    /// scrolls when they don't fit, fading at an edge that cuts them off.
    /// The selected one scrolls into view as it is picked, moves, or gets
    /// less room, however that comes about; between, the user scrolls.
    pub(super) fn scroller(
        &self,
        tabs: Vec<impl IntoElement>,
        cx: &Context<'_, RightPanel>,
    ) -> impl IntoElement {
        let panel = cx.entity_id();
        let selected = self.active.and_then(|key| Some((key, self.position(key)?)));
        let (scroll, in_view) = (self.scroll.clone(), Rc::clone(&self.in_view));
        let overflow = Rc::clone(&self.overflow);
        div()
            .min_w_0()
            // Kit's only row that fades where it is cut off.
            .child(
                AttachmentGroup::new("panel-tabs")
                    .track_scroll(&self.scroll)
                    .with_edge_fade(cx.theme().background)
                    .gap_1()
                    .py_0()
                    .children(tabs),
            )
            // After the row, so it reads where this frame laid the tabs out.
            .on_prepaint(move |_, window, _| {
                // Kit's fades read how far the row can scroll from the frame
                // before, so a change needs one more.
                let last = scroll.max_offset().x;
                if overflow.replace(last) != last {
                    window.on_next_frame(move |_, cx| cx.notify(panel));
                }
                let now = selected.and_then(|(key, index)| InView::of(key, index, &scroll));
                if in_view.replace(now) == now {
                    return;
                }
                let room = window.rem_size() * EDGE_FADE_REMS;
                let Some(offset) = now.map(|now| now.offset(&scroll, room)) else {
                    return;
                };
                if offset != scroll.offset().x {
                    scroll.set_offset(point(offset, Pixels::ZERO));
                    window.on_next_frame(move |_, cx| cx.notify(panel));
                }
            })
    }

    /// Takes the tabs whose keys `remove` picks out. If one was showing,
    /// the last tab left shows, or the list of surfaces when none is.
    pub(super) fn remove(&mut self, remove: impl Fn(TabKey) -> bool) {
        self.tabs.retain(|tab| !remove(tab.key()));
        self.spots.forget_tabs(&remove);
        if self.active.is_some_and(&remove) {
            self.active = self.tabs.last().map(Tab::key);
        }
    }

    /// Moves tab `key` to `index`, where a drag dropped it.
    pub(super) fn move_to(&mut self, key: TabKey, index: usize) {
        let Some(from) = self.position(key) else {
            return;
        };
        let tab = self.tabs.remove(from);
        self.tabs.insert(index.min(self.tabs.len()), tab);
    }
}
