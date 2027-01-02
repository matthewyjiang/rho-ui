use std::time::Duration;

use nsh_base::{button, input, theme};
use nsh_core::{prelude::*, time};

use crate::design::{BODY, Icon, SIBLING, chat_fill, grown, grown_icon, ink, on_primary, quiet};
use crate::session::Open;

// NSH's editor uses 300 ms for a double tap. Don't let the second tap cancel the send.
pub(crate) const DOUBLE_TAP: Duration = Duration::from_millis(300);

#[derive(Clone, Copy)]
pub(super) struct EditorHeight(pub Signal<Points>);

/// The room over and under its name grows with the words, until they need the
/// page for themselves.
pub(super) fn header_height() -> Points {
    let scale = font_scale();
    (px(20.) * scale + px(28.) * scale.clamp(1., 1.6)).max(px(40.) * scale)
}

// Decide from the room before layout: hiding the header changes the measured transcript.
pub(super) fn compact(open: Open) -> bool {
    let natural = use_context::<EditorHeight>().map_or(editor_min(), |h| {
        (h.0.get() + px(24.)).min(px(144.)).max(editor_min())
    });
    keyboard_height() > px(0.)
        && available(open)
            < header_height() + px(22.) + grown(48.) + natural + px(88.) * font_scale()
}

fn editor_min() -> Points {
    grown(48.)
}

fn available(open: Open) -> Points {
    window().height
        - keyboard_height()
        - safe_area().top
        - crate::bot_chat::quotes::height(open)
        - if open.attachments.is_empty() {
            px(0.)
        } else {
            px(56.)
        }
}

fn editor_budget(open: Open) -> Points {
    available(open) - px(8.) - px(44.) * font_scale()
}

pub(super) fn hide_header(open: Open) -> bool {
    compact(open) && editor_budget(open) < grown(44.) + editor_min()
}

pub(crate) fn composer(open: Open, list: ElementRef, sessions: Owner) -> impl IntoElement {
    compose(
        Some(open),
        (open.draft, open.attachments, open.error),
        open.settings,
        open.menu.editor,
        move || (open.busy.get(), open.awaiting_attachments()),
        || (),
        move |choice| open.choose(choice),
        move || {
            let stop = (open.running() || open.handing_off())
                && open.attachments.is_empty()
                && open.draft.with(|t| t.trim().is_empty());
            // A list at its end follows by itself. NSH can cut a scroll short
            // when the list shrinks with it, and then it stops following.
            let follows = open
                .arrivals
                .with_untracked(crate::transcript::Arrivals::following);
            sessions.run(|| open.submit());
            if !stop && !follows {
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
    let chat = open.is_some();
    let starting = move || open.is_none() && busy().0;
    let running = move || open.is_some_and(Open::running);
    let stoppable = move || running() || open.is_some_and(Open::handing_off);
    let composer_card = element_ref();
    let height = use_context::<EditorHeight>().map_or_else(|| signal(px(24.)), |h| h.0);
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
    const HINT: &str = "Message";
    let width = signal(px(0.));
    let metrics = computed(|| {
        let font = format!("{}px system-ui", BODY.0 * font_scale());
        nsh_core::element::text_metrics(&font, HINT)
    });
    let needs_line = computed(move || {
        let box_width = width.get();
        if !chat || box_width == px(0.) {
            return false;
        }
        let controls = grown(44. + 48. + if eligible() { 48. } else { 0. });
        metrics.get().width > box_width - controls - px(24.)
    });
    let short = move || open.is_some_and(compact);
    let editor_height = computed(move || {
        if let Some(height) = open.and_then(|open| open.leaving.box_height()) {
            return height;
        }
        let mut limit = px(144.);
        if let Some(open) = open.filter(|_| short()) {
            limit = limit.min(
                editor_budget(open)
                    - if hide_header(open) {
                        px(0.)
                    } else {
                        grown(44.)
                    },
            );
        }
        (height.get() + px(24.)).min(limit).max(editor_min())
    });
    let summary = move || focused.get() && !short();
    let expanded = move || {
        !short()
            && (needs_line.get()
                || (focused.get() && eligible())
                || !attachments.is_empty()
                || attachments.loading())
    };
    let locked = move || {
        open.map_or_else(
            || busy().1 || (busy().0 && !attachments.is_empty()),
            Open::editor_locked,
        )
    };
    let adding = move || busy().0 || locked() || attachments.loading();
    let sent = signal(None::<time::Instant>);
    let empty = move || attachments.is_empty() && draft.with(|text| text.trim().is_empty());
    let stop = move || stoppable() && empty();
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
            // Words scrolled inside the box have no one place to leave from.
            let whole = height.get() + px(24.) <= editor_height.get() + px(0.5);
            if let Some(open) = open
                && whole
                && attachments.is_empty()
                && open.reply.with(Option::is_none)
                && open.arrivals.with(crate::transcript::Arrivals::following)
            {
                let line = metrics.get().height;
                let bottom = (editor_height.get() - height.get()).max(px(0.)) * 0.5;
                open.leaving.leave(
                    draft.get(),
                    editor,
                    crate::transcript::sending::Boxed {
                        inset: point(px(12.), bottom + (line - px(22.) * font_scale()) * 0.5),
                        line,
                        single: height.get() < line * 1.5,
                        height: editor_height.get(),
                        empty: (line + px(24.)).max(editor_min()),
                    },
                );
            }
            send();
            sent.set(Some(time::now()));
            editor.commit_composition();
        }
    };
    let row = view()
        .style_when(move || !expanded(), |s| s.flex_row().items_end())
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
                        .save(text, !attachments.is_empty(), None)
                        .is_err()
                    {
                        error.set("Couldn’t save draft".into());
                    }
                    draft.set(text.to_owned());
                })
                .placeholder(HINT)
                .placeholder_color(move || {
                    if open.is_some_and(|open| open.leaving.away()) {
                        transparent_black()
                    } else {
                        color(quiet())
                    }
                })
                .caret_color(|| color(ink()))
                .test_id("composer")
                .style_when(move || !expanded(), |s| s.flex_1().ml(|| grown(44.)))
                .h(move || editor_height.get())
                .px(px(12.0))
                .py(move || {
                    let line = metrics.get().height;
                    let inset = (editor_min() - height.get()).max(px(24.));
                    (editor_height.get() - line).max(px(0.)).min(inset) * 0.5
                })
                .style_when(
                    move || {
                        expanded()
                            && open.is_some_and(|o| o.reply.with(Option::is_some))
                            && attachments.is_empty()
                    },
                    |s| s.pt(px(0.)),
                )
                .text_size(BODY)
                .text_color(move || {
                    if open.is_some_and(|open| draft.with(|text| open.leaving.covers(text))) {
                        transparent_black().into()
                    } else {
                        ink()
                    }
                }),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .style_when(expanded, |s| s.pl(|| grown(44.)))
                .child(when(eligible, move || {
                    crate::settings::picker(settings, focused, summary, editor, choose)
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
                                || (empty() && !stoppable())
                        })
                        .active(|s| s.opacity(0.8))
                        .size(|| grown(48.))
                        .items_center()
                        .justify_center()
                        .on_press(submit)
                        .child(
                            view()
                                .size(move || grown(if chat { 34. } else { 40. }))
                                .rounded(move || grown(if chat { 17. } else { 14. }))
                                .items_center()
                                .justify_center()
                                .bg(move || {
                                    if stop() {
                                        if chat { ink() } else { theme().destructive }
                                    } else if empty() {
                                        if chat {
                                            theme().primary.opacity(0.)
                                        } else {
                                            theme().border
                                        }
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
                                            .size(|| grown(22.))
                                            .tint_color(on_primary)
                                            .when(!reduce_motion(), |i| i.animate_spin())
                                    },
                                ))
                                .child(when(
                                    move || attachments.uploading(),
                                    || {
                                        text("×")
                                            .absolute()
                                            .text_size(px(15.))
                                            .text_color(on_primary)
                                    },
                                ))
                                .child(
                                    view()
                                        .absolute()
                                        .size(move || grown(if chat { 12. } else { 14. }))
                                        .rounded(|| grown(3.))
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
                                        .child(grown_icon(
                                            Icon::Send,
                                            if chat { 20. } else { 22. },
                                            move || {
                                                if empty() && !stop() {
                                                    quiet()
                                                } else {
                                                    on_primary()
                                                }
                                            },
                                        )),
                                ),
                        ),
                ),
        )
        .child(
            view()
                .absolute()
                .left(px(0.))
                .bottom(px(2.))
                .child(attachments.add(adding)),
        );
    let Some(open) = open else {
        return view()
            .px_4()
            .pt(SIBLING)
            .pb(|| {
                SIBLING
                    + if keyboard_height() > px(0.) {
                        px(0.)
                    } else {
                        safe_area().bottom
                    }
            })
            .child(notices(settings, attachments, move || busy().0, edit))
            .child(
                view()
                    .element_ref(&composer_card)
                    .p(px(4.))
                    .rounded(px(20.))
                    .border_1()
                    .border_color(|| theme().input)
                    .bg(|| theme().secondary)
                    .child(attachments.strip(locked))
                    .child(row),
            );
    };
    let bottom = move || {
        if short() {
            px(4.)
        } else if keyboard_height() > px(0.) {
            px(10.)
        } else {
            safe_area().bottom
        }
    };
    open.menu
        .fade(view())
        .pl(|| safe_area().left + px(12.))
        .pr(|| safe_area().right + px(12.))
        .pb(bottom)
        .flex_shrink_0()
        .child(
            view()
                .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width))
                .element_ref(&composer_card)
                .rounded_bl(px(24.))
                .rounded_br(px(24.))
                .style_when(
                    move || open.reply.with(Option::is_none) && attachments.is_empty(),
                    |s| s.rounded_tl(px(24.)).rounded_tr(px(24.)),
                )
                .bg(chat_fill)
                .child(row),
        )
}

fn notices(
    settings: Signal<Option<rho_mobile_core::SessionSettings>>,
    attachments: crate::attachments::Attachments,
    busy: impl Fn() -> bool + Copy + 'static,
    edit: impl Fn() + Copy + 'static,
) -> View {
    view()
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
        .child(attachments.unknown(busy, edit))
        .child(dynamic(move || {
            attachments.missing.get().then(|| {
                text("Attachments weren’t restored.")
                    .text_size(crate::design::SMALL)
                    .text_color(quiet)
                    .pb(SIBLING)
            })
        }))
        .child(attachments.warning())
}

pub(super) fn extras(open: Open) -> impl IntoElement {
    let attachments = open.attachments;
    let locked = move || open.editor_locked();
    let top = move || if compact(open) { px(4.) } else { px(12.) };
    view()
        .pl(|| safe_area().left + px(12.))
        .pr(|| safe_area().right + px(12.))
        .pt(top)
        .child(notices(
            open.settings,
            attachments,
            move || open.busy.get(),
            || (),
        ))
        .child(
            view()
                .rounded_tl(px(24.))
                .rounded_tr(px(24.))
                .bg(chat_fill)
                .child(crate::bot_chat::quotes::draft(open))
                .child(attachments.strip(locked)),
        )
}
