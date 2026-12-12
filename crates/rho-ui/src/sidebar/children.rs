//! Agent labels and marks shared by the sidebar, Agents tab and transcript.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, ActiveTheme as _, Icon, IconName, Sizable as _, Size, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled,
};
use rho_ui_core::{Child, ChildRole, Runtime};

use super::SidebarView;
use crate::logos;
use crate::session_list::Fold;

/// The most the agent a child's row names takes of it, cut past that: a
/// definition's name can be as long as a title. 5 rem holds "explorer"
/// or "lead" whole, as [`super::MACHINE_LABEL_REMS`] holds a machine's.
const AGENT_LABEL_REMS: f32 = 5.;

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
    cx: &App,
) -> Vec<AnyElement> {
    let theme = cx.theme();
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
            logos::runtime_mark(id, runtime, Size::XSmall, cx).map(IntoElement::into_any_element),
        )
        .map(|mark| {
            let muted = div().text_xs().text_color(theme.muted_foreground);
            muted.child(mark).into_any_element()
        })
        .collect()
}

/// A line nested under a row, named `label`, that heads what `fold` says
/// shows: a click calls `toggle`, with a chevron, unless something holds
/// it open ([`Fold::Showing`]), which leaves out both.
pub(super) fn nested_line(
    id: SharedString,
    label: String,
    fold: Fold,
    toggle: impl Fn(&mut SidebarView, &mut Context<'_, SidebarView>) + 'static,
    cx: &Context<'_, SidebarView>,
) -> impl ParentElement + Styled + IntoElement {
    let theme = cx.theme();
    let hover = theme.sidebar_accent.opacity(0.5);
    let chevron = match fold {
        Fold::Open => Some(IconName::ChevronDown),
        Fold::Closed => Some(IconName::ChevronRight),
        Fold::Showing => None,
    };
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
                .on_click(cx.listener(move |this, _, _, cx| toggle(this, cx)))
                .child(Icon::new(chevron).xsmall())
        })
}
