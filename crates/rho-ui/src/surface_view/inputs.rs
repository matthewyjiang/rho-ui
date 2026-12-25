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
    div, AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement,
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
            .disabled(input.binding.is_none() || self.stale.is_some())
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
        let disabled = input.binding.is_none() || self.stale.is_some();
        let values: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let chosen: Vec<bool> = options.iter().map(|option| option.selected).collect();
        // The picker's value is the chosen options' values, in the
        // options' order.
        let write = {
            let (panel, binding, edited) = (panel.clone(), input.binding.clone(), target.clone());
            move |chosen: &[bool], cx: &mut App| {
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
        };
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
        let visit = &self.choices[target];
        let checks = if visit.touched || chosen.iter().any(|yes| *yes) {
            Checks::Show
        } else {
            Checks::Hint
        };
        let picker = div()
            .track_focus(&visit.focus)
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
        let disabled = input.binding.is_none() || self.stale.is_some();
        let color = if disabled {
            cx.theme().muted_foreground
        } else {
            cx.theme().primary
        };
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
        let (target, failures) = (&input.target, &input.failures);
        if failures.is_empty() && problem.is_none() {
            return control;
        }
        let problem = problem.map(|problem| {
            let says = match problem {
                Problem::NotANumber => "Enter a number",
            };
            design::problem_line(self.id(Part::Problem(target)), says.into(), cx)
        });
        v_flex()
            .w_full()
            .gap_1()
            .child(control)
            .children(problem)
            .children(failures.iter().enumerate().map(|(ix, failure)| {
                let id = self.id(Part::Failure(target, ix));
                if checks == Checks::Show && failure.blocks() {
                    design::problem_line(id, failure.message.clone().into(), cx).into_any_element()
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
            }))
            .into_any_element()
    }
}

impl SurfacePanel {
    fn chip(&self, id: SharedString, option: &ChoiceOption, choices: &Choices, cx: &App) -> Toggle {
        let disabled = choices.input.binding.is_none() || self.stale.is_some();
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
        let ink = if disabled {
            cx.theme().muted_foreground
        } else {
            cx.theme().primary
        };
        // The mark occupies the padding, never the label's space.
        let mark = h_flex()
            .absolute()
            .left_1()
            .w_3()
            .top_0()
            .bottom_0()
            .justify_center();
        let mark = if choices.style == ChoiceStyle::OneChip {
            mark.child(div().size_1p5().rounded_full().bg(ink))
        } else {
            mark.child(Icon::new(Lucide::Check).xsmall().text_color(ink))
        };
        chip.bg(ink.alpha(0.1)).border_color(ink).child(mark)
    }
}
