//! The Agents surface's view: it reads the sidebar's rows and the PRs each
//! time it draws, and keeps its folded parts' state.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{AccordionTrigger, TestSupportExt as _};
use gpui_kit::component::{
    scroll::ScrollableElement as _, v_flex, ActiveTheme as _, GlobalState, Icon, IconName,
    Sizable as _, StyledExt as _, ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, WeakEntity, Window,
};
use rho_ui_core::PullRequestId;

use super::parts::{header_type, note, part, part_header, row, status_mark, watched_mark};
use super::{pull_requests, sections, Agent, Opens, PrRow, Section, Stage};
use crate::right_panel::{message, RightPanel, Surface};
use crate::{
    leads::Kind,
    machines::SessionKey,
    pr_mark::pr_mark,
    pull_requests::{Mark, PullRequests},
    sidebar::{self, SidebarView},
    work::Disclosure,
};

/// What the row of a linked PR the daemon couldn't read says. Its Pull
/// request surface says why.
const UNREADABLE: &str = "Can't read this pull request";

/// The pull requests' part's header.
const PULL_REQUESTS: &str = "Pull requests";

/// A part that starts folded under a header that counts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fold {
    /// The agents that are done ([`Stage::Finished`]).
    Finished,
    /// A lead's merged and closed PRs, which pile up over a release.
    Merged,
}

impl Fold {
    /// Its header's element ID.
    fn id(self) -> &'static str {
        match self {
            Fold::Finished => Stage::Finished.id(),
            Fold::Merged => "agents-merged",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Fold::Finished => Stage::Finished.label(),
            Fold::Merged => "Merged",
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
    /// The session's kind: a lead's PRs show below its agents.
    kind: Kind,
    /// Lists the session's children, and opens them.
    sidebar: Entity<SidebarView>,
    prs: Entity<PullRequests>,
    /// Shows a PR linked to the lead in its Pull request surface.
    // Called, not sent an event: showing a PR needs a window, and the
    // panel makes this tab where it has none to subscribe with.
    panel: WeakEntity<RightPanel>,
    finished: Folded,
    merged: Folded,
    _subscriptions: [Subscription; 2],
}

impl AgentsSurface {
    pub(in crate::right_panel) fn new(
        session: SessionKey,
        kind: Kind,
        sidebar: Entity<SidebarView>,
        prs: Entity<PullRequests>,
        panel: WeakEntity<RightPanel>,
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
            panel,
            finished: Folded::new(cx),
            merged: Folded::new(cx),
            _subscriptions: subscriptions,
        }
    }

    /// What its tab says: "Agents", and how many there are once there are
    /// any, as "Agents · 5".
    pub(in crate::right_panel) fn label(&self, cx: &App) -> SharedString {
        let base = Surface::Agents.label();
        match self.sidebar.read(cx).children_of(&self.session).count() {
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

    /// Shows PR `id`, linked to the lead, in the lead's Pull request
    /// surface.
    fn show_pull_request(&self, id: &PullRequestId, window: &Window, cx: &mut Context<'_, Self>) {
        let _ = self
            .panel
            .update(cx, |panel, cx| panel.show_pull_request(id, window, cx));
    }

    /// `agent`'s row: how it ends, its title, what it runs in, and what it
    /// is doing, as a child's row in the sidebar says them. It opens the
    /// agent.
    fn render_agent(agent: &Agent<'_>, cx: &Context<'_, Self>) -> AnyElement {
        let row_id = SharedString::from(format!("agents-item-{}", agent.id));
        let (glyph, says) = sidebar::ends(agent.child.role());
        let ends = div()
            .id(SharedString::from(format!("{row_id}-ends")))
            .test_support()
            .aria_label(says)
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(glyph).xsmall())
            .into_any_element();
        let chips = sidebar::child_chips(&row_id, &agent.child, agent.runtime, cx.theme());
        let state = agent.status.map(|status| status_mark(&row_id, status, cx));
        let id = agent.id.clone();
        row(
            &row_id,
            ends,
            agent.title.clone(),
            chips.collect(),
            state,
            cx,
        )
        .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)))
        .into_any_element()
    }

    /// `pr`'s row: its mark and title, and at its end an eye while the
    /// agent watches it; one the daemon couldn't read says so. It shows the PR where
    /// [`Opens`] says.
    fn render_pr(pr: PrRow<'_>, cx: &Context<'_, Self>) -> AnyElement {
        let row_id = SharedString::from(format!("agents-pr-{}", pr.id));
        let muted = cx.theme().muted_foreground;
        let (lead, state) = if let Some(mark) = pr.read {
            // The eye says "watched" apart, so every mark is as wide as
            // its number and checks make it.
            let unwatched = Mark {
                watched: false,
                ..mark
            };
            let lead = div().text_xs().child(pr_mark(&unwatched, cx.theme()));
            let eye = mark.watched.then(|| watched_mark(&row_id, cx));
            (lead, eye)
        } else {
            let lead = div()
                .text_color(muted)
                .child(Icon::new(Lucide::GitPullRequest).xsmall());
            (lead, Some(note(UNREADABLE, cx)))
        };
        let item = row(
            &row_id,
            lead.into_any_element(),
            pr.title(),
            Vec::new(),
            state,
            cx,
        );
        match pr.opens {
            Opens::Lead => {
                let id = pr.id.clone();
                item.on_click(cx.listener(move |this, _, window, cx| {
                    this.show_pull_request(&id, window, cx);
                }))
            }
            Opens::Session(session) => {
                let session = session.clone();
                item.on_click(cx.listener(move |this, _, _, cx| this.open_session(&session, cx)))
            }
        }
        .into_any_element()
    }
}

impl AgentsSurface {
    /// `section`'s header over its rows. Only the finished part's header
    /// folds them away ([`Self::render_folded`]).
    fn render_section(
        &self,
        Section { stage, agents }: Section<'_, '_>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let rows = agents
            .into_iter()
            .map(|agent| Self::render_agent(agent, cx));
        match stage {
            Stage::Finished => self.render_folded(Fold::Finished, rows, window, cx),
            Stage::NeedsYou | Stage::InProgress => {
                part(part_header(stage.id(), stage.label(), cx), rows)
            }
        }
    }

    fn folded(&self, fold: Fold) -> &Folded {
        match fold {
            Fold::Finished => &self.finished,
            Fold::Merged => &self.merged,
        }
    }

    /// `fold`'s header over `rows`, which it counts, and which aren't built
    /// while folded.
    fn render_folded(
        &self,
        fold: Fold,
        rows: impl ExactSizeIterator<Item = AnyElement>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let header = self.render_fold(fold, rows.len(), window, cx);
        let open = self.folded(fold).shows.is_open();
        part(header, open.then_some(rows).into_iter().flatten())
    }

    /// "› Finished · 12": `fold`'s header over its `count` rows, which a
    /// click, or Enter or Space while it has the keyboard, opens or folds.
    fn render_fold(
        &self,
        fold: Fold,
        count: usize,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let Folded { shows, focus } = self.folded(fold);
        let open = shows.is_open();
        let label = format!("{} · {count}", fold.label());
        let chevron = if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let foreground = cx.theme().foreground;
        let view = cx.weak_entity();
        let header = AccordionTrigger::new(fold.id())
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
                    let folded = match fold {
                        Fold::Finished => &mut this.finished,
                        Fold::Merged => &mut this.merged,
                    };
                    folded.shows = if open {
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
        let prs = self.prs.read(cx);
        let agents: Vec<Agent<'_>> = self
            .sidebar
            .read(cx)
            .children_of(&self.session)
            .filter_map(|row| Agent::of(row, prs))
            .collect();
        let linked = prs
            .of(&self.session)
            .map_or(&[][..], |set| set.linked.as_slice());
        let prs = if self.kind == Kind::Lead {
            pull_requests(&agents, linked)
        } else {
            Vec::new()
        };
        let sections = sections(&agents);
        if sections.is_empty() && prs.is_empty() {
            return message("No agents yet.", None);
        }
        let (merged, open): (Vec<PrRow<'_>>, Vec<PrRow<'_>>) =
            prs.into_iter().partition(|pr| pr.ended());
        let open_part = (!open.is_empty()).then(|| {
            let header = part_header("agents-pull-requests", PULL_REQUESTS, cx);
            part(header, open.into_iter().map(|pr| Self::render_pr(pr, cx)))
        });
        let merged_part = (!merged.is_empty()).then(|| {
            let rows = merged.into_iter().map(|pr| Self::render_pr(pr, cx));
            self.render_folded(Fold::Merged, rows, window, cx)
        });
        // Kit's scrollbar takes the scrolled element's ID: the list's, which
        // UI tests find, goes inside it.
        let list = v_flex()
            .id("agents")
            .test_support()
            .gap_4()
            .px_4()
            .py_3()
            .children(
                sections
                    .into_iter()
                    .map(|section| self.render_section(section, window, cx)),
            )
            .children(open_part)
            .children(merged_part);
        div()
            .size_full()
            .overflow_y_scrollbar()
            .child(list)
            .into_any_element()
    }
}
