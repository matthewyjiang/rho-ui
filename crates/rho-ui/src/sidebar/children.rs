//! A session's children under its row: the fold line that counts them, a
//! row for each, drawn the same whichever tool started it, and the line its
//! finished subagents fold behind once its turn ends.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, IconName, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, Context, Div, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, WeakEntity,
};
use rho_ui_core::{Child, ChildRole, Runtime};

use super::{
    runtime_chip, status, Clock, SidebarView, FOLD_REMS, GUTTER_REMS, LINE_REMS, NEST_REMS,
    PAD_REMS, TITLE_REMS,
};
use crate::design::space;
use crate::pr_mark::{mark_label, state_icon};
use crate::pull_requests::Mark;
use crate::session_list::{FinishedLine, Fold, FoldLine, Parent, Row};

/// A child's row: its agent, runtime and status over its title.
pub(super) const CHILD_ROW_REMS: f32 =
    LINE_REMS + TITLE_REMS + space::PART.0 + 2. * PAD_REMS + 2. * GUTTER_REMS;

impl SidebarView {
    /// A child's row: how it ends (a subagent's result returns into its
    /// parent's turn; a started session is kept), the agent it names, its
    /// runtime and worktree, and its status, over its title.
    pub(super) fn render_child(
        &self,
        row: &Row,
        clock: Clock,
        view: &WeakEntity<Self>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let state = self.row_state(row);
        let right = state
            .hovered
            .then(|| self.render_actions(row, cx))
            .flatten()
            .unwrap_or_else(|| status(row, clock, theme));
        // Only a row with a parent folds under one.
        let Some(Parent { child, .. }) = &row.parent else {
            return div().h(rems(CHILD_ROW_REMS)).into_any_element();
        };
        let prs = self.prs.read(cx);
        let (glyph, says) = ends(child.role());
        let glyph = div()
            .id(SharedString::from(format!("{}-ends", row.element_id)))
            .test_support()
            .aria_label(says)
            .flex_shrink_0()
            .child(Icon::new(glyph).xsmall())
            .into_any_element();
        let meta = child_meta(
            &row.element_id,
            glyph,
            child,
            row.runtime,
            prs.mark(&row.id).as_ref(),
            theme,
        )
        .h(rems(LINE_REMS))
        .child(div().flex_1())
        .child(right);
        let inner = v_flex()
            .id(row.element_id.clone())
            .test_support()
            .gap(space::PART)
            .py(rems(PAD_REMS))
            .child(meta)
            .child(self.rename_box(row, cx).unwrap_or_else(|| {
                div()
                    .h(rems(TITLE_REMS))
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .when(state.active, gpui_kit::component::StyledExt::font_medium)
                    .child(row.title())
                    .into_any_element()
            }));
        Self::row_frame(rems(CHILD_ROW_REMS), row, state, inner, view, cx).into_any_element()
    }

    /// "⌄ 5 agents · 1 needs you · 2 working": the line under a session
    /// that started others, indented as they are, with how many of them
    /// wait for the user, are Done (never under a lead, which reads them
    /// itself) and work. A click opens or closes the fold, unless the
    /// search or the filter holds it open, which leaves out the chevron.
    /// Kit's `Collapsible` owns its content, which here is separate rows of
    /// the virtual list, so the line is laid out by hand, as a shelf header
    /// is.
    pub(super) fn render_fold(&self, line: FoldLine, cx: &Context<'_, Self>) -> AnyElement {
        let theme = cx.theme();
        let starter = self.list.row_at(line.starter);
        let chevron = match line.fold {
            Fold::Open => Some(IconName::ChevronDown),
            Fold::Closed => Some(IconName::ChevronRight),
            Fold::Showing => None,
        };
        let counts = line.counts;
        let count = match counts.agents {
            1 => "1 agent".to_owned(),
            agents => format!("{agents} agents"),
        };
        // As their rows say it, in their colors.
        let parts = [
            (counts.waiting, theme.warning, "needs you", "need you"),
            (counts.done, theme.success, "done", "done"),
            (counts.working, theme.blue, "working", "working"),
        ];
        let parts: Vec<_> = parts
            .into_iter()
            .filter(|&(n, ..)| n > 0)
            .map(|(n, color, one, many)| {
                let word = if n == 1 { one } else { many };
                (color, format!("{n} {word}"))
            })
            .collect();
        let label = std::iter::once(count.clone())
            .chain(parts.iter().map(|(_, part)| part.clone()))
            .collect::<Vec<_>>()
            .join(" · ");
        let key = starter.id.clone();
        let line = nested_line(
            SharedString::from(format!("{}-fold", starter.element_id)),
            label,
            chevron,
            cx,
        )
        .when(line.fold != Fold::Showing, |this| {
            this.on_click(cx.listener(move |this, _, _, cx| this.toggle_fold(&key, cx)))
        })
        .child(count)
        .children(parts.into_iter().map(|(color, part)| {
            h_flex()
                .gap_1()
                .child("·")
                .child(div().text_color(color).child(part))
        }));
        nested_slot(line)
    }

    /// "› 3 finished": under a session's children once its turn ended,
    /// the subagents that finished, folded away until a click shows them.
    pub(super) fn render_finished(&self, line: FinishedLine, cx: &Context<'_, Self>) -> AnyElement {
        let starter = self.list.row_at(line.starter);
        let chevron = if line.open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let label = format!("{} finished", line.finished);
        let key = starter.id.clone();
        let line = nested_line(
            SharedString::from(format!("{}-finished", starter.element_id)),
            label.clone(),
            Some(chevron),
            cx,
        )
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_finished(&key, cx)))
        .child(label);
        nested_slot(line)
    }
}

/// How a child of `role` ends, as an icon and in words: a subagent's
/// result returns into its parent's turn; a session its parent started is
/// kept.
pub(crate) fn ends(role: ChildRole) -> (Lucide, &'static str) {
    match role {
        ChildRole::Delegated => (Lucide::CornerDownLeft, "Result returns here"),
        ChildRole::Started => (Lucide::MessageSquare, "Kept as a session"),
    }
}

/// What a child is, in one line, as its row and its card in its parent's
/// transcript say it: `glyph`, then the agent it names, its runtime, a
/// worktree of its own, and a started session's pull request's state, as
/// `pr` marks it; `id`, its element ID, prefixes theirs.
pub(crate) fn child_meta(
    id: &SharedString,
    glyph: AnyElement,
    child: &Child,
    runtime: Option<Runtime>,
    pr: Option<&Mark<'_>>,
    theme: &Theme,
) -> Div {
    let part = |name: &str| SharedString::from(format!("{id}-{name}"));
    let label = child
        .label(runtime)
        .map(|agent| SharedString::from(agent.to_owned()));
    // A subagent's pull request is its parent's to show.
    let pr = pr.filter(|_| !child.is_delegated());
    h_flex()
        .min_w_0()
        .gap_1()
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(glyph)
        .when_some(label, |meta, label| {
            meta.child(
                div()
                    .id(part("agent"))
                    .test_support()
                    .aria_label(label.clone())
                    .min_w_0()
                    .truncate()
                    .child(label),
            )
        })
        .children(runtime_chip(id, runtime, theme))
        .when(child.worktree(), |meta| {
            meta.child(
                div()
                    .id(part("worktree"))
                    .test_support()
                    .aria_label("In a worktree of its own")
                    .flex_shrink_0()
                    .child(Icon::new(Lucide::GitBranch).xsmall()),
            )
        })
        .when_some(pr, |meta, mark| {
            meta.child(
                div()
                    .id(part("pr"))
                    .test_support()
                    .aria_label(mark_label(mark))
                    .flex_shrink_0()
                    .child(state_icon(mark, theme)),
            )
        })
}

/// A line nested under a row, named `label`, with `chevron` when a click
/// opens or closes what it heads.
fn nested_line(
    id: SharedString,
    label: String,
    chevron: Option<IconName>,
    cx: &Context<'_, SidebarView>,
) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement {
    let theme = cx.theme();
    let hover = theme.sidebar_accent.opacity(0.5);
    h_flex()
        .id(id)
        .test_support()
        .aria_label(label)
        .size_full()
        .px_2()
        .gap_1()
        .rounded(theme.radius)
        .text_xs()
        .text_color(theme.muted_foreground)
        .when_some(chevron, |this, chevron| {
            this.cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(Icon::new(chevron).xsmall())
        })
}

/// `line` in its slot of the list, indented as the children are.
fn nested_slot(line: impl IntoElement) -> AnyElement {
    div()
        .h(rems(FOLD_REMS))
        .px_2()
        .pl(rems(NEST_REMS))
        .py(rems(GUTTER_REMS))
        .child(line)
        .into_any_element()
}
