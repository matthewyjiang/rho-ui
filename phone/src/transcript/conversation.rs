//! Tapping a message opens the exchange without replacing the transcript list.
use nsh_base::{SheetEvent, button, sheet, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{
    ConversationMessage, MessageContact, MessageLine, Origin, Speaker, TimelineRow, ToolState,
    WorkRow, WorkStep,
};

use crate::{
    bubble::{self, Side},
    design::{self, GROUP, Icon, PART, SIBLING, SMALL, icon, ink, quiet},
    live::Live,
    session::Open,
};

#[derive(Clone, PartialEq)]
struct Selection {
    source: (String, String),
    replay: u64,
    contacts: Vec<MessageContact>,
}

#[derive(Clone, Copy)]
pub(super) struct Panel {
    open: Open,
    selected: Signal<Option<Selection>>,
}

pub(super) fn is_message(step: &WorkStep) -> bool {
    matches!(step, WorkStep::Tool(tool) if tool.recipient.is_some())
}

impl Panel {
    pub(super) fn new(open: Open) -> Self {
        Self {
            open,
            selected: signal(None),
        }
    }

    pub(super) fn group(self, row: &TimelineRow) -> Option<MessageLine> {
        let entry = match row {
            TimelineRow::User {
                entry,
                origin: Some(Origin::Session { .. }),
                ..
            }
            | TimelineRow::Sent {
                entry,
                delivered: true,
                ..
            }
            | TimelineRow::Notice { entry, .. } => *entry,
            _ => return None,
        };
        let (machine, session) = self.open.target.get();
        self.open
            .client
            .get()
            .message_line(&machine, &session, entry)
    }

    fn title(self, contact: &MessageContact) -> String {
        let (machine, _) = self.open.target.get();
        use_context::<Live>()
            .and_then(|live| {
                live.sessions.with(|list| {
                    list.rows
                        .iter()
                        .find(|row| row.machine == machine && row.id == contact.id)
                        .map(|row| row.plain_title.clone())
                })
            })
            .or_else(|| contact.name.clone())
            .unwrap_or_else(|| "another session".into())
    }

    /// Sessions change far more often than their titles: the text follows
    /// them, not the row.
    fn button(
        self,
        label: impl Fn() -> String + 'static,
        contacts: Vec<MessageContact>,
        failed: bool,
    ) -> AnyElement {
        let label = computed(label);
        let color = if failed {
            design::removed as fn() -> AdaptiveColor
        } else {
            quiet
        };
        button()
            .min_h(px(44.))
            .w_full()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(PART)
            .accessibility_label(move || Some(SharedString::from(label.get())))
            .active(|s| s.opacity(0.65))
            .on_press(move || {
                dismiss_keyboard();
                self.selected.set(Some(Selection {
                    source: self.open.target.get(),
                    replay: self.open.replay.get(),
                    contacts: contacts.clone(),
                }));
            })
            .child(
                text(move || label.get())
                    .text_size(SMALL)
                    .text_color(color)
                    .number_of_lines(2),
            )
            .child(icon(Icon::Folded, 16., color))
            .into_element()
    }

    pub(super) fn lines(self, line: MessageLine) -> Option<AnyElement> {
        if line.to.is_empty() && line.from.is_empty() {
            return None;
        }
        let mut rows = view();
        for (verb, contacts) in [("Messaged", line.to), ("Message from", line.from)] {
            if contacts.is_empty() {
                continue;
            }
            let named = contacts.clone();
            let label = move || match named.as_slice() {
                [one] => format!("{verb} {}", self.title(one)),
                many => format!("{verb} · {} sessions", many.len()),
            };
            rows = rows.child(self.button(label, contacts, false));
        }
        Some(rows.into_element())
    }

    pub(super) fn delivery(self, contact: MessageContact, status: ToolState) -> AnyElement {
        let named = contact.clone();
        let label = move || {
            let name = self.title(&named);
            match status {
                ToolState::Pending | ToolState::Running => format!("Sending to {name}"),
                ToolState::Cancelled => format!("Cancelled · {name}"),
                ToolState::Failed => format!("{name} · not delivered"),
                ToolState::Done => format!("Messaged {name}"),
            }
        };
        self.button(label, vec![contact], status == ToolState::Failed)
    }

    pub(super) fn work(
        self,
        mut work: WorkRow,
        took: Option<String>,
        showing: Signal<bool>,
        steps: Signal<Vec<WorkStep>>,
    ) -> AnyElement {
        let mut rows = view();
        for step in &work.steps {
            if let WorkStep::Tool(tool) = step
                && let Some(id) = &tool.recipient
            {
                rows = rows.child(self.delivery(id.clone(), tool.status));
            }
        }
        work.steps.retain(|step| !is_message(step));
        if let [only] = work.steps.as_slice() {
            work.summary.text = match only {
                WorkStep::Thought { .. } => "Thought".to_owned(),
                WorkStep::Tool(tool) => tool.line.clone(),
            };
        }
        if !work.steps.is_empty() {
            rows = rows.child(super::run(work, took, showing, steps));
        }
        rows.into_element()
    }

    pub(super) fn sheet(self) -> impl IntoElement {
        let current = computed(move || {
            let selection = self.selected.get()?;
            (selection.source == self.open.target.get()
                && selection.replay == self.open.replay.get()
                && self.open.messaging.get() == rho_mobile_core::Messaging::Direct)
                .then_some(selection)
        });
        sheet()
            .open(move || Some(current.with(Option::is_some)))
            .close_on_swipe(true)
            .accessibility_label("Conversation")
            .backdrop_style(|s| s.bg(crate::design::backdrop))
            .on_open_change(move |e: &SheetEvent| {
                if let SheetEvent::OpenChange(false, _) = e {
                    self.selected.set(None);
                }
            })
            .child(dynamic(move || {
                let selection = current.get()?;
                let (machine, session) = selection.source;
                let source = untracked(|| {
                    self.title(&MessageContact {
                        id: session.clone(),
                        name: Some("Session".into()),
                    })
                });
                let (title, body) = if let [one] = selection.contacts.as_slice() {
                    let name = untracked(|| self.title(one));
                    let id = one.id.clone();
                    let messages = computed(move || {
                        self.open.timeline.with(|_| ());
                        self.open
                            .client
                            .get()
                            .conversation(&machine, &session, &id)
                            .unwrap_or_default()
                    });
                    let initial = name
                        .chars()
                        .next()
                        .unwrap_or_default()
                        .to_uppercase()
                        .to_string();
                    let reveals = signal(Default::default());
                    let rows = list(
                        move || messages.with(Vec::len),
                        move |at| {
                            let initial = initial.clone();
                            let part =
                                computed(move || messages.with(|all| all.get(at.index()).cloned()));
                            dynamic(move || {
                                part.get()
                                    .map(|part| bubble_row(part, at.index(), &initial, reveals))
                            })
                        },
                    )
                    .flex_1()
                    .initial_scroll_at_end()
                    .follow_end(super::FOLLOW)
                    .estimated_item_size(px(80.));
                    (format!("{source} ↔ {name}"), rows.into_element())
                } else {
                    let rows = scroll()
                        .flex_1()
                        .children(selection.contacts.into_iter().map(|who| {
                            let named = who.clone();
                            self.button(move || self.title(&named), vec![who], false)
                        }));
                    ("Sessions".into(), rows.into_element())
                };
                Some(
                    crate::design::sheet_body()
                        .h(move || window().height - safe_area().top)
                        .bg(|| theme().background)
                        .px_4()
                        .pb(move || safe_area().bottom)
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(SIBLING)
                                .child(
                                    button()
                                        .min_h(px(44.))
                                        .min_w(px(44.))
                                        .justify_center()
                                        .accessibility_label("Back to session")
                                        .on_press(move || self.selected.set(None))
                                        .child(icon(Icon::Back, 23., ink)),
                                )
                                .child(
                                    text(title)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(ink)
                                        .truncate()
                                        .flex_1(),
                                ),
                        )
                        .child(body),
                )
            }))
    }
}

fn bubble_row(
    part: ConversationMessage,
    index: usize,
    initial: &str,
    reveals: bubble::Reveals,
) -> impl IntoElement + use<> {
    let mut row = view().gap(SIBLING).pb(GROUP);
    if index == 0
        && let Some(at) = part.at
    {
        let at: chrono::DateTime<chrono::Local> = at.into();
        let day = if at.date_naive() == chrono::Local::now().date_naive() {
            "Today".into()
        } else {
            at.format("%b %-d").to_string()
        };
        row = row.child(
            view().items_center().py(GROUP).child(
                text(format!("{day}, {}", design::clock(at)))
                    .text_size(SMALL)
                    .text_color(quiet),
            ),
        );
    }
    let key = bubble::Reveal::Copy(0, index);
    let body = super::reply(part.text.clone());
    match part.speaker {
        Speaker::Rho => row.child(body),
        Speaker::Theirs => row.child(
            view()
                .flex_row()
                .items_center()
                .gap(SIBLING)
                .child(
                    text(initial.to_owned())
                        .text_size(SMALL)
                        .text_color(quiet)
                        .bg(|| theme().muted)
                        .p(PART)
                        .rounded(PART),
                )
                .child(view().flex_1().child(bubble::message(
                    reveals,
                    key,
                    Side::Theirs,
                    body,
                    part.text,
                    part.at,
                ))),
        ),
        our => row
            .child(bubble::message(
                reveals,
                key,
                Side::Mine,
                body,
                part.text,
                part.at,
            ))
            .children(match our {
                Speaker::Attempt(status) => Some(
                    view()
                        .items_end()
                        .child(text(status).text_size(SMALL).text_color(quiet)),
                ),
                _ => None,
            }),
    }
}

#[cfg(test)]
mod tests {
    use rho_mobile_core::{Delivered, SessionId};
    use rho_mobile_core::{FakeMachine, Origin};

    #[test]
    fn conversation_follows_replies_without_mixing_recipients() -> Result<(), String> {
        let machine = FakeMachine::start();
        machine.save_session("release", "Release");
        machine.save_session("checks", "Tests");
        let mut app = crate::tests::phone(&machine, None);
        app.wait_for("label:Release")?;
        app.press("label:Release")?;
        app.wait_for("id:composer")?;
        let release = SessionId::from("release");
        let tests = ("checks", "Tests");
        machine.shells().deliver_messages(
            &release,
            &[
                Delivered::Prompt("Ask Tests to check the build."),
                Delivered::Tell("prompt", tests, "Run the checks, please.", Ok(())),
                Delivered::Tell(
                    "prompt",
                    ("docs", "Manual"),
                    "Write the notes.",
                    Err("Offline"),
                ),
            ],
            "Waiting for results.",
        );
        app.wait_for("label:Messaged Tests")?;
        app.press("label:Messaged Tests")?;
        app.wait_for("text:Run the checks, please.")?;
        assert!(!app.screen().matches("text:Write the notes.")?);
        machine.deliver_message(
            "release",
            Origin::Session {
                id: SessionId::from("checks"),
                on: None,
                title: Some("Tests".into()),
            },
            "All checks passed.",
            "The build is ready.",
        );
        app.wait_for("text:All checks passed.")?;
        app.press("text:All checks passed.")?;
        app.wait_for("text:Copy")?;
        app.press("label:Back to session")?;
        app.wait_for("label:Message from Tests")?;
        Ok(())
    }
}
