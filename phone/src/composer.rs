use std::time::Duration;

use nsh_base::{button, input, theme};
use nsh_core::{prelude::*, time};

use crate::design::{BODY, Icon, SIBLING, icon, ink, quiet};
use crate::session::Open;

// NSH's editor uses 300 ms for a double tap. Don't let the second tap cancel the send.
pub(crate) const DOUBLE_TAP: Duration = Duration::from_millis(300);

pub(crate) fn composer(open: Open, list: ElementRef, sessions: Owner) -> impl IntoElement {
    compose(
        Some(open),
        (open.draft, open.attachments, open.error),
        open.settings,
        element_ref(),
        move || (open.busy.get(), open.awaiting_attachments()),
        || (),
        move |choice| open.choose(choice),
        move || {
            let stop = open.running()
                && open.attachments.is_empty()
                && open.draft.with(|t| t.trim().is_empty());
            sessions.run(|| open.submit());
            if !stop {
                list.scroll_to_end(false);
            }
        },
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "two composer owners share one editor"
)]
pub(crate) fn compose(
    open: Option<Open>,
    (draft, attachments, error): (
        Signal<String>,
        crate::attachments::Attachments,
        Signal<String>,
    ),
    settings: Signal<Option<rho_mobile_core::SessionSettings>>,
    editor: ElementRef,
    busy: impl Fn() -> (bool, bool) + Copy + 'static,
    edit: impl Fn() + Copy + 'static,
    choose: impl Fn(rho_mobile_core::Setting) -> Option<rho_mobile_core::ModelPick> + Copy + 'static,
    send: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let starting = move || open.is_none() && busy().0;
    let running = move || open.is_some_and(Open::running);
    let composer_card = element_ref();
    let height = signal(px(24.0));
    let focused = signal(false);
    let focus = move |next| {
        if !reduce_motion() && focused.get_untracked() != next {
            composer_card.animate_layout(crate::design::COMPOSER_FOCUS);
        }
        focused.set(next);
    };
    let eligible = move || {
        let Some(open) = open else { return true };
        open.timeline.with(|t| {
            t.as_ref()
                .is_some_and(|t| t.composing.writer == rho_mobile_core::SessionWriter::Person)
        })
    };
    let expanded =
        move || (focused.get() && eligible()) || !attachments.is_empty() || attachments.loading();
    let locked = move || busy().1 || (busy().0 && !attachments.is_empty());
    let adding = move || busy().0 || locked() || attachments.loading();
    let sent = signal(None::<time::Instant>);
    let empty = move || attachments.is_empty() && draft.with(|text| text.trim().is_empty());
    let stop = move || running() && empty();
    let label = move || {
        if attachments.uploading() {
            "Cancel upload"
        } else if attachments.uncertain() {
            "Check delivery"
        } else if starting() || attachments.loading() {
            "Opening"
        } else if stop() {
            "Stop"
        } else if running() {
            "Steer"
        } else {
            "Send"
        }
    };
    let submit = move || {
        if attachments.uploading() {
            attachments.cancel();
            return;
        }
        if stop() {
            if sent
                .get()
                .is_none_or(|last| time::now().duration_since(last) >= DOUBLE_TAP)
            {
                send();
            }
        } else if !empty() {
            if attachments.editing_uncertain() {
                spawn(async move {
                    let choice = nsh_base::alert_dialog()
                        .title("Send again?")
                        .description("Rho may already have this message.")
                        .cancel("cancel", "Cancel")
                        .action("send", "Send again")
                        .show()
                        .await;
                    if choice.is_ok_and(|c| c.action.as_deref() == Some("send"))
                        && attachments.editing_uncertain()
                        && !adding()
                    {
                        send();
                    }
                });
                return;
            }
            send();
            sent.set(Some(time::now()));
            editor.commit_composition();
        }
    };
    let card = view()
        .element_ref(&composer_card)
        .style_when(move || !expanded(), |s| s.flex_row().items_end())
        .p(px(4.0))
        .rounded(px(20.0))
        .border_1()
        .border_color(move || theme().input)
        .bg(move || theme().secondary)
        .child(attachments.strip(locked))
        .child(
            input()
                .element_ref(&editor)
                .auto_focus(open.is_none())
                .readonly(locked)
                .paste_max_size(rho_mobile_core::attachment_limits().image_bytes)
                .on_paste(move |event: &PasteEvent| {
                    if !adding() {
                        attachments.paste(event);
                    }
                })
                .multiline(true)
                .on_focus(move || focus(true))
                .on_blur(move || focus(false))
                .on_content_size_change(move |size: &Size<Points>| height.set(size.height))
                .value(draft)
                .on_change(move |text: &str| {
                    if let Some(open) = open {
                        open.edit(text);
                        return;
                    }
                    attachments.missing.set(false);
                    if crate::saved::BoxId::New
                        .save(text, !attachments.is_empty())
                        .is_err()
                    {
                        error.set("Couldn’t save draft".into());
                    }
                    draft.set(text.to_owned());
                })
                .placeholder("Message")
                .placeholder_color(|| color(quiet()))
                .caret_color(|| color(ink()))
                .test_id("composer")
                .style_when(move || !expanded(), |s| s.flex_1().ml(px(44.)))
                .h(move || height.get().max(px(24.0)).min(px(120.0)) + px(24.0))
                .px(px(12.0))
                .py(px(12.0))
                .text_size(BODY)
                .text_color(ink),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .style_when(expanded, |s| s.pl(px(44.)))
                .child(when(eligible, move || {
                    crate::settings::picker(settings, focused, editor, choose)
                }))
                .child(when(
                    move || expanded() && !focused.get(),
                    || view().flex_1(),
                ))
                .child(
                    button()
                        .test_id("send")
                        // Blurring on press-down can wrap the draft and move Send before release.
                        .focusable(false)
                        .accessibility_label(move || Some(SharedString::from(label())))
                        .disabled(move || {
                            (busy().0 && !attachments.uploading())
                                || attachments.uncheckable()
                                || attachments.loading()
                                || (empty() && !running())
                        })
                        .active(|s| s.opacity(0.8))
                        .size(px(48.0))
                        .items_center()
                        .justify_center()
                        .on_press(submit)
                        .child(
                            view()
                                .size(px(40.0))
                                .rounded(px(14.0))
                                .items_center()
                                .justify_center()
                                .bg(move || {
                                    if stop() {
                                        theme().destructive
                                    } else if empty() {
                                        theme().border
                                    } else {
                                        theme().primary
                                    }
                                })
                                .when(!reduce_motion(), |v| {
                                    v.transition_colors().duration(crate::design::SWAP_MS)
                                })
                                .child(when(
                                    move || {
                                        starting()
                                            || attachments.loading()
                                            || (busy().0 && !attachments.is_empty())
                                    },
                                    || {
                                        image(asset!("rows/circle-dashed.svg"))
                                            .absolute()
                                            .size(px(22.))
                                            .tint_color(|| theme().primary_foreground)
                                            .when(!reduce_motion(), |i| i.animate_spin())
                                    },
                                ))
                                .child(when(
                                    move || attachments.uploading(),
                                    || {
                                        text("×")
                                            .absolute()
                                            .text_size(px(15.))
                                            .text_color(|| theme().primary_foreground)
                                    },
                                ))
                                .child(
                                    view()
                                        .absolute()
                                        .size(px(14.0))
                                        .rounded(px(3.0))
                                        .bg(move || theme().background)
                                        .opacity(move || if stop() { 1.0 } else { 0.0_f32 })
                                        .when(!reduce_motion(), |v| {
                                            v.transition_opacity().duration(crate::design::SWAP_MS)
                                        }),
                                )
                                .child(
                                    view()
                                        .opacity(move || {
                                            if stop()
                                                || starting()
                                                || attachments.loading()
                                                || (busy().0 && !attachments.is_empty())
                                            {
                                                0.0_f32
                                            } else {
                                                1.0
                                            }
                                        })
                                        .when(!reduce_motion(), |v| {
                                            v.transition_opacity().duration(crate::design::SWAP_MS)
                                        })
                                        .child(icon(Icon::Send, 22.0, move || {
                                            if empty() && !stop() {
                                                quiet()
                                            } else {
                                                theme().primary_foreground
                                            }
                                        })),
                                ),
                        ),
                ),
        )
        .child(
            view()
                .absolute()
                .left(px(4.))
                .bottom(px(6.))
                .child(attachments.add(adding)),
        );
    view()
        .px_4()
        .pt(SIBLING)
        .pb(move || {
            SIBLING
                + if keyboard_height() > px(0.0) {
                    px(0.0)
                } else {
                    safe_area().bottom
                }
        })
        .child(dynamic(move || {
            let status = settings.with(|s| {
                let s = s.as_ref()?;
                s.error.clone()
            });
            status.map(|message| {
                text(message)
                    .text_size(crate::design::SMALL)
                    .text_color(quiet)
                    .number_of_lines(1)
                    .pb(SIBLING)
            })
        }))
        .child(attachments.unknown(move || busy().0, edit))
        .child(dynamic(move || {
            attachments.missing.get().then(|| {
                text("Attachments weren’t restored.")
                    .text_size(crate::design::SMALL)
                    .text_color(quiet)
                    .pb(SIBLING)
            })
        }))
        .child(attachments.warning())
        .child(card)
}
