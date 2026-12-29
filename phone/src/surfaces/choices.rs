//! Non-text controls. The surface owns the selection, values and checks.

#[path = "moment.rs"]
mod moment;

use super::page::Form;
use crate::design::{BODY, GROUP, Icon, SIBLING, SMALL, icon, ink, quiet};
use nsh_base::{SliderValue, checkbox, radio, radio_group, slider, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{ChoiceStyle, SurfaceEdit, SurfaceInput, SurfaceNode, SurfaceOption};

pub(super) fn control(form: Form, node: SurfaceNode) -> AnyElement {
    let (input, body) = match node {
        SurfaceNode::Choices {
            input,
            options,
            style,
        } => {
            let body = choices(form, &input, options, style);
            (input, body)
        }
        SurfaceNode::CheckBox { mut input, checked } => {
            let target = input.target.clone();
            let label = std::mem::take(&mut input.label);
            let body = checkbox()
                .accessibility_label(input.accessible_name.clone())
                .disabled(!input.editable)
                .invalid(!input.failures.is_empty())
                .checked(checked)
                .on_change(move |next: &bool| {
                    form.edit(&target, SurfaceEdit::Checked { checked: *next })
                })
                .child(option_label(label, checked, ChoiceStyle::Checkboxes))
                .into_element();
            (input, body)
        }
        SurfaceNode::Moment { input, kind, value } => {
            let body = moment::picker(form, &input, kind, value);
            (input, body)
        }
        SurfaceNode::Slider {
            input,
            value,
            min,
            max,
            step,
        } => {
            let target = input.target.clone();
            let mut body = view().child(text(value.to_string()).text_color(ink).text_size(BODY));
            if min < max {
                // NSH tracks the drag. Rebuilding the page mid-drag loses the gesture.
                body = body.child(
                    slider()
                        .accessibility_label(input.accessible_name.clone())
                        .disabled(!input.editable)
                        .min(min)
                        .max(max)
                        .step(step)
                        .value(SliderValue::Single(value))
                        .track_style(|s| s.w_full().h(px(44.0)).px(GROUP).justify_center())
                        .indicator_style(|s| s.h(px(4.0)).bg(|| theme().input))
                        .range_style(|s| s.bg(|| theme().primary))
                        .thumb_style(|s| s.size(px(24.0)).rounded(GROUP).bg(|| theme().primary))
                        .on_change_end(move |next: &SliderValue| {
                            form.edit(&target, SurfaceEdit::Slid { value: next.end() })
                        }),
                );
            }
            (input, body.into_element())
        }
        _ => return view().into_element(),
    };
    view()
        .gap(SIBLING)
        .children((!input.label.is_empty()).then(|| {
            text(input.label)
                .text_size(BODY)
                .text_color(ink)
                .font_weight(FontWeight::SEMIBOLD)
        }))
        .child(
            view()
                .opacity(if input.editable { 1.0_f32 } else { 0.5 })
                .child(body),
        )
        .children(input.failures.into_iter().map(|failure| {
            text(failure.message)
                .text_size(SMALL)
                .text_color(|| theme().destructive)
        }))
        .into_element()
}

fn choices(
    form: Form,
    input: &SurfaceInput,
    options: Vec<SurfaceOption>,
    style: ChoiceStyle,
) -> AnyElement {
    let single = matches!(style, ChoiceStyle::Radios | ChoiceStyle::OneChip);
    let invalid = !input.failures.is_empty();
    let mut list = view();
    if matches!(style, ChoiceStyle::OneChip | ChoiceStyle::Chips) {
        list = list.flex_row().flex_wrap().gap(SIBLING);
    }
    for (index, option) in options.into_iter().enumerate() {
        let target = input.target.clone();
        let form = form.clone();
        let choose = move |_: &bool| {
            form.edit(
                &target,
                SurfaceEdit::Option {
                    option: index as u32,
                },
            )
        };
        let label = option_label(option.label.clone(), option.selected, style);
        list = if single {
            list.child(
                radio()
                    .accessibility_label(option.label)
                    .checked(option.selected)
                    .disabled(!input.editable)
                    .on_change(choose)
                    .child(label),
            )
        } else {
            list.child(
                checkbox()
                    .accessibility_label(option.label)
                    .checked(option.selected)
                    .disabled(!input.editable)
                    .invalid(invalid)
                    .on_change(choose)
                    .child(label),
            )
        };
    }
    if single {
        radio_group()
            .accessibility_label(input.accessible_name.clone())
            .invalid(invalid)
            .child(list)
            .into_element()
    } else {
        list.into_element()
    }
}

fn option_label(label: String, selected: bool, style: ChoiceStyle) -> impl IntoElement {
    let row = view()
        .min_h(px(44.0))
        .min_w(px(44.0))
        .flex_row()
        .items_center()
        .gap(GROUP);
    let label = text(label).flex_shrink_1().text_size(BODY);
    if matches!(style, ChoiceStyle::Chips | ChoiceStyle::OneChip) {
        let chip = row.px(GROUP).rounded(px(22.0)).justify_center();
        return if selected {
            chip.bg(|| theme().primary)
                .child(label.text_color(|| theme().primary_foreground))
        } else {
            chip.border_1()
                .border_color(|| theme().input)
                .child(label.text_color(ink))
        };
    }
    let round = style == ChoiceStyle::Radios;
    let mark = view()
        .size(px(20.0))
        .flex_shrink_0()
        .rounded(px(if round { 10.0 } else { 5.0 }))
        .items_center()
        .justify_center();
    let mark = if !selected {
        mark.border_1().border_color(quiet)
    } else if round {
        mark.bg(|| theme().primary).child(
            view()
                .size(px(8.0))
                .rounded(px(4.0))
                .bg(|| theme().primary_foreground),
        )
    } else {
        mark.bg(|| theme().primary)
            .child(icon(Icon::Check, 14.0, || theme().primary_foreground))
    };
    row.child(mark).child(label.text_color(ink))
}
