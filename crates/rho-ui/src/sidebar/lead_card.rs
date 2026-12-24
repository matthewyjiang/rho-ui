//! One row per lead. The Agents panel lists the workstreams behind its summary.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, Size, Theme,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement, Rems, SharedString, StatefulInteractiveElement as _, Styled, WeakEntity,
};
use rho_ui_core::{InputRequest, PullRequestState};

use super::{
    children::Under, inbox::row_height, project_line, status, status_icon, surface, title_line,
    Clock, SidebarEvent, SidebarView, LINE_REMS, MACHINE_LABEL_REMS,
};
use crate::design::{pill, space};
use crate::machines::{MachineTag, SessionKey};
use crate::pr_mark::{dot, state_shown};
use crate::project_stack::stacked_width;
use crate::pull_requests::PullRequests;
use crate::session_list::{
    Check, LeadSummary, Phase, PrState, Progress, Rollup, Row, Says, StreamKind,
};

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
        let state = self.row_state(row, cx);
        let summary = self.lead_summaries.get(&ix);
        let placed = self.lead_placed(row, cx);
        let actions = state
            .hovered
            .then(|| self.render_actions(row, cx))
            .flatten();
        // At the end of the line under the title, as a session's, for the
        // ages to line up; the actions take the title's end on hover.
        let status = || {
            h_flex()
                .flex_shrink_0()
                .text_xs()
                .child(status(row, self.asked(row), clock, theme))
        };
        let resting = actions.is_none();
        let title = self.rename_box(row, cx).unwrap_or_else(|| {
            title_line(&row.element_id, row.title().into(), row.runtime, cx)
                .child(div().flex_1())
                .children(actions.map(|actions| h_flex().flex_shrink_0().text_xs().child(actions)))
                .when(resting && !placed && summary.is_none(), |line| {
                    line.child(status())
                })
                .into_any_element()
        });
        let metadata = placed.then(|| {
            project_line(&row.element_id, projects, surface(state, theme), theme)
                .when_some(
                    machine.filter(|_| !row.id.machine.is_local()),
                    |line, tag| {
                        line.child(tag.element(
                            format!("{}-machine", row.element_id).into(),
                            Some(rems(MACHINE_LABEL_REMS)),
                            theme,
                        ))
                    },
                )
                .when(resting, |line| line.child(status()))
        });
        let activity = summary.map(|summary| {
            h_flex()
                .justify_between()
                .child(activity(row, summary, projects.len(), cx))
                .when(resting && !placed, |line| line.child(status()))
        });
        let inner = v_flex()
            .id(SharedString::from(&row.element_id))
            .test_support()
            .gap(space::PART)
            .py(space::SIBLING)
            .child(title)
            .children(metadata)
            .children(activity);
        self.row_frame(self.lead_height(ix, cx), row, state, inner, view, cx)
            .into_any_element()
    }

    /// Whether `lead`'s row has a line for where it works: it is in a
    /// project, or on another machine.
    fn lead_placed(&self, lead: &Row, cx: &App) -> bool {
        !lead.id.machine.is_local()
            || !self
                .projects_of(lead.kind, Some(lead.workspace), &lead.added, cx)
                .is_empty()
    }

    /// Shared by the virtual list and the row, as [`Self::inbox_layout`].
    pub(super) fn lead_height(&self, ix: usize, cx: &App) -> Rems {
        let placed = self.lead_placed(self.list.row_at(ix), cx);
        let summed = self.lead_summaries.contains_key(&ix);
        row_height(f32::from(placed) + f32::from(summed))
    }

    pub(super) fn refresh_lead_summaries(&mut self, cx: &App) {
        let prs = self.prs.read(cx);
        self.lead_summaries.clear();
        for item in self.list.items() {
            if let super::Item::Lead(ix) = *item {
                let summary = self.list.linked_lead_summary(ix, |id| prs.of(id));
                if summary.waiting + summary.lost + summary.failed + summary.working + summary.total
                    > 0
                {
                    self.lead_summaries.insert(ix, summary);
                }
            }
        }
    }
}

/// `summary` as an icon and its parts, each in its color: what presses
/// most, then how many pull requests merged. Workstreams at work don't
/// hide the sessions that failed.
fn summary_parts(summary: &LeadSummary, theme: &Theme) -> (Lucide, Vec<(Hsla, String)>) {
    let muted = theme.muted_foreground;
    let working = || (muted, format!("{} working", summary.working));
    let failed = || (theme.danger, format!("{} failed", summary.failed));
    let (icon, mut parts) = if summary.waiting > 0 {
        let text = match summary.waiting {
            1 => "1 needs you".to_owned(),
            n => format!("{n} need you"),
        };
        (Lucide::CircleAlert, vec![(theme.warning, text)])
    } else if summary.lost > 0 {
        let text = "Can't restore".to_owned();
        (Lucide::TriangleAlert, vec![(theme.warning, text)])
    } else if summary.failed > 0 && summary.working > 0 {
        (Lucide::CircleDashed, vec![working(), failed()])
    } else if summary.failed > 0 {
        (Lucide::CircleX, vec![failed()])
    } else if summary.failing > 0 {
        let text = format!("{} failing", summary.failing);
        (Lucide::CircleX, vec![(theme.danger, text)])
    } else if summary.working > 0 {
        (Lucide::CircleDashed, vec![working()])
    } else {
        (Lucide::GitPullRequest, Vec::new())
    };
    if summary.total > 0 {
        let text = format!("{} of {} merged", summary.merged, summary.total);
        parts.push((muted, text));
    }
    (icon, parts)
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
    let (icon, parts) = summary_parts(summary, theme);
    let words: Vec<&str> = parts.iter().map(|(_, word)| word.as_str()).collect();
    let label = words.join(" · ");
    let last = parts.len().saturating_sub(1);
    let color = parts.first().map_or(theme.muted_foreground, |part| part.0);
    let id = row.id.clone();
    let requester = summary.only_request.clone();
    let button = Button::new(SharedString::from(format!("{}-activity", row.element_id)))
        .ghost()
        .tab_stop(false)
        .with_size(Size::XSmall)
        .min_w_0()
        .flex_shrink(1.)
        .accessibility_label(label)
        .tooltip(if requester.is_some() {
            "Open request"
        } else {
            "Open Agents"
        })
        .child(
            h_flex()
                .min_w_0()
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
                .child(
                    h_flex()
                        .min_w_0()
                        .children(parts.into_iter().enumerate().map(|(ix, (color, word))| {
                            let separator = if ix == 0 { "" } else { " · " };
                            div()
                                .text_color(color)
                                .child(format!("{separator}{word}"))
                                // The narrowest sidebar cuts the merged count.
                                .map(|part| {
                                    if ix == last {
                                        part.min_w_0().truncate()
                                    } else {
                                        part.flex_shrink_0()
                                    }
                                })
                        })),
                ),
        )
        // It does something else than its row.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            if !requester.as_ref().is_some_and(|key| this.open(key, cx)) {
                cx.emit(SidebarEvent::Agents(id.clone()));
            }
        }));
    h_flex()
        .min_w_0()
        .h(rems(LINE_REMS))
        .ml(-space::PART)
        .child(button)
        .into_any_element()
}

/// `request`'s question as plain text. rho titles an approval with its
/// command in code spans, which read there as stray backticks.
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
/// muted, with its pull request's state's icon and a dot for its checks as
/// a pull request's mark has them, then what it does, in its color with its
/// icon. A pull request's number is a button, `id`'s `-pr`, which does
/// `open_pr`. Last comes what it says of the sessions under it ([`Under`]),
/// beside which "2 of 4 merged" is left to [`progress_mark`].
/// `None` when it says nothing.
pub(crate) fn rollup_line(
    id: &str,
    rollup: Rollup,
    open_pr: Option<impl FnOnce(Button) -> Button>,
    theme: &Theme,
) -> Option<AnyElement> {
    if rollup.progress.is_none() && rollup.says.is_none() && rollup.under.is_none() {
        return None;
    }
    let own = rollup.says.and_then(|says| match says {
        Says::Status(status) => Some(status),
        Says::Pr(_) => None,
    });
    let under = (rollup.under).and_then(|counts| Under::of(counts, own, theme));
    let label = [
        Some(rollup.label()),
        under.as_ref().map(|under| under.label.to_string()),
    ];
    let label: Vec<String> = (label.into_iter().flatten())
        .filter(|part| !part.is_empty())
        .collect();
    let apart = gives_way(rollup);
    let progress = rollup.progress.filter(|_| !apart).map(|progress| {
        let label = progress.label();
        match (progress, open_pr) {
            (Progress::Pr(_), Some(open)) => {
                open(Button::new(SharedString::from(format!("{id}-pr"))))
                    .ghost()
                    .with_size(Size::XSmall)
                    // Its padding hangs outside the line's own spacing.
                    .mx(-space::PART)
                    .text_color(theme.muted_foreground)
                    .accessibility_label(format!("Open {label}"))
                    .label(label)
                    .into_any_element()
            }
            _ => div().flex_shrink_0().child(label).into_any_element(),
        }
    });
    let separated = progress.is_some();
    let check = rollup.check.filter(|_| !apart);
    let says = rollup.says.map(|says| {
        let (icon, color) = says_icon(says, theme);
        h_flex()
            .min_w_0()
            .gap_1()
            .text_color(color)
            .child(Icon::new(icon).xsmall().flex_shrink_0())
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(says.word())),
            )
    });
    let line = h_flex()
        .id(SharedString::from(format!("{id}-rollup")))
        .test_support()
        .aria_label(label.join(" · "))
        .h(rems(LINE_REMS))
        .min_w_0()
        .gap_1()
        .text_xs()
        .text_color(theme.muted_foreground)
        .children(rollup.state.map(|state| {
            let (_, icon, color) = state_shown(state, theme);
            Icon::new(icon)
                .with_size(pill::ICON)
                .text_color(color)
                .flex_shrink_0()
        }))
        .children(progress)
        .children(check.map(|check| checks_dot(id, check, theme)))
        .when(separated && (says.is_some() || under.is_some()), |line| {
            line.child("·")
        })
        .children(says)
        .children(under.map(|under| under.mark()));
    Some(line.into_any_element())
}

/// Whether `rollup`'s progress is a mark after the row's title
/// ([`progress_mark`]): "2 of 4 merged" beside what is under it.
fn gives_way(rollup: Rollup) -> bool {
    rollup.under.is_some() && matches!(rollup.progress, Some(Progress::Merged { .. }))
}

/// `rollup`'s progress with the dot for its checks, `id`'s `-progress`,
/// where a narrow row drops them before the count of what is under it:
/// [`rollup_line`] leaves both out then.
pub(crate) fn progress_mark(id: &str, rollup: Rollup, theme: &Theme) -> Option<AnyElement> {
    let progress = rollup.progress.filter(|_| gives_way(rollup))?;
    let mark = h_flex()
        .id(SharedString::from(format!("{id}-progress")))
        .test_support()
        .gap_1()
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(progress.label())
        .children(rollup.check.map(|check| checks_dot(id, check, theme)))
        .child("·");
    Some(mark.into_any_element())
}

/// The dot for a rollup's checks, `id`'s `-checks`.
fn checks_dot(id: &str, check: Check, theme: &Theme) -> impl IntoElement {
    dot(check, theme)
        .id(SharedString::from(format!("{id}-checks")))
        .test_support()
}

/// The icon and color of what a rollup says: a session's status as its row
/// in the sidebar has it, and a pull request's state as its mark does.
pub(crate) fn says_icon(says: Says, theme: &Theme) -> (Lucide, Hsla) {
    let pr = |state| {
        let (_, icon, color) = state_shown(state, theme);
        (icon, color)
    };
    match says {
        Says::Status(status) => status_icon(status, theme),
        Says::Pr(Phase::CiFailing) => (Lucide::CircleX, theme.danger),
        Says::Pr(Phase::CiRunning) => (Lucide::CircleDashed, theme.muted_foreground),
        Says::Pr(Phase::CiPassed) => (Lucide::CircleCheck, theme.success),
        Says::Pr(Phase::Draft) => pr(PullRequestState::Draft),
        Says::Pr(Phase::Merged) => pr(PullRequestState::Merged),
        Says::Pr(Phase::Closed) => pr(PullRequestState::Closed),
        Says::Pr(Phase::Open) => pr(PullRequestState::Open),
    }
}
