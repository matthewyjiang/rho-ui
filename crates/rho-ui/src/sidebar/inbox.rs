//! The active inbox. Shelf actions share the title line on hover;
//! activity sits beside the project.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement, Rems, SharedString, StatefulInteractiveElement, Styled, WeakEntity,
};

use super::{
    rail, status, surface, title_line, Clock, SidebarEvent, SidebarView, GUTTER_REMS, LINE_REMS,
    MACHINE_LABEL_REMS, TITLE_REMS,
};
use crate::design::{space, TOOL};
use crate::machines::MachineTag;
use crate::pr_mark::{mark_label, pr_mark};
use crate::project_stack::{self, Naming, ProjectStack};
use crate::session_list::Row;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Lines {
    Compact,
    Detail,
}

impl Lines {
    pub(super) fn height(self) -> Rems {
        let metadata = match self {
            Self::Compact => 1.,
            Self::Detail => 2.,
        };
        row_height(metadata)
    }
}

/// How tall a row of a title over `metadata` lines stands.
pub(super) fn row_height(metadata: f32) -> Rems {
    rems(
        TITLE_REMS + metadata * (LINE_REMS + space::PART.0) + 2. * (space::SIBLING.0 + GUTTER_REMS),
    )
}

impl SidebarView {
    /// Shared by the virtual list and the row. Never depend on hover or job state.
    pub(super) fn inbox_layout(&self, row: &Row, cx: &App) -> Lines {
        let branch = self
            .workspaces
            .read(cx)
            .get(row.workspace)
            .branch
            .as_deref();
        let remote = !row.id.machine.is_local();
        let (open, _) = self.widths(cx);
        if branch.is_some_and(|name| name != "main")
            || self.prs.read(cx).mark(&row.id).is_some()
            || self.list.origin(row).is_some() && row.parent.is_none()
            || self.list.lead_left_out(&row.id).is_some()
            || remote && (branch.is_some() || row.only_heard() || open.0 < rail::DEFAULT_OPEN_REMS)
        {
            Lines::Detail
        } else {
            Lines::Compact
        }
    }

    pub(super) fn render_row(
        &self,
        row: &Row,
        machine: Option<MachineTag>,
        clock: Clock,
        view: &WeakEntity<Self>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let state = self.row_state(row);
        let lines = self.inbox_layout(row, cx);
        let workspace = self.workspaces.read(cx).get(row.workspace);
        let rename = self.rename_box(row, cx);
        let actions = state
            .hovered
            .then(|| self.render_actions(row, cx))
            .flatten();
        let (title_actions, activity) = match actions {
            Some(actions) if row.pinned.is_none() && rename.is_none() => (Some(actions), None),
            Some(actions) => (None, Some(actions)),
            None => (None, Some(self.row_activity(row, clock, cx))),
        };
        let title = rename.unwrap_or_else(|| {
            title_line(&row.element_id, row.title().into(), row.runtime, cx)
                .when_some(title_actions, |line, actions| {
                    line.child(div().flex_1())
                        .child(h_flex().flex_shrink_0().text_xs().child(actions))
                })
                .into_any_element()
        });
        let mut inner = v_flex()
            .id(SharedString::from(&row.element_id))
            .test_support()
            .gap(space::PART)
            .py(space::SIBLING)
            .child(title);
        let line = || {
            h_flex()
                .min_w_0()
                .h(rems(LINE_REMS))
                .gap(space::SIBLING)
                .text_xs()
                .text_color(theme.muted_foreground)
        };
        let identity = self.identity(row, state, cx);
        let machine = self.inbox_machine(row, cx).or_else(|| {
            machine.filter(|_| !row.id.machine.is_local()).map(|tag| {
                tag.element(
                    format!("{}-machine", row.element_id).into(),
                    Some(rems(MACHINE_LABEL_REMS)),
                    theme,
                )
                .into_any_element()
            })
        });
        let branch = workspace.branch.clone().map(|name| {
            h_flex()
                .min_w_0()
                .gap(space::SIBLING)
                .child(
                    h_flex()
                        .w(rems(LINE_REMS))
                        .flex_shrink_0()
                        .justify_center()
                        .child(Icon::new(Lucide::GitBranch).xsmall()),
                )
                .child(div().min_w_0().truncate().text_ellipsis_start().child(name))
        });
        let end = h_flex().flex_shrink_0().children(activity);
        inner = match lines {
            Lines::Compact => inner.child(
                line()
                    .child(identity)
                    .children(branch)
                    .children(machine)
                    .child(div().flex_1())
                    .child(end),
            ),
            Lines::Detail => {
                let pr = self.prs.read(cx).mark(&row.id).map(|mark| {
                    pr_mark(&mark, theme)
                        .id(SharedString::from(format!("{}-pr", row.element_id)))
                        .test_support()
                        .aria_label(mark_label(&mark))
                        .flex_shrink_0()
                });
                let origin = self.row_origin_tag(row, cx);
                inner
                    .child(line().child(identity).child(div().flex_1()).child(end))
                    .child(
                        line()
                            .children(branch)
                            .children(origin)
                            .children(machine)
                            .child(div().flex_1())
                            .children(pr),
                    )
            }
        };
        self.row_frame(lines.height(), row, state, inner, view, cx)
            .into_any_element()
    }

    fn identity(&self, row: &Row, state: super::RowState, cx: &App) -> gpui_kit::Div {
        let theme = cx.theme();
        let client = self.list.client(row);
        let (icon, name, id) = if let Some(name) = client {
            (
                Icon::new(Lucide::Plug)
                    .xsmall()
                    .flex_shrink_0()
                    .into_any_element(),
                SharedString::from(name),
                format!("{}-client", row.element_id),
            )
        } else {
            let projects = &self.projects_of(row.kind, Some(row.workspace), &row.added, cx);
            (
                ProjectStack::new(
                    format!("{}-projects", row.element_id),
                    projects,
                    rems(LINE_REMS),
                )
                .on(surface(state, theme))
                .into_any_element(),
                project_stack::names(projects, Naming::Full),
                format!("{}-project-names", row.element_id),
            )
        };
        h_flex()
            .min_w_0()
            .when(name.is_empty(), Styled::flex_1)
            .gap(space::SIBLING)
            .child(icon)
            .child(
                div()
                    .id(SharedString::from(id))
                    .test_support()
                    .aria_label(name.clone())
                    .min_w_0()
                    .when(name.is_empty(), Styled::flex_1)
                    .truncate()
                    .font_medium()
                    .child(name),
            )
    }

    fn row_activity(&self, row: &Row, clock: Clock, cx: &Context<'_, Self>) -> AnyElement {
        let agents = self.agent_button(row, cx);
        let show_own = agents.is_none() || row.pinned.is_some() || row.status().is_some();
        h_flex()
            .children(show_own.then(|| status(row, self.asked(row), clock, cx.theme())))
            .children(agents)
            .into_any_element()
    }

    fn agent_button(&self, row: &Row, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let counts = self.list.agent_counts(&row.id)?;
        if counts.waiting == 0
            && (row.status().is_some() || counts.working + counts.failed + counts.done == 0)
        {
            return None;
        }
        let theme = cx.theme();
        let (label, _) = super::tally_words(
            counts.agents,
            &[
                (counts.waiting, theme.warning, "needs you", "need you"),
                (counts.failed, theme.danger, "failed", "failed"),
                (counts.done, theme.success, "done", "done"),
                (counts.working, theme.muted_foreground, "working", "working"),
            ],
        );
        let (number, word, icon, color) = if counts.waiting > 0 {
            (
                counts.waiting,
                if counts.waiting == 1 {
                    "needs you"
                } else {
                    "need you"
                },
                Lucide::CircleAlert,
                theme.warning,
            )
        } else if counts.failed > 0 {
            (counts.failed, "failed", Lucide::CircleX, theme.danger)
        } else if counts.done > 0 {
            (counts.done, "done", Lucide::CircleCheck, theme.success)
        } else {
            (
                counts.working,
                "working",
                Lucide::CircleDashed,
                theme.muted_foreground,
            )
        };
        let id = row.id.clone();
        let button = Button::new(SharedString::from(format!("{}-agents", row.element_id)))
            .ghost()
            .tab_stop(false)
            .with_size(TOOL)
            .accessibility_label(label.clone())
            .tooltip(label)
            .child(
                h_flex()
                    .gap(space::PART)
                    .text_xs()
                    .text_color(color)
                    .child(Icon::new(icon).xsmall())
                    .when(row.status().is_none(), |line| {
                        line.child(format!("{number} {word}"))
                    }),
            )
            // It does something else than its row.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if let Some(child) = this.list.only_request(&id).cloned() {
                    if this.open(&child, cx) {
                        return;
                    }
                }
                cx.emit(SidebarEvent::Agents(id.clone()));
            }));
        Some(button.into_any_element())
    }
}
