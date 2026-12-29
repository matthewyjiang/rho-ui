use super::page::Form;
use crate::design::{BODY, BODY_LINE, GROUP, SIBLING, SMALL, ink, quiet};
use nsh_base::{input, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{SurfaceEdit, SurfaceField, SurfaceFieldKind};

pub(super) fn field(form: Form, field: SurfaceField) -> AnyElement {
    let kind = field.kind;
    let long = kind == SurfaceFieldKind::Long;
    let editor = form.input(&field.input.target, field.input.editable);
    let binding = stored((form, field.input.target));
    let focused = signal(false);

    // Bind properties, not the editor's lifetime, to the draft. Never feed a
    // replacement obscured field's value to an outgoing plain-text editor.
    let current = computed(move || {
        let (form, target) = binding.get();
        form.field(&target).filter(|f| f.kind == kind)
    });
    let failures = computed(move || {
        current.with(|f| {
            f.as_ref()
                .map_or_else(Vec::new, |f| f.input.failures.clone())
        })
    });
    let editor_view = input()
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
            let (form, target) = binding.get();
            form.blur(&target);
        })
        .on_submit(move |_: &str| {
            let (form, target) = binding.get();
            form.next(&target);
        })
        .h(move || {
            let line = BODY_LINE * font_scale();
            if long {
                line * 3. + GROUP + GROUP
            } else {
                px(44.).max(line + SIBLING + SIBLING)
            }
        })
        .px(GROUP)
        .py(SIBLING)
        .rounded(GROUP)
        .border_1()
        .border_color(move || {
            if failures.with(|errors| errors.iter().any(|error| error.blocks)) {
                theme().destructive
            } else if focused.get() {
                theme().ring
            } else {
                theme().input
            }
        })
        .bg(|| theme().secondary)
        .text_size(BODY)
        .text_color(ink)
        .caret_color(|| color(ink()))
        .placeholder_color(|| color(quiet()));

    view()
        .gap(SIBLING)
        .children(
            (!field.input.label.is_empty())
                .then(|| text(field.input.label).text_size(SMALL).text_color(ink)),
        )
        .child(editor_view)
        .child(dynamic(move || {
            view()
                .gap(SIBLING)
                .children(failures.get().into_iter().map(|failure| {
                    text(failure.message).text_size(SMALL).text_color(move || {
                        if failure.blocks {
                            theme().destructive
                        } else {
                            quiet()
                        }
                    })
                }))
        }))
        .into_element()
}
