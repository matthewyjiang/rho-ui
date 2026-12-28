use crate::{
    composer::DOUBLE_TAP,
    design::{BODY, GROUP, PART, REPLY_RISE, SIBLING, SMALL, SWAP_MS, ink, quiet},
    session::Open,
};
use nsh_base::{button, input, theme};
use nsh_core::{prelude::*, time};
use rho_mobile_core::{
    ClientError, InputForm, InputPrompt, InputReply, OptionKind, QuestionPrompt,
};

pub(crate) fn cards(open: Open) -> impl IntoElement {
    requests(open.inputs, open.replay, move |id, reply| {
        open.answer(id, reply)
    })
}

fn requests<F: Future<Output = Result<(), ClientError>> + 'static>(
    inputs: Signal<Vec<InputPrompt>>,
    replay: Signal<u64>,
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
            let mut body = view().gap(SIBLING).child(
                view()
                    .flex_row()
                    .gap(SIBLING)
                    .items_center()
                    .child(
                        text(prompt.title)
                            .flex_1()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(BODY)
                            .text_color(ink),
                    )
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
                        } else {
                            note(description).into_element()
                        },
                    );
                }
                match prompt.form {
                    InputForm::Unsupported => body = body.child(note("Answer on desktop")),
                    InputForm::Choices { choices, text, .. } => {
                        let value = signal(String::new());
                        if let Some(field) = &text {
                            actions = actions.child(editor(
                                field.hint.clone(),
                                value,
                                false,
                                leaving,
                                || {},
                            ));
                        }
                        let primary = choices
                            .iter()
                            .position(|c| c.kind == OptionKind::Accept)
                            .unwrap_or_default();
                        for (index, choice) in choices.into_iter().enumerate() {
                            let carries = text.as_ref().is_some_and(|t| {
                                t.enter.as_ref().is_none_or(|id| id == &choice.id)
                            });
                            actions = actions.child(action(
                                choice.label,
                                index == primary,
                                move || sending.get(),
                                move || {
                                    send(InputReply::Choice {
                                        id: choice.id.clone(),
                                        text: if carries { value.get() } else { String::new() },
                                    })
                                },
                            ));
                        }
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
            // Don't reuse a button that may still have a finger on it.
            view()
                .key(format!("{generation}:{id}"))
                .test_id("request")
                .bind_motion(&slide)
                .pointer_events(move || {
                    if leaving.get() {
                        PointerEvents::None
                    } else {
                        PointerEvents::Auto
                    }
                })
                .mx(GROUP)
                .p(GROUP)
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
    use rho_mobile_core::{InputOption, QuestionOption, TextBox};

    #[component]
    fn Forms() -> impl IntoElement {
        let forms = [
            InputForm::Choices {
                choices: vec![InputOption {
                    id: "deny".into(),
                    label: "Deny".into(),
                    kind: OptionKind::Reject,
                }],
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
                    title: format!("Request {id}"),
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
            .child(requests(queue, replay, move |id, reply| async move {
                let expected = match id {
                    0 => InputReply::Choice {
                        id: "deny".into(),
                        text: "Later".into(),
                    },
                    1 => InputReply::Questions {
                        answers: [("where".into(), vec!["local".into(), "there".into()])].into(),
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
            }))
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
            title: format!("Command {id}"),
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
            .child(requests(queue, signal(0), move |id, _| async move {
                allowed.set(id);
                Ok(())
            }))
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
        app.wait_for("text:Command 1")?;
        app.wait(DOUBLE_TAP)?;
        let resolve = app.screen().id("id:resolve")?;
        let allow = app.screen().id("label:Allow once")?;
        // Deliver both without waiting for the exit to finish between presses.
        for target in [resolve, allow] {
            app.engine()
                .control()
                .dispatch_event(target, EventKind::Press, EventPayload::None);
        }
        app.wait_for("text:Command 2")?;
        assert!(app.screen().matches("text:Allowed 0")?);
        Ok(())
    }

    #[test]
    fn double_tap_cannot_approve_the_next_command() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Approvals>())).unwrap();
        app.wait_for("text:Command 1")?;
        let first = app.screen().id("label:Allow once")?;
        app.wait(DOUBLE_TAP)?;
        app.press("label:Allow once")?;
        app.wait_for("text:Allowed 1")?;
        app.wait(DOUBLE_TAP)?;
        app.press("id:resolve")?;
        app.wait_for("text:Command 2")?;
        assert_ne!(first, app.screen().id("label:Allow once")?);
        app.press("label:Allow once")?;
        app.wait(DOUBLE_TAP)?;
        assert!(app.screen().matches("text:Allowed 1")?);
        app.press("label:Allow once")?;
        app.wait_for("text:Allowed 2")?;
        app.press("id:resolve")?;
        assert!(!app.screen().matches("id:request")?);
        app.press("id:ask")?;
        app.wait_for("text:Command 3")?;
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
