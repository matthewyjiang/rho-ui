//! Non-text controls. The surface owns the selection, values and checks.

#[path = "moment.rs"]
mod moment;

use super::fields;
use super::page::Form;
use crate::{
    controls::{ANSWER, ANSWER_PAD, Mark, mark, row_title},
    design::{GROUP, SIBLING, chat_fill, ink},
};
use nsh_base::{SliderValue, checkbox, radio, radio_group, slider, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{ChoiceStyle, SurfaceEdit, SurfaceInput, SurfaceNode, SurfaceOption};

/// Of a slider.
const KNOB: Points = px(28.);

pub(super) fn control(form: Form, node: SurfaceNode) -> AnyElement {
    let tried = form.wrong.with(Option::is_some);
    let shown = move |input: &mut SurfaceInput| {
        input.failures.retain(|failure| tried || !failure.blocks);
    };
    let (input, body) = match node {
        SurfaceNode::Choices {
            mut input,
            options,
            style,
        } => {
            shown(&mut input);
            let body = choices(form, &input, options, style);
            (input, body)
        }
        SurfaceNode::CheckBox { mut input, checked } => {
            shown(&mut input);
            let target = input.target.clone();
            let label = std::mem::take(&mut input.label);
            let body = checkbox()
                // One line is 38 points high. Presses count as on 44.
                .hit_slop(EdgeInsets {
                    top: px(3.),
                    bottom: px(3.),
                    ..EdgeInsets::default()
                })
                .my(-ANSWER_PAD)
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
        SurfaceNode::Moment {
            mut input,
            kind,
            value,
        } => {
            shown(&mut input);
            let body = moment::picker(form, &input, kind, value);
            (input, body)
        }
        SurfaceNode::Slider {
            mut input,
            value,
            min,
            max,
            step,
        } => {
            shown(&mut input);
            let target = input.target.clone();
            let mut body = view().child(row_title(value.to_string()));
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
                        .track_style(|s| s.w_full().h(px(44.0)).px(KNOB * 0.5).justify_center())
                        .indicator_style(|s| s.h(px(4.0)).bg(|| theme().input))
                        .range_style(|s| s.bg(ink))
                        .thumb_style(|s| s.size(KNOB).rounded(KNOB * 0.5).bg(ink))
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
        .children((!input.label.is_empty()).then(|| fields::label(input.label)))
        .child(
            view()
                .opacity(if input.editable { 1.0_f32 } else { 0.5 })
                .child(body),
        )
        .children(input.failures.into_iter().map(fields::problem))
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
    let list = view();
    let mut list = if matches!(style, ChoiceStyle::OneChip | ChoiceStyle::Chips) {
        list.flex_row().flex_wrap().gap(SIBLING)
    } else {
        // The last answer's own room isn't part of the gap under it.
        list.mb(-ANSWER_PAD)
    };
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
                    .min_h(ANSWER)
                    .justify_center()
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
                    .min_h(ANSWER)
                    .justify_center()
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
    let words = row_title(label).flex_shrink_1();
    let kind = match style {
        ChoiceStyle::Chips | ChoiceStyle::OneChip => {
            return view()
                .min_h(px(44.))
                .min_w(px(44.))
                .items_center()
                .justify_center()
                .px(px(18.))
                .rounded(px(22.))
                .bg(move || if selected { ink() } else { chat_fill() })
                .child(
                    words
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || if selected { theme().background } else { ink() }),
                );
        }
        ChoiceStyle::Radios => Mark::Choice,
        ChoiceStyle::Checkboxes => Mark::Check,
    };
    view().py(ANSWER_PAD).child(
        view()
            .flex_row()
            .items_start()
            .gap(GROUP)
            .child(mark(kind, move || selected))
            .child(words),
    )
}
