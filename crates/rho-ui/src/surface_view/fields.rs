//! Text, number, date and time fields and their read-only values.

use gpui_kit::assets::IconName;
use gpui_kit::base::{InputBase, TestSupportExt as _};
use gpui_kit::component::{
    date_picker::DatePicker,
    h_flex,
    input::{Input, NumberInput},
    label::Label,
    time_field::TimeField,
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Rems,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};
use rho_ui_core::surface::{Failure, Field};

use super::{
    controls::{FieldControl, MomentPicker, TextControl, TextInput},
    inputs::{labelled, Checks},
    Part, SurfacePanel,
};
use crate::design;
use crate::typed::{textarea, OnRestart};

/// Room for the two step buttons and a signed, six-digit value.
const NUMBER_WIDTH: Rems = Rems(9.);

#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldState {
    Ready,
    Invalid,
    Disabled,
}

impl SurfacePanel {
    pub(super) fn render_field(&self, field: &Field, cx: &App) -> AnyElement {
        let input = &field.input;
        let Some(widget) = self.fields.get(&input.target) else {
            return div().into_any_element();
        };
        let checks = if widget.show_errors() {
            Checks::Show
        } else {
            Checks::Hint
        };
        let state = if !widget.is_bound() || self.stale.is_some() {
            FieldState::Disabled
        } else if checks == Checks::Show && input.failures.iter().any(Failure::blocks) {
            FieldState::Invalid
        } else {
            FieldState::Ready
        };
        let name = SharedString::from(input.accessible_name.clone());
        let id = self.id(Part::Control(&input.target));
        let (control, problem) = match &widget.control {
            FieldControl::Text(text) => {
                let control = if state == FieldState::Disabled {
                    readout(text, field, id, name, cx)
                } else {
                    editor(text, id, name, state, cx)
                };
                (control, text.problem)
            }
            FieldControl::Moment(moment) => (picker(&moment.picker, id, name, state, cx), None),
        };
        labelled(
            &input.label,
            self.with_messages(input, control, problem, checks, cx),
            cx,
        )
    }
}

/// Kit's disabled editor halves ink opacity, twice for numbers. Use its
/// disabled frame with a label instead, keeping secrets masked.
fn readout(
    text: &TextControl,
    field: &Field,
    id: SharedString,
    name: SharedString,
    cx: &App,
) -> AnyElement {
    let empty = text.shown.is_empty();
    let value = if empty {
        &field.placeholder
    } else {
        &text.shown
    };
    let secret = matches!(text.input, TextInput::Obscured(_));
    InputBase::new(id)
        .when(!secret, |frame| frame.aria_value(text.shown.clone()))
        .when(!field.placeholder.is_empty(), |frame| {
            frame.aria_placeholder(field.placeholder.clone())
        })
        .accessibility_label(name)
        .disabled(true)
        .flex()
        .items_center()
        .px_2()
        .py_1()
        .min_h(rems(2.))
        .max_w_full()
        .when(matches!(text.input, TextInput::Number(_)), |field| {
            field.w(NUMBER_WIDTH).justify_center()
        })
        .when(matches!(text.input, TextInput::Long(_)), |field| {
            field.min_h(rems(5.)).items_start()
        })
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
        .bg(cx.theme().secondary)
        .child(
            Label::new(value.clone())
                .id("value")
                .masked(!empty && secret)
                .text_sm()
                .text_color(cx.theme().muted_foreground),
        )
        .into_any_element()
}

fn editor(
    text: &TextControl,
    id: SharedString,
    name: SharedString,
    state: FieldState,
    cx: &App,
) -> AnyElement {
    let input = &text.input;
    let invalid = state == FieldState::Invalid || text.problem.is_some();
    match input {
        TextInput::Line(state) | TextInput::Obscured(state) => Input::new(state)
            .id(id)
            .aria_label(name)
            .with_size(design::FIELD)
            .when(matches!(input, TextInput::Obscured(_)), Input::mask_toggle)
            // The focus ring takes over the border while typing.
            .when(invalid, |field| {
                field.border_color(cx.theme().danger).suffix(
                    Icon::new(IconName::CircleAlert)
                        .small()
                        .text_color(cx.theme().danger),
                )
            })
            .into_any_element(),
        // NumberInput and Textarea don't take an ID; their frames do.
        TextInput::Number(state) => div()
            .id(id)
            .test_support()
            .w(NUMBER_WIDTH)
            .max_w_full()
            .child(
                NumberInput::new(state)
                    .accessibility_label(name)
                    .with_size(design::FIELD)
                    .when(invalid, |field| field.border_color(cx.theme().danger)),
            )
            .into_any_element(),
        TextInput::Long(state) => div()
            .id(id)
            .test_support()
            .child(
                textarea(state, OnRestart::Loses)
                    .aria_label(name)
                    .with_size(design::FIELD)
                    .when(invalid, |field| field.border_color(cx.theme().danger)),
            )
            .into_any_element(),
    }
}

fn picker(
    kind: &MomentPicker,
    id: SharedString,
    name: SharedString,
    state: FieldState,
    cx: &App,
) -> AnyElement {
    // The date picker reserves room for its calendar and, when present,
    // the time. Without the calendar the time keeps its natural width.
    let disabled = state == FieldState::Disabled;
    let invalid = state == FieldState::Invalid;
    let control = match kind {
        MomentPicker::Date(state) | MomentPicker::DateTime(state) => DatePicker::new(state)
            .accessibility_label(name.clone())
            .with_size(design::FIELD)
            .appearance(!disabled)
            .disabled(disabled)
            .when(disabled, |picker| {
                picker
                    .h_8()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().secondary)
                    .text_color(cx.theme().muted_foreground)
            })
            .when(invalid, |picker| picker.border_color(cx.theme().danger))
            .into_any_element(),
        MomentPicker::Time(state) => TimeField::new(state)
            .invalid(invalid)
            .with_size(design::FIELD)
            .disabled(disabled)
            .when(disabled, |field| {
                field
                    .opacity(1.)
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
            })
            .into_any_element(),
    };
    h_flex()
        .id(id)
        .test_support()
        .aria_label(name)
        .max_w_full()
        .w(rems(match kind {
            MomentPicker::Date(_) => 12.,
            MomentPicker::DateTime(_) => 16.,
            MomentPicker::Time(_) => 8.,
        }))
        .child(control)
        .into_any_element()
}
