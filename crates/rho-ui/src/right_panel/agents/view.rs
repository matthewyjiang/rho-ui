//! The Agents surface's view: it reads the sidebar's rows and the PRs each
//! time it draws, and keeps its folded part's state.

use super::parts::{header_type, part, part_header, row};
use super::{sections, Agent, Part, Stage};
use crate::right_panel::{message, Surface};
use rho_ui_core::Kind;

use crate::{
    logos,
    machines::SessionKey,
    pr_mark::state_icon,
    pull_requests::PullRequests,
    session_list::{AskLine, Rollup, Row, SessionList, Stream},
    sidebar::{self, SidebarView},
    work::Disclosure,
};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{AccordionTrigger, TestSupportExt as _};
use gpui_kit::component::{
    scroll::ScrollableElement as _, v_flex, ActiveTheme as _, GlobalState, Icon, IconName,
    Sizable as _, Size, StyledExt as _, ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, relative, rems, AnyElement, App, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Window,
};

/// Each part's rows, from the session's children as they are now.
#[derive(Default)]
struct Rows {
    needs_you: Vec<AnyElement>,
    workstreams: Vec<AnyElement>,
    in_progress: Vec<AnyElement>,
    finished: Vec<AnyElement>,
    /// How many agents and workstreams are finished, workers aside.
    finished_count: usize,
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
            .children_of(&self.session)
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

    /// `agent`'s row: how it ends, its title, what it runs in, and what it
    /// is doing, as a child's row in the sidebar says them. It opens the
    /// agent.
    fn render_agent(agent: &Agent, cx: &Context<'_, Self>) -> AnyElement {
        let row_id = SharedString::from(format!("agents-item-{}", agent.id));
        let ends = sidebar::ends_mark(&row_id, agent.child.role(), cx.theme()).into_any_element();
        let marks = logos::runtime_mark(&row_id, agent.runtime, Size::XSmall, cx.theme())
            .map(IntoElement::into_any_element)
            .into_iter()
            .collect();
        let state = match agent.pr {
            Some(pr) => Some(sidebar::rollup_line(&row_id, pr.rollup, cx.theme())),
            None => agent
                .status
                .map(|status| sidebar::status_mark(&row_id, status, cx.theme())),
        };
        let id = agent.id.clone();
        row(&row_id, ends, agent.title.clone(), marks, state, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)))
            .into_any_element()
    }
}

impl AgentsSurface {
    /// Each part's rows. A lead's surface lists its tree: the requests
    /// under it that wait on the person, its workstreams, and its own
    /// subagents by stage. Another session's lists its children by stage.
    fn rows(&self, cx: &Context<'_, Self>) -> Rows {
        let prs = self.prs.read(cx);
        let list = self.sidebar.read(cx).list();
        let mut rows = Rows::default();
        let tree = (self.kind == Kind::Lead)
            .then(|| list.lead_tree(&self.session))
            .flatten();
        let mut agents: Vec<Agent> = list
            .children_of(&self.session)
            .filter_map(|row| Agent::of(row, prs))
            .collect();
        if let Some(tree) = &tree {
            agents.retain(|agent| agent.child.is_delegated());
            rows.needs_you.extend(
                tree.asks
                    .iter()
                    .map(|&line| Self::render_ask(list, line, cx)),
            );
            let streams = |streams: &[Stream]| -> Vec<AnyElement> {
                streams
                    .iter()
                    .flat_map(|stream| Self::stream_rows(list, stream, prs, cx))
                    .collect()
            };
            rows.workstreams = streams(&tree.active);
            rows.finished = streams(&tree.done);
            rows.finished_count = tree.done.len();
        }
        for section in sections(&agents) {
            let shown = section
                .agents
                .iter()
                .map(|agent| Self::render_agent(agent, cx));
            match section.stage {
                Stage::NeedsYou => rows.needs_you.extend(shown),
                Stage::InProgress => rows.in_progress.extend(shown),
                Stage::Finished => {
                    rows.finished_count += section.agents.len();
                    rows.finished.extend(shown);
                }
            }
        }
        rows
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

    /// A request under the lead that waits on the person: the question, and
    /// at its right who asks. It opens the asking session.
    fn render_ask(list: &SessionList, line: AskLine, cx: &Context<'_, Self>) -> AnyElement {
        let asker = list.row_at(line.row);
        let row_id = SharedString::from(format!("agents-ask-{}-{}", asker.id, line.ask));
        let question = sidebar::question(&asker.asks[line.ask]);
        let lead = div()
            .text_color(cx.theme().warning)
            .child(Icon::new(Lucide::CircleAlert).xsmall())
            .into_any_element();
        let who = div()
            .id(SharedString::from(format!("{row_id}-asker")))
            .test_support()
            .aria_label(asker.display_title())
            .min_w_0()
            .max_w(relative(ASKER_SHARE))
            .truncate()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(SharedString::from(asker.display_title()))
            .into_any_element();
        let id = asker.id.clone();
        row(&row_id, lead, question, Vec::new(), Some(who), cx)
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)))
            .into_any_element()
    }

    /// `stream`'s row, its rollup at its right, then its workers' rows, set
    /// in under it, each with its PR's number and what it comes to.
    fn stream_rows(
        list: &SessionList,
        stream: &Stream,
        prs: &PullRequests,
        cx: &Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme();
        let head = list.row_at(stream.row);
        let rollup = list.rollup(stream, |id| sidebar::pr_state(prs, id));
        let glyph = glyph_mark(sidebar::stream_glyph(stream.kind), cx);
        let head_row = Self::tree_row(head, glyph, rollup, cx);
        let workers = stream.workers.iter().map(|&ix| {
            let worker = list.row_at(ix);
            let (lead, pr) = match prs.mark(&worker.id) {
                Some(mark) => (
                    state_icon(&mark, theme).into_any_element(),
                    sidebar::pr_state(prs, &worker.id),
                ),
                None => (glyph_mark(Lucide::Circle, cx), None),
            };
            let row = Self::tree_row(worker, lead, worker.rollup(pr), cx);
            div().pl(rems(NEST_REMS)).child(row).into_any_element()
        });
        std::iter::once(head_row).chain(workers).collect()
    }

    /// `session`'s row in a lead's tree: `lead`, its title and the runtime
    /// it runs on, and its `rollup` at its right. It opens the session.
    fn tree_row(
        session: &Row,
        lead: AnyElement,
        rollup: Rollup,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let row_id = SharedString::from(format!("agents-item-{}", session.id));
        let state = sidebar::rollup_line(&row_id, rollup, cx.theme());
        let marks = logos::runtime_mark(&row_id, session.runtime, Size::XSmall, cx.theme())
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

impl Render for AgentsSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let (window, cx) = (&*window, &*cx);
        let rows = self.rows(cx);
        let open = [
            (Part::NeedsYou, rows.needs_you),
            (Part::Workstreams, rows.workstreams),
            (Part::InProgress, rows.in_progress),
        ]
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(shown, rows)| {
            let header = part_header(shown.id(), shown.label(), cx);
            part(shown.id(), header, Disclosure::Open, |_, _| rows)
        });
        let mut parts: Vec<AnyElement> = open.collect();
        if rows.finished_count > 0 {
            parts.push(self.render_folded(rows.finished_count, rows.finished, window, cx));
        }
        if parts.is_empty() {
            return message("No agents yet.", None);
        }
        // Kit's scrollbar takes the scrolled element's ID: the list's, which
        // UI tests find, goes inside it.
        let list = v_flex()
            .id("agents")
            .test_support()
            .gap_4()
            .px_4()
            .py_3()
            .children(parts);
        div()
            .size_full()
            .overflow_y_scrollbar()
            .child(list)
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

/// The most of a needs-you row who asks takes, after the question.
const ASKER_SHARE: f32 = 0.4;

/// How far a worker's row sits in from its workstream's.
const NEST_REMS: f32 = 1.25;
