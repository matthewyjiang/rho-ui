//! Choice and slider controls, and the labels and messages shared by all inputs.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Toggle, ToggleGroup, ToggleVariants as _},
    checkbox::Checkbox,
    h_flex,
    radio::{Radio, RadioGroup},
    slider::Slider as KitSlider,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Context, Div, FocusHandle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window,
};
use rho_ui_core::surface::{
    CheckBox, ChoiceOption, ChoiceStyle, Choices, Input, Problem, Slider, Target,
};
use serde_json::Value;

use super::{controls::number_value, emit, Handle, Part, SurfaceEvent, SurfacePanel};
use crate::{
    design::{self, space},
    scroll_keys::SLIDER_CONTEXT,
};

/// Focus belongs to individual options. Moving between them isn't leaving
/// the picker, so watch the group's focus path, not one radio or chip.
pub(super) struct ChoiceVisit {
    focus: FocusHandle,
    touched: bool,
    _leave: Subscription,
}

impl ChoiceVisit {
    pub(super) fn new(
        target: Target,
        window: &mut Window,
        cx: &mut Context<'_, SurfacePanel>,
    ) -> Self {
        let focus = cx.focus_handle();
        let leave = cx.on_focus_out(&focus, window, move |panel, _, _, cx| {
            if let Some(visit) = panel.choices.get_mut(&target) {
                if !visit.touched {
                    visit.touched = true;
                    cx.notify();
                }
            }
        });
        Self {
            focus,
            touched: false,
            _leave: leave,
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub(super) enum Checks {
    Hint,
    Show,
}

impl SurfacePanel {
    /// The color of what is chosen or set in `input`.
    pub(super) fn ink(&self, input: &Input, cx: &App) -> Hsla {
        if self.is_closed(input) {
            cx.theme().muted_foreground
        } else {
            cx.theme().primary
        }
    }

    /// The fill and border of what is chosen in `input`. Once closed it steps
    /// back behind what still waits for an answer: it has an open choice's
    /// border, and a fill that tells it from one in either theme.
    pub(super) fn chosen_colors(&self, input: &Input, cx: &App) -> (Hsla, Hsla) {
        let ink = self.ink(input, cx);
        if self.is_closed(input) {
            (ink.alpha(0.15), cx.theme().input)
        } else {
            (ink.alpha(0.1), ink)
        }
    }

    /// Whether the picker's failed checks matter yet: the reader chose
    /// something or left it.
    pub(super) fn choice_checks(&self, choices: &Choices) -> Checks {
        let touched = self.choices[&choices.input.target].touched;
        if touched || choices.options.iter().any(|option| option.selected) {
            Checks::Show
        } else {
            Checks::Hint
        }
    }

    /// What tells that the reader left the picker `target`.
    pub(super) fn choice_focus(&self, target: &Target) -> &FocusHandle {
        &self.choices[target].focus
    }
}

/// `mark` in the padding before a choice's label, never in the label's space.
pub(super) fn before_label(mark: impl IntoElement) -> Div {
    h_flex()
        .absolute()
        .w_3()
        .top_0()
        .bottom_0()
        .justify_center()
        .child(mark)
}

/// The dot of a chosen option.
pub(super) fn dot(ink: Hsla) -> Div {
    div().size_1p5().rounded_full().bg(ink)
}

/// Writes which of the picker's options are chosen. Its value is their
/// values, in the options' order.
pub(super) fn writer(
    choices: &Choices,
    panel: &Handle,
) -> impl Fn(&[bool], &mut App) + Clone + use<> {
    let (panel, binding) = (panel.clone(), choices.input.binding.clone());
    let edited = choices.input.target.clone();
    let options = choices.options.iter();
    let values: Vec<String> = options.map(|option| option.value.clone()).collect();
    move |chosen, cx| {
        let Some(binding) = binding.clone() else {
            return;
        };
        let value = values
            .iter()
            .zip(chosen)
            .filter(|(_, chosen)| **chosen)
            .map(|(value, _)| Value::String(value.clone()))
            .collect();
        let _ = panel.update(cx, |panel, cx| {
            if let Some(visit) = panel.choices.get_mut(&edited) {
                visit.touched = true;
            }
            cx.emit(SurfaceEvent::Write { binding, value });
        });
    }
}

impl SurfacePanel {
    pub(super) fn render_checkbox(
        &self,
        checkbox: &CheckBox,
        panel: &Handle,
        cx: &App,
    ) -> AnyElement {
        let input = &checkbox.input;
        let (panel, writes) = (panel.clone(), input.binding.clone());
        let kit = Checkbox::new(self.id(Part::Control(&input.target)))
            .with_size(design::FIELD)
            .label(SharedString::from(input.label.clone()))
            .accessibility_label(input.accessible_name.clone())
            .checked(checkbox.checked)
            .disabled(self.is_closed(input))
            .on_click(move |checked, _, cx| {
                if let Some(binding) = writes.clone() {
                    let value = Value::Bool(*checked);
                    emit(&panel, SurfaceEvent::Write { binding, value }, cx);
                }
            });
        self.with_messages(input, kit.into_any_element(), None, Checks::Show, cx)
    }

    pub(super) fn render_choices(&self, choices: &Choices, panel: &Handle, cx: &App) -> AnyElement {
        let input = &choices.input;
        let target = &input.target;
        let options = &choices.options;
        let disabled = self.is_closed(input);
        let chosen: Vec<bool> = options.iter().map(|option| option.selected).collect();
        let write = writer(choices, panel);
        let picker = match choices.style {
            ChoiceStyle::Chips | ChoiceStyle::OneChip => {
                let single = choices.style == ChoiceStyle::OneChip;
                let group = ToggleGroup::new(self.id(Part::Control(target)))
                    .accessibility_label(input.accessible_name.clone())
                    .flex_wrap()
                    .outline()
                    .with_size(design::FIELD)
                    .when(single, ToggleGroup::single)
                    .disabled(disabled)
                    .children(options.iter().enumerate().map(|(ix, option)| {
                        self.chip(self.id(Part::Option(target, ix)), option, choices, cx)
                    }))
                    .on_click(move |chosen, _, cx| write(chosen, cx));
                h_flex().flex_wrap().child(group).into_any_element()
            }
            ChoiceStyle::Checkboxes => v_flex()
                .gap_2()
                .children(options.iter().enumerate().map(|(ix, option)| {
                    let (write, chosen) = (write.clone(), chosen.clone());
                    Checkbox::new(self.id(Part::Option(target, ix)))
                        .with_size(design::FIELD)
                        .label(SharedString::from(option.label.clone()))
                        .checked(option.selected)
                        .disabled(disabled)
                        .on_click(move |checked, _, cx| {
                            let mut chosen = chosen.clone();
                            if let Some(chosen) = chosen.get_mut(ix) {
                                *chosen = *checked;
                            }
                            write(&chosen, cx);
                        })
                }))
                .into_any_element(),
            ChoiceStyle::Radios => {
                let count = options.len();
                RadioGroup::vertical(self.id(Part::Control(target)))
                    .disabled(disabled)
                    .selected_index(options.iter().position(|option| option.selected))
                    .children(options.iter().enumerate().map(|(ix, option)| {
                        Radio::new(self.id(Part::Option(target, ix)))
                            .with_size(design::FIELD)
                            .label(SharedString::from(option.label.clone()))
                    }))
                    .on_click(move |picked, _, cx| {
                        let chosen: Vec<bool> = (0..count).map(|ix| ix == *picked).collect();
                        write(&chosen, cx);
                    })
                    .into_any_element()
            }
        };
        let checks = self.choice_checks(choices);
        let picker = div()
            .track_focus(self.choice_focus(target))
            .child(picker)
            .into_any_element();
        labelled(
            &input.label,
            self.with_messages(input, picker, None, checks, cx),
            cx,
        )
    }

    pub(super) fn render_slider(&self, slider: &Slider, cx: &App) -> AnyElement {
        let input = &slider.input;
        let Some(control) = self.sliders.get(&input.target) else {
            return div().into_any_element();
        };
        let disabled = self.is_closed(input);
        let color = self.ink(input, cx);
        let kit = v_flex()
            .w_full()
            .gap(space::PART)
            .child(
                h_flex()
                    .gap_2()
                    .child(div().text_sm().font_medium().child(input.label.clone()))
                    .child(
                        div()
                            .id(self.id(Part::SliderValue(&input.target)))
                            .test_support()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(number_value(slider.value).to_string()),
                    ),
            )
            .child(
                div()
                    .id(self.id(Part::Control(&input.target)))
                    .test_support()
                    .w_full()
                    .when(disabled, |track| track.opacity(design::DISABLED_OPACITY))
                    .when(!disabled, |track| track.key_context(SLIDER_CONTEXT))
                    .child(
                        KitSlider::new(&control.state)
                            .bg(color)
                            .text_color(color)
                            .accessibility_label(input.accessible_name.clone())
                            .disabled(disabled),
                    ),
            );
        self.with_messages(input, kit.into_any_element(), None, Checks::Show, cx)
    }
}

/// `control` under its `label`, if it has one. Kit's form `Field` would
/// draw the same, but takes its ID and layout from a `Form` around it.
pub(super) fn labelled(label: &str, control: AnyElement, cx: &App) -> AnyElement {
    if label.is_empty() {
        return control;
    }
    v_flex()
        .w_full()
        .gap(space::PART)
        .child(
            div()
                .text_sm()
                .font_medium()
                .text_color(cx.theme().foreground)
                .child(label.to_owned()),
        )
        .child(control)
        .into_any_element()
}

impl SurfacePanel {
    /// `control` over why what it shows is kept out of the data model, if
    /// it is, and the messages of its checks that fail, each colored by
    /// how much it matters: Kit's form `Field` has one muted description
    /// instead.
    pub(super) fn with_messages(
        &self,
        input: &Input,
        control: AnyElement,
        problem: Option<Problem>,
        checks: Checks,
        cx: &App,
    ) -> AnyElement {
        match self.messages(input, problem, checks, cx) {
            Some(messages) => v_flex()
                .w_full()
                .gap_1()
                .child(control)
                .child(messages)
                .into_any_element(),
            None => control,
        }
    }

    pub(super) fn messages(
        &self,
        input: &Input,
        problem: Option<Problem>,
        checks: Checks,
        cx: &App,
    ) -> Option<Div> {
        let (target, failures) = (&input.target, &input.failures);
        if failures.is_empty() && problem.is_none() {
            return None;
        }
        let problem = problem.map(|problem| {
            let says = match problem {
                Problem::NotANumber => "Enter a number",
            };
            design::problem_line(self.id(Part::Problem(target)), says.into(), cx)
        });
        let messages =
            v_flex()
                .w_full()
                .gap_1()
                .children(problem)
                .children(failures.iter().enumerate().map(|(ix, failure)| {
                    let id = self.id(Part::Failure(target, ix));
                    if checks == Checks::Show && failure.blocks() {
                        design::problem_line(id, failure.message.clone().into(), cx)
                            .into_any_element()
                    } else {
                        div()
                            .id(id)
                            .test_support()
                            .aria_label(failure.message.clone())
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(failure.message.clone())
                            .into_any_element()
                    }
                }));
        Some(messages)
    }
}

impl SurfacePanel {
    fn chip(&self, id: SharedString, option: &ChoiceOption, choices: &Choices, cx: &App) -> Toggle {
        let disabled = self.is_closed(&choices.input);
        let chip = Toggle::new(id)
            .relative()
            .px_5()
            .border_color(cx.theme().input)
            .label(option.label.clone())
            .checked(option.selected);
        let chip = if disabled {
            chip.bg(cx.theme().secondary)
                .text_color(cx.theme().muted_foreground)
                .border_color(cx.theme().border)
        } else {
            chip
        };
        if !option.selected {
            return chip;
        }
        let ink = self.ink(&choices.input, cx);
        // The mark occupies the padding, never the label's space.
        let mark = if choices.style == ChoiceStyle::OneChip {
            dot(ink).into_any_element()
        } else {
            let check = Icon::new(Lucide::Check).xsmall().text_color(ink);
            check.into_any_element()
        };
        let mark = before_label(mark).left_1();
        let (fill, border) = self.chosen_colors(&choices.input, cx);
        chip.bg(fill).border_color(border).child(mark)
    }
}
