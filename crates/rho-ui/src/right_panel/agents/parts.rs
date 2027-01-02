//! The pieces the Agents surface's parts, headers and rows are built of.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    h_flex, list::ListItem, tooltip::Tooltip, v_flex, ActiveTheme as _, Size, StyledExt as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Rems,
    SharedString, StatefulInteractiveElement as _, Styled, Window,
};

use crate::design::space;
use crate::fold::Folding;
use crate::work::Disclosure;

/// A line of a name or a question: 20 px under its 14 px text.
const NAME_LINE: Rems = Rems(1.25);

/// A line of small text: 16 px under its 12 px.
const SMALL_LINE: Rems = Rems(1.);

/// The icon that leads a row: 16 px.
pub(super) const SIGN: Size = Size::Medium;

/// `header` in a part header's type: small, bold and muted.
pub(super) fn header_type<E: Styled>(header: E, cx: &App) -> E {
    header
        .text_xs()
        .line_height(SMALL_LINE)
        .font_semibold()
        .text_color(cx.theme().muted_foreground)
}

/// Row `id`, called `label`: `sign`, an icon, beside the first line of
/// `text`, its name over what it says, which wraps, and `end` at the right
/// of that line.
pub(super) fn row(
    id: &SharedString,
    label: SharedString,
    sign: AnyElement,
    text: Vec<AnyElement>,
    end: Vec<AnyElement>,
    cx: &App,
) -> ListItem {
    let first_line = || h_flex().flex_shrink_0().h(NAME_LINE);
    let row = h_flex()
        .items_start()
        .gap(space::SIBLING)
        .child(first_line().child(sign))
        .child(v_flex().flex_1().min_w_0().gap_0p5().children(text))
        .children((!end.is_empty()).then(|| first_line().gap(space::PART).children(end)));
    ListItem::new(id.clone())
        .accessibility_label(label)
        .px_2()
        .py_1p5()
        .rounded(cx.theme().radius)
        .child(row)
}

/// `name`, whole, as the name in row `id`.
pub(super) fn name(id: &SharedString, name: SharedString) -> impl Styled + IntoElement {
    div()
        .id(SharedString::from(format!("{id}-title")))
        .test_support()
        .text_sm()
        .line_height(NAME_LINE)
        .child(name)
}

/// A line under a row's name, small and muted.
pub(super) fn under(cx: &App) -> gpui_kit::Div {
    h_flex()
        .flex_wrap()
        .gap_x(space::PART)
        .text_xs()
        .line_height(SMALL_LINE)
        .text_color(cx.theme().muted_foreground)
}

/// `question` as element `id`, on up to three lines, and whole in a tooltip
/// that cuts only a script ([`tooltip_lines`]).
pub(super) fn question_text(id: SharedString, question: SharedString) -> impl IntoElement {
    let whole = question.clone();
    div()
        .id(id)
        .test_support()
        .aria_label(question.clone())
        .tooltip(move |window, cx| {
            Tooltip::new(whole.clone())
                .max_w(QUESTION_WIDTH)
                .line_clamp(tooltip_lines(window))
                .text_ellipsis()
                .build(window, cx)
        })
        .text_sm()
        .line_height(NAME_LINE)
        .line_clamp(3)
        .text_ellipsis()
        .child(question)
}

/// The widest a question's tooltip gets before it wraps.
const QUESTION_WIDTH: Rems = Rems(24.);

/// How many lines of a question a tooltip has room for in `window`, as an
/// approval asks with its whole script and a tooltip doesn't scroll. A line of
/// `text_sm` is 1.41 rem (measured); counting 1.5 and leaving two out makes
/// room for the tooltip's frame.
fn tooltip_lines(window: &Window) -> usize {
    let room = usize::from(window.viewport_size().height);
    let line = usize::from(window.rem_size() * 1.5);
    (room / line).saturating_sub(2).max(3)
}

/// A part's plain header, `label`, as element `id`.
pub(super) fn part_header(id: &'static str, label: &'static str, cx: &App) -> AnyElement {
    let header = div().id(id).test_support().aria_label(label).child(label);
    header_type(header, cx).into_any_element()
}

/// The rows of a part, `id`, which fold away and back as `shows` says, and
/// are built only while some of them show.
pub(super) fn part_rows(
    id: &'static str,
    shows: Disclosure,
    rows: impl FnOnce(&mut Window, &mut App) -> Vec<AnyElement> + 'static,
) -> Folding {
    Folding::new(
        SharedString::from(format!("{id}-rows")),
        shows,
        |window, cx| {
            let rows = rows(window, cx);
            v_flex().children(rows).into_any_element()
        },
    )
}

/// The space above a workstream that follows another thing in its part, more
/// than is between the rows inside one.
pub(super) fn apart(row: AnyElement) -> AnyElement {
    div().pt(rems(0.75)).child(row).into_any_element()
}
