//! The pieces the Agents surface's parts, headers and rows are built of.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    collapsible::Collapsible, h_flex, list::ListItem, tooltip::Tooltip, v_flex, ActiveTheme as _,
    Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled,
};

use crate::{
    design::{self, space},
    session_list::Status,
    sidebar,
};

/// What a row's eye says, while the agent watches its PR.
const WATCHED: &str = "Watched by the agent";

/// `header` in a part header's type: small, bold and muted, over a gap.
pub(super) fn header_type<E: Styled>(header: E, cx: &App) -> E {
    header
        .pb_1()
        .text_xs()
        .font_semibold()
        .text_color(cx.theme().muted_foreground)
}

/// What a session is doing, in row `row_id`, with the icon, color and word
/// of its row in the sidebar.
pub(super) fn status_mark(row_id: &str, status: Status, cx: &App) -> AnyElement {
    let (icon, color) = sidebar::status_icon(status, cx.theme());
    let label = status.word();
    h_flex()
        .id(SharedString::from(format!("{row_id}-status")))
        .test_support()
        .aria_label(label.clone())
        .flex_shrink_0()
        .gap_1()
        .text_xs()
        .text_color(color)
        .child(icon.xsmall())
        .child(label)
        .into_any_element()
}

/// The eye that says the agent watches row `row_id`'s PR.
pub(super) fn watched_mark(row_id: &str, cx: &App) -> AnyElement {
    div()
        .id(SharedString::from(format!("{row_id}-watched")))
        .test_support()
        .aria_label(WATCHED)
        .tooltip(|window, cx| Tooltip::new(WATCHED).build(window, cx))
        .flex_shrink_0()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(Lucide::Eye).xsmall())
        .into_any_element()
}

/// `text`, small and muted, at a row's right end.
pub(super) fn note(text: &'static str, cx: &App) -> AnyElement {
    div()
        .flex_shrink_0()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}

/// Row `id`, one line [`design::LIST_ROW`] tall whatever it holds: `lead`,
/// then `title`, taking the free width and cut to fit, then `marks`, which
/// give way from the last in a narrow row ([`design::title_and_marks`]),
/// and `state` at its right end.
pub(super) fn row(
    id: &SharedString,
    lead: AnyElement,
    title: SharedString,
    marks: Vec<AnyElement>,
    state: Option<AnyElement>,
    cx: &App,
) -> ListItem {
    let shown = div()
        .id(SharedString::from(format!("{id}-title")))
        .test_support()
        .child(title.clone());
    ListItem::new(id.clone())
        .accessibility_label(title)
        .h(design::LIST_ROW)
        .px_2()
        .rounded(cx.theme().radius)
        .child(
            h_flex()
                .min_w_0()
                // The lead stands apart from the title; the marks and state
                // sit close, so a narrow row keeps its title.
                .gap(space::PART)
                .text_sm()
                .child(div().flex_shrink_0().mr(space::PART).child(lead))
                .child(design::title_and_marks(shown, marks))
                .children(state),
        )
}

/// A part's plain header, `label`, as element `id`.
pub(super) fn part_header(id: &'static str, label: &'static str, cx: &App) -> AnyElement {
    let header = div().id(id).test_support().aria_label(label).child(label);
    header_type(header, cx).into_any_element()
}

/// A part of the surface: `header` over `rows`, if any.
pub(super) fn part(header: AnyElement, rows: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    let rows: Vec<AnyElement> = rows.into_iter().collect();
    let open = !rows.is_empty();
    Collapsible::new()
        .open(open)
        .gap_0p5()
        .child(header)
        .when(open, |this| this.content(v_flex().gap_0p5().children(rows)))
        .into_any_element()
}
