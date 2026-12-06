//! The panel's joined groups of [`CHROME`] toggles, one of which is the
//! choice: its items, whose selection fades from one to the next, and
//! whether a row of them fits.
//!
//! Kit's own `ToggleGroup::segmented().single()` draws this, but takes no
//! keyboard: it acts on a click that reaches the group, which a focused
//! item's Enter or Space never does (gpui-component 0.12.0's
//! `button/toggle.rs`, its test
//! `legacy_toggle_group_keyboard_click_does_not_reach_the_group_callback`).
//! So each item here is a Kit `Toggle` that acts itself, in Base's
//! `ToggleGroup`, joined as Kit's segmented group joins them
//! (`ToggleGroup::render`, lines 356-397).
//!
//! What Kit's toggle looks like, copied here to measure it and fade it, is
//! from the same file: its size table (`Toggle::render`, lines 185-190)
//! and its outline and pressed colors (196-219).

use gpui_kit::base::ToggleGroup;
use gpui_kit::component::{
    button::{Toggle, ToggleVariants as _},
    ActiveTheme as _, Sizable as _, Size,
};
use gpui_kit::{
    font, px, rems, App, ParentElement as _, Pixels, Rems, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextRun, Window,
};

use crate::design::CHROME;
use crate::motion;

/// How Kit sizes a toggle of [`CHROME`] size.
struct Metrics {
    /// Its label's text size.
    text: Rems,
    /// Its padding, each side.
    padding: Rems,
    /// Its least width, and its height.
    least: Rems,
}

const METRICS: Metrics = match CHROME {
    // `min_w_5().h_5().px_0p5().text_xs()`
    Size::XSmall => Metrics {
        text: Rems(0.75),
        padding: Rems(0.125),
        least: Rems(1.25),
    },
    // `min_w_6().h_6().px_1().text_sm()`
    Size::Small => Metrics {
        text: Rems(0.875),
        padding: Rems(0.25),
        least: Rems(1.5),
    },
    // `min_w_9().h_9().px_3().text_base()`
    Size::Large => Metrics {
        text: Rems(1.),
        padding: Rems(0.75),
        least: Rems(2.25),
    },
    // `min_w_8().h_8().px_2().text_sm()`
    _ => Metrics {
        text: Rems(0.875),
        padding: Rems(0.5),
        least: Rems(2.),
    },
};

/// The width of a toggle's outline.
#[expect(
    clippy::disallowed_methods,
    reason = "Kit draws a toggle's border 1 px wide"
)]
const HAIRLINE: Pixels = px(1.);

/// The side of a toggle that shows only its icon.
pub(super) const SQUARE: Rems = METRICS.least;

/// A row of `items` joined into one outline, named `label` to assistive
/// technology.
pub(super) fn group(
    id: &'static str,
    label: &'static str,
    items: impl IntoIterator<Item = Toggle>,
) -> ToggleGroup {
    let items: Vec<Toggle> = items.into_iter().collect();
    let last = items.len().saturating_sub(1);
    ToggleGroup::new(id)
        .aria_label(label)
        .flex()
        .items_center()
        .children(items.into_iter().enumerate().map(|(ix, item)| {
            // The first keeps its left edge and corners, the last its
            // right ones; each after the first shares its left edge.
            match ix {
                _ if last == 0 => item,
                0 => item.rounded_r_none(),
                _ if ix == last => item.rounded_l_none().border_l_0(),
                _ => item.rounded_none().border_l_0(),
            }
        }))
}

/// An item of a [`group`], checked when it is the group's `current`; a
/// click on it, or Enter or Space, picks it, and does nothing while it is
/// the choice. While the group's selection moves, its fill and label fade
/// between Kit's two ([`motion::selection`]); at rest Kit draws it.
pub(super) fn item<T: PartialEq>(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    (item, current): (T, T),
    pick: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Toggle {
    let id: SharedString = id.into();
    let checked = item == current;
    let toggle = Toggle::new(id.clone())
        .outline()
        .with_size(CHROME)
        .label(label)
        .checked(checked)
        .on_click(move |&on, window, cx| {
            if on {
                pick(window, cx);
            }
        });
    let target = if checked { 1. } else { 0. };
    let Some(shown) = motion::selection(id, target, window, cx) else {
        return toggle;
    };
    // An outline toggle's fill and its pressed one, on the panel.
    let theme = cx.theme();
    let fill = |color| theme.popover.blend(color);
    let (rest, lit) = (
        fill(theme.tokens.background.color),
        fill(theme.tokens.accent.color),
    );
    toggle.bg(rest.blend(lit.opacity(shown))).text_color(
        theme
            .popover_foreground
            .blend(theme.accent_foreground.opacity(shown)),
    )
}

/// Whether items labelled `labels` fit side by side in `room` at their
/// own widths, as items that grow from their content (`flex_grow`, no
/// basis) take: each label in the theme's font with the item's padding,
/// or the item's least width, and the outlines between them. Measured,
/// not a constant: the font is the user's choice.
pub(super) fn fits(
    labels: impl IntoIterator<Item = &'static str>,
    room: Pixels,
    window: &Window,
    cx: &App,
) -> bool {
    let rem = window.rem_size();
    let size = METRICS.text.to_pixels(rem);
    let font = font(cx.theme().font_family.clone());
    let needed = labels.into_iter().fold(HAIRLINE, |needed, label| {
        let run = TextRun {
            len: label.len(),
            font: font.clone(),
            color: cx.theme().foreground,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text = window
            .text_system()
            .shape_line(SharedString::new_static(label), size, &[run], None)
            .width;
        let padded = text + rems(METRICS.padding.0 * 2.).to_pixels(rem);
        needed + padded.max(METRICS.least.to_pixels(rem)) + HAIRLINE
    });
    needed <= room
}
