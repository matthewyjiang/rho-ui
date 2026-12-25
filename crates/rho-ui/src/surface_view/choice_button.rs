//! Choices beside a section's title: a check box or a picker's options, each
//! drawn as one of the block of buttons.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::CheckboxIndicator;
use gpui_kit::component::{
    button::Button, h_flex, ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rems, AnyElement, App, IntoElement as _, ParentElement as _, Pixels, Rems, Role,
    SharedString, Styled as _, Window,
};
use rho_ui_core::surface::{CheckBox, ChoiceStyle, Choices, Input};
use serde_json::Value;

use super::{
    emit,
    inputs::{before_label, dot, writer},
    pointer::Does,
    render::{share_room, width_around},
    Handle, Part, SurfaceEvent, SurfacePanel,
};
use crate::design::{self, space};

/// What stands before a choice in a block of buttons, chosen or not. A
/// check stands for "sent" there, so that a choice never has one.
#[derive(Clone, Copy)]
pub(super) enum Mark {
    /// Of a picker's option, once it is chosen.
    Dot,
    /// Of a check box.
    Square,
}

impl Mark {
    /// How wide a choice with this mark draws `label`, chosen or not.
    pub(super) fn width(self, label: &str, window: &Window) -> Pixels {
        let around = match self {
            Self::Dot => rems(0.5 + 2. * DOT_ROOM.0),
            Self::Square => rems(1.25 + 1. + space::SIBLING.0),
        };
        width_around(label, around, window)
    }
}

/// What an option keeps free on both sides of its label, so that its dot
/// moves nothing.
const DOT_ROOM: Rems = Rems(1.);

/// The corner of Kit's check box.
#[expect(clippy::disallowed_methods, reason = "Kit has it in pixels")]
const CORNER: Pixels = px(4.);

/// A choice drawn as one of a block of buttons.
struct Choice<'a> {
    input: &'a Input,
    /// Which option of a picker it is; a check box has one.
    ix: usize,
    id: SharedString,
    label: &'a str,
    name: SharedString,
    chosen: bool,
    mark: Mark,
}

impl Choice<'_> {
    /// The square of Kit's check box, which Kit draws only with its own label
    /// and its own press.
    fn square(&self, cx: &App) -> CheckboxIndicator {
        let (checked, theme) = (self.chosen, cx.theme());
        CheckboxIndicator::new()
            .checked(checked)
            .size_4()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(theme.muted_foreground)
            .bg(theme.input_background())
            .rounded(theme.radius.min(CORNER))
            .styles(|styles| {
                styles.checked(|style| style.border_color(theme.primary).bg(theme.tokens.primary))
            })
            .when(checked, |square| {
                square.child(
                    Icon::new(Lucide::Check)
                        .size_3()
                        .text_color(theme.primary_foreground),
                )
            })
    }
}

impl SurfacePanel {
    /// `checkbox` as one of a block of buttons, called `title` where it has
    /// no name of its own.
    pub(super) fn render_checkbox_button(
        &self,
        checkbox: &CheckBox,
        title: &SharedString,
        panel: &Handle,
        cx: &App,
    ) -> AnyElement {
        let input = &checkbox.input;
        let choice = Choice {
            input,
            ix: 0,
            id: self.id(Part::Control(&input.target)),
            label: &input.label,
            name: name_or(input, title),
            chosen: checkbox.checked,
            mark: Mark::Square,
        };
        let (writes, checked, emits) = (input.binding.clone(), checkbox.checked, panel.clone());
        self.render_choice(choice, panel, cx, move |cx| {
            if let Some(binding) = writes.clone() {
                let value = Value::Bool(!checked);
                emit(&emits, SurfaceEvent::Write { binding, value }, cx);
            }
        })
    }

    /// The options of `choices`, each as one of a block of buttons.
    pub(super) fn render_option_buttons<'a>(
        &'a self,
        choices: &'a Choices,
        panel: &'a Handle,
        cx: &'a App,
    ) -> impl Iterator<Item = AnyElement> + 'a {
        let input = &choices.input;
        choices.options.iter().enumerate().map(move |(ix, option)| {
            let choice = Choice {
                input,
                ix,
                id: self.id(Part::Option(&input.target, ix)),
                label: &option.label,
                name: option.label.clone().into(),
                chosen: option.selected,
                mark: Mark::Dot,
            };
            // As in Kit's group of toggles, a press on what is chosen clears it.
            let mut next: Vec<bool> = match choices.style {
                ChoiceStyle::Chips | ChoiceStyle::Checkboxes => choices
                    .options
                    .iter()
                    .map(|option| option.selected)
                    .collect(),
                ChoiceStyle::OneChip | ChoiceStyle::Radios => vec![false; choices.options.len()],
            };
            next[ix] = !option.selected;
            let write = writer(choices, panel);
            self.render_choice(choice, panel, cx, move |cx| write(&next, cx))
        })
    }

    fn render_choice(
        &self,
        choice: Choice<'_>,
        panel: &Handle,
        cx: &App,
        choose: impl Fn(&mut App) + 'static,
    ) -> AnyElement {
        let Choice { input, chosen, .. } = choice;
        let control = &self.controls[&input.target];
        let press = &control.presses[choice.ix];
        let closed = self.is_closed(input);
        let ink = self.ink(input, cx);
        let label = div()
            .min_w_0()
            .whitespace_normal()
            .child(choice.label.to_owned());
        let line = match choice.mark {
            Mark::Dot => h_flex()
                .relative()
                .min_w_0()
                .px(DOT_ROOM)
                .when(chosen, |line| line.child(before_label(dot(ink)).left_0()))
                .child(label),
            Mark::Square => h_flex()
                .min_w_0()
                .gap(space::SIBLING)
                .child(
                    choice
                        .square(cx)
                        .when(closed, |square| square.opacity(design::DISABLED_OPACITY)),
                )
                .child(label),
        };
        let kit = Button::new(choice.id)
            .outline()
            .with_size(design::FIELD)
            .map(share_room)
            .track_focus(&press.focus)
            .accessibility_label(choice.name)
            .toggled(chosen)
            .selected(chosen)
            .disabled(closed)
            .text_color(if closed {
                cx.theme().muted_foreground
            } else {
                cx.theme().foreground
            })
            .when(chosen, |kit| {
                let (fill, border) = self.chosen_colors(input, cx);
                kit.bg(fill).border_color(border)
            })
            .map(|kit| match choice.mark {
                Mark::Dot => kit.px_1(),
                Mark::Square => kit.role(Role::CheckBox),
            })
            .child(line)
            .on_click({
                let (panel, target) = (panel.clone(), input.target.clone());
                let (control, press) = (Rc::clone(control), Rc::clone(press));
                move |event, _, cx| {
                    if press.counts(event) && control.is_open(&panel, &target, cx) {
                        choose(cx);
                    }
                }
            });
        self.pointer
            .guard(kit, press, Does::Chooses)
            .into_any_element()
    }
}

/// What assistive technology calls `input` beside the title `title`.
pub(super) fn name_or(input: &Input, title: &SharedString) -> SharedString {
    if input.accessible_name.is_empty() {
        title.clone()
    } else {
        input.accessible_name.clone().into()
    }
}
