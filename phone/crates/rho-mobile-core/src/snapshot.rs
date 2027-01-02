//! Plain owned copies of the requests rho-ui-core's `Session` waits on a
//! person for, for the app to show beside its timeline (`timeline.rs`).
//! Each maps to a record or an enum of records across the FFI.

use rho_ui_core::{ChoiceKind, Form, InputChoice, InputRequest};

/// What a session's turn asks a person.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct InputPrompt {
    /// The daemon's own id for it (rho-ui-core's `InputId::as_u64`), which
    /// names it in [`crate::Client::answer`], and to every client alike.
    /// Unique within its session only while the daemon has the session
    /// loaded: after the daemon loads it again, as after a restart, a new
    /// request may take the same id. So nothing should keep one longer, and
    /// an answer from a prompt shown before a [`crate::ClientEvent::TimelineReplaced`]
    /// may reach another request.
    pub id: u64,
    /// The question, such as "Run `cargo test`?".
    pub title: String,
    /// More detail, such as why rho asks, or the plan.
    pub description: Option<String>,
    /// How to answer it.
    pub form: InputForm,
    /// Whether it waits on a person, rather than on the session that
    /// started this one.
    pub for_person: bool,
}

impl InputPrompt {
    pub(crate) fn of(request: &InputRequest) -> Self {
        Self {
            id: request.id().as_u64(),
            title: request.title().to_owned(),
            description: request.description().map(str::to_owned),
            form: InputForm::of(request.form()),
            for_person: request.for_person(),
        }
    }
}

/// How an [`InputPrompt`] is answered.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum InputForm {
    /// One of `choices`, such as Allow once, Allow for this session or
    /// Deny; some carry the text typed in the box.
    Choices {
        /// The answers on offer, the default first.
        choices: Vec<InputOption>,
        /// The box for the text some of them carry, if the request has one.
        text: Option<TextBox>,
        /// Whether it approves a plan, the request's description, in
        /// Markdown: its choices carry the plan out in a mode or keep
        /// planning (rho-ui-core's `Form::is_plan`).
        plan: bool,
    },
    /// A questionnaire, answered together, or declined.
    Questions {
        /// Why the agent asks, in Markdown.
        reason: Option<String>,
        /// The questions.
        questions: Vec<QuestionPrompt>,
    },
    /// A secret for the session's commands, typed masked, or declined.
    Secret {
        /// The environment variable the commands read it as.
        name: String,
        /// Why the agent asks, in Markdown.
        reason: Option<String>,
    },
    /// Nothing this app can answer: it is answered on the desktop.
    Unsupported,
}

impl InputForm {
    fn of(form: &Form) -> Self {
        match form {
            Form::Choices { choices, text } => Self::Choices {
                choices: choices.iter().map(InputOption::of).collect(),
                text: text.as_ref().map(TextBox::of),
                plan: form.is_plan(),
            },
            Form::Questions(questions) => Self::Questions {
                reason: questions.reason.clone(),
                questions: questions.questions.iter().map(QuestionPrompt::of).collect(),
            },
            Form::Secret { name, reason, .. } => Self::Secret {
                name: name.clone(),
                reason: reason.clone(),
            },
            Form::Unsupported => Self::Unsupported,
        }
    }
}

/// The box for the text some of an [`InputForm::Choices`]' answers carry
/// ([`crate::InputReply::Choice`]'s `text`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TextBox {
    /// What it asks for, such as "Reason to deny (optional)".
    pub hint: String,
    /// The [`InputOption::id`] of the answer the text is a reason for, if
    /// it goes with that one alone: an approval's Deny, as a reason typed
    /// there asks not to run. `None` where it goes with any answer, as a
    /// plan's feedback does.
    pub enter: Option<String>,
}

impl TextBox {
    fn of(text: &rho_ui_core::TextBox) -> Self {
        Self {
            hint: text.hint.to_owned(),
            enter: text.enter.as_ref().map(|choice| choice.id().to_owned()),
        }
    }
}

/// One answer an [`InputForm::Choices`] offers.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct InputOption {
    /// Names it in [`crate::InputReply::Choice`], such as `allow-once`.
    pub id: String,
    /// Its button's text.
    pub label: String,
    /// How it reads.
    pub kind: OptionKind,
}

impl InputOption {
    fn of(choice: &InputChoice) -> Self {
        Self {
            id: choice.id().to_owned(),
            label: choice.label().to_owned(),
            kind: match choice.kind() {
                ChoiceKind::Accept => OptionKind::Accept,
                ChoiceKind::Reject => OptionKind::Reject,
                ChoiceKind::Other => OptionKind::Other,
            },
        }
    }
}

/// How an answer reads, so the app can style it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum OptionKind {
    /// Lets the turn go on once; the default.
    Accept,
    /// Turns the request down.
    Reject,
    /// Any other answer.
    Other,
}

/// One question of an [`InputForm::Questions`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct QuestionPrompt {
    /// Names it in [`crate::InputReply::Questions`].
    pub id: String,
    /// What it asks.
    pub prompt: String,
    /// A short label for it.
    pub header: Option<String>,
    /// More about it.
    pub help: Option<String>,
    /// The answers it offers.
    pub choices: Vec<QuestionOption>,
    /// Whether an answer may pick several choices.
    pub multiple: bool,
    /// Whether an answer may give the user's own text.
    pub takes_text: bool,
    /// Whether the answer must answer it.
    pub required: bool,
    /// The values of the choices the agent suggests.
    pub suggested: Vec<String>,
}

impl QuestionPrompt {
    fn of(question: &rho_ui_core::Question) -> Self {
        Self {
            id: question.id.clone(),
            prompt: question.prompt.clone(),
            header: question.header.clone(),
            help: question.help.clone(),
            choices: question
                .choices
                .iter()
                .map(|choice| QuestionOption {
                    value: choice.value.clone(),
                    label: choice.label.clone(),
                    description: choice.description.clone(),
                })
                .collect(),
            multiple: question.multiple,
            takes_text: question.takes_text,
            required: question.required,
            suggested: question
                .suggestion
                .as_ref()
                .map_or_default(|suggestion| suggestion.choices.clone()),
        }
    }
}

/// One choice a [`QuestionPrompt`] offers.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct QuestionOption {
    /// What an answer sends when it picks this choice.
    pub value: String,
    /// What the user reads.
    pub label: String,
    /// More about it.
    pub description: Option<String>,
}
