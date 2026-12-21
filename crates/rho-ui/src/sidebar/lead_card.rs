//! One row per lead. The Agents panel lists the workstreams behind its summary.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, Size, Theme,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement as _, Styled, WeakEntity,
};
use rho_ui_core::{InputRequest, PullRequestState};

use super::{
    inbox::Lines, project_line, status, surface, title_line, Clock, SidebarEvent, SidebarView,
    LINE_REMS, MACHINE_LABEL_REMS,
};
use crate::design::space;
use crate::machines::{MachineTag, SessionKey};
use crate::pr_mark::state_shown;
use crate::project_stack::stacked_width;
use crate::pull_requests::PullRequests;
use crate::session_list::{LeadSummary, Phase, PrState, Progress, Rollup, Row, StreamKind};

impl SidebarView {
    pub(super) fn render_lead(
        &self,
        ix: usize,
        machine: Option<MachineTag>,
        clock: Clock,
        view: &WeakEntity<Self>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let row = self.list.row_at(ix);
        let theme = cx.theme();
        let projects = &self.projects_of(row.kind, Some(row.workspace), &row.added, cx);
        let state = self.row_state(row);
        let title = self.rename_box(row, cx).unwrap_or_else(|| {
            let right = state
                .hovered
                .then(|| self.render_actions(row, cx))
                .flatten()
                .unwrap_or_else(|| status(row, self.asked(row), clock, theme));
            title_line(&row.element_id, row.title().into(), row.runtime, cx)
                .child(div().flex_1())
                .child(h_flex().flex_shrink_0().text_xs().child(right))
                .into_any_element()
        });
        let metadata = project_line(&row.element_id, projects, surface(state, theme), theme)
            .when_some(
                machine.filter(|_| !row.id.machine.is_local()),
                |line, tag| {
                    line.child(tag.element(
                        format!("{}-machine", row.element_id).into(),
                        Some(rems(MACHINE_LABEL_REMS)),
                        theme,
                    ))
                },
            );
        let summary = self.lead_summaries.get(&ix);
        let inner = v_flex()
            .id(SharedString::from(&row.element_id))
            .test_support()
            .gap(space::PART)
            .py(space::SIBLING)
            .child(title)
            .child(metadata)
            .children(summary.map(|summary| activity(row, summary, projects.len(), cx)));
        Self::row_frame(self.lead_lines(ix).height(), row, state, inner, view, cx)
            .into_any_element()
    }

    pub(super) fn lead_lines(&self, ix: usize) -> Lines {
        if self.lead_summaries.contains_key(&ix) {
            Lines::Detail
        } else {
            Lines::Compact
        }
    }

    pub(super) fn refresh_lead_summaries(&mut self, cx: &App) {
        let prs = self.prs.read(cx);
        self.lead_summaries.clear();
        for item in self.list.items() {
            if let super::Item::Lead(ix) = *item {
                let summary = self.list.linked_lead_summary(ix, |id| prs.of(id));
                if summary.waiting + summary.lost + summary.working + summary.total > 0 {
                    self.lead_summaries.insert(ix, summary);
                }
            }
        }
    }
}

/// What `row`'s workstreams come to, as a button. Its icon sits under the
/// first of the row's `projects` badges and its text under their names; the
/// button's own padding hangs outside them.
fn activity(
    row: &Row,
    summary: &LeadSummary,
    projects: usize,
    cx: &Context<'_, SidebarView>,
) -> AnyElement {
    let theme = cx.theme();
    let (icon, color, text) = if summary.waiting > 0 {
        let text = match summary.waiting {
            1 => "1 needs you".to_owned(),
            n => format!("{n} need you"),
        };
        (Lucide::CircleAlert, theme.warning, text)
    } else if summary.lost > 0 {
        (
            Lucide::TriangleAlert,
            theme.warning,
            "Can't restore".to_owned(),
        )
    } else if summary.failing > 0 {
        (
            Lucide::CircleX,
            theme.danger,
            format!("{} failing", summary.failing),
        )
    } else if summary.working > 0 {
        (
            Lucide::CircleDashed,
            theme.muted_foreground,
            format!("{} working", summary.working),
        )
    } else {
        (
            Lucide::GitPullRequest,
            theme.muted_foreground,
            String::new(),
        )
    };
    let progress = (summary.total > 0).then(|| {
        let separator = if text.is_empty() { "" } else { " · " };
        format!("{separator}{} of {} merged", summary.merged, summary.total)
    });
    let label = format!("{text}{}", progress.as_deref().unwrap_or_default());
    let id = row.id.clone();
    let requester = summary.only_request.clone();
    let button = Button::new(SharedString::from(format!("{}-activity", row.element_id)))
        .ghost()
        .with_size(Size::XSmall)
        .accessibility_label(label)
        .tooltip(if requester.is_some() {
            "Open request"
        } else {
            "Open Agents"
        })
        .child(
            h_flex()
                .gap(space::SIBLING)
                .text_xs()
                .text_color(color)
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .w(stacked_width(projects, rems(LINE_REMS)))
                        .child(
                            h_flex()
                                .w(rems(LINE_REMS))
                                .justify_center()
                                .child(Icon::new(icon).xsmall()),
                        ),
                )
                .child(h_flex().child(text).when_some(progress, |line, progress| {
                    line.child(div().text_color(theme.muted_foreground).child(progress))
                })),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            if !requester.as_ref().is_some_and(|key| this.open(key, cx)) {
                cx.emit(SidebarEvent::Agents(id.clone()));
            }
        }));
    h_flex()
        .h(rems(LINE_REMS))
        .ml(-space::PART)
        .child(button)
        .into_any_element()
}

/// `request`'s question on one line of plain text. rho titles an approval
/// with its command in code spans, which read there as stray backticks.
pub(crate) fn question(request: &InputRequest) -> SharedString {
    request.title().replace('`', "").into()
}

/// What leads a workstream's row: a tree for an orchestrator, a pull
/// request for a worker.
pub(crate) fn stream_glyph(kind: StreamKind) -> Lucide {
    match kind {
        StreamKind::Orchestrator => Lucide::Network,
        StreamKind::Worker => Lucide::GitPullRequest,
    }
}

/// What a rollup reads of session `id`'s pull request in `prs`.
pub(crate) fn pr_state(prs: &PullRequests, id: &SessionKey) -> Option<PrState> {
    let mark = prs.mark(id)?;
    Some(PrState {
        number: mark.pr.id.number,
        state: mark.pr.state,
        checks: mark.pr.rollup,
    })
}

/// `rollup` as a line of small text, `id`'s `-rollup`: how far it got,
/// muted, then what it does, in its color with its icon.
pub(crate) fn rollup_line(id: &str, rollup: Rollup, theme: &Theme) -> AnyElement {
    let progress = rollup.progress.map(Progress::label);
    let (icon, color) = phase_mark(rollup.phase, theme);
    h_flex()
        .id(SharedString::from(format!("{id}-rollup")))
        .test_support()
        .aria_label(rollup.label())
        .h(rems(LINE_REMS))
        .min_w_0()
        .gap_1()
        .text_xs()
        .text_color(theme.muted_foreground)
        .when_some(progress, |this, progress| {
            this.child(div().flex_shrink_0().child(progress)).child("·")
        })
        .child(
            h_flex()
                .min_w_0()
                .gap_1()
                .text_color(color)
                .child(Icon::new(icon).xsmall().flex_shrink_0())
                .child(div().min_w_0().truncate().child(rollup.phase.word())),
        )
        .into_any_element()
}

/// The icon and color a workstream's rollup says `phase` in: as a
/// session's row says its status, and a pull request's mark its state.
fn phase_mark(phase: Phase, theme: &Theme) -> (Lucide, Hsla) {
    let pr = |state| {
        let (_, icon, color) = state_shown(state, theme);
        (icon, color)
    };
    match phase {
        Phase::NeedsYou => (Lucide::CircleAlert, theme.warning),
        Phase::CantRestore => (Lucide::TriangleAlert, theme.warning),
        Phase::Done | Phase::CiPassed => (Lucide::CircleCheck, theme.success),
        Phase::Asking => (Lucide::MessageCircleQuestionMark, theme.blue),
        Phase::Queued(_) => (Lucide::Hourglass, theme.muted_foreground),
        Phase::CiFailing => (Lucide::CircleX, theme.danger),
        Phase::Working | Phase::CiRunning => (Lucide::CircleDashed, theme.muted_foreground),
        Phase::Merged => pr(PullRequestState::Merged),
        Phase::Draft => pr(PullRequestState::Draft),
        Phase::Closed => pr(PullRequestState::Closed),
        Phase::Open => pr(PullRequestState::Open),
        Phase::Idle => (Lucide::Circle, theme.muted_foreground),
    }
}
