//! Controls that several screens draw alike. Each is made once, here.

use nsh_base::{
    ButtonElement, CheckboxElement, Input, TabsElement, button, checkbox, tab, tabs, theme, toast,
};
use nsh_core::prelude::*;

use crate::design::{BODY, GROUP, Icon, PART, SIBLING, SMALL, icon, ink, quiet};

/// The side margin of a page.
pub(crate) const MARGIN: Points = px(16.);

/// The width between a page's side margins.
pub(crate) fn page_width() -> Points {
    window().width - safe_area().left - safe_area().right - MARGIN * 2.
}

/// Keeps what is in `element` between a page's side margins.
pub(crate) fn sides<E: Styled>(element: E) -> E {
    element
        .pl(|| safe_area().left + MARGIN)
        .pr(|| safe_area().right + MARGIN)
}

/// What scrolls under a page's header, down to the screen's bottom edge.
pub(crate) fn page_scroll(content: View) -> Scroll {
    scroll()
        .flex_1()
        .fading_edge_length(|| nsh_core::FadingEdge {
            start: GROUP,
            end: px(0.),
        })
        .child(content.pb(|| safe_area().bottom + GROUP))
}

/// A line of a page, its content between the side margins. As a button, all
/// of it is the target.
pub(crate) fn row<E: Styled>(element: E) -> E {
    sides(element)
        .flex_row()
        .items_center()
        .min_h(px(48.))
        .py(px(9.))
}

/// The room above and below an answer's words, half of [`ROW`].
pub(crate) const ANSWER_PAD: Points = px(8.);

/// The least height of an answer, which one short line doesn't fill. The
/// answers touch: none takes another's presses, and there is no dead space
/// between them.
pub(crate) const ANSWER: Points = px(44.);

/// What a row is about.
pub(crate) fn row_title(words: impl IntoReactive<SharedString>) -> Text {
    text(words)
        .text_size(BODY)
        .line_height(px(22.))
        .text_color(ink)
}

/// A row's second line, or what stands at its end.
pub(crate) fn row_detail(words: impl IntoReactive<SharedString>) -> Text {
    text(words)
        .text_size(SMALL)
        .line_height(px(20.))
        .text_color(quiet)
}

/// A row's leading icon, in the column that icons share.
pub(crate) fn row_icon(mark: impl IntoElement) -> View {
    view()
        .w(px(22.))
        .mr(px(14.))
        .flex_shrink_0()
        .items_center()
        .child(mark)
}

/// The end of a row that opens something. Its tip, not its empty square, ends
/// at the margin.
pub(crate) fn row_chevron() -> View {
    view()
        .ml(px(6.))
        .mr(px(-5.))
        .flex_shrink_0()
        .child(icon(Icon::Folded, 16., quiet))
}

/// A text field's outline and fill, around its input.
pub(crate) fn field_frame(
    fill: fn() -> AdaptiveColor,
    focused: impl Fn() -> bool + 'static,
    invalid: impl Fn() -> bool + 'static,
) -> View {
    view()
        .flex_row()
        .items_center()
        .rounded(px(14.))
        .bg(fill)
        .border_2()
        .border_color(move || {
            let theme = theme();
            let ground = color(theme.background).blend(color(fill()));
            if invalid() {
                theme.destructive
            } else if !focused() {
                fill()
            } else if ground.contrast_ratio(ground.blend(color(theme.ring))) < 3. {
                ink()
            } else {
                theme.ring
            }
        })
}

/// A field's height, its outline included.
pub(crate) fn field_height() -> Points {
    px(48.).max(px(22.) * font_scale() + px(26.))
}

/// An input's line is as high as the font's own, which isn't 22 points.
pub(crate) fn input_line() -> Points {
    let font = format!("{}px system-ui", BODY.0 * font_scale());
    nsh_core::element::text_metrics(&font, "Name").height
}

/// Sets `input` up for [`field_frame`], its line in the field's middle.
pub(crate) fn field_input(input: Input) -> Input {
    let height = || field_height() - px(4.);
    field_text(input)
        .h(height)
        .py(move || (height() - input_line()).max(px(0.)) * 0.5)
}

/// Sets `input` up for [`field_frame`], but for its height.
pub(crate) fn field_text(input: Input) -> Input {
    input
        .flex_1()
        .min_w(px(0.))
        .px(GROUP)
        .text_size(BODY)
        .text_color(ink)
        .placeholder_color(|| color(quiet()))
        .caret_color(|| color(ink()))
}

/// The words over a group of rows.
pub(crate) fn section_heading(label: impl IntoReactive<SharedString>) -> Text {
    text(label)
        .text_size(SMALL)
        .line_height(px(20.))
        .text_color(quiet)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    /// Several may be on.
    Check,
    /// One of several is on.
    Choice,
}

/// The mark before the words of something to pick, centered on their first
/// line if they wrap.
pub(crate) fn mark(kind: Mark, on: impl Fn() -> bool + Copy + 'static) -> View {
    let inside = move || match kind {
        Mark::Check => icon(Icon::Check, 14., || theme().background).into_element(),
        Mark::Choice => view()
            .size(px(8.))
            .rounded(px(4.))
            .bg(|| theme().background)
            .into_element(),
    };
    view()
        .h(|| px(22.) * font_scale())
        .flex_shrink_0()
        .justify_center()
        .child(
            view()
                .size(px(20.))
                .rounded(px(match kind {
                    Mark::Check => 6.,
                    Mark::Choice => 10.,
                }))
                .items_center()
                .justify_center()
                .border(px(1.5))
                .border_color(move || if on() { ink() } else { quiet() })
                .bg(move || {
                    if on() {
                        ink()
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .child(when(on, inside)),
        )
}

/// A box to check, and its words.
pub(crate) fn check_row(
    label: &'static str,
    checked: impl Fn() -> bool + Copy + 'static,
    change: impl Fn(bool) + 'static,
) -> CheckboxElement {
    checkbox()
        .accessibility_label(label)
        .checked(checked)
        .on_change(move |next: &bool| change(*next))
        .min_h(px(44.))
        .justify_center()
        .active(|s| s.opacity(0.65))
        .child(
            view()
                .flex_row()
                .items_start()
                .gap(GROUP)
                .child(mark(Mark::Check, checked))
                .child(
                    text(label)
                        .flex_shrink_1()
                        .text_size(BODY)
                        .line_height(px(22.))
                        .text_color(ink),
                ),
        )
}

const TAB_PADDING: Points = px(8.);

/// Whether the words of [`segmented`] fit beside each other in `width`.
pub(crate) fn segments_fit(labels: &[&str], width: Points) -> bool {
    let font = format!("500 {}px system-ui", BODY.0 * font_scale());
    let part = (width - PART * 2.) / labels.len() as f32 - TAB_PADDING * 2.;
    labels
        .iter()
        .all(|label| nsh_core::element::text_metrics(&font, label).width <= part)
}

/// The height of [`segmented`].
pub(crate) fn segments_height(count: usize, fit: bool) -> Points {
    let part = px(44.).max(px(22.) * font_scale());
    PART * 2.
        + if fit {
            part
        } else {
            part * count as f32 + PART * (count as f32 - 1.)
        }
}

/// One of a few views of the same thing, under each other if their words
/// don't fit beside each other.
pub(crate) fn segmented<T: Copy + PartialEq + 'static>(
    parts: &[(T, &'static str)],
    picked: impl Fn() -> T + Copy + 'static,
    fit: impl Fn() -> bool + Copy + 'static,
    pick: impl Fn(T) + Copy + 'static,
) -> TabsElement {
    let parts = parts.iter().map(|&(part, label)| (part, label.into()));
    segments(parts.collect(), picked, fit, pick)
}

/// [`segmented`], of parts known only once they are shown.
pub(crate) fn segments<T: Copy + PartialEq + 'static>(
    parts: Vec<(T, SharedString)>,
    picked: impl Fn() -> T + Copy + 'static,
    fit: impl Fn() -> bool + Copy + 'static,
    pick: impl Fn(T) + Clone + 'static,
) -> TabsElement {
    tabs()
        .p(PART)
        .gap(move || if fit() { px(0.) } else { PART })
        .rounded(px(18.))
        .bg(crate::design::chat_fill)
        .style_when(fit, |s| s.flex_row())
        .children(parts.into_iter().map(move |(part, label)| {
            let pick = pick.clone();
            tab()
                .selected(move || picked() == part)
                .on_press(move || pick(part))
                .accessibility_label(label.clone())
                .min_h(|| px(44.).max(px(22.) * font_scale()))
                .items_center()
                .justify_center()
                .rounded(px(14.))
                .style_when(fit, |s| s.flex_1())
                .active(|s| s.opacity(0.65))
                .bg(move || {
                    if picked() == part {
                        theme().background
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .child(
                    text(label)
                        .text_size(BODY)
                        .line_height(px(22.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || if picked() == part { ink() } else { quiet() }),
                )
        }))
}

/// The top of a sheet's title, and the height of its row.
pub(crate) const SHEET_TOP: Points = px(12.);

pub(crate) fn sheet_title_height() -> Points {
    px(24.) * font_scale() + sheet_title_pad() * 2.
}

/// The room over and under a sheet's title, however many lines it takes. It
/// grows with the words, up to where they need the sheet for themselves.
fn sheet_title_pad() -> Points {
    px(14.) * font_scale().clamp(1., 1.6)
}

/// The shape of every sheet from the bottom, under its grabber.
pub(crate) fn sheet_frame() -> View {
    view()
        .bg(|| theme().background)
        .rounded_t(px(24.))
        .pl(|| MARGIN + safe_area().left)
        .pr(|| MARGIN + safe_area().right)
        .pt(SIBLING)
        .child(
            view()
                .self_center()
                .flex_shrink_0()
                .w(px(36.))
                .h(px(4.))
                .rounded(px(2.))
                .bg(|| theme().input),
        )
}

/// The room under what a sheet shows.
pub(crate) fn sheet_bottom() -> Points {
    safe_area().bottom + GROUP
}

/// The most a sheet that scrolls may take: some of the page stays in view.
pub(crate) fn sheet_limit() -> Points {
    window().height - safe_area().top - keyboard_height() - SIBLING
}

/// A sheet's first row.
pub(crate) fn sheet_title_row() -> View {
    view()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .min_h(sheet_title_height)
        // Over content that reaches up under it.
        .z_index(1)
}

pub(crate) fn sheet_title(title: impl IntoReactive<SharedString>) -> Text {
    text(title)
        .flex_1()
        .py(sheet_title_pad)
        .text_size(px(18.))
        .line_height(px(24.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink)
}

/// [`sheet_title`] beside something `beside` wide. Its words grow with the
/// text size only until the longest would break in two.
pub(crate) fn sheet_title_beside(
    title: impl IntoReactive<SharedString>,
    beside: impl Fn() -> Points + 'static,
) -> Text {
    let title = title.into_reactive();
    let words = title.clone();
    sheet_title(title).max_font_size_multiplier(move || {
        let longest = (words.get().split_whitespace())
            .map(|word| nsh_core::element::text_metrics("600 18px system-ui", word).width)
            .fold(px(1.), Points::max);
        ((page_width() - beside() - GROUP) / longest).max(1.)
    })
}

/// The width of a button's `label` in a sheet's title row.
pub(crate) fn sheet_action_width(label: &str) -> Points {
    let font = format!("500 {}px system-ui", BODY.0 * font_scale());
    nsh_core::element::text_metrics(&font, label)
        .width
        .max(px(44.))
}

pub(crate) fn sheet_done(done: impl Fn() + 'static) -> ButtonElement {
    button()
        .test_id("done")
        .accessibility_label("Done")
        .min_w(px(44.))
        .min_h(px(44.))
        .justify_center()
        .items_end()
        .active(|s| s.opacity(0.65))
        .on_press(done)
        .child(
            text("Done")
                .text_size(BODY)
                .line_height(px(22.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink),
        )
}

/// The way back at the start of a sheet's title row, where a page has it.
pub(crate) fn sheet_back(label: &'static str, back: impl Fn() + 'static) -> ButtonElement {
    button()
        .accessibility_label(label)
        .ml(px(-12.))
        .size(px(44.))
        .flex_shrink_0()
        .justify_center()
        .items_center()
        .active(|s| s.opacity(0.65))
        .on_press(back)
        .child(icon(Icon::Back, 22., ink))
}

/// What a sheet from the bottom shows, under its title.
pub(crate) fn sheet_panel(
    title: impl IntoReactive<SharedString>,
    done: impl Fn() + 'static,
    content: impl IntoElement,
) -> View {
    sheet_frame()
        .child(
            sheet_title_row()
                .child(sheet_title_beside(title, || sheet_action_width("Done")))
                .child(sheet_done(done)),
        )
        .child(content)
}

/// A field that narrows the list under it.
pub(crate) fn search_field(focused: Signal<bool>, input: Input) -> View {
    field_frame(crate::design::chat_fill, move || focused.get(), || false)
        .flex_shrink_0()
        .child(
            view()
                .pl(GROUP)
                .flex_shrink_0()
                .child(icon(Icon::Search, 18., quiet)),
        )
        .child(
            field_input(input)
                .auto_capitalize(AutoCapitalize::None)
                .on_focus(move || focused.set(true))
                .on_blur(move || focused.set(false)),
        )
}

/// The black message over a page's bottom, with what can be done about it.
pub(crate) fn notice(
    message: &'static str,
    dismiss: impl Fn() + 'static,
    action: Option<impl IntoElement>,
) -> impl IntoElement {
    toast()
        .accessibility_label(message)
        .on_dismiss_request(dismiss)
        .child(
            view()
                .bg(ink)
                .rounded(GROUP)
                .min_h(px(54.))
                .flex_row()
                .items_center()
                .pl_4()
                .child(
                    text(message)
                        .py(SIBLING)
                        .flex_1()
                        .text_size(BODY)
                        .text_color(|| theme().background),
                )
                .children(action),
        )
}
