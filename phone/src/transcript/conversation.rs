//! Tapping a message opens the exchange without replacing the transcript list.
use nsh_base::{SheetEvent, button, sheet, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{
    ConversationMessage, MessageContact, MessageLine, Origin, Speaker, TimelineRow, ToolState,
    WorkRow, WorkStep,
};

use crate::{
    bubble::{self, Side},
    controls,
    design::{self, GROUP, Icon, PART, SIBLING, SMALL, icon, quiet},
    live::Live,
    rows::Lead,
    session::Open,
};

#[derive(Clone, PartialEq)]
struct Selection {
    source: (String, String),
    replay: u64,
    contacts: Vec<MessageContact>,
}

/// How many sessions' marks a line shows, as on the desktop.
const MARKS: usize = 3;

/// What a line says around a session's name.
#[derive(Clone, Copy)]
struct Words {
    before: &'static str,
    /// Between a word and the name, when they are read out.
    spoken: &'static str,
    after: &'static str,
    failed: bool,
}

impl Words {
    fn before(before: &'static str) -> Self {
        Self {
            before,
            spoken: " ",
            after: "",
            failed: false,
        }
    }

    fn around(self, name: &str) -> String {
        let parts = [self.before, name, self.after];
        let said: Vec<_> = (parts.into_iter())
            .filter(|part| !part.is_empty())
            .collect();
        said.join(self.spoken)
    }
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

    /// What leads the names of `contacts` on Home: one mark for those who
    /// look the same there.
    fn leads(self, contacts: &[MessageContact]) -> Vec<Lead> {
        let (machine, _) = self.open.target.get();
        let Some(live) = use_context::<Live>() else {
            return Vec::new();
        };
        let mut leads = Vec::new();
        live.sessions.with(|list| {
            for contact in contacts {
                let row =
                    (list.rows.iter()).find(|row| row.machine == machine && row.id == contact.id);
                let lead = Lead::of(row);
                if !leads.contains(&lead) {
                    leads.push(lead);
                }
            }
        });
        leads.truncate(MARKS);
        leads
    }

    /// The name of the one in `contacts`, or how many they are.
    fn name(self, contacts: &[MessageContact]) -> String {
        match contacts {
            [one] => self.title(one),
            many => format!("{} sessions", many.len()),
        }
    }

    /// The marks of `contacts`. Sessions change far more often than their
    /// marks and titles: those follow them, not the row.
    fn marks(self, contacts: Vec<MessageContact>) -> impl IntoElement {
        let leads = computed(move || self.leads(&contacts));
        dynamic(move || {
            let live = use_context::<Live>()?;
            let marks = leads.get().into_iter().map(|lead| lead.draw(live));
            Some(view().flex_row().flex_shrink_0().gap(PART).children(marks))
        })
    }

    fn show(self, contacts: Vec<MessageContact>) {
        dismiss_keyboard();
        self.selected.set(Some(Selection {
            source: self.open.target.get(),
            replay: self.open.replay.get(),
            contacts,
        }));
    }

    /// `words`, around the marks and name of `contacts`. It opens what was
    /// said.
    fn button(self, words: Words, contacts: Vec<MessageContact>) -> AnyElement {
        let named = contacts.clone();
        let name = computed(move || self.name(&named));
        let color = if words.failed {
            design::removed as fn() -> AdaptiveColor
        } else {
            quiet
        };
        let word = move |word: String| {
            (!word.is_empty()).then(|| controls::row_detail(word).flex_shrink_0().text_color(color))
        };
        let who = view()
            .flex_row()
            .items_center()
            .flex_shrink_1()
            .min_w(px(0.))
            .max_w_full()
            .gap(SIBLING)
            .child(self.marks(contacts.clone()))
            .child(
                controls::row_detail(move || name.get())
                    .flex_shrink_1()
                    .min_w(px(0.))
                    .text_color(color)
                    .truncate(),
            );
        let chevron = icon(Icon::Folded, 16., color);
        let line = view()
            .flex_row()
            .items_center()
            .justify_center()
            .max_w_full()
            .gap_x(SIBLING)
            .children(word(words.before.into()));
        // Very large words leave no room for the name beside them.
        let line = if font_scale() > 1.3 {
            line.flex_wrap()
                .child(who.child(chevron))
                .children(word(words.after.into()))
        } else {
            let after = match words.after {
                "" => String::new(),
                after => format!("· {after}"),
            };
            line.child(who).children(word(after)).child(chevron)
        };
        button()
            .min_h(px(44.))
            .w_full()
            .items_center()
            .justify_center()
            .accessibility_label(move || {
                let said = name.with(|name| words.around(name));
                Some(SharedString::from(said))
            })
            .active(|s| s.opacity(0.65))
            .on_press(move || self.show(contacts.clone()))
            .child(line)
            .into_element()
    }

    /// One of several that a line stands for, in their list.
    fn recipient(self, who: MessageContact) -> impl IntoElement {
        let contacts = vec![who];
        let named = contacts.clone();
        let name = computed(move || self.name(&named));
        button()
            .min_h(px(48.))
            .py(px(9.))
            .flex_row()
            .items_center()
            .gap(GROUP)
            .accessibility_label(move || Some(SharedString::from(name.get())))
            .active(|s| s.opacity(0.65))
            .child(self.marks(contacts.clone()))
            .child(controls::row_title(move || name.get()).flex_1().truncate())
            .child(controls::row_chevron())
            .on_press(move || self.show(contacts.clone()))
    }

    pub(super) fn lines(self, line: MessageLine) -> Option<AnyElement> {
        if line.to.is_empty() && line.from.is_empty() {
            return None;
        }
        let mut rows = view();
        for (verb, contacts) in [("Messaged", line.to), ("Message from", line.from)] {
            if !contacts.is_empty() {
                rows = rows.child(self.button(Words::before(verb), contacts));
            }
        }
        Some(rows.into_element())
    }

    pub(super) fn delivery(self, contact: MessageContact, status: ToolState) -> AnyElement {
        let words = match status {
            ToolState::Pending | ToolState::Running => Words::before("Sending to"),
            ToolState::Cancelled => Words {
                spoken: " · ",
                ..Words::before("Cancelled")
            },
            ToolState::Failed => Words {
                before: "",
                spoken: " · ",
                after: "not delivered",
                failed: true,
            },
            ToolState::Done => Words::before("Messaged"),
        };
        self.button(words, vec![contact])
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
                    let rows = scroll().flex_1().children(
                        selection
                            .contacts
                            .into_iter()
                            .map(|who| self.recipient(who)),
                    );
                    ("Sessions".into(), rows.into_element())
                };
                Some(
                    controls::sheet_frame()
                        .h(move || window().height - safe_area().top)
                        .pb(move || safe_area().bottom)
                        .child(
                            controls::sheet_title_row()
                                .child(controls::sheet_back("Back to session", move || {
                                    self.selected.set(None);
                                }))
                                .child(controls::sheet_title(title).truncate()),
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

    /// A line names one session in full, and only counts several, whatever
    /// became of its messages.
    #[test]
    fn a_line_says_what_became_of_its_messages() -> Result<(), String> {
        let machine = FakeMachine::start();
        machine.save_session("release", "Release");
        machine.save_session("checks", "Tests of the whole release on every device");
        let mut app = crate::tests::phone(&machine, None);
        app.wait_for("label:Release")?;
        app.press("label:Release")?;
        app.wait_for("id:composer")?;
        let checks = ("checks", "Tests");
        machine.shells().start_messages(
            &SessionId::from("release"),
            &[
                Delivered::Tell("prompt", checks, "Run the checks.", Ok(())),
                Delivered::Tell("prompt", ("docs", "Manual"), "Write the notes.", Ok(())),
                Delivered::Tool("git status"),
                Delivered::Untold(("docs", "Manual"), "Stop."),
                Delivered::Telling(checks, "Run them again."),
            ],
        );
        app.wait_for("label:Messaged 2 sessions")?;
        app.wait_for("label:Cancelled · Manual")?;
        app.wait_for("label:Sending to Tests of the whole release on every device")?;
        app.press("label:Messaged 2 sessions")?;
        app.wait_for("label:Manual")?;
        app.press("label:Tests of the whole release on every device")?;
        app.wait_for("text:Run the checks.")
    }
}
