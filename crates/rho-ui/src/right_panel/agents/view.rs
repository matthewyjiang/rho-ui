//! The Agents surface's view: it reads the sidebar's rows and the PRs each
//! time it draws, and keeps its folded part's state.

mod lead;

use super::parts::{ask_row, header_type, part, part_header, question_text, row};
use super::{Agent, Part, Stage};
use crate::right_panel::{message, Surface};
use rho_ui_core::{Kind, PullRequestId};
use std::collections::HashSet;

use crate::{
    logos,
    machines::SessionKey,
    pr_mark::state_icon,
    pull_requests::PullRequests,
    session_list::{AskLine, Progress, Rollup, Row, SessionList, Stream},
    sidebar::{self, SidebarEvent, SidebarView},
    work::Disclosure,
};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{AccordionTrigger, ScrollBounce, TestSupportExt as _};
use gpui_kit::component::{
    scroll::ScrollableElement as _, v_flex, ActiveTheme as _, GlobalState, Icon, IconName,
    InteractiveElementExt as _, Sizable as _, Size, StyledExt as _, ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, ClickEvent, Context, ElementId, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window,
};

/// Each part's rows, from the session's children as they are now.
#[derive(Default)]
struct Rows {
    needs_you: Vec<AnyElement>,
    workstreams: Vec<AnyElement>,
    in_progress: Vec<AnyElement>,
    /// The leads a lead started, which are no agents of its own.
    leads: Vec<AnyElement>,
    finished: Vec<AnyElement>,
    /// How many agents and workstreams are finished, workers aside.
    finished_count: usize,
}

impl Rows {
    fn push(&mut self, stage: Stage, row: AnyElement) {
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

/// Whether a folded part shows its rows, and its header, a Tab stop. It
/// lives as long as its tab: the panel keeps a session's tabs while the app
/// runs, unless the user closes one.
struct Folded {
    shows: Disclosure,
    focus: FocusHandle,
}

impl Folded {
    fn new(cx: &mut Context<'_, AgentsSurface>) -> Self {
        Self {
            shows: Disclosure::Folded,
            focus: cx.focus_handle(),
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
    finished: Folded,
    filters: lead::Filters,
    board: bool,
    /// Kept here, as Kit's own scroll area forgets where it was while
    /// another session's panel shows.
    scroll: ScrollHandle,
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
            finished: Folded::new(cx),
            filters: lead::Filters::default(),
            board: false,
            scroll: ScrollHandle::new(),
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

    /// What session `id` comes to, `rollup`, in its row `row_id`. The number
    /// it says, `pr`'s, opens that pull request.
    fn rollup(
        id: &SessionKey,
        row_id: &SharedString,
        rollup: Rollup,
        pr: Option<PullRequestId>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let id = id.clone();
        let open = pr.map(|pr| {
            cx.listener(move |this, _: &ClickEvent, _, cx| this.open_pull_request(&id, &pr, cx))
        });
        sidebar::rollup_line(row_id, rollup, open, cx.theme())
    }

    fn agent_state(
        agent: &Agent,
        row_id: &SharedString,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        match &agent.pr {
            Some(pr) => {
                let id = Some(pr.id.clone());
                Some(Self::rollup(&agent.id, row_id, pr.rollup, id, cx))
            }
            None => agent
                .status
                .map(|status| sidebar::status_mark(row_id, status, cx.theme())),
        }
    }

    /// `agent`'s row: how it ends, its title, what it runs in, and what it
    /// is doing, as a child's row in the sidebar says them. It opens the
    /// agent.
    fn render_agent(agent: &Agent, cx: &Context<'_, Self>) -> AnyElement {
        let row_id = SharedString::from(format!("agents-item-{}", agent.id));
        let ends = sidebar::ends_mark(&row_id, agent.child.role(), cx.theme()).into_any_element();
        let marks = logos::runtime_mark(&row_id, agent.runtime, Size::XSmall, cx)
            .map(IntoElement::into_any_element)
            .into_iter()
            .collect();
        let state = Self::agent_state(agent, &row_id, cx);
        let id = agent.id.clone();
        row(&row_id, ends, agent.title.clone(), marks, state, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)))
            .into_any_element()
    }
}

impl AgentsSurface {
    /// Each part's rows. A lead's surface lists its tree: the requests
    /// under it that wait on the person, its workstreams, and its own
    /// subagents by stage. On its board, a waiting session's card holds its
    /// requests, and only a session with no card lists them apart. Another
    /// session's lists its children by stage.
    fn rows(&self, cx: &Context<'_, Self>) -> Rows {
        let prs = self.prs.read(cx);
        let list = self.sidebar.read(cx).list();
        let mut rows = Rows::default();
        let lead = self.kind == Kind::Lead;
        let tree = lead.then(|| list.lead_tree(&self.session)).flatten();
        if let Some(tree) = &tree {
            let carded: HashSet<usize> = tree
                .active
                .iter()
                .chain(&tree.done)
                .filter(|_| self.board)
                .flat_map(|stream| {
                    std::iter::once(stream.row).chain(stream.workers.iter().copied())
                })
                .collect();
            rows.needs_you.extend(
                tree.asks
                    .iter()
                    .filter(|line| !carded.contains(&line.row))
                    .filter(|line| {
                        !self.filters.active()
                            || Agent::of(list.row_at(line.row), prs)
                                .is_some_and(|agent| self.filters.matches(&agent, prs))
                    })
                    .map(|&line| self.render_ask(list, line, cx)),
            );
            for stream in tree.active.iter().chain(&tree.done) {
                let head = list.row_at(stream.row);
                if self.board {
                    for (row, parent) in std::iter::once((head, None)).chain(
                        stream
                            .workers
                            .iter()
                            .map(|&ix| (list.row_at(ix), Some(head))),
                    ) {
                        if let Some(agent) =
                            Agent::of(row, prs).filter(|agent| self.filters.matches(agent, prs))
                        {
                            rows.push(agent.stage(), Self::card(&agent, row, parent, cx));
                        }
                    }
                } else {
                    let items = self.stream_rows(list, stream, prs, cx);
                    if head.finished() && !items.is_empty() && !self.filters.active() {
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
                Agent::of(row, prs).filter(|agent| !lead || self.filters.matches(agent, prs))
            {
                let item = if lead && self.board {
                    Self::card(&agent, row, None, cx)
                } else {
                    Self::render_agent(&agent, cx)
                };
                rows.push(agent.stage(), item);
            }
        }
        if lead && !self.board && !self.filters.active() {
            let leads = list.leads_started_by(&self.session);
            rows.leads.extend(leads.map(|row| Self::lead_row(row, cx)));
        }
        rows
    }

    /// The row of `lead`, which this lead started: its title and what it
    /// does itself, whatever is under it. It opens the lead.
    fn lead_row(lead: &Row, cx: &Context<'_, Self>) -> AnyElement {
        let row_id = SharedString::from(format!("agents-item-{}", lead.id));
        let glyph = glyph_mark(sidebar::LEAD_ICON, cx);
        let state = lead
            .status()
            .map(|status| sidebar::status_mark(&row_id, status, cx.theme()));
        let id = lead.id.clone();
        let title = lead.display_title().into();
        row(&row_id, glyph, title, Vec::new(), state, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)))
            .into_any_element()
    }

    /// The finished part's header over its `count` rows, which fold away
    /// and back with it.
    fn render_folded(
        &self,
        count: usize,
        rows: Vec<AnyElement>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let header = self.render_fold(count, window, cx);
        part(Part::Finished.id(), header, self.finished.shows, |_, _| {
            rows
        })
    }

    /// A request under the lead that waits on the person: the question over
    /// who asks. It opens the asking session.
    fn render_ask(&self, list: &SessionList, line: AskLine, cx: &Context<'_, Self>) -> AnyElement {
        let asker = list.row_at(line.row);
        let row_id = SharedString::from(format!("agents-ask-{}-{}", asker.id, line.ask));
        let question = sidebar::question(&asker.asks[line.ask]);
        let id = asker.id.clone();
        ask_row(&row_id, question, asker.display_title().into(), cx)
            // Among the board's cards, it looks like one.
            .when(self.board, |row| row.py_2().bg(cx.theme().background))
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)))
            .into_any_element()
    }

    /// `stream`'s row, its rollup at its right, then its workers' rows, set
    /// in under it, each with its PR's number and what it comes to.
    fn stream_rows(
        &self,
        list: &SessionList,
        stream: &Stream,
        prs: &PullRequests,
        cx: &Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme();
        let head = list.row_at(stream.row);
        let matches = |row| {
            !self.filters.active()
                || Agent::of(row, prs).is_some_and(|agent| self.filters.matches(&agent, prs))
        };
        let mut workers = stream
            .workers
            .iter()
            .map(|&ix| list.row_at(ix))
            .filter(|row| matches(row))
            .peekable();
        let head_row = if matches(head) {
            let (rollup, pr) = if self.filters.active() {
                let pr = prs.mark(&head.id).map(|mark| mark.pr.id.clone());
                (head.rollup(sidebar::pr_state(prs, &head.id)), pr)
            } else {
                let rollup = list.linked_rollup(stream, |id| prs.of(id));
                let links = prs.of(&head.id).map_or(&[][..], |set| &set.linked);
                let shown = links
                    .iter()
                    .find(|link| rollup.progress == Some(Progress::Pr(link.id.number)));
                (rollup, shown.map(|link| link.id.clone()))
            };
            let glyph = glyph_mark(sidebar::stream_glyph(stream.kind), cx);
            Self::tree_row(head, glyph, rollup, pr, cx)
        } else if workers.peek().is_some() {
            div()
                .px_2()
                .truncate()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(head.display_title()))
                .into_any_element()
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
            let rollup = worker.rollup(sidebar::pr_state(prs, &worker.id));
            let row = Self::tree_row(worker, lead, rollup, pr, cx);
            div().pl(rems(NEST_REMS)).child(row).into_any_element()
        });
        std::iter::once(head_row).chain(workers).collect()
    }

    /// `session`'s row in a lead's tree: `lead`, its title and the runtime
    /// it runs on, and its `rollup` at its right, whose number is `pr`'s. It
    /// opens the session.
    fn tree_row(
        session: &Row,
        lead: AnyElement,
        rollup: Rollup,
        pr: Option<PullRequestId>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let row_id = SharedString::from(format!("agents-item-{}", session.id));
        let state = Self::rollup(&session.id, &row_id, rollup, pr, cx);
        let marks = logos::runtime_mark(&row_id, session.runtime, Size::XSmall, cx)
            .map(IntoElement::into_any_element)
            .into_iter()
            .collect();
        let id = session.id.clone();
        row(
            &row_id,
            lead,
            session.display_title().into(),
            marks,
            Some(state),
            cx,
        )
        .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)))
        .into_any_element()
    }
}

impl AgentsSurface {
    /// "› Finished · 12": the finished part's header over its `count`
    /// rows, which a click, or Enter or Space while it has the keyboard,
    /// opens or folds.
    fn render_fold(&self, count: usize, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let Folded { shows, focus } = &self.finished;
        let open = shows.is_open();
        let label = format!("{} · {count}", Part::Finished.label());
        let chevron = if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let foreground = cx.theme().foreground;
        let view = cx.weak_entity();
        let header = AccordionTrigger::new(Part::Finished.id())
            .open(open)
            .track_focus(focus)
            .tab_index(0)
            .aria_label(label.clone())
            .h_flex()
            .gap_1()
            // The focus ring hugs the label, with room around it, and the
            // label lines up with the other parts' headers.
            .self_start()
            .px_1()
            .ml_neg_1()
            .rounded(cx.theme().radius)
            .cursor_pointer()
            .hover(move |style| style.text_color(foreground))
            // As Kit's Button does: a press neither moves the keyboard here
            // nor starts selecting text, so only Tab focuses the header.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                GlobalState::suppress_text_selection(cx);
            })
            .when(focus.is_focused(window), |this| {
                this.focus_ring_style(window, cx)
            })
            .child(Icon::new(chevron).xsmall())
            .child(label)
            .on_change(move |open, _, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.finished.shows = if open {
                        Disclosure::Open
                    } else {
                        Disclosure::Folded
                    };
                    cx.notify();
                });
            });
        header_type(header, cx).into_any_element()
    }
}

impl AgentsSurface {
    fn content(&self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let rows = self.rows(cx);
        let lead = self.kind == Kind::Lead;
        let filtered = lead && self.filters.active();
        if rows.needs_you.is_empty()
            && rows.workstreams.is_empty()
            && rows.in_progress.is_empty()
            && rows.leads.is_empty()
            && rows.finished.is_empty()
        {
            return message(
                if filtered {
                    "No matching agents."
                } else {
                    "No agents yet."
                },
                None,
            );
        }
        if lead && self.board {
            return self.scrolled(lead::board(rows, cx), cx);
        }
        let open = [
            (Part::NeedsYou, rows.needs_you),
            (Part::Workstreams, rows.workstreams),
            (Part::InProgress, rows.in_progress),
            (Part::Leads, rows.leads),
        ]
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(shown, rows)| {
            let header = part_header(shown.id(), shown.label(), cx);
            part(shown.id(), header, Disclosure::Open, |_, _| rows)
        });
        let mut parts: Vec<AnyElement> = open.collect();
        if rows.finished_count > 0 {
            if filtered {
                let id = Part::Finished.id();
                let header = part_header(id, Part::Finished.label(), cx);
                parts.push(part(id, header, Disclosure::Open, |_, _| rows.finished));
            } else {
                parts.push(self.render_folded(rows.finished_count, rows.finished, window, cx));
            }
        }
        let list = v_flex()
            .id("agents")
            .test_support()
            .gap_4()
            .px_4()
            .py_3()
            .children(parts);
        self.scrolled(list.into_any_element(), cx)
    }

    /// `content` scrolling under Kit's scrollbar: its `overflow_y_scrollbar`
    /// taken apart, to keep the scroll handle.
    fn scrolled(&self, content: AnyElement, cx: &Context<'_, Self>) -> AnyElement {
        let area = div()
            .id("agents-scroll")
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .lock_scroll_axis()
            .child(content);
        let bounce = (ElementId::View(cx.entity_id()), "agents-bounce");
        div()
            .relative()
            .size_full()
            .child(ScrollBounce::new(bounce, &self.scroll, area))
            .vertical_scrollbar(&self.scroll)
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
