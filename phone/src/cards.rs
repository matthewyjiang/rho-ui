use crate::{
    composer::DOUBLE_TAP,
    controls::{self, Mark},
    design::{
        BLOCK, BODY, GROUP, PART, REPLY_RISE, ROW, SIBLING, SMALL, SWAP_MS, chat_fill, ink,
        main_button, outline_button, quiet,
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
    /// The height of a request that nothing limits. The scroll view starts
    /// from it: what it gets of that is the request's limit in turn.
    request: Signal<Option<Points>>,
    open: Open,
}

impl Stack {
    /// What isn't the request.
    fn rest(self) -> Points {
        self.extras.get() + GROUP + if self.open.writable() { px(0.) } else { GROUP }
    }
}

/// The input stays below this viewport, even when the approval and the quote
/// cannot each fit a single control in separate scroll views.
pub(crate) fn stack(open: Open, extras: View) -> impl IntoElement {
    let stack = Stack {
        scroll: element_ref(),
        viewport: signal(px(0.)),
        extras: signal(px(0.)),
        request: signal(None),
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
        .opacity(move || open.menu.opacity())
        .element_ref(&stack.scroll)
        .keyboard_taps(KeyboardTaps::Handled)
        .min_h(px(0.))
        .flex_shrink_1()
        .style_when(
            move || stack.request.get().is_some(),
            move |s| s.h(move || stack.request.get().unwrap_or_default() + stack.rest()),
        )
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
                            ClientError::UnknownInput { .. } => "Request closed".to_owned(),
                            ClientError::NotConnected { .. } | ClientError::NotAttached { .. } => {
                                "Disconnected".to_owned()
                            }
                            ClientError::InvalidAnswer { message } => message,
                            _ => "Answer refused".to_owned(),
                        }));
                        sending.set(false);
                    }
                });
            };
            // Don't reuse a button that may still have a finger on it.
            let card = view()
                .key(format!("{generation}:{id}"))
                .test_id("request")
                .bind_motion(&slide)
                .pointer_events(move || {
                    if leaving.get() {
                        PointerEvents::None
                    } else {
                        PointerEvents::Auto
                    }
                });
            let approval = prompt.for_person && matches!(prompt.form, InputForm::Choices { .. });
            let question = signal(px(0.));
            let (list_top, first) = (signal(px(0.)), First::new());
            let viewport = signal(px(0.));
            let asks = matches!(prompt.form, InputForm::Questions { .. });
            let title = if approval {
                approval_title(&prompt.title)
            } else if asks {
                // The question is what to read; this says what it is about.
                note(prompt.title)
            } else {
                title_text(prompt.title)
            }
            .on_layout(move |b: &Bounds<Points>| question.set(b.size.height));
            let mut body = view().gap(PART).child(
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
            let mut actions = None;
            let mut field = Field::None;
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
                        field = Field::Below {
                            focused,
                            top: field_top,
                        };
                        actions = Some(controls);
                    }
                    InputForm::Secret { name, reason } => {
                        if let Some(reason) = reason {
                            body = body.child(note(reason));
                        }
                        let value = signal(String::new());
                        let typing = signal(None);
                        field = Field::Inside(typing);
                        let valid = computed(move || value.with(|s| !s.trim().is_empty()));
                        let tried = signal(0);
                        let missing = computed(move || tried.get() > 0 && !valid.get());
                        let key = element_ref();
                        effect(move || {
                            if tried.get() > 0 {
                                key.reveal(RevealOptions::default());
                            }
                        });
                        body = body.child(
                            view().pt(ROW - PART).element_ref(&key).child(
                                Editor {
                                    value,
                                    typing,
                                    index: 0,
                                    missing,
                                    leaving,
                                    viewport,
                                }
                                .field(name, true, || {}),
                            ),
                        );
                        actions = Some(submit(sending, send, valid, tried, move || {
                            InputReply::Secret { value: value.get() }
                        }));
                    }
                    InputForm::Questions { reason, questions } => {
                        if let Some(reason) = reason {
                            body = body.child(note(reason));
                        }
                        let typing = signal(None);
                        field = Field::Inside(typing);
                        let tried = signal(0);
                        let mut fields = Vec::new();
                        let mut all: Vec<Memo<bool>> = Vec::new();
                        let mut list = view().pt(BLOCK - PART).gap(BLOCK);
                        for (index, question) in questions.into_iter().enumerate() {
                            let picks = signal(question.suggested.clone());
                            let own = signal(String::new());
                            let optional = !question.required;
                            let answered = computed(move || {
                                optional
                                    || picks.with(|p| !p.is_empty())
                                    || own.with(|t| !t.trim().is_empty())
                            });
                            let missing = computed(move || tried.get() > 0 && !answered.get());
                            let typed_only = question.choices.is_empty();
                            let editor = Editor {
                                value: own,
                                typing,
                                index,
                                missing: computed(move || typed_only && missing.get()),
                                leaving,
                                viewport,
                            };
                            let asked = element_ref();
                            let before = all.clone();
                            all.push(answered);
                            effect(move || {
                                // The first one missing, each time Send is pressed.
                                if tried.get() > 0
                                    && untracked(|| {
                                        missing.get() && before.iter().all(|it| it.get())
                                    })
                                {
                                    asked.reveal(RevealOptions::default());
                                }
                            });
                            list = list.child(
                                question_view(
                                    question.clone(),
                                    picks,
                                    editor,
                                    missing,
                                    (index == 0).then_some(first),
                                    too_soon,
                                )
                                .element_ref(&asked),
                            );
                            fields.push((question, picks, own));
                        }
                        body = body.child(list.on_layout(move |b: &Bounds<Points>| {
                            list_top.set(b.top() + BLOCK - PART)
                        }));
                        let valid = computed(move || all.iter().all(|it| it.get()));
                        actions = Some(submit(sending, send, valid, tried, move || {
                            InputReply::Questions {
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
                            }
                        }));
                    }
                }
            }
            let gap = match &actions {
                None => px(0.),
                Some(_) => BLOCK,
            };
            card.mt(GROUP)
                .ml(|| safe_area().left + GROUP)
                .mr(|| safe_area().right + GROUP)
                .mb(move || if has_composer() { px(0.) } else { GROUP })
                .rounded(px(22.))
                .bg(chat_fill)
                // In a stack, all of it scrolls with the rest.
                .when(use_context::<Stack>().is_none(), |card| {
                    card.min_h(px(0.)).flex_shrink(1.)
                })
                .child(request_scroll(
                    body,
                    actions.unwrap_or_else(view),
                    Room {
                        question,
                        asked: computed(move || {
                            list_top.get() + first.top.get() + first.name.get()
                        }),
                        problem,
                        field,
                        viewport,
                        gap,
                    },
                ))
        })
    })
}

fn title_text(title: impl Into<SharedString>) -> Text {
    text(title.into())
        .text_size(BODY)
        .line_height(px(22.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink)
}

fn approval_title(title: &str) -> Text {
    let line = title_text("");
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

/// Where a request takes typed text.
#[derive(Clone, Copy)]
enum Field {
    None,
    /// Among the choices, this far down.
    Below {
        focused: Signal<bool>,
        top: Signal<Points>,
    },
    /// In the part that scrolls. Each field shows itself; this is the focused
    /// one.
    Inside(Signal<Option<usize>>),
}

impl Field {
    fn focused(self) -> bool {
        match self {
            Self::None => false,
            Self::Below { focused, .. } => focused.get(),
            Self::Inside(typing) => typing.get().is_some(),
        }
    }
}

/// The first choice of the first question.
#[derive(Clone, Copy)]
struct First {
    /// Where its name starts, or where a question without choices ends.
    top: Signal<Points>,
    /// The height of its name.
    name: Signal<Points>,
}

impl First {
    fn new() -> Self {
        Self {
            top: signal(px(0.)),
            name: signal(px(0.)),
        }
    }
}

struct Room {
    /// The height of the request's title.
    question: Signal<Points>,
    /// Down to the end of the first question, and of its first choice's name,
    /// if it asks any.
    asked: Memo<Points>,
    problem: Signal<Option<String>>,
    field: Field,
    viewport: Signal<Points>,
    /// Above the choices.
    gap: Points,
}

fn request_scroll(body: View, controls: View, room: Room) -> impl IntoElement {
    let Room {
        question,
        asked,
        problem,
        field,
        viewport,
        gap,
    } = room;
    const PAD: Points = px(16.);
    let more = || nsh_core::FadingEdge {
        start: px(0.),
        end: BODY * font_scale(),
    };
    let stack = use_context::<Stack>();
    let outer = stack.map_or_else(element_ref, |s| s.scroll);
    let details = element_ref();
    let content = signal(px(0.));
    let actions = signal(px(0.));
    let fixed = move || actions.get() + PAD * 2. + gap;
    let minimum = move || {
        let title = question.get().min(px(44.) * font_scale());
        fixed()
            + if let Field::Inside(_) = field {
                title.max(asked.get()).max(controls::field_height())
            } else {
                title
            }
    };
    let room =
        computed(move || stack.map_or_else(|| viewport.get(), |s| s.viewport.get() - s.rest()));
    let pinned = computed(move || room.get() >= minimum());
    effect(move || {
        if !pinned.get() {
            // All of it scrolls with the choices then.
            details.scroll_to_offset(px(0.), false);
        }
    });
    // Keep the editor mounted when the keyboard takes the last two lines.
    effect(move || {
        let height = stack.map_or_else(|| viewport.get(), |s| s.viewport.get());
        if problem.get().is_some() && !field.focused() {
            outer.scroll_to_offset(px(0.), false);
            details.scroll_to_offset(px(0.), false);
        } else if let Field::Below { focused, top } = field
            && height > px(0.)
            && !pinned.get()
            && focused.get()
        {
            let over = if stack.is_some() { GROUP } else { px(0.) };
            outer.scroll_to_offset(over + content.get() + gap + top.get(), false);
        }
    });
    let height = move || {
        let cap = (window().height - keyboard_height()) * 0.65;
        (content.get() + fixed()).min(cap.max(minimum()))
    };
    if let Some(stack) = stack {
        effect(move || stack.request.set(Some(height())));
        cleanup(move || stack.request.set(None));
    }
    let panel = view()
        .px(PAD)
        .pt(move || if pinned.get() { PAD } else { px(0.) })
        .pb(PAD)
        .gap(gap)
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
            .h(move || {
                if pinned.get() {
                    height().min(room.get())
                } else {
                    content.get() + gap + actions.get() + PAD
                }
            })
            .on_layout(move |b: &Bounds<Points>| viewport.set(b.size.height))
            .into_element();
    }
    scroll()
        .element_ref(&outer)
        .fading_edge_length(move || {
            if field.focused() {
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
    let mut controls = view().gap(ROW);
    let mut reason = field.as_ref().map(|field| {
        let editor = element_ref();
        effect(move || {
            if leaving.get() {
                editor.blur();
            }
        });
        controls::field_frame(|| theme().background, move || focused.get(), || false).child(
            controls::field_input(input())
                .element_ref(&editor)
                .test_id("answer-field")
                .disabled(move || leaving.get())
                .value(value)
                .on_change(move |s: &str| value.set(s.to_owned()))
                .on_focus(move || focused.set(true))
                .on_blur(move || focused.set(false))
                .placeholder(field.hint.clone()),
        )
    });
    let placed = move |row: View| row.on_layout(move |b: &Bounds<Points>| field_top.set(b.top()));
    if inline.is_none()
        && let Some(field) = reason.take()
    {
        controls = controls.child(placed(field));
    }
    for (index, choice) in choices.into_iter().enumerate() {
        let carries = field
            .as_ref()
            .is_some_and(|f| f.enter.as_ref().is_none_or(|id| id == &choice.id));
        let deny = inline == Some(index);
        let action = if index == primary && !deny {
            main_button(choice.label, None)
        } else {
            outline_button(choice.label)
        }
        .disabled(move || sending.get())
        .on_press(move || {
            send(InputReply::Choice {
                id: choice.id.clone(),
                text: if carries { value.get() } else { String::new() },
            })
        })
        .opacity(move || if sending.get() { 0.5 } else { 1.0_f32 });
        controls = if deny && let Some(field) = reason.take() {
            controls.child(placed(
                view()
                    .gap_x(SIBLING)
                    .gap_y(ROW)
                    .style_when(one_line, |s| s.flex_row())
                    .child(field.style_when(one_line, |s| s.flex_1().min_w(px(0.))))
                    .child(action.px(GROUP)),
            ))
        } else {
            controls.child(action)
        };
    }
    controls
}

/// Whether two buttons, or a field and its button, share a line.
fn one_line() -> bool {
    window().width / font_scale() >= px(240.)
}

fn note(label: impl Into<String>) -> Text {
    text(label.into())
        .text_size(SMALL)
        .line_height(px(20.))
        .text_color(quiet)
}

/// A field in the part of a request that scrolls.
#[derive(Clone, Copy)]
struct Editor {
    value: Signal<String>,
    /// Which field of the request has the focus.
    typing: Signal<Option<usize>>,
    index: usize,
    /// Whether Send was pressed without it.
    missing: Memo<bool>,
    leaving: Memo<bool>,
    viewport: Signal<Points>,
}

impl Editor {
    fn field(self, hint: String, secret: bool, typed: impl Fn() + 'static) -> impl IntoElement {
        let Self {
            value,
            typing,
            index,
            missing,
            leaving,
            viewport,
        } = self;
        let editor = element_ref();
        let frame = element_ref();
        effect(move || {
            if leaving.get() {
                editor.blur();
            }
        });
        let focused = move || typing.get() == Some(index);
        let stack = use_context::<Stack>();
        effect(move || {
            // The keyboard and what it leaves of the request come after the focus.
            viewport.get();
            if let Some(stack) = stack {
                stack.viewport.get();
            }
            if focused() {
                // The scroll views around it change size with this.
                request_animation_frame(move |_| {
                    let nearest = RevealOptions::default().vertical(ScrollAlignment::Nearest);
                    frame.reveal(nearest.animated(false));
                });
            }
        });
        controls::field_frame(|| theme().background, focused, move || missing.get())
            .element_ref(&frame)
            .child(
                controls::field_input(input())
                    .element_ref(&editor)
                    .test_id("answer-field")
                    .disabled(move || leaving.get())
                    .masked(secret)
                    .value(value)
                    .on_change(move |s: &str| {
                        typed();
                        value.set(s.to_owned());
                    })
                    .on_focus(move || typing.set(Some(index)))
                    .on_blur(move || {
                        if typing.get_untracked() == Some(index) {
                            typing.set(None);
                        }
                    })
                    .placeholder(hint),
            )
    }
}

/// `tried` counts the presses of Send while an answer is missing.
fn submit(
    sending: Signal<bool>,
    send: impl Fn(InputReply) + Copy + 'static,
    valid: Memo<bool>,
    tried: Signal<u32>,
    reply: impl Fn() -> InputReply + 'static,
) -> View {
    let faded = move || if sending.get() { 0.5 } else { 1.0_f32 };
    view()
        // Send is over Decline where they can't share a line.
        .flex_col_reverse()
        .gap_x(SIBLING)
        .gap_y(ROW)
        .style_when(one_line, |s| s.flex_row())
        .child(
            outline_button("Decline".into())
                .style_when(one_line, |s| s.flex_1())
                .disabled(move || sending.get())
                .opacity(faded)
                .on_press(move || send(InputReply::Decline)),
        )
        .child(
            main_button("Send".into(), None)
                .style_when(one_line, |s| s.flex_1())
                .disabled(move || sending.get())
                .opacity(faded)
                .on_press(move || {
                    if valid.get() {
                        send(reply());
                    } else {
                        tried.update(|times| *times += 1);
                    }
                }),
        )
}

fn question_view(
    q: QuestionPrompt,
    picks: Signal<Vec<String>>,
    own: Editor,
    missing: Memo<bool>,
    first: Option<First>,
    too_soon: impl Fn() -> bool + Copy + 'static,
) -> View {
    // The header names the question for the agent's tabs. Read out, it still
    // helps; on screen it says the question twice.
    let (asked, about) = if q.prompt.trim().is_empty() {
        (q.header.unwrap_or_default(), None)
    } else {
        (q.prompt, q.header)
    };
    let mut spoken = about.map_or_else(String::new, |about| format!("{about}. "));
    spoken.push_str(&asked);
    let mut question = title_text("").child(asked);
    if !q.required {
        spoken.push_str(", optional");
        question = question.child(
            text("  Optional")
                .text_size(SMALL)
                .font_weight(FontWeight::NORMAL)
                .text_color(quiet),
        );
    }
    let hint = match (q.choices.is_empty(), q.takes_text) {
        (true, _) => "Type an answer",
        (false, true) => "Choose or type an answer",
        (false, false) => "Choose an answer",
    };
    let listed = !q.choices.is_empty();
    let mut body = view()
        .child(question.label(spoken).on_layout(move |b: &Bounds<Points>| {
            if let Some(first) = first.filter(|_| !listed) {
                first.top.set(b.bottom());
            }
        }))
        .children(q.help.map(|help| note(help).pt(PART)))
        .child(when(
            move || missing.get(),
            move || note(hint).pt(PART).text_color(|| theme().destructive),
        ));
    if listed {
        body = body.child(view().h(ROW - controls::ANSWER_PAD));
    }
    for (index, item) in q.choices.into_iter().enumerate() {
        let value = item.value.clone();
        let selected = computed(move || picks.with(|p| p.contains(&value)));
        let kind = if q.multiple {
            Mark::Check
        } else {
            Mark::Choice
        };
        let suggested = q.suggested.contains(&item.value);
        body = body.child(
            button()
                .accessibility_label(item.label.clone())
                .selected(selected)
                .active(|s| s.opacity(0.65))
                .min_h(controls::ANSWER)
                .justify_center()
                .py(controls::ANSWER_PAD)
                .on_layout(move |b: &Bounds<Points>| {
                    if let Some(first) = first.filter(|_| index == 0) {
                        first.top.set(b.top() + controls::ANSWER_PAD);
                    }
                })
                .child(
                    view()
                        .flex_row()
                        .items_start()
                        .gap(GROUP)
                        .child(controls::mark(kind, move || selected.get()))
                        .child(
                            view()
                                .flex_1()
                                .child(
                                    view()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_x(SIBLING)
                                        .gap_y(PART)
                                        .on_layout(move |b: &Bounds<Points>| {
                                            if let Some(first) = first.filter(|_| index == 0) {
                                                // What describes it may be long, and
                                                // scrolls: it fades out below the name.
                                                let fade = BODY * font_scale();
                                                first.name.set(b.size.height + fade);
                                            }
                                        })
                                        .child(controls::row_title(item.label).flex_shrink_1())
                                        .children(suggested.then(|| note("Suggested"))),
                                )
                                .children(item.description.map(|words| note(words).pt(PART))),
                        ),
                )
                .on_press(move || {
                    if too_soon() {
                        return;
                    }
                    if !q.multiple {
                        own.value.set(String::new());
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
        let field = own.field("Your answer".into(), false, move || {
            if !q.multiple {
                picks.set(Vec::new());
            }
        });
        let above = if listed {
            ROW - controls::ANSWER_PAD
        } else {
            ROW
        };
        return body.child(view().pt(above).child(field));
    }
    // The last answer's own room isn't part of the gap under it.
    body.mb(-controls::ANSWER_PAD)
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
            assert!(deny.left() >= field.right());
            assert_eq!(deny.center().y, field.center().y);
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
        app.press("label:Send")?;
        app.wait_for("text:Choose or type an answer")?;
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

    /// Send may stay in view only where the first answer does too.
    #[test]
    fn send_never_covers_the_first_answer() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::start();
        desk.save_session("atlas", "Chart routes");
        let mut app = crate::tests::phone(&desk, None);
        app.set_viewport(size(px(852.), px(393.)))?;
        app.set_environment("large text", |e| e.font_scale = 1.76)?;
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:composer")?;
        desk.ask("atlas", "Configure the project");
        app.wait_for("text:Rust")?;
        app.settle();
        let bounds = |what: &str| -> Result<_, String> {
            let layout = app.screen().layout(what)?.ok_or("not laid out")?;
            Ok(layout.bounds)
        };
        let answer = bounds("text:Rust")?;
        assert!(answer.bottom() <= bounds("id:request >> label:Send")?.top());
        assert!(answer.bottom() <= bounds("id:composer")?.top());
        Ok(())
    }

    #[component]
    fn LongAnswer() -> impl IntoElement {
        let question = InputPrompt {
            id: 1,
            title: "Plan".into(),
            description: None,
            form: InputForm::Questions {
                reason: None,
                questions: vec![QuestionPrompt {
                    id: "route".into(),
                    prompt: "Which route?".into(),
                    header: None,
                    help: None,
                    choices: vec![QuestionOption {
                        label: "The long route past both lakes and the old mill".into(),
                        value: "long".into(),
                        description: Some("It has water all the way. ".repeat(9)),
                    }],
                    suggested: vec![],
                    multiple: false,
                    takes_text: false,
                    required: true,
                }],
            },
            for_person: true,
        };
        view().flex_1().child(requests(
            signal(vec![question]),
            signal(0),
            || true,
            |_, _| async { Ok(()) },
        ))
    }

    #[test]
    fn send_never_covers_an_answer_of_several_lines() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<LongAnswer>())).unwrap();
        app.set_environment("large text", |e| e.font_scale = 2.)?;
        for height in (300..800).step_by(20) {
            app.set_viewport(size(px(393.), px(height as f32)))?;
            app.settle();
            let bounds = |what: &str| -> Result<_, String> {
                let layout = app.screen().layout(what)?.ok_or("not laid out")?;
                Ok(layout.bounds)
            };
            let answer = bounds("text:/The long route/")?;
            assert!(
                answer.bottom() <= bounds("label:Send")?.top(),
                "{height} tall"
            );
        }
        Ok(())
    }
}
