//! The session's PRs, from the same snapshots as its sidebar mark, and
//! those of the sessions under it ([`super::tree`]). Only opening one asks
//! for detail.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    menu::{PopupMenu, PopupMenuItem},
    Icon, IconName, Selectable as _,
};
use gpui_kit::{Anchor, FocusHandle, WeakEntity};
use rho_ui_core::{
    session_list::{Check, Naming, Note, TreePr, Urgency},
    set_prs, LinkedPullRequest, PrKey, PullRequestLinkOrigin, PullRequestState, PullRequestTrouble,
    SessionPullRequests,
};

use super::{
    header::full_name,
    rows::{self, Row as ListRow, RowKeys},
    *,
};
use crate::{
    machines::MachineId,
    menus::DropdownMenu as _,
    pr_mark::{note_shown, state_shown},
    pull_requests::link_trouble,
    session_list::{Row, Status},
};

pub(super) struct ListPage {
    search: Entity<InputState>,
    _events: Subscription,
    pub(super) filters: Filters,
    pub(super) board: bool,
    pub(super) page: PageScroll,
    pub(super) keys: RowKeys,
    /// The folds the user opened.
    open: HashSet<ListFold>,
    /// Whether the search shows: once the list was longer than the panel, and
    /// from then on, so it doesn't go while the user types in it.
    has_search: bool,
    /// The PR Back came from, whose row the keyboard goes to.
    came_from: Option<PrKey>,
}

/// What a list or board over several sessions folds into a line.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum ListFold {
    /// The drafts that nothing blocks.
    Drafts,
    /// Those whose summary couldn't be read.
    Unread,
    /// The merged and closed ones of a workstream, by the session that
    /// heads it, or of all.
    Ended(SessionKey),
    /// Those of a lead's list that only folders have.
    EndedInFolder,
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
        menu = menu.check_side(gpui_kit::component::Side::Right);
        let choice = |label: &'static str, next: Self| {
            let view = view.clone();
            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    if let Some(pr_list) = &mut this.pr_list {
                        pr_list.filters = next;
                        cx.notify();
                    }
                });
            })
        };
        if agent == AgentLinks::Any || self.work.is_some() {
            menu = menu.label("Working status");
            for (label, stage, icon) in [
                ("Needs you", Work::NeedsYou, Lucide::CircleAlert),
                ("In progress", Work::InProgress, Lucide::CircleDashed),
                ("Finished", Work::Finished, Lucide::CircleCheck),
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
                    .icon(icon)
                    .checked(checked),
                );
            }
            menu = menu.separator();
        }
        menu = menu.label("Pull request");
        for status in GROUPS {
            let checked = self.status == Some(status);
            let (label, icon, _) = look(status, cx);
            menu = menu.item(
                choice(
                    label,
                    Self {
                        status: (!checked).then_some(status),
                        ..self
                    },
                )
                .icon(icon)
                .checked(checked),
            );
        }
        menu.separator().item(
            choice("Clear filters", Self::default())
                .icon(Lucide::X)
                .disabled(self == Self::default()),
        )
    }
}

impl ListPage {
    /// Gives the keyboard to `pr`'s row, once the list shows, or to the page
    /// if it has none.
    pub(super) fn return_from(&mut self, pr: &PullRequestId) {
        self.came_from = Some(PrKey::of(pr));
    }

    /// Follows [`Self::return_from`], once the rows are made.
    fn return_keyboard(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(pr) = self.came_from.take() {
            match self.keys.listed(&pr) {
                Some(row) => window.focus(&row, cx),
                None => self.page.focus(window, cx),
            }
        }
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, PullRequestSurface>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a PR"));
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
            has_search: false,
            came_from: None,
        }
    }

    /// What the search holds, as rows are matched with it.
    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_lowercase()
    }

    pub(super) fn is_open(&self, fold: &ListFold) -> bool {
        self.open.contains(fold)
    }

    pub(super) fn toggle(&mut self, fold: &ListFold) {
        if !self.open.remove(fold) {
            self.open.insert(fold.clone());
        }
    }

    /// How many of `found` are open, over the search, and one button for the
    /// rest: the filters, the board and linking, if `reading` allows it.
    fn controls(
        &self,
        found: &Found,
        reading: &Reading<'_>,
        inset: Rems,
        cx: &Context<'_, PullRequestSurface>,
    ) -> impl IntoElement {
        let (filters, board, agent) = (self.filters, self.board, found.agent);
        let view = cx.weak_entity();
        let links = reading.seen.asks();
        let active = filters != Filters::default();
        let label = if active {
            "Filter and more (filtered)"
        } else {
            "Filter and more"
        };
        let more = Button::new("pr-more")
            .ghost()
            .with_size(TOOL)
            .icon(Lucide::ListFilter)
            .selected(active)
            .accessibility_label(label)
            .tooltip(label)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                let switched = view.clone();
                let (layout, icon) = if board {
                    ("Show as list", Lucide::LayoutList)
                } else {
                    ("Show as board", Lucide::Columns2)
                };
                let menu = filters.menu(menu, &view, agent, cx).separator().item(
                    PopupMenuItem::new(layout)
                        .icon(icon)
                        .on_click(move |_, _, cx| {
                            let _ = switched.update(cx, |this, cx| {
                                if let Some(pr_list) = &mut this.pr_list {
                                    pr_list.board = !board;
                                    cx.notify();
                                }
                            });
                        }),
                );
                if !links {
                    return menu;
                }
                let linked = view.clone();
                menu.item(
                    PopupMenuItem::new("Link a pull request")
                        .icon(Lucide::Link)
                        .on_click(move |_, window, cx| {
                            let _ = linked.update(cx, |this, cx| this.start_linking(window, cx));
                        }),
                )
            });
        v_flex()
            .flex_shrink_0()
            .child(
                h_flex()
                    .h_10()
                    .pl(inset)
                    // Its icon ends 5 px before the button does.
                    .pr(rems(inset.0 - 0.3125))
                    .child(div().flex_1().children(
                        (found.open > 0).then(|| quiet(format!("{} open", found.open), cx)),
                    ))
                    .child(more),
            )
            .when(self.has_search, |this| {
                this.child(
                    div().id("pr-search").test_support().px(inset).pb_2().child(
                        Input::new(&self.search)
                            .aria_label("Find a PR")
                            .small()
                            .prefix(Icon::new(IconName::Search).small())
                            .cleanable(true),
                    ),
                )
            })
    }

    /// `list`, which has the search show once it is longer than its page.
    fn finds_when_long(&self, list: Div, cx: &Context<'_, PullRequestSurface>) -> Div {
        let (scroll, view) = (self.page.scroll.clone(), cx.weak_entity());
        // After the page, whose layout tells.
        list.on_prepaint(move |_, window, _| {
            if scroll.max_offset().y > Pixels::ZERO {
                window.on_next_frame(move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if let Some(pr_list) = &mut this.pr_list {
                            pr_list.has_search = true;
                            cx.notify();
                        }
                    });
                });
            }
        })
    }
}

impl PullRequestSurface {
    pub(super) fn list_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let mut pr_list = self
            .pr_list
            .take()
            .unwrap_or_else(|| ListPage::new(window, cx));
        pr_list.keys.follow(window);
        let top = pr_list.page.back_to_top(window, cx);
        let query = pr_list.query(cx);
        let prs = self.prs.read(cx);
        let reading = prs.listing(&self.session);
        let set = prs.of(&self.session);
        let tree = self.tree(cx);
        // A folder's pull requests are listed as a tree's: most pressing
        // first, each naming its repository, with those that ended folded.
        let found = if tree.is_lone() && !holds_repos(set) {
            self.own_list(&pr_list, &query, window, cx)
        } else {
            self.tree_list(&pr_list, &tree, &query, window, cx)
        };
        let inset = self.inset(cx);
        let links = reading.seen.asks();
        let is_empty = matches!(found.list, Listed::Nothing(Nothing::Unlinked, _));
        let controls = (!is_empty).then(|| {
            pr_list
                .controls(&found, &reading, inset, cx)
                .into_any_element()
        });
        let decides = !pr_list.has_search && !found.is_loading;
        let content = match found.list {
            Listed::Rows(list) => {
                let results = div().id("pr-results").test_support().child(list);
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(pr_list.page.page(results, top))
                    .when(decides, |this| pr_list.finds_when_long(this, cx))
                    .into_any_element()
            }
            Listed::Nothing(why, missing) => v_flex()
                .flex_1()
                .child(empty(
                    why,
                    set,
                    &reading,
                    &self.session.machine,
                    (is_empty && links).then(|| link_button(cx)),
                    cx,
                ))
                .children(missing)
                .into_any_element(),
        };
        let trouble = reading.trouble.map(|why| {
            div()
                .px(inset)
                .pt_2()
                .child(Alert::warning("trouble", why).small())
        });
        let view = self
            .measured(v_flex(), cx)
            .id("pr-overview")
            .test_support()
            .size_full()
            .children(controls)
            .children(self.link_form(cx))
            .children(trouble)
            .child(content)
            .into_any_element();
        pr_list.return_keyboard(window, cx);
        self.pr_list = Some(pr_list);
        view
    }

    /// The PRs of the panel's session, as one with no other under it shows
    /// them.
    fn own_list(
        &self,
        pr_list: &ListPage,
        query: &str,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> Found {
        let set = self.prs.read(cx).of(&self.session);
        let mut prs: Vec<_> = set
            .into_iter()
            .flat_map(set_prs)
            .map(|pr| TreePr::new(0, pr))
            .collect();
        let list = self.sidebar.read(cx).list();
        let work = list.row(&self.session).map(Work::of);
        let all = prs.clone();
        prs.retain(|pr| pr_list.shows(pr, query, || work));
        let list = if prs.is_empty() {
            Listed::Nothing(Nothing::of(all.len()), None)
        } else if pr_list.board {
            let header = |_, _, line: Div| (line.px_1().into_any_element(), true);
            let card = |pr: &TreePr<'_>| {
                let row = self.own_row(*pr, Shape::Card, pr_list, cx);
                card(&row, &self.under_way, cx)
            };
            Listed::Rows(board(&prs, card, header, self.inset(cx), cx))
        } else {
            let rows = prs
                .iter()
                .map(|pr| self.own_row(*pr, Shape::Row, pr_list, cx))
                .collect();
            Listed::Rows(
                div()
                    .px(row_inset(self.inset(cx)))
                    .pb_3()
                    .child(self.rows(rows, pr_list, window, cx))
                    .into_any_element(),
            )
        };
        Found::new(&all, list)
    }

    /// `pr`, one of the panel's session's.
    fn own_row<'a>(
        &'a self,
        pr: TreePr<'a>,
        shape: Shape,
        pr_list: &ListPage,
        cx: &App,
    ) -> PrRow<'a> {
        PrRow {
            pr,
            session: &self.session,
            naming: Naming::Full,
            whose: None,
            shape,
            focus: pr_list.keys.of(PrKey::of(pr.id), cx),
        }
    }

    /// `rows` of the list, of which only those in view are laid out where
    /// their heights are known without.
    pub(super) fn rows(
        &self,
        rows: Vec<PrRow<'_>>,
        pr_list: &ListPage,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        // Those that say why they couldn't be read are of any height.
        let is_even = rows.iter().all(|row| row.pr.summary.is_some());
        let drawn = rows.into_iter().map(|row| ListRow {
            title: title(&row.pr).to_owned().into(),
            element: card(&row, &self.under_way, cx).into_any_element(),
            focus: row.focus,
        });
        if is_even {
            let scroll = &pr_list.page.scroll;
            let rows = pr_list.keys.rows(drawn.collect(), scroll, window);
            return rows.into_any_element();
        }
        v_flex()
            .children(drawn.map(|row| row.element))
            .into_any_element()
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
        Self::follow(id, None, failed, read, land, window, cx);
        cx.notify();
    }
}

/// The space at the sides of the rows, which pad themselves by 8 px for
/// their fill on hover, where the rest has `inset`.
pub(super) fn row_inset(inset: Rems) -> Rems {
    rems(inset.0 - 0.5)
}

/// The PRs a list is of, and those it lists.
pub(super) struct Found {
    agent: AgentLinks,
    /// How many are open, drafts too, whether they are listed or not.
    open: usize,
    /// Whether the summaries of some are on their way.
    is_loading: bool,
    list: Listed,
}

impl Found {
    /// `list`, of `all`.
    pub(super) fn new(all: &[TreePr<'_>], list: Listed) -> Self {
        let is_open = |pr: &&TreePr<'_>| {
            matches!(
                group(pr),
                Some(PullRequestState::Open | PullRequestState::Draft)
            )
        };
        Self {
            agent: AgentLinks::of(all.iter().filter_map(|pr| pr.link)),
            open: all.iter().filter(is_open).count(),
            is_loading: (all.iter()).any(|pr| pr.standing.urgency == Urgency::Loading),
            list,
        }
    }
}

/// What the list lists, under its controls.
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

impl ListPage {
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
enum AgentLinks {
    Any,
    Absent,
}

impl AgentLinks {
    fn of<'a>(mut links: impl Iterator<Item = &'a LinkedPullRequest>) -> Self {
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

/// Whether reading a link again may end `trouble`: not a pause, which ends
/// by itself, nor one a newer rho sends.
pub(super) fn retry_helps(trouble: &PullRequestTrouble) -> bool {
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
    /// Beside its state's icon, with its note, name and session on one line.
    Row,
    /// In a lane that says its state, too narrow for all that: its session
    /// has a line of its own.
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
    pub(super) focus: FocusHandle,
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

/// What a row says under its title: its `note`, its name and, where there is
/// room, whose it is.
fn under_title(
    row: &PrRow<'_>,
    note: Option<(&'static str, Lucide, Hsla)>,
    whose: Option<SharedString>,
    cx: &App,
) -> Div {
    let pr = row.pr;
    let is_stale = pr.summary.is_some() && pr.link.is_some_and(|link| link.trouble.is_some());
    let name = match row.naming {
        Naming::Number => format!("#{}", pr.id.number),
        Naming::Repository => format!("{} #{}", pr.id.name, pr.id.number),
        Naming::Full => full_name(pr.id),
    };
    h_flex()
        .w_full()
        .min_w_0()
        .gap_x_3()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .when(row.shape == Shape::Card, gpui_kit::Styled::flex_wrap)
        .children(
            note.map(|(words, _, color)| div().flex_shrink_0().text_color(color).child(words)),
        )
        .child(
            div()
                .min_w_0()
                // Beside a session's name, that one gives way.
                .when(row.naming != Naming::Full, gpui_kit::Styled::flex_shrink_0)
                .truncate()
                .child(name),
        )
        .when(is_stale, |this| {
            this.child(div().flex_shrink_0().child("Stale"))
        })
        .children(whose.map(|whose| div().min_w_0().truncate().child(whose)))
}

/// What a PR's row says in full, with whose it is on a line of its own.
fn label(row: &PrRow<'_>, state: &str, note: Option<&str>, why: Option<&str>) -> String {
    let pr = &row.pr;
    let mut label = format!("{}  {} · {state}", full_name(pr.id), title(pr));
    for words in note.into_iter().chain(why) {
        label.push_str(" · ");
        label.push_str(words);
    }
    if let Some(whose) = &row.whose {
        label.push('\n');
        label.push_str(whose);
    }
    label
}

/// A PR's row, which opens it: its title, on two lines if it needs them, over
/// its note and name. Checks that passed go unsaid. One whose summary couldn't
/// be read says why, over Retry where that may help: beside it, a narrow
/// panel would leave the reason a word or two a line.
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
    let (state, icon, color) = look(group(&pr), cx);
    let title = title(&pr);
    let trouble = pr.link.and_then(|link| link.trouble.as_ref());
    let why = pr
        .link
        .and_then(|link| link_trouble(link, &session.machine));
    let note = (pr.standing.note)
        .filter(|note| *note != Note::Checks(Check::Passed))
        .map(|note| note_shown(note, theme));
    let label = label(row, state, note.map(|(words, ..)| words), why.as_deref());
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
    let under = under.map(|whose| div().truncate().text_xs().text_color(muted).child(whose));
    let text = v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            // Cut at one line, titles lose what they are about.
            div()
                .w_full()
                .text_size(rows::TITLE_SIZE)
                .line_height(rows::TITLE_LINE)
                .text_left()
                .whitespace_normal()
                .line_clamp(2)
                .text_ellipsis()
                .child(title.to_owned()),
        )
        .children(under)
        .child(under_title(row, note, beside, cx))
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
        });
    let icon = (shape == Shape::Row).then(|| {
        h_flex()
            .flex_shrink_0()
            .w(rows::ICON)
            .h(rows::TITLE_LINE)
            .child(Icon::new(icon).small().text_color(color))
    });
    let open = Button::new(SharedString::from(format!("pr-{}/{id}", id.host)))
        .ghost()
        .h_auto()
        .w_full()
        .min_w_0()
        .px_2()
        .py_2p5()
        .rounded(theme.radius)
        .track_focus(&row.focus)
        .accessibility_label(label.replace('\n', " · "))
        .tooltip(label)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(rows::AFTER_ICON)
                .children(icon)
                .child(text),
        )
        .on_click(cx.listener({
            let session = session.clone();
            move |this, _, _, cx| this.pick_of(&session, &id, cx)
        }));
    // Under the text, past the icon a row has.
    let before_text = match shape {
        Shape::Row => rems(0.5 + rows::ICON.0 + rows::AFTER_ICON.0),
        Shape::Card => rems(0.5),
    };
    v_flex()
        .w_full()
        .rounded(theme.radius)
        .child(open)
        .children(retry.map(|retry| h_flex().pl(before_text).pb_2p5().child(retry)))
}

/// A board of `prs`, each drawn by `card`: a lane for each state one is
/// in. `header` makes a lane's of its state, how many it holds and the line
/// that says both, and tells whether the lane is open.
pub(super) fn board(
    prs: &[TreePr<'_>],
    card: impl Fn(&TreePr<'_>) -> Div,
    header: impl Fn(StatusGroup, usize, Div) -> (AnyElement, bool),
    inset: Rems,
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
        .px(inset)
        .pb_3()
        .gap_3()
        .children(lanes)
        .into_any_element()
}

/// Whether a session with `set` works in a folder that holds repositories.
fn holds_repos(set: Option<&SessionPullRequests>) -> bool {
    set.is_some_and(|set| !set.repos.is_empty())
}

/// What shows in place of rows, for `why`, in the panel of a session with
/// `set`.
fn empty(
    why: Nothing,
    set: Option<&SessionPullRequests>,
    reading: &crate::pull_requests::Reading<'_>,
    machine: &MachineId,
    link: Option<AnyElement>,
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
            Seen::Pr(_) | Seen::Nothing(_) if holds_repos(set) => (
                "pr-empty",
                "No pull requests on the branches of this folder's repositories".into(),
            ),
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
        // Its sentence takes two lines.
        .when(holds_repos(set), gpui_kit::Styled::text_center)
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(Lucide::GitPullRequest).large())
        .child(text)
        .children(update)
        .children(link)
        .into_any_element()
}
