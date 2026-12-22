//! The pieces the Agents surface's parts, headers and rows are built of.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    h_flex, list::ListItem, tooltip::Tooltip, v_flex, ActiveTheme as _, Icon, Sizable as _,
    StyledExt as _,
};
use gpui_kit::{
    div, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Rems,
    SharedString, StatefulInteractiveElement as _, Styled, Window,
};

use crate::design::{self, space};
use crate::fold::Folding;
use crate::work::Disclosure;

/// `header` in a part header's type: small, bold and muted, over a gap.
pub(super) fn header_type<E: Styled>(header: E, cx: &App) -> E {
    header
        .pb_1()
        .text_xs()
        .font_semibold()
        .text_color(cx.theme().muted_foreground)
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

/// Row `id` of a request that waits on the person: its `question` over
/// `asker`, the title of the session that asks.
pub(super) fn ask_row(
    id: &SharedString,
    question: SharedString,
    asker: SharedString,
    cx: &App,
) -> ListItem {
    let theme = cx.theme();
    let alert = Icon::new(Lucide::CircleAlert).xsmall();
    let who = div()
        .id(SharedString::from(format!("{id}-asker")))
        .test_support()
        .aria_label(asker.clone())
        .truncate()
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(asker);
    ListItem::new(id.clone())
        .accessibility_label(question.clone())
        .px_2()
        .rounded(theme.radius)
        .child(
            h_flex()
                .items_start()
                .gap(space::SIBLING)
                .child(
                    h_flex()
                        .flex_shrink_0()
                        // As tall as the question's first line.
                        .h(design::ROW_LINE)
                        .text_color(theme.warning)
                        .child(alert),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(question_text(format!("{id}-question").into(), question))
                        .child(who),
                ),
        )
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
        // A card is a button, which keeps its text on one line.
        .whitespace_normal()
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
            v_flex()
                .pt_0p5()
                .gap_0p5()
                .children(rows)
                .into_any_element()
        },
    )
}

/// A part of the surface: `header` over `rows`.
pub(super) fn part(header: AnyElement, rows: Folding) -> AnyElement {
    v_flex().child(header).child(rows).into_any_element()
}
