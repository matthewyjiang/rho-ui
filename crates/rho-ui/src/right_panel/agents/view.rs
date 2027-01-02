//! The Agents surface's view: it reads the sidebar's rows and the PRs each
//! time it draws, and keeps its folded part's state.

mod board;
mod controls;
mod keys;
mod search;

use self::keys::RowId;
use super::parts::{ask_row, header_type, part_header, part_rows, row};
use super::{part_id, stages, Agent};
use crate::right_panel::{
    message,
    tabs::{AgentsOffer, TabKey},
    Family, RightPanel, Surface,
};
use rho_ui_core::PullRequestId;
use std::collections::HashSet;

use crate::{
    fold::Folding,
    in_view::InView,
    logos,
    machines::SessionKey,
    pr_mark::state_icon,
    pull_requests::PullRequests,
    row_keys::{self, RowCursor},
    session_list::{
        AgentsLine, AgentsPart, LeadTree, Progress, Rollup, Row, Says, SessionList, Stage, Stages,
        Status, Stream,
    },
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

impl RightPanel {
    /// Leads and bots start with Agents. Other sessions get it once the
    /// sidebar lists their first child, even before their agent is known.
    pub(in crate::right_panel) fn offer_agents(&mut self, cx: &mut Context<'_, Self>) {
        let sidebar = self.sidebar.read(cx);
        let due: Vec<_> = self
            .sets
            .iter()
            .filter(|(_, set)| set.agents_offered == AgentsOffer::Pending)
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
                    set.agents_offered = AgentsOffer::Automatic;
                }
            }
        }
        self.sync_shown(cx);
        cx.notify();
    }
}

/// Something a part lists: a row the keyboard goes to, or a plain line.
struct Item {
    /// What the row is, and its accessible name.
    row: Option<(RowId, SharedString)>,
    /// How many levels it sits in under its ancestors.
    depth: usize,
    element: AnyElement,
}

impl Item {
    fn row(id: RowId, name: SharedString, element: impl IntoElement) -> Self {
        Self {
            row: Some((id, name)),
            depth: 0,
            element: element.into_any_element(),
        }
    }

    fn line(element: impl IntoElement) -> Self {
        Self {
            row: None,
            depth: 0,
            element: element.into_any_element(),
        }
    }

    fn nested(self) -> Self {
        Self {
            depth: self.depth + 1,
            ..self
        }
    }
}

/// These rows cannot open. Looking them up one by one would scan the
/// entire sidebar for each card, even those outside the viewport.
fn heard_only(list: &SessionList) -> HashSet<&SessionKey> {
    list.rows()
        .filter(|row| row.only_heard())
        .map(|row| &row.id)
        .collect()
}

/// Each part's rows, from the session's children as they are now.
#[derive(Default)]
struct Rows {
    /// The parts that hold any, in the order they show.
    parts: Vec<(AgentsPart, Vec<Item>)>,
    /// How many agents and workstreams are finished, workers aside.
    finished_count: usize,
}

/// A lead's own subagents are separate from its workstream tree.
fn delegated<'a>(list: &'a SessionList, lead: &'a Row) -> impl Iterator<Item = &'a Row> {
    list.agents_of(&lead.id).filter(|row| row.is_delegated())
}

/// The Agents surface of [`RightPanel`], for one session.
pub(in crate::right_panel) struct AgentsSurface {
    session: SessionKey,
    /// The session's kind: a lead's surface lists its tree.
    kind: Family,
    /// Lists the session's children, and opens them.
    sidebar: Entity<SidebarView>,
    prs: Entity<PullRequests>,
    /// Whether the finished part shows its rows. It lives as long as its
    /// tab: the panel keeps a session's tabs while the app runs, unless the
    /// user closes one.
    finished: Disclosure,
    filters: controls::Filters,
    search: Option<search::Search>,
    board: Option<board::Board>,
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
        kind: Family,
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
            filters: controls::Filters::default(),
            search: None,
            board: None,
            scroll: InView::default(),
            cursor: RowCursor::new(cx),
            walked: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Whether anything it lists waits for the user, a lead it started
    /// included.
    pub(in crate::right_panel) fn needs_you(&self, cx: &App) -> bool {
        let list = self.sidebar.read(cx).list();
        let waits = |row: &Row| matches!(row.status(), Some(Status::NeedsYou(_)));
        let waits_under = |lead: &SessionKey| {
            list.lead_tree(lead)
                .is_some_and(|tree| !tree.waiting.is_empty())
        };
        let own = if self.kind == Family::Lead {
            waits_under(&self.session)
        } else {
            list.agent_counts(&self.session)
                .is_some_and(|counts| counts.waiting > 0)
        };
        own || (self.kind.controls()
            && list.leads_started_by(&self.session).any(|lead| {
                waits(lead)
                    || (self.kind == Family::Bot
                        && (waits_under(&lead.id) || delegated(list, lead).any(waits)))
            }))
    }

    /// The session's kind is decided as `kind`, after this tab opened
    /// taking it for a plain session.
    pub(in crate::right_panel) fn set_kind(&mut self, kind: Family, cx: &mut Context<'_, Self>) {
        self.kind = kind;
        if !kind.controls() {
            self.board = None;
            self.search = None;
            self.filters = controls::Filters::default();
        }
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
    fn render_agent(&self, agent: &Agent, cx: &Context<'_, Self>) -> AnyElement {
        let row_id = SharedString::from(format!("agents-item-{}", agent.id));
        let ends = sidebar::ends_mark(&row_id, agent.child.role(), cx.theme()).into_any_element();
        let marks = logos::runtime_mark(&row_id, agent.runtime, Size::XSmall, cx)
            .map(IntoElement::into_any_element)
            .into_iter()
            .collect();
        let state = self.agent_state(agent, agent.rollup, &row_id, cx);
        let id = agent.id.clone();
        row(&row_id, ends, agent.title.clone(), marks, state, cx)
            .w_full()
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)))
            .into_any_element()
    }

    /// A broad search can uncover every finished child. Reserve each row's
    /// place for scrolling and the keyboard, but build only nearby controls.
    fn agent_item(&self, agent: Agent, cx: &Context<'_, Self>) -> Item {
        let id = RowId::Session(agent.id.clone());
        let title = agent.title.clone();
        if !self.kind.controls() {
            return Item::row(id, title, self.render_agent(&agent, cx));
        }
        let render = cx.processor(move |this, (), _, cx| this.render_agent(&agent, cx));
        let row = crate::decoded::near(move |window, cx| render((), window, cx))
            .w_full()
            .h(crate::design::LIST_ROW);
        Item::row(id, title, row)
    }
}

impl AgentsSurface {
    /// Each part's rows that the search and the filter keep. The keyboard
    /// passes by a session only another machine's daemon lists, which can't
    /// open.
    fn rows(&self, cx: &Context<'_, Self>) -> Rows {
        let prs = self.prs.read(cx);
        let list = self.sidebar.read(cx).list();
        let stages = stages(list, prs);
        let heard = heard_only(list);
        let mut rows = Rows::default();
        for (part, lines) in list.agents_parts(&self.session, &stages) {
            let mut items = Vec::new();
            for line in &lines {
                let mut shown = self.line_rows(list, line, prs, &stages, cx);
                if part == AgentsPart::Finished && !shown.is_empty() {
                    rows.finished_count += 1;
                }
                for item in &mut shown {
                    item.row
                        .take_if(|(id, _)| id.session().is_some_and(|id| heard.contains(id)));
                }
                items.append(&mut shown);
            }
            if !items.is_empty() {
                rows.parts.push((part, items));
            }
        }
        rows
    }

    /// What `line` shows: none where the search or the filter leaves it out.
    fn line_rows(
        &self,
        list: &SessionList,
        line: &AgentsLine<'_>,
        prs: &PullRequests,
        stages: &Stages<'_>,
        cx: &Context<'_, Self>,
    ) -> Vec<Item> {
        let filtered = |row| {
            Agent::of(list, row, prs, stages).filter(|agent| self.filters.matches(row, agent, prs))
        };
        match line {
            AgentsLine::Ask(row, ask) => {
                let passes = !self.filters.active() || filtered(row).is_some();
                let ask = passes.then(|| self.render_ask(list, row, *ask, cx));
                ask.flatten().into_iter().collect()
            }
            AgentsLine::Stream(stream) => self.stream_rows(list, stream, prs, stages, cx),
            AgentsLine::Agent(row) => filtered(row)
                .filter(|agent| self.matches(row, agent.rollup, cx))
                .map(|agent| self.agent_item(agent, cx))
                .into_iter()
                .collect(),
            AgentsLine::Lead(lead, under) => {
                let under: Vec<_> = under
                    .iter()
                    .flat_map(|line| self.line_rows(list, line, prs, stages, cx))
                    .collect();
                let rollup = || list.session_rollup(lead, sidebar::pr_state(prs, &lead.id));
                let passes = !self.filters.active() && self.matches(lead, rollup(), cx);
                if under.is_empty() && !passes {
                    return Vec::new();
                }
                std::iter::once(self.lead_row(list, lead, prs, cx))
                    .chain(under.into_iter().map(Item::nested))
                    .collect()
            }
        }
    }

    fn tree<'a>(&self, list: &'a SessionList) -> Option<std::borrow::Cow<'a, LeadTree>> {
        (self.kind == Family::Lead)
            .then(|| list.lead_tree(&self.session))
            .flatten()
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
        let pr = prs.mark(&lead.id).map(|mark| mark.id.clone());
        let state = self.rollup(&lead.id, &row_id, rollup, pr, cx);
        let id = lead.id.clone();
        let title = SharedString::from(lead.display_title());
        let row = row(&row_id, glyph, title.clone(), Vec::new(), state, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)));
        Item::row(RowId::Session(lead.id.clone()), title, row)
    }

    /// A request under the lead that waits on the person: the question over
    /// who asks. It opens the asking session.
    fn render_ask(
        &self,
        list: &SessionList,
        asker: &Row,
        ix: usize,
        cx: &Context<'_, Self>,
    ) -> Option<Item> {
        let row_id = SharedString::from(format!("agents-ask-{}-{ix}", asker.id));
        let question = sidebar::question(list, asker, &asker.asks[ix]);
        if !self.contains(&asker.display_title()) && !self.contains(&question) {
            return None;
        }
        let id = asker.id.clone();
        let who = asker.display_title().into();
        let row = ask_row(&row_id, question.clone(), who, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)));
        Some(Item::row(
            RowId::Ask(asker.id.clone(), asker.asks[ix].id()),
            question,
            row,
        ))
    }

    /// `stream`'s row, its rollup at its right, then its workers' rows, set
    /// in under it, each with its PR's number and what it comes to.
    fn stream_rows(
        &self,
        list: &SessionList,
        stream: &Stream,
        prs: &PullRequests,
        stages: &Stages<'_>,
        cx: &Context<'_, Self>,
    ) -> Vec<Item> {
        let theme = cx.theme();
        let head = list.row_at(stream.row);
        let passes = |row| {
            !self.filters.active()
                || Agent::of(list, row, prs, stages)
                    .is_some_and(|agent| self.filters.matches(row, &agent, prs))
        };
        let mut workers = stream
            .workers
            .iter()
            .map(|&ix| list.row_at(ix))
            .filter(|&row| passes(row))
            .map(|row| {
                (
                    row,
                    list.session_rollup(row, sidebar::pr_state(prs, &row.id)),
                )
            })
            .filter(|(row, rollup)| self.matches(row, *rollup, cx))
            .peekable();
        let linked = list.linked_rollup(stream, |id| prs.of(id));
        let mark = prs.mark(&head.id);
        // Its branch can have a pull request that nothing linked.
        let unlinked = linked.says == Some(Says::Idle) && mark.is_some();
        let (rollup, pr) = if self.filters.active() || unlinked {
            let pr = mark.map(|mark| mark.id.clone());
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
        let head_row = if passes(head) && self.matches(head, rollup, cx) {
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
        let workers = workers.map(|(worker, rollup)| {
            let (lead, pr) = match prs.mark(&worker.id) {
                Some(mark) => (
                    state_icon(mark, theme).into_any_element(),
                    Some(mark.id.clone()),
                ),
                None => (glyph_mark(Lucide::Circle, cx), None),
            };
            let rollup = Rollup {
                // Its row leads with it.
                state: None,
                ..rollup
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
        let label = SharedString::from(format!("{} · {count}", AgentsPart::Finished.label()));
        let chevron = if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let foreground = cx.theme().foreground;
        let view = cx.weak_entity();
        let header = AccordionTrigger::new(part_id(AgentsPart::Finished))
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
    /// under. A filter shows it whole, with none.
    fn parts(&self, cx: &Context<'_, Self>) -> (Vec<(AgentsPart, Vec<Item>)>, Option<Item>) {
        let rows = self.rows(cx);
        let whole = self.filtering();
        let folds = rows.finished_count > 0 && !whole;
        let fold = folds.then(|| self.render_fold(rows.finished_count, cx));
        (rows.parts, fold)
    }

    fn list(&mut self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let was = self.cursor.at().cloned();
        let (mut parts, mut fold) = self.parts(cx);
        self.follow_rows(&parts, fold.as_ref());
        if self.cursor.at() != was.as_ref() {
            // The highlighted row left: the one in its place has the Tab
            // stop its pull request's number is.
            (parts, fold) = self.parts(cx);
        }
        if parts.is_empty() {
            return self.empty();
        }
        let parts = parts.into_iter().map(|(shown, items)| {
            let rows = items.into_iter().map(|item| self.draw(item, cx)).collect();
            let id = part_id(shown);
            let (header, rows) =
                if let Some(header) = fold.take_if(|_| shown == AgentsPart::Finished) {
                    let rows = part_rows(id, self.finished, |_, _| rows);
                    // For the arrows to scroll to a row as soon as it shows.
                    let rows = rows.when(self.cursor.has_keyboard(), Folding::at_once);
                    (self.draw(header, cx), rows)
                } else {
                    let header = part_header(id, shown.label(), cx);
                    (
                        header,
                        part_rows(id, Disclosure::Open, |_, _| rows).at_once(),
                    )
                };
            let heading = div()
                .when(self.kind.controls(), |slot| slot.line_height(rems(1.)))
                .child(header);
            // The line already leaves 1.5–3.5 px below its ink at 100%.
            // Add 3 px before the first row’s hover area, even for Finished.
            v_flex()
                .gap(if self.kind.controls() {
                    rems(0.1875)
                } else {
                    rems(0.375)
                })
                .child(heading)
                .child(rows)
        });
        let list = v_flex()
            .id("agents")
            .test_support()
            .gap_4()
            .pb_3()
            .map(|list| {
                if self.kind.controls() {
                    list.px_3().pt_4()
                } else {
                    list.px_4().pt_3()
                }
            })
            .children(parts);
        self.scrolled(list, window, cx)
    }

    fn empty(&self) -> AnyElement {
        message(
            if self.filtering() {
                "No matching sessions"
            } else {
                "No agents yet"
            },
            None,
        )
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
        (0..item.depth).fold(element, |child, _| {
            div().pl(rems(NEST_REMS)).child(child).into_any_element()
        })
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
        if self.kind.controls() && self.search.is_none() {
            self.search = Some(search::Search::new(window, cx));
        }
        self.follow_keyboard(window, cx);
        let content = if self.board.is_some() {
            self.board(window, cx)
        } else {
            self.list(window, cx)
        };
        let Some(search) = &self.search else {
            return content;
        };
        v_flex()
            .size_full()
            .child(self.toolbar(search, window, cx))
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
