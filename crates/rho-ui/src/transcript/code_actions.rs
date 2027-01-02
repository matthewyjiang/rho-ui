//! What a code block has in its corner.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::text::CodeBlock;
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{div, App, ClipboardItem, IntoElement, ParentElement as _, Styled as _, Window};

use super::COPIED_FOR;

/// A code block's corner in a message or card: its language, and a button
/// that copies its code. Kit drops its own language name once a block has
/// actions, so this sets it, as Kit does.
pub(crate) fn code_actions(
    block: &CodeBlock,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let copied = window.use_keyed_state("copy-code-copied", cx, |_, _| false);
    let shows_check = *copied.read(cx);
    let code = block.code();
    // Not Kit's `Clipboard`: that is a ghost button, whose hover is the
    // theme's accent, the color Kit fills a code block with, so hovering it
    // showed nothing. This is its button and behavior, with a hover the
    // block shows.
    let hover = cx.theme().secondary_active;
    let copy = Button::new("copy-code")
        .custom(
            ButtonCustomVariant::new(cx)
                .foreground(cx.theme().secondary_foreground)
                .hover(hover)
                .active(hover),
        )
        .xsmall()
        .icon(if shows_check {
            Lucide::Check
        } else {
            Lucide::Copy
        })
        .tooltip("Copy code")
        .accessibility_label("Copy code")
        .when(!shows_check, |button| {
            button.on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
                copied.update(cx, |copied, cx| {
                    *copied = true;
                    cx.notify();
                });
                let copied = copied.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(COPIED_FOR).await;
                    copied.update(cx, |copied, cx| {
                        *copied = false;
                        cx.notify();
                    });
                })
                .detach();
            })
        });
    h_flex()
        .gap_1()
        .children(block.lang().filter(|lang| !lang.is_empty()).map(|lang| {
            div()
                .font_family(cx.theme().font_family.clone())
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(lang)
        }))
        .child(copy)
}
