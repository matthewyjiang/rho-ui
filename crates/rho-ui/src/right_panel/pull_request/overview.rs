//! The session's PRs, from the same snapshots as its sidebar mark, and
//! those of the sessions under it ([`super::tree`]). Only opening one asks
//! for detail.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    Icon, IconName, Selectable as _,
};
use gpui_kit::{Anchor, FocusHandle, Focusable as _, WeakEntity};
use rho_ui_core::{
    session_list::{Check, Naming, Note, TreePr, Urgency},
    set_prs, LinkedPullRequest, PrKey, PullRequestLinkOrigin, PullRequestState, PullRequestTrouble,
};

use super::{header::full_name, rows::RowKeys, *};
use crate::{
    design::{CHROME, TOOL},
    machines::MachineId,
    pr_mark::state_shown,
    pull_requests::link_trouble,
    session_list::{Row, Status},
};

pub(super) struct Overview {
    search: Entity<InputState>,
    _events: Subscription,
    pub(super) filters: Filters,
    pub(super) board: bool,
    pub(super) page: PageScroll,
    pub(super) keys: RowKeys,
    /// The folds the user opened.
    open: HashSet<Fold>,
}

/// What a list or board over several sessions folds into a line.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Fold {
    /// The drafts that nothing blocks.
    Drafts,
    /// Those whose summary couldn't be read.
    Unread,
    /// The merged and closed ones of a workstream, by the session that
    /// heads it, or of all.
    Ended(SessionKey),
    /// A board's lane.
    Lane(StatusGroup),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Filters {
    pub(super) work: Option<Work>,
    pub(super) status: Option<StatusGroup>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Work {
    NeedsYou,
    InProgress,
    Finished,
}

impl Work {
    pub(super) fn of(row: &Row) -> Self {
        match row.status() {
            Some(Status::NeedsYou(_) | Status::CantRestore) => Self::NeedsYou,
            // Done for the user to read, and its pull request goes on.
            Some(Status::Done) if row.watching => Self::InProgress,
            None | Some(Status::Done | Status::Ended(_)) => Self::Finished,
            Some(
                Status::Working(_)
                | Status::Watching
                | Status::Failed
                | Status::Queued(_)
                | Status::Asking
                | Status::Background,
            ) => Self::InProgress,
        }
    }
}

pub(super) type StatusGroup = Option<PullRequestState>;
pub(super) const GROUPS: [StatusGroup; 5] = [
    Some(PullRequestState::Open),
    Some(PullRequestState::Draft),
    Some(PullRequestState::Merged),
    Some(PullRequestState::Closed),
    None,
];

pub(super) fn look(status: StatusGroup, cx: &App) -> (&'static str, Lucide, gpui_kit::Hsla) {
    status.map_or(
        (
            "Unknown",
            Lucide::CircleQuestionMark,
            cx.theme().muted_foreground,
        ),
        |state| state_shown(state, cx.theme()),
    )
}

impl Filters {
    fn menu(
        self,
        mut menu: PopupMenu,
        view: &WeakEntity<PullRequestSurface>,
        agent: AgentLinks,
        cx: &App,
    ) -> PopupMenu {
        let choice = |label: &'static str, next: Self| {
            let view = view.clone();
            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    if let Some(overview) = &mut this.overview {
                        overview.filters = next;
                        cx.notify();
                    }
                });
            })
        };
        if agent == AgentLinks::Any || self.work.is_some() {
            menu = menu.label("Working status");
            for (label, stage) in [
                ("Needs you", Work::NeedsYou),
                ("In progress", Work::InProgress),
                ("Finished", Work::Finished),
            ] {
                let checked = self.work == Some(stage);
                menu = menu.item(
                    choice(
                        label,
                        Self {
                            work: (!checked).then_some(stage),
                            ..self
                        },
                    )
                    .checked(checked),
                );
            }
            menu = menu.separator();
        }
        menu = menu.label("Pull request");
        for status in GROUPS {
            let checked = self.status == Some(status);
            menu = menu.item(
                choice(
                    look(status, cx).0,
                    Self {
                        status: (!checked).then_some(status),
                        ..self
                    },
                )
                .checked(checked),
            );
        }
        menu.separator()
            .item(choice("Clear filters", Self::default()).disabled(self == Self::default()))
    }
}

impl Overview {
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.search.focus_handle(cx), cx);
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, PullRequestSurface>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a linked PR"));
        let events = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            search,
            _events: events,
            filters: Filters::default(),
            board: false,
            page: PageScroll::new(cx.entity_id(), cx),
            keys: RowKeys::default(),
            open: HashSet::new(),
        }
    }

    /// What the search holds, as rows are matched with it.
    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_lowercase()
    }

    pub(super) fn is_open(&self, fold: &Fold) -> bool {
        self.open.contains(fold)
    }

    pub(super) fn toggle(&mut self, fold: &Fold) {
        if !self.open.remove(fold) {
            self.open.insert(fold.clone());
        }
    }

    fn controls(
        &self,
        agent: AgentLinks,
        cx: &Context<'_, PullRequestSurface>,
    ) -> impl IntoElement {
        let filters = self.filters;
        let view = cx.weak_entity();
        let active = filters != Filters::default();
        let label = if active {
            "Filter pull requests (active)"
        } else {
            "Filter pull requests"
        };
        let (icon, switch) = if self.board {
            (Lucide::LayoutList, "Switch to list view")
        } else {
            (Lucide::Columns2, "Switch to board view")
        };
        h_flex()
            .px_3()
            .py_2()
            .gap_1()
            .flex_shrink_0()
            .child(
                div()
                    .id("pr-search")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .mr_1()
                    .child(
                        Input::new(&self.search)
                            .aria_label("Find a linked PR")
                            .small()
                            .prefix(Icon::new(IconName::Search).small())
                            .cleanable(true),
                    ),
            )
            .child(
                Button::new("pr-filter")
                    .ghost()
                    .with_size(CHROME)
                    .icon(Lucide::ListFilter)
                    .selected(active)
                    .accessibility_label(label)
                    .tooltip(label)
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                        filters.menu(menu, &view, agent, cx)
                    }),
            )
            .child(
                Button::new("pr-layout")
                    .ghost()
                    .with_size(CHROME)
                    .icon(icon)
                    .accessibility_label(switch)
                    .tooltip(switch)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(overview) = &mut this.overview {
                            overview.board = !overview.board;
                            cx.notify();
                        }
                    })),
            )
    }
}

impl PullRequestSurface {
    pub(super) fn overview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let mut overview = self
            .overview
            .take()
            .unwrap_or_else(|| Overview::new(window, cx));
        overview.keys.follow(window);
        let top = overview.page.back_to_top(window, cx);
        let query = overview.query(cx);
        let prs = self.prs.read(cx);
        let reading = prs.reading(&Shown {
            session: self.session.clone(),
            which: Which::Branch,
        });
        let tree = self.tree(cx);
        let (agent, list) = if tree.is_lone() {
            self.own_list(&overview, &query, cx)
        } else {
            self.tree_list(&overview, &tree, &query, cx)
        };
        let content = match list {
            Listed::Rows(list) => overview
                .page
                .page(div().id("pr-results").test_support().child(list), top)
                .into_any_element(),
            Listed::Nothing(why, missing) => v_flex()
                .flex_1()
                .child(empty(why, &reading, &self.session.machine, cx))
                .children(missing)
                .into_any_element(),
        };
        let view = v_flex()
            .id("pr-overview")
            .test_support()
            .size_full()
            .child(overview.controls(agent, cx))
            .children(self.link_form(cx))
            .when_some(reading.trouble, |this, why| {
                this.child(Alert::warning("trouble", why).small())
            })
            .child(content)
            .when(reading.seen.asks(), |this| {
                this.child(
                    h_flex()
                        .flex_shrink_0()
                        .px_3()
                        .py_2()
                        .child(link_button(cx)),
                )
            })
            .into_any_element();
        self.overview = Some(overview);
        view
    }

    /// The PRs of the panel's session, as one with no other under it shows
    /// them.
    fn own_list(
        &self,
        overview: &Overview,
        query: &str,
        cx: &Context<'_, Self>,
    ) -> (AgentLinks, Listed) {
        let set = self.prs.read(cx).of(&self.session);
        let mut prs: Vec<_> = set
            .into_iter()
            .flat_map(set_prs)
            .map(|pr| TreePr::new(0, pr))
            .collect();
        let list = self.sidebar.read(cx).list();
        let work = list.row(&self.session).map(Work::of);
        let agent = AgentLinks::of(prs.iter().filter_map(|pr| pr.link));
        let count = prs.len();
        prs.retain(|pr| overview.shows(pr, query, || work));
        let row = |pr: &TreePr<'_>| {
            let row = PrRow {
                pr: *pr,
                session: &self.session,
                naming: Naming::Full,
                whose: None,
                shape: Shape::Row,
                focus: None,
            };
            card(&row, &self.under_way, cx)
        };
        let list = if prs.is_empty() {
            Listed::Nothing(Nothing::of(count), None)
        } else if overview.board {
            let header = |_, _, line: Div| (line.px_1().into_any_element(), true);
            Listed::Rows(board(&prs, row, header, cx))
        } else {
            Listed::Rows(
                v_flex()
                    .px_2()
                    .children(prs.iter().map(row))
                    .into_any_element(),
            )
        };
        (agent, list)
    }

    /// Has the daemon of `session` read its linked PR `id`, whose summary
    /// it couldn't, again.
    fn retry(
        &mut self,
        session: SessionKey,
        id: PullRequestId,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.pr_mut(&id).retrying = true;
        let shown = Shown {
            session,
            which: Which::Linked(id.clone()),
        };
        let read = self.prs.update(cx, |prs, cx| prs.read_again(shown, cx));
        let failed = format!("Couldn't read {}", full_name(&id));
        let of = id.clone();
        let land = move |this: &mut Self, _, _: &mut Window, _: &mut Context<'_, Self>| {
            this.pr_mut(&of).retrying = false;
        };
        Self::follow(id, failed, read, land, window, cx);
        cx.notify();
    }
}

/// What the overview lists, under its search.
pub(super) enum Listed {
    Rows(AnyElement),
    /// Nothing, and the line that says what isn't listed.
    Nothing(Nothing, Option<AnyElement>),
}

/// Why it lists nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Nothing {
    /// There is no PR.
    Unlinked,
    /// The search and filters match none.
    Unmatched,
}

impl Nothing {
    /// Why nothing shows of `count` PRs.
    pub(super) fn of(count: usize) -> Self {
        if count == 0 {
            Self::Unlinked
        } else {
            Self::Unmatched
        }
    }
}

impl Overview {
    /// Whether `pr` matches the search for `query` and the filters, where
    /// its session's work stands at `work`.
    pub(super) fn shows(
        &self,
        pr: &TreePr<'_>,
        query: &str,
        work: impl FnOnce() -> Option<Work>,
    ) -> bool {
        self.filters.status.is_none_or(|status| group(pr) == status)
            && (query.is_empty()
                || format!("{}/{} {}", pr.id.host, pr.id, title(pr))
                    .to_lowercase()
                    .contains(query))
            && self
                .filters
                .work
                .is_none_or(|stage| pr.link.is_some_and(agent_link) && work() == Some(stage))
    }
}

/// Whether an agent links any of the PRs, for which there is a working
/// status to filter by.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AgentLinks {
    Any,
    Absent,
}

impl AgentLinks {
    pub(super) fn of<'a>(mut links: impl Iterator<Item = &'a LinkedPullRequest>) -> Self {
        if links.any(agent_link) {
            Self::Any
        } else {
            Self::Absent
        }
    }
}

fn agent_link(link: &LinkedPullRequest) -> bool {
    link.watched || link.origin == PullRequestLinkOrigin::Agent
}

fn group(pr: &TreePr<'_>) -> StatusGroup {
    pr.summary
        .map(|pr| pr.state)
        .filter(|state| GROUPS.contains(&Some(*state)))
}

fn title<'a>(pr: &TreePr<'a>) -> &'a str {
    match pr.summary {
        Some(summary) => &summary.title,
        None if pr.standing.urgency == Urgency::Unread => "Summary unavailable",
        None => "Loading summary…",
    }
}

/// How a PR's row says `note`, its checks in the Agents tab's words.
fn note_shown(note: Note, cx: &App) -> (&'static str, Lucide, gpui_kit::Hsla) {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    match note {
        Note::Checks(Check::Failing) => ("CI failing", Lucide::CircleX, theme.danger),
        Note::Checks(Check::Running) => ("CI running", Lucide::CircleDashed, muted),
        Note::Checks(Check::Passed) => ("CI passed", Lucide::CircleCheck, theme.success),
        Note::Checks(Check::Unknown) => ("CI unknown", Lucide::CircleQuestionMark, muted),
        Note::Conflicts => ("Conflicts", Lucide::GitMergeConflict, theme.warning),
        Note::Ready => ("Ready to merge", Lucide::GitMerge, theme.success),
    }
}

/// Whether reading a link again may end `trouble`: not a pause, which ends
/// by itself, nor one a newer rho sends.
fn retry_helps(trouble: &PullRequestTrouble) -> bool {
    matches!(
        trouble,
        PullRequestTrouble::NotInstalled
            | PullRequestTrouble::NoForge { .. }
            | PullRequestTrouble::SignedOut { .. }
            | PullRequestTrouble::NotFound { .. }
            | PullRequestTrouble::Failed { .. }
    )
}

/// How a PR's row is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    /// Its state, name, note and session on one line.
    Row,
    /// In a lane that says its state, too narrow for all that: its session
    /// has a line of its own, and its note wraps.
    Card,
}

/// A PR as a list or board shows it.
pub(super) struct PrRow<'a> {
    pub(super) pr: TreePr<'a>,
    /// The session it opens and is read through.
    pub(super) session: &'a SessionKey,
    pub(super) naming: Naming,
    /// The session or workstream it is of, where that isn't clear.
    pub(super) whose: Option<SharedString>,
    pub(super) shape: Shape,
    /// Its keyboard focus, where the list keeps it.
    pub(super) focus: Option<FocusHandle>,
}

/// Has a row's PR read again.
fn retry_button(
    session: &SessionKey,
    id: &PullRequestId,
    under_way: &HashMap<PrKey, PrState>,
    cx: &Context<'_, PullRequestSurface>,
) -> Button {
    let retrying = under_way.get(&PrKey::of(id)).is_some_and(|pr| pr.retrying);
    let (session, id) = (session.clone(), id.clone());
    Button::new(SharedString::from(format!("pr-retry-{}/{id}", id.host)))
        .outline()
        .with_size(TOOL)
        .label("Retry")
        .loading(retrying)
        .on_click(cx.listener(move |this, _, window, cx| {
            this.retry(session.clone(), id.clone(), window, cx);
        }))
}

/// A row's state, name and `note`.
fn state_line(
    row: &PrRow<'_>,
    note: Option<(&'static str, Lucide, gpui_kit::Hsla)>,
    cx: &App,
) -> Div {
    let PrRow { pr, shape, .. } = *row;
    let (_, icon, color) = look(group(&pr), cx);
    let is_stale = pr.summary.is_some() && pr.link.is_some_and(|link| link.trouble.is_some());
    let name = match row.naming {
        Naming::Number => format!("#{}", pr.id.number),
        Naming::Repository => format!("{} #{}", pr.id.name, pr.id.number),
        Naming::Full => full_name(pr.id),
    };
    h_flex()
        .gap_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .map(|this| match shape {
            Shape::Row => {
                this.child(Icon::new(icon).small().text_color(color).flex_shrink_0())
                    .child(
                        div()
                            .min_w_0()
                            // Beside a session's name, that one gives way.
                            .when(row.naming != Naming::Full, gpui_kit::Styled::flex_shrink_0)
                            .truncate()
                            .child(name),
                    )
            }
            Shape::Card => this
                .flex_wrap()
                .gap_x_2()
                .child(div().min_w_0().truncate().child(name)),
        })
        .when_some(note, |this, (words, icon, color)| {
            this.when(shape == Shape::Row, |this| this.child("·"))
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1()
                        .text_color(color)
                        .child(Icon::new(icon).xsmall())
                        .child(words),
                )
        })
        .when(is_stale, |this| this.child("· Stale"))
}

/// A PR's row, which opens it: its title, state, name and note. One whose
/// summary couldn't be read says why, beside Retry where that may help.
pub(super) fn card(
    row: &PrRow<'_>,
    under_way: &HashMap<PrKey, PrState>,
    cx: &Context<'_, PullRequestSurface>,
) -> Div {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let PrRow {
        pr, session, shape, ..
    } = *row;
    let id = pr.id.clone();
    let (state, ..) = look(group(&pr), cx);
    let title = title(&pr);
    let trouble = pr.link.and_then(|link| link.trouble.as_ref());
    let why = pr
        .link
        .and_then(|link| link_trouble(link, &session.machine));
    let note = pr.standing.note.map(|note| note_shown(note, cx));
    let mut label = format!("{}  {title} · {state}", full_name(&id));
    if let Some((words, ..)) = note {
        label.push_str(" · ");
        label.push_str(words);
    }
    if let Some(why) = &why {
        label.push_str(" · ");
        label.push_str(why);
    }
    if let Some(whose) = &row.whose {
        label.push('\n');
        label.push_str(whose);
    }
    let unread = why.filter(|_| pr.summary.is_none());
    let retry = trouble
        .filter(|_| unread.is_some())
        .is_some_and(retry_helps)
        .then(|| retry_button(session, &id, under_way, cx));
    let whose = row.whose.clone();
    let (beside, under) = match shape {
        Shape::Row => (whose, None),
        Shape::Card => (None, whose),
    };
    let line = state_line(row, note, cx).when_some(beside, |this, whose| {
        this.w_full()
            .min_w_0()
            .child("·")
            .child(div().min_w_0().truncate().child(whose))
    });
    let under = under.map(|whose| div().truncate().text_xs().text_color(muted).child(whose));
    let open = Button::new(SharedString::from(format!("pr-{}/{id}", id.host)))
        .ghost()
        .h_auto()
        .flex_1()
        .min_w_0()
        .px_2()
        .py_2()
        .rounded(theme.radius)
        .when_some(row.focus.as_ref(), Button::track_focus)
        .accessibility_label(label.replace('\n', " · "))
        .tooltip(label)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .child(div().text_sm().truncate().child(title.to_owned()))
                .children(under)
                .child(line)
                .when_some(unread, |this, why| {
                    this.child(
                        div()
                            .w_full()
                            .whitespace_normal()
                            .text_left()
                            .text_xs()
                            .text_color(muted)
                            .child(why),
                    )
                }),
        )
        .on_click(cx.listener({
            let session = session.clone();
            move |this, _, _, cx| this.pick_of(&session, &id, cx)
        }));
    h_flex()
        .w_full()
        .gap(space::SIBLING)
        .rounded(theme.radius)
        .child(open)
        .children(retry.map(|retry| div().flex_shrink_0().pr_2().child(retry)))
}

/// A board of `prs`, each drawn by `card`: a lane for each state one is
/// in. `header` makes a lane's of its state, how many it holds and the line
/// that says both, and tells whether the lane is open.
pub(super) fn board(
    prs: &[TreePr<'_>],
    card: impl Fn(&TreePr<'_>) -> Div,
    header: impl Fn(StatusGroup, usize, Div) -> (AnyElement, bool),
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let lanes = GROUPS.into_iter().filter_map(|status| {
        let held: Vec<_> = prs.iter().filter(|pr| group(pr) == status).collect();
        if held.is_empty() {
            return None;
        }
        let line = h_flex()
            .w_full()
            .gap_2()
            .text_xs()
            .child(look(status, cx).0)
            .child(quiet(held.len().to_string(), cx));
        let (header, is_open) = header(status, held.len(), line);
        let cards = held.into_iter().filter(|_| is_open);
        Some(
            v_flex()
                .min_w_0()
                .flex_grow(1.)
                .flex_basis(rems(12.))
                .rounded(theme.radius)
                .bg(theme.muted)
                .p_2()
                .gap_2()
                .child(header)
                .children(cards.map(|pr| card(pr).bg(theme.background))),
        )
    });
    h_flex()
        .id("pr-board")
        .test_support()
        .flex_wrap()
        .items_stretch()
        .px_3()
        .pb_3()
        .gap_3()
        .children(lanes)
        .into_any_element()
}

fn empty(
    why: Nothing,
    reading: &crate::pull_requests::Reading<'_>,
    machine: &MachineId,
    cx: &App,
) -> AnyElement {
    let unlinked = why == Nothing::Unlinked;
    let update = (unlinked && matches!(reading.seen, Seen::Unserved(_)))
        .then(|| UpdateRho::new("pull-request", machine));
    let (id, text): (_, SharedString) = if unlinked {
        match &reading.seen {
            Seen::Disconnected(why) | Seen::Unserved(why) => ("pull-request-unserved", why.clone()),
            _ if reading.trouble.is_some() => {
                ("pr-unavailable", "Pull requests unavailable".into())
            }
            Seen::Looking => ("pr-looking", "Looking for a pull request…".into()),
            Seen::Pr(_) | Seen::Nothing(_) => ("pr-empty", "No linked pull requests".into()),
        }
    } else {
        ("pr-no-match", "No matching pull requests".into())
    };
    v_flex()
        .id(id)
        .test_support()
        .aria_label(text.clone())
        .flex_1()
        .justify_center()
        .items_center()
        .gap_2()
        .px_3()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(Lucide::GitPullRequest).large())
        .child(text)
        .children(update)
        .into_any_element()
}
