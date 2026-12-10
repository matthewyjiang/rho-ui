//! Joined groups of [`CHROME`]-sized choices, one of which is in use, as
//! in the session settings panel and the Machines page's Graph | List: its
//! items, whose selection fades from one to the next, and whether a row of
//! them fits.
//!
//! Each group is Base's `RadioGroup` of Base `Radio`s (gpui-base 0.12.0):
//! the group is one Tab stop, the arrow keys move the choice and Space
//! picks the focused one, and each item has its own name to assistive
//! technology. Base draws nothing, so each item is drawn as Kit's outline
//! `Toggle` of the same size is, and the items are joined as Kit's
//! segmented `ToggleGroup` joins its toggles: gpui-component 0.12.0's
//! `button/toggle.rs`, its size table (`Toggle::render`, lines 185-190),
//! its outline and pressed colors (196-219) and its joins
//! (`ToggleGroup::render`, 356-397). Kit's styled `Radio` is a dot and a
//! label, and its `ToggleGroup` takes no keyboard (its test
//! `legacy_toggle_group_keyboard_click_does_not_reach_the_group_callback`).

use gpui_kit::base::{Radio, RadioGroup};
use gpui_kit::component::{ActiveTheme as _, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    font, point, px, relative, rems, App, Axis, BoxShadow, ClickEvent, InteractiveElement as _,
    MouseButton, ParentElement as _, Pixels, Rems, SharedString, StatefulInteractiveElement as _,
    Styled as _, TextRun, Window,
};

use crate::design::CHROME;
use crate::motion;

/// How Kit sizes a toggle of [`CHROME`] size, which an item is drawn as.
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

/// The width of the ring keyboard focus draws.
#[expect(
    clippy::disallowed_methods,
    reason = "Kit's tabs draw keyboard focus as a 2 px ring"
)]
const RING: Pixels = px(2.);

/// How opaque a control that takes no change draws, as Kit draws a
/// disabled outline button, radio or switch: at half (gpui-component
/// 0.12.0's `button/button.rs` `disabled`, `radio.rs`, `switch.rs`).
pub(crate) const OFF: f32 = 0.5;

/// The side of a Kit toggle that shows only its icon.
pub(crate) const SQUARE: Rems = METRICS.least;

/// A row of `items` joined into one outline, a radio group named `label`
/// to assistive technology.
pub(crate) fn group(
    id: &'static str,
    label: &'static str,
    items: impl IntoIterator<Item = Radio>,
) -> RadioGroup {
    let items: Vec<Radio> = items.into_iter().collect();
    let count = items.len();
    let last = count.saturating_sub(1);
    RadioGroup::new(id)
        .axis(Axis::Horizontal)
        .aria_label(label)
        .flex()
        .items_center()
        .children(items.into_iter().enumerate().map(|(ix, item)| {
            let item = item.set_position(ix + 1, count);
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

/// An item of a [`group`] labelled `label`, which also names it to
/// assistive technology unless the caller names it again, checked when it
/// is the group's `current`. A click, an arrow key landing on it, or Space
/// picks it, through `pick`, which is told how; `pick` is `None` while the
/// group takes no change, which dims it ([`OFF`]). It does nothing while
/// it is the choice. While the group's selection moves, its fill and label fade between the two
/// ([`motion::selection`]).
pub(crate) fn item<T: PartialEq>(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    (item, current): (T, T),
    pick: Option<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
    window: &mut Window,
    cx: &mut App,
) -> Radio {
    let id: SharedString = id.into();
    let label: SharedString = label.into();
    let checked = item == current;
    let target = if checked { 1. } else { 0. };
    let shown = motion::selection(id.clone(), target, window, cx);
    let radio = Radio::new(id)
        .checked(checked)
        .disabled(pick.is_none())
        .accessibility_label(label.clone())
        .child(label);
    let look = match (checked, &pick) {
        (true, _) => Look::Checked,
        (false, Some(_)) => Look::Pickable,
        (false, None) => Look::Still,
    };
    let radio =
        outline_toggle(radio, look, shown, cx).when(pick.is_none(), |this| this.opacity(OFF));
    match pick {
        Some(pick) => radio.on_change(move |_, event, window, cx| pick(event, window, cx)),
        // Kept from whatever holds the keyboard around it, as a disabled
        // Base `Toggle` keeps its press (gpui-base 0.12.0's `toggle.rs`).
        None => radio.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
    }
}

/// How an item draws at rest.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    /// The choice: lit.
    Checked,
    /// Another the group can pick: lit while hovered.
    Pickable,
    /// Another, while the group takes no change.
    Still,
}

/// `radio` drawn as Kit's outline toggle of [`CHROME`] size, as `look`
/// asks, or `shown` lit partway while its selection fades. Keyboard focus draws the theme's ring inside
/// it, as Kit's tabs do (gpui-component 0.12.0's `tab/tab.rs`,
/// `Tab::render`): inside, the next item doesn't cover it, and it takes
/// the corners the group's joins leave.
fn outline_toggle(radio: Radio, look: Look, shown: Option<f32>, cx: &App) -> Radio {
    let theme = cx.theme();
    let ring = theme.ring;
    radio
        .flex()
        .items_center()
        .justify_center()
        .line_height(relative(1.25))
        .min_w(METRICS.least)
        .h(METRICS.least)
        .px(METRICS.padding)
        .text_size(METRICS.text)
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.tokens.background)
        .when(look == Look::Checked, |this| {
            this.bg(theme.tokens.accent)
                .text_color(theme.accent_foreground)
        })
        // Registered always, as Kit's toggle does: GPUI refreshes a hover
        // only while one is set.
        .hover(|this| {
            if look != Look::Pickable {
                return this;
            }
            this.bg(theme.tokens.accent)
                .text_color(theme.accent_foreground)
        })
        .when_some(shown, |this, shown| {
            // The outline fill and the checked one, on the panel.
            let fill = |color| theme.popover.blend(color);
            let (rest, lit) = (
                fill(theme.tokens.background.color),
                fill(theme.tokens.accent.color),
            );
            this.bg(rest.blend(lit.opacity(shown))).text_color(
                theme
                    .popover_foreground
                    .blend(theme.accent_foreground.opacity(shown)),
            )
        })
        .focus_visible(|style| {
            style.shadow(vec![BoxShadow {
                color: ring,
                offset: point(Pixels::ZERO, Pixels::ZERO),
                blur_radius: Pixels::ZERO,
                spread_radius: RING,
                inset: true,
            }])
        })
}

/// Whether items labelled `labels` fit side by side in `room` at their
/// own widths, as items that grow from their content (`flex_grow`, no
/// basis) take: each label in the theme's font with the item's padding,
/// or the item's least width, and the outlines between them. Measured,
/// not a constant: the font is the user's choice.
pub(crate) fn fits(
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
