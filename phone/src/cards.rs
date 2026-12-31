use crate::{
    composer::DOUBLE_TAP,
    design::{
        BODY, GROUP, PART, REPLY_RISE, SIBLING, SMALL, SWAP_MS, chat_fill, ink, main_button, quiet,
    },
    session::Open,
};
use nsh_base::{button, input, theme};
use nsh_core::{prelude::*, time};
use rho_mobile_core::{
    ClientError, InputForm, InputOption, InputPrompt, InputReply, OptionKind, QuestionPrompt,
    TextBox,
};

#[derive(Clone, Copy)]
struct Stack {
    scroll: ElementRef,
    viewport: Signal<Points>,
    extras: Signal<Points>,
    open: Open,
}

/// The input stays below this viewport, even when the approval and the quote
/// cannot each fit a single control in separate scroll views.
pub(crate) fn stack(open: Open, extras: View) -> impl IntoElement {
    let stack = Stack {
        scroll: element_ref(),
        viewport: signal(px(0.)),
        extras: signal(px(0.)),
        open,
    };
    provide_context(stack);
    let current = computed(move || open.inputs.with(|q| q.first().map(|p| p.id)));
    effect(move || {
        if current.get().is_some() {
            stack.scroll.scroll_to_offset(px(0.), false);
        }
    });
    scroll()
        .test_id("conversation-controls")
        .element_ref(&stack.scroll)
        .keyboard_taps(KeyboardTaps::Handled)
        .min_h(px(0.))
        .flex_shrink_1()
        .on_layout(move |b: &Bounds<Points>| stack.viewport.set(b.size.height))
        .child(cards(open))
        .child(extras.on_layout(move |b: &Bounds<Points>| stack.extras.set(b.size.height)))
}

pub(crate) fn cards(open: Open) -> impl IntoElement {
    requests(
        open.inputs,
        open.replay,
        move || open.writable(),
        move |id, reply| open.answer(id, reply),
    )
}

fn requests<F: Future<Output = Result<(), ClientError>> + 'static>(
    inputs: Signal<Vec<InputPrompt>>,
    replay: Signal<u64>,
    has_composer: impl Fn() -> bool + Copy + 'static,
    answer: impl Fn(u64, InputReply) -> F + Copy + 'static,
) -> impl IntoElement {
    // A queue update must not remount the editor of an unchanged request.
    let oldest = computed(move || inputs.with(|queue| queue.first().map(|prompt| prompt.id)));
    let shown = signal(None);
    effect(move || {
        let generation = replay.get();
        if shown.get().is_none_or(|(epoch, _)| epoch != generation) {
            shown.set(oldest.get().map(|id| (generation, id)));
        }
    });
    dynamic(move || {
        let (generation, id) = shown.get()?;
        let current = inputs.with_untracked(|queue| queue.first().cloned());
        current.map(|prompt| {
            let leaving = computed(move || oldest.get() != Some(id) || replay.get() != generation);
            let slide = untracked(|| {
                motion().entering(
                    MotionSpec::new(KeyframeTiming::new(SWAP_MS))
                        .values(MotionChannel::TranslateY, [REPLY_RISE, 0.0])
                        .values(MotionChannel::Opacity, [0.0, 1.0]),
                )
            });
            effect(move || {
                if leaving.get() {
                    let exit = untracked(|| {
                        slide.play(
                            MotionSpec::new(KeyframeTiming::new(SWAP_MS))
                                .values(MotionChannel::TranslateY, [0.0, REPLY_RISE])
                                .values(MotionChannel::Opacity, [1.0, 0.0]),
                        )
                    });
                    spawn(async move {
                        exit.await;
                        shown.set(oldest.get().map(|id| (generation, id)));
                    });
                }
            });
            let appeared = time::now();
            let too_soon =
                move || leaving.get() || time::now().duration_since(appeared) < DOUBLE_TAP;
            let sending = signal(false);
            let problem = signal(None);
            let send = move |reply| {
                if too_soon() || sending.get() {
                    return;
                }
                sending.set(true);
                problem.set(None);
                dismiss_keyboard();
                spawn(async move {
                    if let Err(error) = answer(id, reply).await {
                        problem.set(Some(match error {
                            ClientError::UnknownInput { .. } => "Request closed",
                            ClientError::NotConnected { .. } | ClientError::NotAttached { .. } => {
                                "Disconnected"
                            }
                            ClientError::InvalidAnswer { .. } => "Invalid answer",
                            _ => "Answer refused",
                        }));
                        sending.set(false);
                    }
                });
            };
            // Don't reuse a button that may still have a finger on it.
            let card = view()
                .key(format!("{generation}:{id}"))
                .test_id("request")
                .when_some(
                    use_context::<crate::bot_chat::actions::Menu>(),
                    |v, menu| menu.fade(v),
                )
                .bind_motion(&slide)
                .pointer_events(move || {
                    if leaving.get() {
                        PointerEvents::None
                    } else {
                        PointerEvents::Auto
                    }
                })
                .mx(GROUP);
            let approval = prompt.for_person && matches!(prompt.form, InputForm::Choices { .. });
            let question = signal(px(0.));
            let title = if approval {
                approval_title(&prompt.title)
                    .on_layout(move |b: &Bounds<Points>| question.set(b.size.height))
            } else {
                text(prompt.title)
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(BODY)
                    .text_color(ink)
            };
            let mut body = view().gap(if approval { PART } else { SIBLING }).child(
                view()
                    .flex_row()
                    .gap(SIBLING)
                    .items_center()
                    .child(title.flex_1())
                    .child(dynamic(move || {
                        inputs.with(|queue| {
                            (queue.len() > 1).then(|| note(format!("1 of {}", queue.len())))
                        })
                    })),
            );
            let mut actions = view().gap(PART);
            if !prompt.for_person {
                body = body.child(note("Waiting for the starting session"));
            } else {
                if let Some(description) = prompt.description {
                    body = body.child(
                        if matches!(prompt.form, InputForm::Choices { plan: true, .. }) {
                            crate::transcript::reply(description).into_element()
                        } else if approval {
                            text(description)
                                .text_size(SMALL)
                                .line_height(px(20.))
                                .text_color(quiet)
                                .into_element()
                        } else {
                            note(description).into_element()
                        },
                    );
                }
                match prompt.form {
                    InputForm::Unsupported => body = body.child(note("Answer on desktop")),
                    InputForm::Choices { choices, text, .. } => {
                        let focused = signal(false);
                        let field_top = signal(px(0.));
                        let controls = approval_controls(
                            choices, text, leaving, sending, focused, field_top, send,
                        );
                        return card
                            .mt(GROUP)
                            .ml(|| safe_area().left + GROUP)
                            .mr(|| safe_area().right + GROUP)
                            .mb(move || {
                                if has_composer() {
                                    px(0.)
                                } else {
                                    safe_area().bottom + GROUP
                                }
                            })
                            .rounded(px(22.))
                            .bg(chat_fill)
                            .min_h(px(0.))
                            .flex_shrink(1.)
                            .child(approval_scroll(
                                body, controls, question, problem, focused, field_top,
                            ));
                    }
                    InputForm::Secret { name, reason } => {
                        if let Some(reason) = reason {
                            body = body.child(note(reason));
                        }
                        let value = signal(String::new());
                        actions = actions
                            .child(editor(name, value, true, leaving, || {}))
                            .child(submit(
                                sending,
                                send,
                                computed(move || value.with(|s| !s.trim().is_empty())),
                                move || InputReply::Secret { value: value.get() },
                            ));
                    }
                    InputForm::Questions { reason, questions } => {
                        if let Some(reason) = reason {
                            body = body.child(note(reason));
                        }
                        let mut fields = Vec::new();
                        for question in questions {
                            let picks = signal(question.suggested.clone());
                            let own = signal(String::new());
                            body = body.child(question_view(
                                question.clone(),
                                picks,
                                own,
                                leaving,
                                too_soon,
                            ));
                            fields.push((question, picks, own));
                        }
                        let fields = std::rc::Rc::new(fields);
                        let check = fields.clone();
                        actions = actions.child(submit(
                            sending,
                            send,
                            computed(move || {
                                check.iter().all(|(q, p, t)| {
                                    !q.required || !p.get().is_empty() || !t.get().trim().is_empty()
                                })
                            }),
                            move || InputReply::Questions {
                                answers: fields
                                    .iter()
                                    .map(|(q, p, t)| {
                                        let mut picked = p.get();
                                        let own = t.get().trim().to_owned();
                                        if !own.is_empty() && !picked.contains(&own) {
                                            picked.push(own);
                                        }
                                        (q.id.clone(), picked)
                                    })
                                    .collect(),
                            },
                        ));
                    }
                }
            }
            card.p(GROUP)
                .rounded(px(20.0))
                .border_1()
                .border_color(|| theme().input)
                .bg(|| theme().secondary)
                .max_h(move || (window().height - keyboard_height()) * 0.65)
                .child(scroll().min_h(px(0.0)).flex_shrink(1.0).child(body))
                .child(dynamic(move || {
                    problem.get().map(|why| {
                        text(why)
                            .text_color(|| theme().destructive)
                            .text_size(SMALL)
                    })
                }))
                .child(actions.mt(SIBLING))
        })
    })
}

fn approval_title(title: &str) -> Text {
    let line = text("")
        .text_size(BODY)
        .line_height(px(22.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink);
    if let Some((prefix @ ("Run " | "Allow "), rest)) = title.split_once('`')
        && let Some(command) = rest.strip_suffix("`?")
    {
        return line
            .child(prefix.to_owned())
            .child(
                text(command.to_owned())
                    .text_size(SMALL)
                    .font_family("monospace")
                    .font_weight(FontWeight::MEDIUM),
            )
            .child("?");
    }
    line.child(title.to_owned())
}

fn approval_scroll(
    body: View,
    controls: View,
    question: Signal<Points>,
    problem: Signal<Option<&'static str>>,
    focused: Signal<bool>,
    field_top: Signal<Points>,
) -> impl IntoElement {
    const PAD: Points = px(16.);
    let more = || nsh_core::FadingEdge {
        start: px(0.),
        end: BODY * font_scale(),
    };
    let stack = use_context::<Stack>();
    let outer = stack.map_or_else(element_ref, |s| s.scroll);
    let details = element_ref();
    let viewport = signal(px(0.));
    let content = signal(px(0.));
    let actions = signal(px(0.));
    let fixed = move || actions.get() + PAD * 3.;
    let minimum = move || fixed() + question.get().min(px(44.) * font_scale());
    let room = computed(move || {
        stack.map_or_else(
            || viewport.get(),
            |s| {
                s.viewport.get()
                    - s.extras.get()
                    - GROUP
                    - if s.open.writable() {
                        px(0.)
                    } else {
                        safe_area().bottom + GROUP
                    }
            },
        )
    });
    let pinned = computed(move || room.get() >= minimum());
    // Keep the editor mounted when the keyboard takes the last two lines.
    effect(move || {
        let height = stack.map_or_else(|| viewport.get(), |s| s.viewport.get());
        if problem.get().is_some() && !focused.get() {
            outer.scroll_to_offset(px(0.), false);
            details.scroll_to_offset(px(0.), false);
        } else if height > px(0.) && !pinned.get() && focused.get() {
            let top = if stack.is_some() { GROUP } else { px(0.) };
            outer.scroll_to_offset(top + content.get() + PAD + field_top.get(), false);
        }
    });
    let height = move || {
        let cap = (window().height - keyboard_height()) * 0.65;
        (content.get() + fixed()).min(cap.max(minimum()))
    };
    let panel = view()
        .px(PAD)
        .py(move || if pinned.get() { PAD } else { px(0.) })
        .gap(PAD)
        .child(
            scroll()
                .element_ref(&details)
                .fading_edge_length(more)
                .scrollable(move || pinned.get())
                .max_h(move || {
                    if pinned.get() {
                        viewport.get() - fixed()
                    } else {
                        content.get()
                    }
                })
                .child(
                    view()
                        .gap(PART)
                        .on_layout(move |b: &Bounds<Points>| content.set(b.size.height))
                        .child(dynamic(move || {
                            problem.get().map(|why| {
                                text(why)
                                    .text_color(|| theme().destructive)
                                    .text_size(SMALL)
                            })
                        }))
                        .child(body),
                ),
        )
        .child(controls.on_layout(move |b: &Bounds<Points>| actions.set(b.size.height)));
    if stack.is_some() {
        return panel
            .min_h(minimum)
            .style_when(
                move || pinned.get(),
                |s| s.h(move || height().min(room.get())),
            )
            .on_layout(move |b: &Bounds<Points>| viewport.set(b.size.height))
            .into_element();
    }
    scroll()
        .element_ref(&outer)
        .fading_edge_length(move || {
            if focused.get() {
                Default::default()
            } else {
                more()
            }
        })
        .keyboard_taps(KeyboardTaps::Handled)
        .min_h(px(0.))
        .flex_shrink(1.)
        .h(height)
        .on_layout(move |b: &Bounds<Points>| viewport.set(b.size.height))
        .child(panel)
        .into_element()
}

fn approval_controls(
    choices: Vec<InputOption>,
    field: Option<TextBox>,
    leaving: Memo<bool>,
    sending: Signal<bool>,
    focused: Signal<bool>,
    field_top: Signal<Points>,
    send: impl Fn(InputReply) + Copy + 'static,
) -> View {
    let value = signal(String::new());
    let primary = choices
        .iter()
        .position(|c| c.kind == OptionKind::Accept)
        .unwrap_or_default();
    let inline = field
        .as_ref()
        .and_then(|f| f.enter.as_ref())
        .and_then(|id| {
            choices
                .iter()
                .position(|c| c.kind == OptionKind::Reject && &c.id == id)
        });
    let mut controls = view().gap(px(2.));
    let mut reason = field.as_ref().map(|field| {
        let editor = element_ref();
        effect(move || {
            if leaving.get() {
                editor.blur();
            }
        });
        view()
            .on_layout(move |b: &Bounds<Points>| field_top.set(b.top()))
            .flex_row()
            .items_center()
            .rounded(px(14.))
            .bg(|| theme().background)
            .border_2()
            .border_color(move || {
                let t = theme();
                let bg = color(t.background);
                if !focused.get() {
                    t.background
                } else if bg.contrast_ratio(bg.blend(color(t.ring))) < 3. {
                    ink()
                } else {
                    t.ring
                }
            })
            .child(
                input()
                    .element_ref(&editor)
                    .test_id("answer-field")
                    .flex_1()
                    .min_w(px(0.))
                    .disabled(move || leaving.get())
                    .value(value)
                    .on_change(move |s: &str| value.set(s.to_owned()))
                    .on_focus(move || focused.set(true))
                    .on_blur(move || focused.set(false))
                    .placeholder(field.hint.clone())
                    .placeholder_color(|| color(quiet()))
                    .text_size(BODY)
                    .text_color(ink)
                    .pl(GROUP)
                    .h(|| px(48.).max(px(22.) * font_scale())),
            )
    });
    if inline.is_none()
        && let Some(row) = reason.take()
    {
        controls = controls.child(row);
    }
    for (index, choice) in choices.into_iter().enumerate() {
        let carries = field
            .as_ref()
            .is_some_and(|f| f.enter.as_ref().is_none_or(|id| id == &choice.id));
        let deny = inline == Some(index);
        let default = index == primary && !deny;
        let action = if default {
            main_button(choice.label, None).py(px(0.))
        } else {
            let mut action = button()
                .accessibility_label(choice.label.clone())
                .min_h(px(44.))
                .justify_center()
                .items_center()
                .rounded(px(14.))
                .active(|s| s.opacity(0.65));
            if deny {
                action = action.min_h(px(48.)).px(px(16.)).flex_shrink(1.);
            }
            action.child(
                text(choice.label)
                    .text_size(BODY)
                    .line_height(px(22.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ink),
            )
        }
        .disabled(move || sending.get())
        .on_press(move || {
            send(InputReply::Choice {
                id: choice.id.clone(),
                text: if carries { value.get() } else { String::new() },
            })
        })
        .opacity(move || if sending.get() { 0.5 } else { 1.0_f32 });
        controls = if deny && let Some(row) = reason.take() {
            controls.child(row.child(action))
        } else {
            controls.child(action)
        };
    }
    controls
}

fn note(label: impl Into<String>) -> impl IntoElement {
    text(label.into()).text_size(SMALL).text_color(quiet)
}

fn editor(
    hint: String,
    value: Signal<String>,
    secret: bool,
    leaving: Memo<bool>,
    typed: impl Fn() + 'static,
) -> impl IntoElement {
    let field = element_ref();
    effect(move || {
        if leaving.get() {
            field.blur();
        }
    });
    input()
        .element_ref(&field)
        .disabled(move || leaving.get())
        .masked(secret)
        .value(value)
        .on_change(move |s: &str| {
            typed();
            value.set(s.to_owned());
        })
        .placeholder(hint)
        .test_id("answer-field")
        .text_size(BODY)
        .text_color(ink)
        .placeholder_color(|| color(quiet()))
        .px(GROUP)
        .h(px(44.0))
        .rounded(GROUP)
        .bg(|| theme().background)
}

fn action(
    label: String,
    primary: bool,
    disabled: impl Fn() -> bool + Copy + 'static,
    press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(label.clone())
        .disabled(disabled)
        .on_press(press)
        .min_h(px(44.0))
        .justify_center()
        .items_center()
        .rounded(GROUP)
        .active(|s| s.opacity(0.65))
        .opacity(move || if disabled() { 0.5 } else { 1.0_f32 })
        .bg(move || {
            if primary {
                theme().primary
            } else {
                theme().muted
            }
        })
        .child(text(label).text_size(BODY).text_color(move || {
            if primary {
                theme().primary_foreground
            } else {
                ink()
            }
        }))
}

fn submit(
    sending: Signal<bool>,
    send: impl Fn(InputReply) + Copy + 'static,
    valid: Memo<bool>,
    reply: impl Fn() -> InputReply + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .gap(SIBLING)
        .child(view().flex_1().child(action(
            "Decline".into(),
            false,
            move || sending.get(),
            move || send(InputReply::Decline),
        )))
        .child(view().flex_1().child(action(
            "Send".into(),
            true,
            move || sending.get() || !valid.get(),
            move || send(reply()),
        )))
}

fn question_view(
    q: QuestionPrompt,
    picks: Signal<Vec<String>>,
    own: Signal<String>,
    leaving: Memo<bool>,
    too_soon: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    let mut body = view().gap(PART);
    if let Some(header) = q.header {
        body = body.child(note(header));
    }
    body = body.child(text(q.prompt).text_size(BODY).text_color(ink));
    if q.required {
        body = body.child(note("Required"));
    }
    if let Some(help) = q.help {
        body = body.child(note(help));
    }
    for item in q.choices {
        let value = item.value.clone();
        let selected = computed(move || picks.with(|p| p.contains(&value)));
        let mut row = view()
            .flex_1()
            .child(text(item.label.clone()).text_size(BODY).text_color(ink));
        if let Some(description) = item.description {
            row = row.child(note(description));
        }
        if q.suggested.contains(&item.value) {
            row = row.child(note("Suggested"));
        }
        body = body.child(
            button()
                .accessibility_label(item.label)
                .selected(selected)
                .active(|s| s.opacity(0.65))
                .min_h(px(44.0))
                .flex_row()
                .gap(SIBLING)
                .items_center()
                .child(
                    view()
                        .size(px(18.0))
                        .rounded(if q.multiple { PART } else { px(9.0) })
                        .border_1()
                        .border_color(quiet)
                        .bg(move || {
                            if selected.get() {
                                theme().primary
                            } else {
                                theme().background
                            }
                        }),
                )
                .child(row)
                .on_press(move || {
                    if too_soon() {
                        return;
                    }
                    if !q.multiple {
                        own.set(String::new());
                    }
                    picks.update(|p| {
                        if let Some(index) = p.iter().position(|v| v == &item.value) {
                            p.remove(index);
                        } else {
                            if !q.multiple {
                                p.clear();
                            }
                            p.push(item.value.clone());
                        }
                    });
                }),
        );
    }
    if q.takes_text {
        body = body.child(editor(
            "Your answer".into(),
            own,
            false,
            leaving,
            move || {
                if !q.multiple {
                    picks.set(Vec::new())
                }
            },
        ));
    }
    body
}
#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::QuestionOption;

    #[component]
    fn Forms() -> impl IntoElement {
        let forms = [
            InputForm::Choices {
                choices: vec![
                    InputOption {
                        id: "deny".into(),
                        label: "Deny".into(),
                        kind: OptionKind::Reject,
                    },
                    InputOption {
                        id: "other".into(),
                        label: "Not now".into(),
                        kind: OptionKind::Other,
                    },
                ],
                text: Some(TextBox {
                    hint: "Reason".into(),
                    enter: Some("deny".into()),
                }),
                plan: false,
            },
            InputForm::Questions {
                reason: None,
                questions: vec![QuestionPrompt {
                    id: "where".into(),
                    prompt: "Where?".into(),
                    header: None,
                    help: None,
                    choices: vec![QuestionOption {
                        label: "Here".into(),
                        value: "local".into(),
                        description: None,
                    }],
                    suggested: vec!["local".into()],
                    multiple: true,
                    takes_text: true,
                    required: true,
                }],
            },
            InputForm::Secret {
                name: "Key".into(),
                reason: None,
            },
            InputForm::Unsupported,
        ];
        let queue = signal(
            forms
                .into_iter()
                .enumerate()
                .map(|(id, form)| InputPrompt {
                    id: id as u64,
                    title: if id == 0 {
                        "Run `echo  `pwd`/docs`?".into()
                    } else {
                        format!("Request {id}")
                    },
                    description: None,
                    form,
                    for_person: true,
                })
                .collect::<Vec<_>>(),
        );
        let count = signal(0);
        let replay = signal(0);
        view()
            .flex_1()
            .child(requests(
                queue,
                replay,
                || true,
                move |id, reply| async move {
                    let expected = match id {
                        0 => InputReply::Choice {
                            id: "deny".into(),
                            text: "Later".into(),
                        },
                        1 => InputReply::Questions {
                            answers: [("where".into(), vec!["local".into(), "there".into()])]
                                .into(),
                        },
                        2 => InputReply::Secret {
                            value: "sample".into(),
                        },
                        _ => panic!(),
                    };
                    assert_eq!(reply, expected);
                    count.update(|n| *n += 1);
                    if count.get() == 1 {
                        Err(ClientError::NotAttached {
                            session: String::new(),
                        })
                    } else {
                        Ok(())
                    }
                },
            ))
            .child(
                button()
                    .test_id("update")
                    .on_press(move || {
                        queue.update(|q| {
                            q.pop();
                        })
                    })
                    .child(text("Update")),
            )
            .child(
                button()
                    .test_id("resolve")
                    .on_press(move || {
                        queue.update(|q| {
                            q.remove(0);
                        })
                    })
                    .child(text("Resolve")),
            )
            .child(
                button()
                    .test_id("reload")
                    .on_press(move || replay.update(|n| *n += 1))
                    .child(text("Reload")),
            )
            .child(dynamic(move || text(format!("Sent {}", count.get()))))
    }

    #[test]
    fn approval_keeps_the_reason_beside_deny_through_resize() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Forms>())).unwrap();
        app.wait_for("text:Run echo  `pwd`/docs?")?;
        app.type_text("id:answer-field", "Later")?;
        for height in [px(130.), px(844.)] {
            app.set_viewport(size(px(390.), height))?;
            let field = app.screen().layout("id:answer-field")?.unwrap().bounds;
            let deny = app.screen().layout("label:Deny")?.unwrap().bounds;
            assert!(deny.left() >= field.right() && deny.top() == field.top());
            let card = app.screen().layout("id:request")?.unwrap().bounds;
            assert!(
                deny.size.height >= px(48.)
                    && deny.top() >= card.top()
                    && deny.bottom() <= card.bottom(),
                "{deny:?} in {card:?}"
            );
            assert_eq!(app.screen().input_text("id:answer-field")?, Some("Later"));
        }
        Ok(())
    }

    #[test]
    fn retry_without_losing_edits_and_advance_only_when_resolved() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Forms>())).unwrap();
        app.wait_for("id:answer-field")?;
        let original = app.screen().id("label:Deny")?;
        app.type_text("id:answer-field", "Old draft")?;
        app.wait(DOUBLE_TAP)?;
        app.press("id:reload")?;
        assert_eq!(app.screen().input_text("id:answer-field")?, Some(""));
        let replayed = app.screen().id("label:Deny")?;
        assert_ne!(original, replayed);
        app.type_text("id:answer-field", "Later")?;
        app.set_environment("reduce motion", |env| env.reduce_motion = true)?;
        assert_eq!(app.screen().input_text("id:answer-field")?, Some("Later"));
        app.press("label:Deny")?;
        app.wait(DOUBLE_TAP)?;
        assert!(app.screen().matches("text:Sent 0")?);
        app.press("id:update")?;
        assert_eq!(replayed, app.screen().id("label:Deny")?);
        app.wait_for("text:/1 of 3/")?;
        assert_eq!(app.screen().input_text("id:answer-field")?, Some("Later"));
        app.press("label:Deny")?;
        app.wait_for("text:/Disconnected/")?;
        app.press("label:Deny")?;
        app.wait_for("text:/Sent 2/")?;
        assert!(app.press("label:Deny").is_err());
        app.press("id:resolve")?;
        app.wait(DOUBLE_TAP)?;
        app.press("label:Here")?;
        assert!(app.press("label:Send").is_err());
        app.press("label:Here")?;
        app.type_text("id:answer-field", "there")?;
        app.press("label:Send")?;
        app.wait_for("text:/Sent 3/")?;
        app.press("id:resolve")?;
        app.type_text("id:answer-field", "sample")?;
        app.wait(DOUBLE_TAP)?;
        app.press("label:Send")?;
        app.wait_for("text:/Sent 4/")?;
        app.press("id:resolve")?;
        assert!(!app.screen().matches("id:request")?);
        Ok(())
    }

    #[component]
    fn Approvals() -> impl IntoElement {
        let command = |id| InputPrompt {
            id,
            title: match id {
                1 => "Allow `show `topic` now`?",
                2 => "Connect to https://example.org/`route`?",
                _ => "Read docs/`guide`?",
            }
            .into(),
            description: None,
            for_person: true,
            form: InputForm::Choices {
                choices: vec![InputOption {
                    id: "once".into(),
                    label: "Allow once".into(),
                    kind: OptionKind::Accept,
                }],
                text: None,
                plan: false,
            },
        };
        let queue = signal(vec![command(1), command(2)]);
        let allowed = signal(0);
        view()
            .flex_1()
            .child(requests(
                queue,
                signal(0),
                || true,
                move |id, _| async move {
                    allowed.set(id);
                    Ok(())
                },
            ))
            .child(
                button()
                    .test_id("resolve")
                    .on_press(move || {
                        queue.update(|q| {
                            q.remove(0);
                        })
                    })
                    .child(text("Resolve")),
            )
            .child(
                button()
                    .test_id("ask")
                    .on_press(move || queue.set(vec![command(3)]))
                    .child(text("Ask")),
            )
            .child(text(move || format!("Allowed {}", allowed.get())))
    }

    #[test]
    fn a_press_in_flight_cannot_answer_a_leaving_request() -> Result<(), String> {
        use nsh_core::{EventKind, EventPayload};
        let mut app = Headless::start(EngineConfig::new(Root::of::<Approvals>())).unwrap();
        app.wait_for("text:Allow show `topic` now?")?;
        app.wait(DOUBLE_TAP)?;
        let resolve = app.screen().id("id:resolve")?;
        let allow = app.screen().id("label:Allow once")?;
        // Deliver both without waiting for the exit to finish between presses.
        for target in [resolve, allow] {
            app.engine()
                .control()
                .dispatch_event(target, EventKind::Press, EventPayload::None);
        }
        app.wait_for("text:Connect to https://example.org/`route`?")?;
        assert!(app.screen().matches("text:Allowed 0")?);
        Ok(())
    }

    #[test]
    fn double_tap_cannot_approve_the_next_command() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Approvals>())).unwrap();
        app.wait_for("text:Allow show `topic` now?")?;
        let first = app.screen().id("label:Allow once")?;
        app.wait(DOUBLE_TAP)?;
        app.press("label:Allow once")?;
        app.wait_for("text:Allowed 1")?;
        app.wait(DOUBLE_TAP)?;
        app.press("id:resolve")?;
        app.wait_for("text:Connect to https://example.org/`route`?")?;
        assert_ne!(first, app.screen().id("label:Allow once")?);
        app.press("label:Allow once")?;
        app.wait(DOUBLE_TAP)?;
        assert!(app.screen().matches("text:Allowed 1")?);
        app.press("label:Allow once")?;
        app.wait_for("text:Allowed 2")?;
        app.press("id:resolve")?;
        assert!(!app.screen().matches("id:request")?);
        app.press("id:ask")?;
        app.wait_for("text:Read docs/`guide`?")?;
        app.press("label:Allow once")?;
        app.wait(DOUBLE_TAP)?;
        assert!(app.screen().matches("text:Allowed 2")?);
        app.press("label:Allow once")?;
        app.wait_for("text:Allowed 3")
    }

    #[test]
    fn answer_a_live_question() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::start();
        desk.save_session("atlas", "Chart routes");
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:composer")?;
        desk.ask("atlas", "Configure the project");
        app.wait_for("id:request")?;
        app.wait(DOUBLE_TAP)?;
        app.press("label:Rust")?;
        app.press("id:request >> label:Send")?;
        app.wait_for_gone("id:request", std::time::Duration::from_secs(5))
    }
}
