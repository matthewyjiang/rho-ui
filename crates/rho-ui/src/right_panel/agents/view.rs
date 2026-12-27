//! The Agents surface's view: it reads the sidebar's rows and the PRs each
//! time it draws, and keeps its folded part's state.

mod keys;
mod lead;

use self::keys::RowId;
use super::parts::{ask_row, header_type, part, part_header, part_rows, row};
use super::{Agent, Part, Stage};
use crate::right_panel::{message, Surface};
use rho_ui_core::{Kind, PullRequestId};
use std::collections::HashSet;

use crate::{
    fold::Folding,
    in_view::InView,
    logos,
    machines::SessionKey,
    pr_mark::state_icon,
    pull_requests::PullRequests,
    row_keys::{self, RowCursor},
    session_list::{AskLine, Progress, Rollup, Row, Says, SessionList, Stream},
    sidebar::{self, SidebarEvent, SidebarView},
    work::Disclosure,
};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{AccordionTrigger, ScrollBounce, TestSupportExt as _};
use gpui_kit::component::{
    button::Button, scroll::ScrollableElement as _, v_flex, ActiveTheme as _, GlobalState, Icon,
    IconName, InteractiveElementExt as _, Sizable as _, Size, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, ClickEvent, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Window,
};

/// Something a part lists: a row the keyboard goes to, or a plain line.
struct Item {
    /// What the row is, and its accessible name.
    row: Option<(RowId, SharedString)>,
    /// Whether it sits in under the row above it.
    nested: bool,
    element: AnyElement,
}

impl Item {
    fn row(id: RowId, name: SharedString, element: impl IntoElement) -> Self {
        Self {
            row: Some((id, name)),
            nested: false,
            element: element.into_any_element(),
        }
    }

    fn line(element: impl IntoElement) -> Self {
        Self {
            row: None,
            nested: false,
            element: element.into_any_element(),
        }
    }

    fn nested(self) -> Self {
        Self {
            nested: true,
            ..self
        }
    }
}

/// Each part's rows, from the session's children as they are now.
#[derive(Default)]
struct Rows {
    needs_you: Vec<Item>,
    workstreams: Vec<Item>,
    in_progress: Vec<Item>,
    /// The leads a lead started, which are no agents of its own.
    leads: Vec<Item>,
    /// A bot's channels, which are never finished.
    channels: Vec<Item>,
    finished: Vec<Item>,
    /// How many agents and workstreams are finished, workers aside.
    finished_count: usize,
}

impl Rows {
    /// The parts that hold any, in the order they show. The keyboard passes
    /// by a session only another machine's daemon lists, which can't open.
    fn parts(self, list: &SessionList) -> Vec<(Part, Vec<Item>)> {
        let opens = |id: &RowId| {
            let row = id.session().and_then(|id| list.row(id));
            !row.is_some_and(Row::only_heard)
        };
        let mut parts = [
            (Part::NeedsYou, self.needs_you),
            (Part::Workstreams, self.workstreams),
            (Part::InProgress, self.in_progress),
            (Part::Leads, self.leads),
            (Part::Channels, self.channels),
            (Part::Finished, self.finished),
        ];
        for item in parts.iter_mut().flat_map(|(_, items)| items) {
            item.row.take_if(|(id, _)| !opens(id));
        }
        let shown = parts.into_iter().filter(|(_, items)| !items.is_empty());
        shown.collect()
    }

    fn push(&mut self, stage: Stage, row: Item) {
        match stage {
            Stage::NeedsYou => self.needs_you.push(row),
            Stage::InProgress => self.in_progress.push(row),
            Stage::Finished => {
                self.finished_count += 1;
                self.finished.push(row);
            }
        }
    }
}

/// The Agents surface of [`RightPanel`], for one session.
pub(in crate::right_panel) struct AgentsSurface {
    session: SessionKey,
    /// The session's kind: a lead's surface lists its tree.
    kind: Kind,
    /// Lists the session's children, and opens them.
    sidebar: Entity<SidebarView>,
    prs: Entity<PullRequests>,
    /// Whether the finished part shows its rows. It lives as long as its
    /// tab: the panel keeps a session's tabs while the app runs, unless the
    /// user closes one.
    finished: Disclosure,
    filters: lead::Filters,
    board: bool,
    /// Kept here, as Kit's own scroll area forgets where it was while
    /// another session's panel shows.
    scroll: InView<RowId>,
    /// The row the keyboard is at.
    cursor: RowCursor<RowId>,
    /// The rows it walks, as last drawn.
    walked: Vec<RowId>,
    _subscriptions: [Subscription; 2],
}

impl AgentsSurface {
    pub(in crate::right_panel) fn new(
        session: SessionKey,
        kind: Kind,
        sidebar: Entity<SidebarView>,
        prs: Entity<PullRequests>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let subscriptions = [
            cx.observe(&sidebar, |_, _, cx| cx.notify()),
            cx.observe(&prs, |_, _, cx| cx.notify()),
        ];
        Self {
            session,
            kind,
            sidebar,
            prs,
            finished: Disclosure::Folded,
            filters: lead::Filters::default(),
            board: false,
            scroll: InView::default(),
            cursor: RowCursor::new(cx),
            walked: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    /// What its tab says: "Agents", and how many there are once there are
    /// any, as "Agents · 5".
    pub(in crate::right_panel) fn label(&self, cx: &App) -> SharedString {
        let base = Surface::Agents.label();
        match self
            .sidebar
            .read(cx)
            .list()
            .agents_of(&self.session)
            .count()
        {
            0 => base.into(),
            count => format!("{base} · {count}").into(),
        }
    }

    /// The session's kind is decided as `kind`, after this tab opened
    /// taking it for a plain session.
    pub(in crate::right_panel) fn set_kind(&mut self, kind: Kind, cx: &mut Context<'_, Self>) {
        self.kind = kind;
        cx.notify();
    }

    /// Opens session `id`, as a sidebar row does: a subagent under its
    /// parent.
    fn open_session(&self, id: &SessionKey, cx: &mut Context<'_, Self>) {
        self.sidebar.update(cx, |sidebar, cx| sidebar.open(id, cx));
    }

    /// Opens session `id`, as its row does, with its pull request `pr`
    /// showing in its panel.
    fn open_pull_request(&self, id: &SessionKey, pr: &PullRequestId, cx: &mut Context<'_, Self>) {
        let (id, pr) = (id.clone(), pr.clone());
        self.sidebar
            .update(cx, |_, cx| cx.emit(SidebarEvent::PullRequest { id, pr }));
    }

    /// What session `id` comes to, `rollup`, in its row `row_id`, if it says
    /// anything. The number it says, `pr`'s, opens that pull request; Tab
    /// goes to it from the row the keyboard is at.
    fn rollup(
        &self,
        id: &SessionKey,
        row_id: &SharedString,
        rollup: Rollup,
        pr: Option<PullRequestId>,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let here = self.cursor.at() == Some(&RowId::Session(id.clone()));
        let id = id.clone();
        let open = pr.map(|pr| {
            let open = cx.listener(move |this, _: &ClickEvent, _, cx| {
                // The row under it opens the session.
                cx.stop_propagation();
                this.open_pull_request(&id, &pr, cx);
            });
            move |button: Button| button.tab_stop(here).on_click(open)
        });
        sidebar::rollup_line(row_id, rollup, open, cx.theme())
    }

    /// What `rollup` says of `agent`, in its row or card `row_id`.
    fn agent_state(
        &self,
        agent: &Agent,
        rollup: Rollup,
        row_id: &SharedString,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let pr = agent.pr.as_ref().map(|pr| pr.id.clone());
        self.rollup(&agent.id, row_id, rollup, pr, cx)
    }

    /// `agent`'s row: how it ends, its title, what it runs in, and what it
    /// is doing, as a child's row in the sidebar says them. It opens the
    /// agent.
    fn render_agent(&self, agent: &Agent, cx: &Context<'_, Self>) -> Item {
        let row_id = SharedString::from(format!("agents-item-{}", agent.id));
        let ends = sidebar::ends_mark(&row_id, agent.child.role(), cx.theme()).into_any_element();
        let marks = logos::runtime_mark(&row_id, agent.runtime, Size::XSmall, cx)
            .map(IntoElement::into_any_element)
            .into_iter()
            .collect();
        let state = self.agent_state(agent, agent.rollup, &row_id, cx);
        let id = agent.id.clone();
        let row = row(&row_id, ends, agent.title.clone(), marks, state, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)));
        Item::row(RowId::Session(agent.id.clone()), agent.title.clone(), row)
    }
}

impl AgentsSurface {
    /// Each part's rows. A lead's surface lists its tree: the requests
    /// under it that wait on the person, its workstreams, and its own
    /// subagents by stage. Its board has a card for each session instead,
    /// which holds its requests, down to its workstreams' workers, and for any
    /// under those that waits on the person. Another session's lists its
    /// children by stage.
    fn rows(&self, cx: &Context<'_, Self>) -> Rows {
        let prs = self.prs.read(cx);
        let list = self.sidebar.read(cx).list();
        let mut rows = Rows::default();
        let lead = self.kind == Kind::Lead;
        let tree = lead.then(|| list.lead_tree(&self.session)).flatten();
        if let Some(tree) = &tree {
            let streams = tree.active.iter().chain(&tree.done);
            if self.board {
                let mut carded = HashSet::new();
                let family = streams.flat_map(|stream| {
                    let workers = stream.workers.iter().copied();
                    std::iter::once(stream.row).chain(workers)
                });
                // One too deep in the tree for these still waits for the person.
                for ix in family.chain(tree.waiting.iter().copied()) {
                    if !carded.insert(ix) {
                        continue;
                    }
                    let row = list.row_at(ix);
                    if let Some(agent) =
                        Agent::of(list, row, prs).filter(|agent| self.filters.matches(agent, prs))
                    {
                        // The lead's own don't say that they are under it.
                        let parent = row.folds_under().filter(|id| **id != self.session);
                        let parent = parent.and_then(|id| list.row(id));
                        rows.push(agent.stage(), self.card(&agent, row, parent, cx));
                    }
                }
            } else {
                let asks = tree.asks.iter().filter(|line| {
                    !self.filters.active()
                        || Agent::of(list, list.row_at(line.row), prs)
                            .is_some_and(|agent| self.filters.matches(&agent, prs))
                });
                rows.needs_you
                    .extend(asks.map(|&line| Self::render_ask(list, line, cx)));
                for stream in streams {
                    let head = list.row_at(stream.row);
                    let items = self.stream_rows(list, stream, prs, cx);
                    // Folded, a session under it that needs the user would be out
                    // of sight.
                    let needed = std::iter::once(&stream.row)
                        .chain(&stream.workers)
                        .filter_map(|&ix| list.agent_counts(&list.row_at(ix).id))
                        .any(|under| under.waiting > 0);
                    if head.finished() && !needed && !items.is_empty() && !self.filters.active() {
                        rows.finished_count += 1;
                        rows.finished.extend(items);
                    } else {
                        rows.workstreams.extend(items);
                    }
                }
            }
        }
        for row in list.agents_of(&self.session) {
            if tree.is_some() && !row.is_delegated() {
                continue;
            }
            if let Some(agent) =
                Agent::of(list, row, prs).filter(|agent| !lead || self.filters.matches(agent, prs))
            {
                let item = if lead && self.board {
                    self.card(&agent, row, None, cx)
                } else {
                    self.render_agent(&agent, cx)
                };
                match agent.stage() {
                    Stage::InProgress | Stage::Finished if row.is_channels() => {
                        rows.channels.push(item);
                    }
                    stage => rows.push(stage, item),
                }
            }
        }
        if lead && !self.board && !self.filters.active() {
            let leads = list.leads_started_by(&self.session);
            rows.leads
                .extend(leads.map(|row| self.lead_row(list, row, prs, cx)));
        }
        rows
    }

    /// The row of `lead`, which this lead started: its title and what it
    /// comes to. It opens the lead.
    fn lead_row(
        &self,
        list: &SessionList,
        lead: &Row,
        prs: &PullRequests,
        cx: &Context<'_, Self>,
    ) -> Item {
        let row_id = SharedString::from(format!("agents-item-{}", lead.id));
        let glyph = glyph_mark(sidebar::LEAD_ICON, cx);
        let rollup = list.session_rollup(lead, sidebar::pr_state(prs, &lead.id));
        let pr = prs.mark(&lead.id).map(|mark| mark.pr.id.clone());
        let state = self.rollup(&lead.id, &row_id, rollup, pr, cx);
        let id = lead.id.clone();
        let title = SharedString::from(lead.display_title());
        let row = row(&row_id, glyph, title.clone(), Vec::new(), state, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)));
        Item::row(RowId::Session(lead.id.clone()), title, row)
    }

    /// A request under the lead that waits on the person: the question over
    /// who asks. It opens the asking session.
    fn render_ask(list: &SessionList, line: AskLine, cx: &Context<'_, Self>) -> Item {
        let asker = list.row_at(line.row);
        let row_id = SharedString::from(format!("agents-ask-{}-{}", asker.id, line.ask));
        let question = sidebar::question(list, asker, &asker.asks[line.ask]);
        let id = asker.id.clone();
        let who = asker.display_title().into();
        let row = ask_row(&row_id, question.clone(), who, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)));
        Item::row(
            RowId::Ask(asker.id.clone(), asker.asks[line.ask].id()),
            question,
            row,
        )
    }

    /// `stream`'s row, its rollup at its right, then its workers' rows, set
    /// in under it, each with its PR's number and what it comes to.
    fn stream_rows(
        &self,
        list: &SessionList,
        stream: &Stream,
        prs: &PullRequests,
        cx: &Context<'_, Self>,
    ) -> Vec<Item> {
        let theme = cx.theme();
        let head = list.row_at(stream.row);
        let matches = |row| {
            !self.filters.active()
                || Agent::of(list, row, prs).is_some_and(|agent| self.filters.matches(&agent, prs))
        };
        let mut workers = stream
            .workers
            .iter()
            .map(|&ix| list.row_at(ix))
            .filter(|row| matches(row))
            .peekable();
        let head_row = if matches(head) {
            let linked = list.linked_rollup(stream, |id| prs.of(id));
            let mark = prs.mark(&head.id);
            // Its branch can have a pull request that nothing linked.
            let unlinked = linked.says == Some(Says::Idle) && mark.is_some();
            let (rollup, pr) = if self.filters.active() || unlinked {
                let pr = mark.map(|mark| mark.pr.id.clone());
                (
                    list.session_rollup(head, sidebar::pr_state(prs, &head.id)),
                    pr,
                )
            } else {
                let links = prs.of(&head.id).map_or(&[][..], |set| &set.linked);
                let shown = links
                    .iter()
                    .find(|link| linked.progress == Some(Progress::Pr(link.id.number)));
                (linked, shown.map(|link| link.id.clone()))
            };
            let glyph = glyph_mark(sidebar::stream_glyph(stream.kind), cx);
            self.tree_row(head, glyph, rollup, pr, cx)
        } else if workers.peek().is_some() {
            Item::line(
                div()
                    .px_2()
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(head.display_title())),
            )
        } else {
            return Vec::new();
        };
        let workers = workers.map(|worker| {
            let (lead, pr) = match prs.mark(&worker.id) {
                Some(mark) => (
                    state_icon(&mark, theme).into_any_element(),
                    Some(mark.pr.id.clone()),
                ),
                None => (glyph_mark(Lucide::Circle, cx), None),
            };
            let rollup = Rollup {
                // Its row leads with it.
                state: None,
                ..list.session_rollup(worker, sidebar::pr_state(prs, &worker.id))
            };
            self.tree_row(worker, lead, rollup, pr, cx).nested()
        });
        std::iter::once(head_row).chain(workers).collect()
    }

    /// `session`'s row in a lead's tree: `lead`, its title and the runtime
    /// it runs on, and its `rollup` at its right, whose number is `pr`'s. It
    /// opens the session.
    fn tree_row(
        &self,
        session: &Row,
        lead: AnyElement,
        rollup: Rollup,
        pr: Option<PullRequestId>,
        cx: &Context<'_, Self>,
    ) -> Item {
        let row_id = SharedString::from(format!("agents-item-{}", session.id));
        let state = self.rollup(&session.id, &row_id, rollup, pr, cx);
        let marks = logos::runtime_mark(&row_id, session.runtime, Size::XSmall, cx)
            .map(IntoElement::into_any_element)
            .into_iter()
            .chain(sidebar::progress_mark(&row_id, rollup, cx.theme()))
            .collect();
        let id = session.id.clone();
        let title = SharedString::from(session.display_title());
        let row = row(&row_id, lead, title.clone(), marks, state, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)));
        Item::row(RowId::Session(session.id.clone()), title, row)
    }
}

impl AgentsSurface {
    /// "› Finished · 12": the finished part's header over its `count`
    /// rows, which a click, or Enter at it, opens or folds.
    fn render_fold(&self, count: usize, cx: &Context<'_, Self>) -> Item {
        let open = self.finished.is_open();
        let label = SharedString::from(format!("{} · {count}", Part::Finished.label()));
        let chevron = if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let foreground = cx.theme().foreground;
        let view = cx.weak_entity();
        let header = AccordionTrigger::new(Part::Finished.id())
            .open(open)
            .aria_label(label.clone())
            .h_flex()
            .gap_1()
            .cursor_pointer()
            .hover(move |style| style.text_color(foreground))
            // As Kit's Button does: a press doesn't start selecting text.
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                GlobalState::suppress_text_selection(cx);
            })
            .child(Icon::new(chevron).xsmall())
            .child(label.clone())
            .on_change(move |_, _, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.finished.toggle();
                    cx.notify();
                });
            });
        Item::row(RowId::Finished, label, header_type(header, cx))
    }
}

impl AgentsSurface {
    /// The parts that hold any rows, and the header the finished one folds
    /// under. A filter and the board show it whole, with none.
    fn parts(&self, cx: &Context<'_, Self>) -> (Vec<(Part, Vec<Item>)>, Option<Item>) {
        let rows = self.rows(cx);
        let whole = self.kind == Kind::Lead && (self.filters.active() || self.board);
        let folds = rows.finished_count > 0 && !whole;
        let fold = folds.then(|| self.render_fold(rows.finished_count, cx));
        (rows.parts(self.sidebar.read(cx).list()), fold)
    }

    fn content(&mut self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        self.follow_keyboard(window);
        let was = self.cursor.at().cloned();
        let (mut parts, mut fold) = self.parts(cx);
        self.follow_rows(&parts, fold.as_ref());
        if self.cursor.at() != was.as_ref() {
            // The highlighted row left: the one in its place has the Tab
            // stop its pull request's number is.
            (parts, fold) = self.parts(cx);
        }
        let lead = self.kind == Kind::Lead;
        if parts.is_empty() {
            return message(
                if lead && self.filters.active() {
                    "No matching agents"
                } else {
                    "No agents yet"
                },
                None,
            );
        }
        let parts = parts.into_iter().map(|(shown, items)| {
            let items = items.into_iter().map(|item| self.draw(item, cx));
            (shown, items.collect::<Vec<_>>())
        });
        if lead && self.board {
            return self.scrolled(lead::board(parts, cx), window, cx);
        }
        let parts = parts.map(|(shown, rows)| {
            let id = shown.id();
            if let Some(header) = fold.take_if(|_| shown == Part::Finished) {
                let rows = part_rows(id, self.finished, |_, _| rows);
                // For the arrows to scroll to a row as soon as it shows.
                let rows = rows.when(self.cursor.has_keyboard(), Folding::at_once);
                part(self.draw(header, cx), rows)
            } else {
                let header = part_header(id, shown.label(), cx);
                part(header, part_rows(id, Disclosure::Open, |_, _| rows))
            }
        });
        let list = v_flex()
            .id("agents")
            .test_support()
            .gap_4()
            .px_4()
            .py_3()
            .children(parts);
        self.scrolled(list, window, cx)
    }

    /// `item` as its part shows it: a row the keyboard goes to says where
    /// it is drawn, and is highlighted while the keyboard is at it.
    fn draw(&self, item: Item, cx: &Context<'_, Self>) -> AnyElement {
        let element = match item.row {
            Some((id, name)) => {
                let row = v_flex()
                    .id(id.element_id())
                    .aria_label(name)
                    // Said here, as the highlighted row is what is read out.
                    // Its outline has room around the chevron, which still
                    // lines up with the other parts' headers.
                    .when(id == RowId::Finished, |row| {
                        let open = self.finished.is_open();
                        row.aria_expanded(open).px_1().mx_neg_1()
                    })
                    .child(item.element);
                let row = self.scroll.note(row, id.clone());
                self.cursor.mark(row, &id, cx).into_any_element()
            }
            None => item.element,
        };
        if item.nested {
            div().pl(rems(NEST_REMS)).child(element).into_any_element()
        } else {
            element
        }
    }

    /// `list`, which the keyboard walks, scrolling under Kit's scrollbar: its
    /// `overflow_y_scrollbar` taken apart, to keep the scroll handle.
    fn scrolled(
        &self,
        list: impl StatefulInteractiveElement + IntoElement,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let scroll = &self.scroll.scroll;
        let list = list.aria_label(Surface::Agents.label());
        let list = self.cursor.list(list, Self::row_key, window, cx);
        let area = div()
            .id("agents-scroll")
            .size_full()
            .track_scroll(scroll)
            .overflow_y_scroll()
            .lock_scroll_axis()
            .child(list);
        let bounce = (ElementId::View(cx.entity_id()), "agents-bounce");
        // Around the list, for Escape on a pull request's number too.
        row_keys::leaves(div())
            .relative()
            .size_full()
            .child(ScrollBounce::new(bounce, scroll, area))
            .vertical_scrollbar(scroll)
            .into_any_element()
    }
}

impl Render for AgentsSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let content = self.content(window, cx);
        if self.kind != Kind::Lead {
            return content;
        }
        v_flex()
            .size_full()
            .child(self.controls(cx))
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }
}

/// `glyph`, small and muted, to lead a row.
fn glyph_mark(glyph: Lucide, cx: &App) -> AnyElement {
    div()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(glyph).xsmall())
        .into_any_element()
}

/// How far a worker's row sits in from its workstream's.
const NEST_REMS: f32 = 1.25;
