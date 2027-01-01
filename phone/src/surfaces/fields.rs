use super::page::Form;
use crate::{
    controls::{field_frame, field_input, field_text, input_line, row_detail},
    design::{PART, SIBLING, chat_fill, quiet},
};
use nsh_base::input;
use nsh_core::prelude::*;
use rho_mobile_core::{SurfaceEdit, SurfaceFailure, SurfaceField, SurfaceFieldKind};

pub(super) fn field(form: Form, field: SurfaceField) -> AnyElement {
    let kind = field.kind;
    let long = kind == SurfaceFieldKind::Long;
    let editor = form.input(&field.input.target, field.input.editable);
    let viewport = form.viewport;
    let wrong = form.wrong;
    let group = element_ref();
    let frame = element_ref();
    form.show_when_wrong(field.input.target.clone(), group);
    // Over its label and message, where they don't all fit.
    form.show_when_wrong(field.input.target.clone(), frame);
    let binding = stored((form, field.input.target));
    let focused = signal(false);
    // An empty field isn't wrong before someone had the chance to fill it in.
    let left = signal(false);

    // Bind properties, not the editor's lifetime, to the draft. Never feed a
    // replacement obscured field's value to an outgoing plain-text editor.
    let current = computed(move || {
        let (form, target) = binding.get();
        form.field(&target).filter(|f| f.kind == kind)
    });
    let failures = computed(move || {
        let all = left.get() || wrong.with(Option::is_some);
        let mut failures = current.with(|f| {
            f.as_ref()
                .map_or_else(Vec::new, |f| f.input.failures.clone())
        });
        failures.retain(|failure| all || !failure.blocks);
        failures
    });
    let editor_view = if long {
        let line = || input_line().max(px(22.) * font_scale());
        field_text(input())
            .h(move || line() * 3. + px(22.))
            .py(px(11.))
    } else {
        field_input(input())
    };
    let editor_view = editor_view
        .element_ref(&editor)
        .label(field.input.accessible_name)
        .placeholder(field.placeholder)
        .masked(kind == SurfaceFieldKind::Obscured)
        .multiline(long)
        .keyboard_type(if kind == SurfaceFieldKind::Number {
            KeyboardType::NumbersAndPunctuation
        } else {
            KeyboardType::Default
        })
        .submit_behavior(if long {
            SubmitBehavior::Newline
        } else {
            SubmitBehavior::Submit
        })
        .disabled(move || current.with(|f| f.as_ref().is_none_or(|f| !f.input.editable)))
        .value(move || current.get().map_or_else(String::new, |f| f.value))
        .on_change(move |text: &str| {
            let (form, target) = binding.get();
            form.edit(&target, SurfaceEdit::Text { text: text.into() });
        })
        .on_focus(move || {
            focused.set(true);
            let (form, target) = binding.get();
            form.focused(&target);
        })
        .on_blur(move || {
            focused.set(false);
            left.set(true);
            let (form, target) = binding.get();
            form.blur(&target);
        })
        .on_submit(move |_: &str| {
            let (form, target) = binding.get();
            form.next(&target);
        });

    effect(move || {
        // The keyboard and the row above it come after the focus.
        viewport.get();
        if focused.get() {
            let nearest = RevealOptions::default()
                .vertical(ScrollAlignment::Nearest)
                .animated(false);
            group.reveal(nearest);
            // Where its name takes the room too, the field itself counts.
            frame.reveal(nearest);
        }
    });
    view()
        .element_ref(&group)
        .children((!field.input.label.is_empty()).then(|| label(field.input.label)))
        .child(
            field_frame(
                chat_fill,
                move || focused.get(),
                move || failures.with(|all| all.iter().any(|failure| failure.blocks)),
            )
            .element_ref(&frame)
            .child(editor_view),
        )
        .child(dynamic(move || {
            view().children(failures.get().into_iter().map(problem))
        }))
        .into_element()
}

/// The name over a field.
pub(super) fn label(words: String) -> Text {
    row_detail(words).pb(SIBLING)
}

/// What is wrong with a field or a choice, or only worth knowing.
pub(super) fn problem(failure: SurfaceFailure) -> Text {
    row_detail(failure.message).pt(PART).text_color(move || {
        if failure.blocks {
            nsh_base::theme().destructive
        } else {
            quiet()
        }
    })
}
