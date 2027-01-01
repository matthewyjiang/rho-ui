//! The sheet for a color that isn't a ready one. The bot above it stays in
//! view, undimmed.

use nsh_base::{
    ColorPickerEvent, SheetEvent, color_area, color_picker, color_slider, input, theme,
};
use nsh_core::{BoxShadow, Color, element::StyleRefinement, prelude::*};
use rho_ui_mascot::Rgb;

use super::{
    Editing,
    look::{Part, hex, parse_hex},
    tiles::paint,
};
use crate::{
    controls::{self, MARGIN, field_frame, field_height, field_input, sheet_title_height},
    design::chat_fill,
};

const AREA: Points = px(256.);
const LEAST_AREA: Points = px(120.);
const KNOB: Points = px(28.);
const OVER_HUE: Points = px(16.);
const HUE: Points = px(44.);
const OVER_HEX: Points = px(20.);

fn rgb_of(color: Hsla) -> Rgb {
    let [_, blue, green, red] = Color::from(color).0.to_le_bytes();
    [red, green, blue]
}

pub(super) fn sheet(edit: Editing) -> impl IntoElement {
    let sheet = Sheet::new(edit);
    nsh_base::sheet()
        .open(move || Some(edit.coloring.get()))
        .close_on_swipe(true)
        .accessibility_label(move || Some(SharedString::from(title(edit.part.get()))))
        .backdrop_style(|s| s.bg(AdaptiveColor::TRANSPARENT))
        .on_open_change(move |event: &SheetEvent| {
            if let SheetEvent::OpenChange(false, _) = event {
                sheet.close();
            }
        })
        .child(sheet.panel())
}

fn title(part: Part) -> &'static str {
    match part {
        Part::Body => "Color",
        Part::Eyes => "Eyes",
    }
}

fn under() -> Points {
    safe_area().bottom + px(12.)
}

/// What the keyboard takes of a sheet, which reaches under the home bar.
fn lifted() -> Points {
    (keyboard_height() - safe_area().bottom).max(px(0.))
}

#[derive(Clone, Copy)]
struct Sheet {
    edit: Editing,
    /// The hex value as typed, until it is taken.
    typed: Signal<Option<String>>,
    typing: Signal<bool>,
    /// The last one of a color that had any, for a gray.
    last_hue: Signal<f32>,
}

impl Sheet {
    fn new(edit: Editing) -> Self {
        Self {
            edit,
            typed: signal(None),
            typing: signal(false),
            last_hue: signal(0.),
        }
    }

    fn now(self) -> Rgb {
        self.edit.draft.get().color(self.edit.part.get())
    }

    fn hue(self) -> f32 {
        let now = paint(self.now());
        if now.s > 0. {
            now.h
        } else {
            self.last_hue.get()
        }
    }

    fn pick(self, color: Rgb) {
        if color != untracked(|| self.now()) {
            self.last_hue.set(untracked(|| self.hue()));
            let part = self.edit.part.get_untracked();
            self.edit.change(|draft| draft.with_color(part, color));
        }
    }

    /// Takes the typed color, or brings the last one back.
    fn take_typed(self) {
        if let Some(color) = self.typed.get_untracked().as_deref().and_then(parse_hex) {
            self.pick(color);
        }
        self.typed.set(None);
    }

    fn close(self) {
        self.take_typed();
        self.edit.coloring.set(false);
    }

    /// The sheet's height, from 12 below the name to the screen's edge or the
    /// keyboard, and the color area's. With too little room it covers the bot
    /// too, and scrolls if that isn't enough either.
    fn heights(self) -> (Points, Points) {
        let head = controls::SHEET_TOP + sheet_title_height();
        let screen = window().height;
        let most = screen - safe_area().top - super::room::header_height() - px(8.);
        let under_name = screen - self.edit.name_bottom() - px(12.);
        if self.typing.get() {
            let needed = head + field_height() + under();
            let height = (under_name - lifted()).max(needed).min(most - lifted());
            return (height, px(0.));
        }
        let around = head + OVER_HUE + HUE + OVER_HEX + field_height() + under();
        let height = if under_name < around + LEAST_AREA {
            (around + LEAST_AREA).min(most)
        } else {
            under_name
        };
        (height, (height - around).min(AREA).max(LEAST_AREA))
    }

    fn panel(self) -> impl IntoElement {
        let pickers = color_picker()
            .value(move || paint(self.now()))
            .on_change(move |event: &ColorPickerEvent| {
                if let ColorPickerEvent::Change(value, _) = event {
                    self.pick(rgb_of(*value));
                }
            })
            .style_when(move || self.typing.get(), |s| s.hidden())
            .child(
                color_area()
                    .test_id("color-area")
                    .accessibility_label("Saturation and brightness")
                    .h(move || self.heights().1)
                    .panel_style(|s| s.rounded(px(14.)))
                    .fill_thumb(true)
                    .thumb_style(knob),
            )
            .child(
                color_slider()
                    .test_id("hue")
                    .accessibility_label("Hue")
                    .mt(OVER_HUE)
                    .h(HUE)
                    .justify_center()
                    .track_style(|s| s.h(px(12.)).rounded(px(6.)))
                    .thumb_style(move |s| {
                        // `fill_thumb` would take the color, not its hue.
                        knob(s).bg(move || {
                            let pure = hsla(self.hue(), 1., 0.5, 1.);
                            AdaptiveColor::new(pure, pure)
                        })
                    }),
            );
        let value = field_frame(|| theme().background, move || self.typing.get(), || false)
            .mt(move || if self.typing.get() { px(0.) } else { OVER_HEX })
            .child(
                field_input(input())
                    .test_id("hex")
                    .label("Hex color")
                    .tabular_nums()
                    .auto_capitalize(AutoCapitalize::Characters)
                    .auto_correct(false)
                    .return_key_type(ReturnKeyType::Done)
                    .value(move || self.typed.get().unwrap_or_else(|| hex(self.now())))
                    .on_change(move |text: &str| self.typed.set(Some(text.to_owned())))
                    .on_focus(move || self.typing.set(true))
                    .on_blur(move || {
                        self.typing.set(false);
                        self.take_typed();
                    }),
            );
        let body = scroll()
            .flex_1()
            .bounces(false)
            .mx(-MARGIN)
            // A knob reaches past the ends of its line or area.
            .mt(KNOB * -0.5)
            .keyboard_taps(KeyboardTaps::Always)
            .child(
                view()
                    .px(MARGIN)
                    .pt(KNOB * 0.5)
                    .pb(under)
                    .child(pickers)
                    .child(value),
            );
        controls::sheet_panel(
            move || title(self.edit.part.get()),
            move || self.close(),
            body,
        )
        .bg(chat_fill)
        .h(move || self.heights().0)
        .shadow([BoxShadow {
            offset_x: px(0.),
            offset_y: px(8.),
            blur: px(28.),
            spread: px(0.),
            inset: false,
            color: black().alpha(0.24).into(),
        }])
    }
}

/// A white ring, so that the knob shows on every color.
fn knob(style: StyleRefinement) -> StyleRefinement {
    style
        .size(KNOB)
        .rounded(KNOB * 0.5)
        .border(px(3.))
        .border_color(AdaptiveColor::new(white(), white()))
        .shadow([BoxShadow {
            offset_x: px(0.),
            offset_y: px(1.),
            blur: px(4.),
            spread: px(0.),
            inset: false,
            color: black().alpha(0.3).into(),
        }])
}
