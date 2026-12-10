//! The sessions a session started under its row: the fold line that counts
//! them and a row for each. Its subagents show only in its Agents tab,
//! which draws their rows with the same parts. A holder's sessions get a
//! second line, for the machine each runs on.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Icon, IconName, Sizable as _, Size, Theme,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, relative, rems, AnyElement, Context, Hsla, InteractiveElement as _, IntoElement,
    ParentElement, Rems, SharedString, StatefulInteractiveElement, Styled, WeakEntity,
};
use rho_ui_core::{Child, ChildRole, Runtime};

use super::{
    status, Clock, Indent, SidebarView, FOLD_REMS, GUTTER_REMS, LINE_REMS, NEST_REMS,
    SHELVED_PAD_REMS, SHELVED_ROW_REMS, TITLE_REMS,
};
use crate::design::{self, space};
use crate::logos;
use crate::pr_mark::{mark_label, state_icon};
use crate::session_list::{Fold, FoldLine, Parent, Row, SettledLine, Status};

/// The most of a child's row "Asking" and its starter's title take.
const ASKING_SHARE: f32 = 0.4;

/// A child's row: one line, as tall as a shelved row.
pub(super) const CHILD_ROW_REMS: f32 = SHELVED_ROW_REMS;

/// A holder's session's row: a child's, and a line for its machine.
pub(super) const HELD_ROW_REMS: f32 = CHILD_ROW_REMS + LINE_REMS;

/// Where a child's row sits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Under {
    /// Under the session that started it.
    Session,
    /// Under the holder whose outside agent started it.
    Holder,
}

/// The most the agent a child's row names takes of it, cut past that: a
/// definition's name can be as long as a title. 5 rem holds "explorer"
/// or "lead" whole, as [`super::MACHINE_LABEL_REMS`] holds a machine's.
const AGENT_LABEL_REMS: f32 = 5.;

impl SidebarView {
    /// A started session's row under its starter, on one line as its row
    /// in the Agents tab: how it ends (kept, as a session), its title, cut
    /// to fit, the agent it names and its runtime, which give way from the
    /// last in a narrow row ([`design::title_and_marks`]), its PR, and its
    /// status at the right, which hovering swaps for Settle, or Restore
    /// once it is away from the fold ([`Row::away`]), muted as a shelved
    /// row is. Renaming it, the box takes all but the glyph.
    pub(super) fn render_child(
        &self,
        row: &Row,
        clock: Clock,
        view: &WeakEntity<Self>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        self.render_under(row, Under::Session, clock, view, cx)
    }

    /// A holder's session's row under it: a child's line, with the title
    /// whole, then the machine it runs on in a machine tag
    /// ([`Self::held_tag`]), under the title.
    pub(super) fn render_held(
        &self,
        row: &Row,
        clock: Clock,
        view: &WeakEntity<Self>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        self.render_under(row, Under::Holder, clock, view, cx)
    }

    /// A row under a starter, as `under` lays it out.
    fn render_under(
        &self,
        row: &Row,
        under: Under,
        clock: Clock,
        view: &WeakEntity<Self>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let state = self.row_state(row);
        let right = state
            .hovered
            .then(|| Self::icon_actions(row, cx))
            .flatten()
            .unwrap_or_else(|| status(row, self.asked(row), clock, theme));
        let away = row.away();
        // Only a row with a parent folds under one.
        let height = match under {
            Under::Session => CHILD_ROW_REMS,
            Under::Holder => HELD_ROW_REMS,
        };
        let Some(Parent { child, .. }) = &row.parent else {
            return div().h(rems(height)).into_any_element();
        };
        let glyph = ends_mark(&row.element_id, child.role(), theme).mr(space::PART);
        let inner = h_flex()
            // The lead stands apart from the title; the marks and state
            // sit close, so a narrow row keeps its title.
            .gap(space::PART)
            .child(glyph);
        // Renaming, the box takes the line.
        let inner = if let Some(rename) = self.rename_box(row, cx) {
            inner.child(rename)
        } else {
            let title = div()
                .id(SharedString::from(format!("{}-title", row.element_id)))
                .test_support()
                .text_sm()
                .when(state.active, gpui_kit::component::StyledExt::font_medium)
                .when(away && !state.active, |this| {
                    this.text_color(theme.muted_foreground)
                })
                .child(SharedString::from(row.display_title()));
            let marks = child_marks(&row.element_id, child, row.runtime, theme);
            let pr = self.prs.read(cx).mark(&row.id).map(|mark| {
                div()
                    .id(SharedString::from(format!("{}-pr", row.element_id)))
                    .test_support()
                    .aria_label(mark_label(&mark))
                    .flex_shrink_0()
                    .child(state_icon(&mark, theme))
            });
            // "Asking" and a starter's title, often long, gives way to the
            // child's own title: at most two fifths of the row, so the title
            // keeps more than it after the glyph and gaps.
            let asking = !state.hovered && row.status() == Some(Status::Asking);
            inner
                .child(design::title_and_marks(title, marks))
                .children(match under {
                    Under::Session => self.machine_pill(row, cx),
                    Under::Holder => None,
                })
                .children(pr)
                .child(
                    div()
                        .map(|this| {
                            if asking {
                                this.flex().min_w_0().max_w(relative(ASKING_SHARE))
                            } else {
                                this.flex_shrink_0()
                            }
                        })
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(right),
                )
        };
        let id = SharedString::from(&row.element_id);
        let inner = match under {
            Under::Session => inner.id(id),
            // Under the title: past the glyph, its margin and the gap.
            Under::Holder => v_flex().id(id).child(inner.h(rems(TITLE_REMS))).child(
                h_flex()
                    .h(rems(LINE_REMS))
                    .pl(ENDS_MARK + space::PART + space::PART)
                    .min_w_0()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .children(self.held_tag(row, cx)),
            ),
        }
        .test_support()
        .py(rems(SHELVED_PAD_REMS));
        Self::row_frame(rems(height), row, Indent::Family, state, inner, view, cx)
            .into_any_element()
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
        // As their rows say it, in their colors.
        let (label, words) = tally_words(
            counts.agents,
            &[
                (counts.waiting, theme.warning, "needs you", "need you"),
                (counts.done, theme.success, "done", "done"),
                (counts.working, theme.blue, "working", "working"),
            ],
        );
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
        .children(words);
        nested_slot(line)
    }

    /// "› 12 settled": the line over the sessions of an active family
    /// settled or snoozed on their own ([`SettledLine`]), indented as they
    /// are. A click shows them under it, or hides them.
    pub(super) fn render_settled(&self, line: SettledLine, cx: &Context<'_, Self>) -> AnyElement {
        let starter = self.list.row_at(line.starter);
        let chevron = if line.open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let label = format!("{} settled", line.count);
        let key = starter.id.clone();
        let line = nested_line(
            SharedString::from(format!("{}-settled", starter.element_id)),
            label.clone(),
            Some(chevron),
            cx,
        )
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_settled(&key, cx)))
        .child(label);
        nested_slot(line)
    }
}

/// How many agents there are, then each part of them `parts` counts; see
/// [`tally`]. A fold line and the header of a box of children's cards
/// count alike.
pub(crate) fn tally_words(
    agents: usize,
    parts: &[(usize, Hsla, &str, &str)],
) -> (String, Vec<AnyElement>) {
    let count = match agents {
        1 => "1 agent".to_owned(),
        agents => format!("{agents} agents"),
    };
    tally(count, parts)
}

/// `head`, then each of `parts`, as (count, color, word for one, word for
/// more), in words and as the elements that say it: "5 agents · 1 needs
/// you · 2 working", each part in its color. A part of none is left out.
pub(super) fn tally(
    head: String,
    parts: &[(usize, Hsla, &str, &str)],
) -> (String, Vec<AnyElement>) {
    let mut label = head.clone();
    let mut words = vec![head.into_any_element()];
    for &(n, color, one, many) in parts.iter().filter(|&&(n, ..)| n > 0) {
        let word = if n == 1 { one } else { many };
        let part = format!("{n} {word}");
        label.push_str(" · ");
        label.push_str(&part);
        words.push(
            h_flex()
                .gap_1()
                .child("·")
                .child(div().text_color(color).child(part))
                .into_any_element(),
        );
    }
    (label, words)
}

/// The width of [`ends_mark`]'s glyph: Kit's extra-small icon.
const ENDS_MARK: Rems = Rems(0.75);

/// How a child of `role` ends, as element `id`'s `-ends`: an icon, and
/// words for it, as a child's row, its row in the Agents tab and its card
/// lead with it. A subagent's result returns into its parent's turn; a
/// session its parent started is kept.
pub(crate) fn ends_mark(id: &str, role: ChildRole, theme: &Theme) -> impl Styled + IntoElement {
    let (glyph, says) = match role {
        ChildRole::Delegated => (Lucide::CornerDownLeft, "Result returns here"),
        ChildRole::Started => (Lucide::MessageSquare, "Kept as a session"),
    };
    div()
        .id(SharedString::from(format!("{id}-ends")))
        .test_support()
        .aria_label(says)
        .flex_shrink_0()
        .text_color(theme.muted_foreground)
        .child(Icon::new(glyph).xsmall())
}

/// What a child's row and card name after its title, as marks that give
/// way from the last in a narrow row ([`design::title_and_marks`]): the
/// agent it names and its runtime's mark. `id`, the row's or card's element
/// ID, prefixes theirs.
pub(crate) fn child_marks(
    id: &str,
    child: &Child,
    runtime: Option<Runtime>,
    theme: &Theme,
) -> Vec<AnyElement> {
    let label = child.label(runtime).map(|agent| {
        let label = SharedString::from(agent.to_owned());
        div()
            .id(SharedString::from(format!("{id}-agent")))
            .test_support()
            .aria_label(label.clone())
            .max_w(rems(AGENT_LABEL_REMS))
            .truncate()
            .child(label)
            .into_any_element()
    });
    label
        .into_iter()
        .chain(
            logos::runtime_mark(id, runtime, Size::XSmall, theme)
                .map(IntoElement::into_any_element),
        )
        .map(|mark| {
            let muted = div().text_xs().text_color(theme.muted_foreground);
            muted.child(mark).into_any_element()
        })
        .collect()
}

/// A line nested under a row, named `label`, with `chevron` when a click
/// opens or closes what it heads.
pub(super) fn nested_line(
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
pub(super) fn nested_slot(line: impl IntoElement) -> AnyElement {
    div()
        .h(rems(FOLD_REMS))
        .px_2()
        .pl(rems(NEST_REMS))
        .py(rems(GUTTER_REMS))
        .child(line)
        .into_any_element()
}
