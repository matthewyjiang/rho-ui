//! What a turn asks a person, as the UI shows it: a title, some detail, and
//! a [`Form`] to answer it with. Built from the daemon's input requests.
//!
//! - An approval offers Allow once, Allow for this session, and Deny, with
//!   a text box for the reason Deny gives the tool. A subagent's lasts only
//!   for its run, so it offers Allow for this run instead. One of the machine's
//!   bot ([`Work`]) is allowed once or refused, with no reason.
//! - A plan approval offers each mode the plan may be carried out in, and
//!   Keep planning, with a text box for feedback either gives the model.
//! - A question is a questionnaire of [`Question`]s, answered together, or
//!   declined. It may come with a [`Timeout`]: the daemon answers it itself
//!   at the deadline unless a client holds it first
//!   ([`crate::Daemon::hold`]). A timed question queued behind an older
//!   request has no deadline yet: its clock starts once it is the session's
//!   oldest open request.
//! - A secret is a value, such as an API key, typed masked and given with
//!   [`SecretTarget::answer`], or declined. It goes to the session's
//!   commands as an environment variable until the turn that asked ends,
//!   or, from a daemon before rho 3.16, to an MCP server, which the daemon
//!   stores it for. The agent never sees it. It never times out.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use web_time::{SystemTime, UNIX_EPOCH};

use rho_protocol::{
    ApprovalAsk, Ask, BotAction, BotApproval, DefaultStyle, InputAnswer, InputAsker, InputTimeout,
    Operation, PermissionMode, QuestionAsk, SecretAsk, SecretDestination, SecretValue, Selection,
    SessionSecretAsk,
};

use crate::{
    daemon::SessionId,
    options::mode_label,
    session_control::SessionControl,
    visible::{visible, visible_line, visible_path},
};

/// Names one open request within its session: the daemon's own request id
/// (rho-protocol's `InputRequestId`), the same for every client.
///
/// It is unique only while the daemon has the session loaded: the daemon
/// numbers a session's requests from 0 each time it loads the session, as
/// after unloading it while idle (`--unload-idle-after`). An answer to a
/// request that is no longer open comes back as [`crate::Answered::NotOpen`],
/// unless a newer request of the session took its number after a reload:
/// the answer goes to that one, which takes it if it fits and refuses it
/// as an error if not. rho is making the ids unique across loads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InputId(pub(crate) u64);

impl InputId {
    /// Rebuilds an id from [`InputId::as_u64`]'s number, as one kept in a
    /// notification. It names the same request only while the daemon keeps
    /// the session loaded; see [`InputId`].
    pub fn from_daemon(id: u64) -> Self {
        Self(id)
    }

    /// The daemon's number for the request, as it sends it on the wire.
    pub fn as_u64(self) -> u64 {
        self.0
    }
}

/// The daemon's number for the request.
impl std::fmt::Display for InputId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// How an answer reads, so a host can style it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceKind {
    /// Lets the turn go on once; the default answer.
    Accept,
    /// Turns the request down.
    Reject,
    /// Any other answer.
    Other,
}

/// An answer to send with [`crate::Daemon::answer`]: a choice's, with
/// [`InputChoice::answer`], a questionnaire's, with [`Answer::questions`],
/// or a secret's, with [`SecretTarget::answer`]. Its `Debug` shows a secret as
/// `[redacted]` ([`SecretValue`]'s), so logging one leaks nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer(pub(crate) InputAnswer);

impl Answer {
    /// Answers a questionnaire: the values each question's answer sends,
    /// by question ID. A question left out goes unanswered.
    pub fn questions(answers: BTreeMap<String, Vec<String>>) -> Self {
        Self(InputAnswer::Answers { answers })
    }

    /// Answers a [`Form::Secret`] with `value`, trimmed, as a pasted key
    /// often ends in a space; `None` when that leaves nothing, which the
    /// daemon refuses. It checks only that, not a session secret's
    /// minimum, which the daemon then refuses: [`SecretTarget::answer`]
    /// checks both. rho-mobile answers with it: delete it once it calls
    /// that instead.
    pub fn secret(value: &str) -> Option<Self> {
        SecretTarget::McpServer.answer(value).ok()
    }
}

/// What gets a [`Form::Secret`]'s value, which decides what it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretTarget {
    /// An MCP server reads it, and the daemon stores it for the server.
    /// Only a daemon before rho 3.16 asks for one.
    McpServer,
    /// The session's commands get it as an environment variable until
    /// the turn that asked ends.
    Session,
}

impl SecretTarget {
    /// The fewest characters a value takes, once trimmed. rho masks a
    /// session secret wherever tool output shows it, so it refuses one
    /// shorter than its `MIN_SECRET_CHARS`, 8, which would mask ordinary
    /// words. rho-protocol doesn't carry the number yet, so a change to it
    /// in rho needs one here.
    fn min_chars(self) -> usize {
        match self {
            Self::McpServer => 1,
            Self::Session => 8,
        }
    }

    /// Answers with `typed`, trimmed, as a pasted key often ends in a
    /// space.
    ///
    /// # Errors
    ///
    /// Why the daemon would refuse it: it is blank, or shorter than its
    /// target takes ([`SecretRefusal::Short`]).
    pub fn answer(self, typed: &str) -> Result<Answer, SecretRefusal> {
        let value = typed.trim();
        match value.chars().count() {
            0 => Err(SecretRefusal::Blank),
            chars if chars < self.min_chars() => Err(SecretRefusal::Short {
                min: self.min_chars(),
            }),
            _ => Ok(Answer(InputAnswer::Secret {
                value: SecretValue::new(value),
            })),
        }
    }
}

/// Why a typed secret isn't sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretRefusal {
    /// Nothing but spaces.
    Blank,
    /// Fewer characters than its target takes.
    Short {
        /// The fewest it takes.
        min: usize,
    },
}

impl SecretRefusal {
    /// What to tell the user about the value for secret `name`.
    pub fn message(self, name: &str) -> String {
        match self {
            Self::Blank => format!("{name} must not be empty"),
            Self::Short { min } => format!("{name} must be at least {min} characters"),
        }
    }
}

/// What a choice answers, and whether it carries the user's text.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Reply {
    Fixed(InputAnswer),
    Deny,
    ApprovePlan(PermissionMode),
    KeepPlanning,
}

/// One answer on offer for an [`InputRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputChoice {
    id: String,
    label: String,
    kind: ChoiceKind,
    reply: Reply,
}

impl InputChoice {
    fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        kind: ChoiceKind,
        reply: Reply,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind,
            reply,
        }
    }

    /// Stable within its request, such as `allow-once`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Button text, such as "Allow once".
    pub fn label(&self) -> &str {
        &self.label
    }

    /// How the answer reads.
    pub fn kind(&self) -> ChoiceKind {
        self.kind
    }

    /// This choice as an answer. A denial carries `text` as its reason,
    /// and a plan approval as its feedback, unless `text` is blank; any
    /// other choice ignores it.
    pub fn answer(&self, text: &str) -> Answer {
        let given = Some(text.trim()).filter(|text| !text.is_empty());
        let given = given.map(str::to_owned);
        Answer(match &self.reply {
            Reply::Fixed(answer) => answer.clone(),
            Reply::Deny => InputAnswer::Deny { reason: given },
            Reply::ApprovePlan(mode) => InputAnswer::ApprovePlan {
                mode: *mode,
                feedback: given,
            },
            Reply::KeepPlanning => InputAnswer::KeepPlanning { feedback: given },
        })
    }
}

/// How a request is answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Form {
    /// One of `choices`, the default first where there is one.
    Choices {
        /// The answers on offer.
        choices: Vec<InputChoice>,
        /// The text some of the choices carry.
        text: Option<TextBox>,
    },
    /// A questionnaire.
    Questions(Questions),
    /// A secret, typed in a masked box and given with
    /// [`SecretTarget::answer`], or declined. The request's title names
    /// what gets it, and its description what can see it. Only a person
    /// answers it, and it never times out.
    Secret {
        /// The environment variable or header it is given as.
        name: String,
        /// Why the agent asks, as Markdown, if it said.
        reason: Option<String>,
        /// Turns it down.
        decline: InputChoice,
        /// What gets it.
        target: SecretTarget,
    },
    /// Nothing this app can answer: answer it in rho's terminal UI.
    Unsupported,
}

impl Form {
    /// Whether it answers a plan approval: the session, in plan mode, asks
    /// to carry out its plan, which is the request's
    /// [`InputRequest::description`], in Markdown. Its choices approve the
    /// plan in a mode or keep planning.
    #[must_use]
    pub fn is_plan(&self) -> bool {
        matches!(self, Self::Choices { choices, .. } if choices.iter().any(|choice| {
            matches!(choice.reply, Reply::ApprovePlan(_) | Reply::KeepPlanning)
        }))
    }
}

/// A box for the text some choices carry ([`InputChoice::answer`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextBox {
    /// What it asks for, such as "Feedback (optional)".
    pub hint: &'static str,
    /// The choice Enter in the box answers with, if any: a denial, as a
    /// reason typed there asks not to run. A plan's feedback may go with
    /// either answer, so the user picks one.
    pub enter: Option<InputChoice>,
}

/// Questions answered together, or declined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Questions {
    /// Why the agent asks, in Markdown: the context the user needs to
    /// answer well, from a sentence to a whole design. `None` when the agent
    /// gave none, never blank.
    pub reason: Option<String>,
    /// No two share an ID, and no question offers two choices of one
    /// value.
    pub questions: Vec<Question>,
    /// Turns them all down.
    pub decline: InputChoice,
    /// When the daemon answers them itself, if it will; `None` once a
    /// client holds the request.
    pub timeout: Option<Timeout>,
}

/// One question of a questionnaire, as the agent asked it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// Names the question in [`Answer::questions`].
    pub id: String,
    /// What it asks.
    pub prompt: String,
    /// A short label for the question, such as a tab title.
    pub header: Option<String>,
    /// More about the question.
    pub help: Option<String>,
    /// The answers it offers.
    pub choices: Vec<QuestionChoice>,
    /// Whether an answer may pick several choices, rather than one.
    pub multiple: bool,
    /// Whether an answer may give the user's own text: when the question
    /// allows it, or offers no choices.
    pub takes_text: bool,
    /// Whether the questionnaire's answer must answer it.
    pub required: bool,
    /// The answer the agent suggests, if any.
    pub suggestion: Option<Suggestion>,
}

impl Question {
    /// The agent's suggestion, if it is picked already.
    pub fn picked(&self) -> Option<&Suggestion> {
        self.suggested(SuggestionStyle::Selected)
    }

    /// The agent's suggestion, if it is only marked.
    pub fn marked(&self) -> Option<&Suggestion> {
        self.suggested(SuggestionStyle::Marked)
    }

    fn suggested(&self, style: SuggestionStyle) -> Option<&Suggestion> {
        self.suggestion
            .as_ref()
            .filter(|suggestion| suggestion.style == style)
    }

    /// The label of the choice of value `value`, if one has it.
    fn label_of(&self, value: &str) -> Option<&str> {
        let choice = self.choices.iter().find(|choice| choice.value == value)?;
        Some(&choice.label)
    }
}

/// One choice a [`Question`] offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionChoice {
    /// What an answer sends when it picks this choice.
    pub value: String,
    /// What the user reads.
    pub label: String,
    /// More about the choice.
    pub description: Option<String>,
}

/// The answer the agent suggests for a [`Question`]: as many choices as the
/// question takes, and text of its own where the question takes text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// The values of the choices it picks; at most one for a question
    /// that takes one.
    pub choices: Vec<String>,
    /// Its own text, for a question that takes text; never beside a
    /// choice for a question that takes one.
    pub own: Option<String>,
    /// How to offer it.
    pub style: SuggestionStyle,
}

impl Suggestion {
    /// Whether it names the choice of value `value`.
    pub fn names(&self, value: &str) -> bool {
        self.choices.iter().any(|choice| choice == value)
    }
}

/// How a host offers a [`Suggestion`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuggestionStyle {
    /// Picked already; the user may change it.
    Selected,
    /// Only marked, so the user still picks it.
    Marked,
}

/// When the daemon answers a request itself, and with what, unless a
/// client holds it first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timeout {
    /// `None` while the clock waits for the session's older requests to
    /// close; a daemon from before queued clocks always gives one.
    deadline: Option<SystemTime>,
    fallback: String,
    assumption: Option<String>,
}

impl Timeout {
    /// How long until the daemon answers, as of `now`; zero once due.
    /// `None` while the clock waits for an older request: the daemon gives
    /// the whole timeout once this request is the session's oldest.
    pub fn remaining(&self, now: SystemTime) -> Option<Duration> {
        let deadline = self.deadline?;
        Some(deadline.duration_since(now).unwrap_or_default())
    }

    /// Whether the clock waits for an older request of the session to
    /// close, so nothing counts down yet.
    pub fn is_queued(&self) -> bool {
        self.deadline.is_none()
    }

    /// The answer the daemon gives, which the agent then continues with,
    /// as a person reads it: the labels of the choices it picks, for a
    /// questionnaire.
    pub fn fallback(&self) -> &str {
        &self.fallback
    }

    /// What the agent assumes in offering that answer, in one short line;
    /// `None` when it gave no assumption.
    pub fn assumption(&self) -> Option<&str> {
        self.assumption.as_deref()
    }
}

/// What an approval lets through, whole and apart from the question about
/// it: an agent writes it as long as it likes, such as a script of many
/// lines, so a card shows it under the question, where it can scroll.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subject {
    /// The question, such as "Run this command?".
    pub question: &'static str,
    /// The command line, the call as its agent describes it, or the URL, with
    /// each character that would hide or reorder others written as its code:
    /// to show, not to run.
    pub text: String,
    /// The folder a command runs in, on the session's machine.
    pub folder: Option<PathBuf>,
}

/// Work the machine's bot asks its person to let it start, whole and in
/// parts, each plain text that Rho made safe to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Work {
    /// The project, from `~` under the home.
    pub folder: String,
    /// The linked machine it is on, by name; none for the bot's own.
    pub machine: Option<String>,
    /// All the session is told, with its line breaks.
    pub task: String,
    /// The permission mode it runs in.
    pub mode: &'static str,
    /// Who asked for it on Discord.
    pub asker: Option<WorkAsker>,
}

/// The Discord account that asked for [`Work`], and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkAsker {
    /// Discord's id of it, which no other has.
    pub id: String,
    /// What it is called now, which another account may share.
    pub name: String,
    /// The channel's name, without its `#`.
    pub channel: String,
}

/// An open request. Answer it with [`crate::Daemon::answer`]; any client may,
/// and the first answer wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputRequest {
    id: InputId,
    title: String,
    subject: Option<Subject>,
    work: Option<Work>,
    from_bot: bool,
    control: Option<SessionControl>,
    description: Option<String>,
    form: Form,
    asker: InputAsker,
    holder: Holder,
}

/// Who may answer a request now. Anyone still may, here too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holder {
    /// The person: it asks for their attention.
    Person,
    /// A session, which answers it or passes it on: the one named, first
    /// the session that started the asking one, then, as each holder that
    /// reports to its own starter leaves it unanswered, that starter. A
    /// daemon before rho 3.12 names none, and gives a question only to the
    /// session that started the asking one.
    Session(Option<SessionId>),
}

/// Where to answer what this app can't.
const ELSEWHERE: &str = "Answer it in Rho's terminal UI.";

impl InputRequest {
    /// Names the request in [`crate::Daemon::answer`].
    pub fn id(&self) -> InputId {
        self.id
    }

    /// The question, such as "Run `cargo test`?". An approval's holds all
    /// of its [`Self::subject`], however long.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// What an approval lets through, for a card that shows it in place of
    /// the title; `None` where the title is short enough to say it all.
    pub fn subject(&self) -> Option<&Subject> {
        self.subject.as_ref()
    }

    /// The work an approval starts, for a card that shows it in place of
    /// the [`Self::description`], which says all of it too.
    pub fn work(&self) -> Option<&Work> {
        self.work.as_ref()
    }

    /// What an approval does to another session, for a card that shows it in
    /// place of the title.
    pub fn control(&self) -> Option<&SessionControl> {
        self.control.as_ref()
    }

    /// More detail, when there is any: why rho asks, or the plan.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// How to answer it.
    pub fn form(&self) -> &Form {
        &self.form
    }

    /// When the daemon answers the request itself, if it will; `None` once
    /// a client holds it.
    pub fn timeout(&self) -> Option<&Timeout> {
        match &self.form {
            Form::Questions(questions) => questions.timeout.as_ref(),
            _ => None,
        }
    }

    /// Whether a subagent asks, rather than the session's own turn.
    pub fn from_subagent(&self) -> bool {
        self.asker == InputAsker::Subagent
    }

    /// Whether the machine's bot asks, beside whatever turn runs: nothing
    /// waits on it, and it may stay open for days.
    pub fn from_bot(&self) -> bool {
        self.from_bot
    }

    /// Whether it waits on a person, so the app asks for their attention:
    /// every request but a question a session holds ([`Self::holder`]).
    pub fn for_person(&self) -> bool {
        self.holder == Holder::Person
    }

    /// Who may answer it now.
    pub fn holder(&self) -> &Holder {
        &self.holder
    }

    /// Moves the question to `held_by`, a session, or with `None` to the
    /// person, as the daemon's `InputHolderChanged` says.
    pub(crate) fn move_to(&mut self, held_by: Option<SessionId>) {
        self.holder = held_by.map_or(Holder::Person, |id| Holder::Session(Some(id)));
    }

    /// Drops the timeout, as the daemon does once a client holds it.
    pub(crate) fn hold(&mut self) {
        if let Form::Questions(questions) = &mut self.form {
            questions.timeout = None;
        }
    }

    /// Starts a queued timeout's clock, to answer at `deadline_ms`, Unix
    /// time in milliseconds. A held request has no timeout to start.
    pub(crate) fn start_clock(&mut self, deadline_ms: u64) {
        if let Form::Questions(Questions {
            timeout: Some(timeout),
            ..
        }) = &mut self.form
        {
            timeout.deadline = Some(unix_ms(deadline_ms));
        }
    }

    pub(crate) fn from_wire(request: rho_protocol::InputRequest) -> Self {
        let holder = match (request.held_by, request.told_starter) {
            (Some(id), _) => Holder::Session(Some(id.into())),
            (None, true) => Holder::Session(None),
            (None, false) => Holder::Person,
        };
        let mut subject = None;
        let mut work = None;
        let mut from_bot = false;
        let mut control = None;
        let (title, description, form) = match request.ask {
            Ask::Approval(ApprovalAsk {
                operation: Operation::Bot(asked),
                reason,
                ..
            }) => {
                from_bot = true;
                work = bot_work(asked);
                let (title, form) = bot_form(work.as_ref());
                (title.to_owned(), Some(reason), form)
            }
            Ask::Approval(ask) => {
                control = SessionControl::of(&ask.operation);
                let (title, reason) = if let Some(control) = &control {
                    (control.title(None), visible_line(&ask.reason))
                } else {
                    let (title, asked) = approval(ask.operation);
                    subject = asked;
                    (title, visible(&ask.reason))
                };
                (
                    title,
                    Some(reason).filter(|reason| !reason.is_empty()),
                    approval_form(request.asker),
                )
            }
            Ask::PlanApproval(ask) => {
                let approve = ask.modes.iter().filter_map(|mode| {
                    let (value, name) = mode_label(*mode)?;
                    Some(InputChoice::new(
                        format!("approve-{value}"),
                        format!("Approve in {name}"),
                        ChoiceKind::Other,
                        Reply::ApprovePlan(*mode),
                    ))
                });
                let keep = InputChoice::new(
                    "keep-planning",
                    "Keep planning",
                    ChoiceKind::Reject,
                    Reply::KeepPlanning,
                );
                let text = TextBox {
                    hint: "Feedback (optional)",
                    enter: None,
                };
                (
                    "Carry out this plan?".to_owned(),
                    Some(ask.plan),
                    Form::Choices {
                        choices: approve.chain([keep]).collect(),
                        text: Some(text),
                    },
                )
            }
            Ask::Question(ask) => questions(ask, request.timeout),
            Ask::Secret(ask) => mcp_secret(ask),
            Ask::SessionSecret(ask) => session_secret(ask),
            // A kind a newer daemon added: nothing here can answer it.
            _ => (
                "Rho is waiting for an answer this app can't show".to_owned(),
                Some(ELSEWHERE.to_owned()),
                Form::Unsupported,
            ),
        };
        Self {
            id: InputId(request.id.0),
            title,
            subject,
            work,
            from_bot,
            control,
            description,
            form,
            asker: request.asker,
            holder,
        }
    }
}

/// The answers to an ordinary approval `asker` waits on, with an optional
/// reason to deny.
fn approval_form(asker: InputAsker) -> Form {
    let lasting = match asker {
        InputAsker::Subagent => "Allow for this run",
        _ => "Allow for this session",
    };
    let deny = InputChoice::new("deny", "Deny", ChoiceKind::Reject, Reply::Deny);
    let choices = vec![
        InputChoice::new(
            "allow-once",
            "Allow once",
            ChoiceKind::Accept,
            Reply::Fixed(InputAnswer::AllowOnce),
        ),
        InputChoice::new(
            "allow-session",
            lasting,
            ChoiceKind::Other,
            Reply::Fixed(InputAnswer::AllowForSession),
        ),
        deny.clone(),
    ];
    let text = TextBox {
        hint: "Reason to deny (optional)",
        enter: Some(deny),
    };
    Form::Choices {
        choices,
        text: Some(text),
    }
}

/// The work `asked` is for, if it is for work this app can show whole.
fn bot_work(asked: BotApproval) -> Option<Work> {
    let BotAction::StartWork(work) = asked.action else {
        return None;
    };
    let (_, mode) = mode_label(work.mode)?;
    Some(Work {
        folder: work.folder,
        machine: work.machine.map(|machine| machine.name),
        task: work.task,
        mode,
        asker: asked.asker.map(|asker| WorkAsker {
            id: asker.id,
            name: asker.name,
            channel: asker.channel.name,
        }),
    })
}

/// The title and form of what the bot asks for, `work` or another action a
/// newer daemon knows, of which the reason says all. It takes no reason, and
/// nothing is allowed but this once.
fn bot_form(work: Option<&Work>) -> (&'static str, Form) {
    let (title, yes, no) = match work {
        Some(_) => ("Start this work?", "Start", "Refuse"),
        None => ("Allow this?", "Allow once", "Deny"),
    };
    let allow = Reply::Fixed(InputAnswer::AllowOnce);
    let form = Form::Choices {
        choices: vec![
            InputChoice::new("allow-once", yes, ChoiceKind::Accept, allow),
            InputChoice::new("deny", no, ChoiceKind::Reject, Reply::Deny),
        ],
        text: None,
    };
    (title, form)
}

/// The title, description and form of a secret an MCP server reads: the
/// description says what receives it.
fn mcp_secret(ask: SecretAsk) -> (String, Option<String>, Form) {
    let SecretAsk {
        server,
        name,
        reason,
        destination,
    } = ask;
    (
        format!("Secret {name} for {server}"),
        Some(secret_destination(&name, &destination)),
        Form::Secret {
            name,
            reason: reason.filter(|reason| !reason.trim().is_empty()),
            decline: decline(),
            target: SecretTarget::McpServer,
        },
    )
}

/// The title, description and form of a secret for the session's
/// commands: the description says what can use it, as rho's terminal UI
/// does.
fn session_secret(ask: SessionSecretAsk) -> (String, Option<String>, Form) {
    let SessionSecretAsk { name, reason, .. } = ask;
    (
        format!("Secret {name} for this session"),
        Some(format!(
            "Commands this session runs get it as ${name} until this turn ends; \
             the agent sees only the name"
        )),
        Form::Secret {
            name,
            reason: reason.filter(|reason| !reason.trim().is_empty()),
            decline: decline(),
            target: SecretTarget::Session,
        },
    )
}

/// A question request's title, detail and form. Answers name questions by
/// ID and choices by value, so a questionnaire that repeats one can't be
/// answered here.
fn questions(ask: QuestionAsk, timeout: Option<InputTimeout>) -> (String, Option<String>, Form) {
    let QuestionAsk {
        title,
        reason,
        questions,
    } = ask;
    let questions: Vec<Question> = questions.into_iter().map(question).collect();
    let ids: Vec<&str> = questions
        .iter()
        .map(|question| question.id.as_str())
        .collect();
    let answerable = unique(ids)
        && questions.iter().all(|question| {
            unique(
                question
                    .choices
                    .iter()
                    .map(|choice| choice.value.as_str())
                    .collect(),
            )
        });
    if !answerable {
        let why = format!("Two of its questions, or two choices of one, are the same. {ELSEWHERE}");
        return (title, Some(why), Form::Unsupported);
    }
    let decline = decline();
    let timeout = timeout.map(|timeout| {
        Timeout {
            deadline: timeout.running_deadline_ms().map(unix_ms),
            fallback: fallback(&timeout.answer, &questions),
            // As with the question's `reason` below: no empty line if rho
            // sent one blank.
            assumption: timeout
                .assumption
                .filter(|assumption| !assumption.trim().is_empty()),
        }
    });
    let form = Form::Questions(Questions {
        // rho sends none blank; this keeps an empty box off the card if one did.
        reason: reason.filter(|reason| !reason.trim().is_empty()),
        questions,
        decline,
        timeout,
    });
    (title, None, form)
}

fn unix_ms(ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms)
}

fn unique(mut values: Vec<&str>) -> bool {
    let all = values.len();
    values.sort_unstable();
    values.dedup();
    values.len() == all
}

/// The title of an approval of `operation`, and its subject, where an
/// agent writes that at any length.
fn approval(operation: Operation) -> (String, Option<Subject>) {
    let (title, question, text, folder) = match operation {
        Operation::RunProcess {
            program,
            args,
            shell_command,
            cwd,
        } => {
            let command = shell_command.unwrap_or_else(|| {
                std::iter::once(program.display().to_string())
                    .chain(args)
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            let command = visible(&command);
            let title = format!("Run `{command}`?");
            (
                title,
                "Run this command?",
                command,
                Some(visible_path(&cwd)),
            )
        }
        // What an agent on another runtime describes one of its own calls
        // as, such as a command line.
        Operation::AgentTool { title } => {
            let title = visible(&title);
            (format!("Allow `{title}`?"), "Allow this?", title, None)
        }
        Operation::Network { url: Some(url) } => {
            let url = visible(&url);
            (
                format!("Connect to {url}?"),
                "Connect to this address?",
                url,
                None,
            )
        }
        other => return (short_title(&other), None),
    };
    let subject = Subject {
        question,
        text,
        folder,
    };
    (title, Some(subject))
}

/// The title of an approval with no [`Subject`].
fn short_title(operation: &Operation) -> String {
    match operation {
        Operation::ReadPath { path, .. } => format!("Read {}?", visible_path(path).display()),
        Operation::WritePath { path, .. } => format!("Write {}?", visible_path(path).display()),
        Operation::DiscoverInstructions { path, .. } => {
            format!("Read instructions in {}?", visible_path(path).display())
        }
        Operation::Network { url: None } => "Use the network?".to_owned(),
        Operation::LoadSkill { name, .. } => format!("Load the skill {}?", visible_line(name)),
        _ => "Allow this?".to_owned(),
    }
}

fn question(question: rho_protocol::Question) -> Question {
    // A selection a newer daemon sends: one choice answers any, as rho's
    // terminal UI reads it.
    let multiple = question.selection == Selection::Many;
    let takes_text = question.allow_other || question.choices.is_empty();
    let choices: Vec<QuestionChoice> = question
        .choices
        .into_iter()
        .map(|choice| QuestionChoice {
            value: choice.value,
            label: choice.label,
            description: choice.description,
        })
        .collect();
    let suggestion = question.default.map(|default| {
        let (mut picked, own): (Vec<String>, Vec<String>) = default
            .values
            .into_iter()
            .partition(|value| choices.iter().any(|choice| choice.value == *value));
        if !multiple {
            picked.truncate(1);
        }
        let own = own
            .into_iter()
            .next()
            .filter(|_| takes_text && (multiple || picked.is_empty()));
        Suggestion {
            choices: picked,
            own,
            style: match default.style {
                DefaultStyle::Selected => SuggestionStyle::Selected,
                // A style a newer daemon sends: the person still picks.
                _ => SuggestionStyle::Marked,
            },
        }
    });
    Question {
        id: question.id,
        prompt: question.prompt,
        header: question.header,
        help: question.help,
        choices,
        multiple,
        takes_text,
        required: question.required,
        suggestion,
    }
}

/// `answer` as a person reads it: each value as its choice's label, or as
/// the text it is, and "none" for no value. With several questions
/// answered, each answer is named by its question's header, else its ID.
fn fallback(answer: &InputAnswer, questions: &[Question]) -> String {
    let answers = match answer {
        InputAnswer::Answers { answers } => answers,
        InputAnswer::Decline => return "Decline".to_owned(),
        InputAnswer::Dismiss => return "Dismiss".to_owned(),
        _ => return "an answer of its own".to_owned(),
    };
    let named = |question: &Question, values: &[String]| {
        if values.is_empty() {
            return "none".to_owned();
        }
        let labels = values
            .iter()
            .map(|value| question.label_of(value).unwrap_or(value));
        labels.collect::<Vec<_>>().join(", ")
    };
    let answered: Vec<(&Question, &Vec<String>)> = questions
        .iter()
        .filter_map(|question| Some((question, answers.get(&question.id)?)))
        .collect();
    match answered.as_slice() {
        [(question, values)] => named(question, values),
        _ => answered
            .iter()
            .map(|(question, values)| {
                let name = question.header.as_deref().unwrap_or(&question.id);
                format!("{name}: {}", named(question, values))
            })
            .collect::<Vec<_>>()
            .join("; "),
    }
}

/// Turning down questions or a secret ask.
fn decline() -> InputChoice {
    InputChoice::new(
        "decline",
        "Decline",
        ChoiceKind::Reject,
        Reply::Fixed(InputAnswer::Decline),
    )
}

/// What receives secret `name`, which a secret ask shows as its
/// description: the agent may have written the server's config. Plain
/// text, as the card shows a description.
fn secret_destination(name: &str, destination: &SecretDestination) -> String {
    match destination {
        SecretDestination::Process { command, args } => {
            let line = std::iter::once(command.as_str())
                .chain(args.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            format!("{name} goes to the process {line}")
        }
        SecretDestination::Http { url } => format!("{name} goes as a header to {url}"),
        // A destination a newer daemon names.
        _ => format!("{name} goes where the server's config sends it"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn request(request: &serde_json::Value) -> InputRequest {
        let wire = serde_json::from_value(request.clone()).expect("a valid request");
        InputRequest::from_wire(wire)
    }

    fn ask(ask: &serde_json::Value) -> InputRequest {
        request(&json!({"id": 1, "ask": ask}))
    }

    /// The choices and text box of a request answered by choosing.
    fn choices(request: &InputRequest) -> (&[InputChoice], Option<&TextBox>) {
        match request.form() {
            Form::Choices { choices, text } => (choices, text.as_ref()),
            other => panic!("not answered by choosing: {other:?}"),
        }
    }

    fn questions(request: &InputRequest) -> &Questions {
        match request.form() {
            Form::Questions(questions) => questions,
            other => panic!("not a questionnaire: {other:?}"),
        }
    }

    fn offered(request: &InputRequest) -> Vec<(&str, &str)> {
        let (choices, _) = choices(request);
        choices
            .iter()
            .map(|choice| (choice.id(), choice.label()))
            .collect()
    }

    fn choice<'a>(request: &'a InputRequest, id: &str) -> &'a InputChoice {
        let (choices, _) = choices(request);
        let found = choices.iter().find(|choice| choice.id() == id);
        found.unwrap_or_else(|| panic!("{id} is offered"))
    }

    #[test]
    fn a_denial_carries_its_reason_and_an_allow_carries_none() {
        let request = ask(&json!({"kind": "approval",
            "source": {"kind": "built_in_tool", "name": "bash"},
            "operation": {"kind": "run_process", "program": "ls", "args": [], "cwd": "/w"},
            "reason": "asks"}));
        assert!(!request.form().is_plan());
        let (_, text) = choices(&request);
        let text = text.expect("a reason may go with Deny");
        let enter = text.enter.as_ref().expect("Enter in the box denies");
        assert_eq!(enter.id(), "deny", "Enter in the box denies");
        assert_eq!(
            enter.answer("  not that dir \n").0,
            InputAnswer::Deny {
                reason: Some("not that dir".to_owned())
            }
        );
        assert_eq!(enter.answer("  ").0, InputAnswer::Deny { reason: None });
        let allow = choice(&request, "allow-once");
        assert_eq!(allow.answer("ignored").0, InputAnswer::AllowOnce);
    }

    /// Rho keeps what a person allows a subagent only while its run lasts.
    #[test]
    fn a_lasting_allow_says_how_long_it_lasts() {
        for (asker, label) in [
            ("turn", "Allow for this session"),
            ("subagent", "Allow for this run"),
        ] {
            let request = request(&json!({"id": 1, "asker": asker, "ask": {
                "kind": "approval",
                "source": {"kind": "built_in_tool", "name": "bash"},
                "operation": {"kind": "run_process", "program": "ls", "args": [], "cwd": "/w"},
                "reason": "asks"}}));
            let lasting = choice(&request, "allow-session");
            assert_eq!(lasting.label(), label);
            assert_eq!(lasting.answer("").0, InputAnswer::AllowForSession);
        }
    }

    /// What an agent writes at any length is apart from the question, for a
    /// card, and whole in the title, for a list.
    #[test]
    fn an_approval_sets_its_subject_apart_from_its_question() {
        let long = |question, text: &str, folder: Option<&str>| {
            Some(Subject {
                question,
                text: text.to_owned(),
                folder: folder.map(PathBuf::from),
            })
        };
        for (operation, title, subject) in [
            (
                json!({"kind": "run_process", "program": "ls", "args": ["-a", "src"], "cwd": "/w"}),
                "Run `ls -a src`?",
                long("Run this command?", "ls -a src", Some("/w")),
            ),
            (
                json!({"kind": "run_process", "program": "bash", "args": ["-c", "a\nb"],
                    "shell_command": "a\nb", "cwd": "/w"}),
                "Run `a\nb`?",
                long("Run this command?", "a\nb", Some("/w")),
            ),
            (
                json!({"kind": "agent_tool", "title": "make \u{202e}all"}),
                r"Allow `make \u{202e}all`?",
                long("Allow this?", r"make \u{202e}all", None),
            ),
            (
                json!({"kind": "network", "url": "https://rho\u{200b}.dev"}),
                r"Connect to https://rho\u{200b}.dev?",
                long("Connect to this address?", r"https://rho\u{200b}.dev", None),
            ),
            // Line breaks, tabs, letters of any script and emoji are as sent.
            (
                json!({"kind": "agent_tool", "title": "a\r\n\tשלום 👩\u{200d}👧 é \\u{202e}"}),
                "Allow `a\r\n\tשלום 👩\u{200d}👧 é \\u{202e}`?",
                long("Allow this?", "a\r\n\tשלום 👩\u{200d}👧 é \\u{202e}", None),
            ),
            (
                json!({"kind": "run_process", "program": "sh", "args": [],
                    "shell_command": "ls \u{202e}fr\u{200b} \u{1b}[8m\rx", "cwd": "/w\u{2066}\n"}),
                r"Run `ls \u{202e}fr\u{200b} \u{1b}[8m\u{d}x`?",
                long(
                    "Run this command?",
                    r"ls \u{202e}fr\u{200b} \u{1b}[8m\u{d}x",
                    Some(r"/w\u{2066}\n"),
                ),
            ),
            (json!({"kind": "network"}), "Use the network?", None),
            (
                json!({"kind": "read_path", "path": "/w/a\u{202e}b\n", "scope": {"kind": "workspace"}}),
                r"Read /w/a\u{202e}b\n?",
                None,
            ),
            (
                json!({"kind": "write_path", "path": "/w/a\u{202e}b", "scope": {"kind": "workspace"}}),
                r"Write /w/a\u{202e}b?",
                None,
            ),
            (
                json!({"kind": "discover_instructions", "path": "/w/\u{200b}", "scope": {"kind": "workspace"}}),
                r"Read instructions in /w/\u{200b}?",
                None,
            ),
            (
                json!({"kind": "load_skill", "name": "a\u{202e}b\n"}),
                r"Load the skill a\u{202e}b\n?",
                None,
            ),
        ] {
            let request = ask(&json!({"kind": "approval", "operation": operation,
                "source": {"kind": "built_in_tool", "name": "bash"}, "reason": "as\nks\u{202e}"}));
            assert_eq!(request.title(), title);
            assert_eq!(request.subject().cloned(), subject, "{title}");
            assert_eq!(request.description(), Some("as\nks\\u{202e}"));
        }
    }

    /// Work is shown in parts and started or refused, never for the session.
    /// What this app doesn't know is shown by its reason, and can still be
    /// answered.
    #[test]
    fn the_bot_asks_to_start_work_or_for_what_its_reason_says() {
        let bot = |operation: serde_json::Value| {
            ask(&json!({"kind": "approval", "source": {"kind": "rho"},
                "operation": operation, "reason": "all of it"}))
        };
        let work = |mode: &str| {
            json!({"kind": "bot",
                "action": {"kind": "start_work", "folder": "~/shop", "task": "a\nb", "mode": mode},
                "asker": {"id": "1", "name": "john", "channel": {"id": "2", "name": "agents"}}})
        };
        let request = bot(work("auto"));
        assert_eq!(
            request.work(),
            Some(&Work {
                machine: None,
                folder: "~/shop".to_owned(),
                task: "a\nb".to_owned(),
                mode: "Auto",
                asker: Some(WorkAsker {
                    id: "1".to_owned(),
                    name: "john".to_owned(),
                    channel: "agents".to_owned(),
                }),
            })
        );
        assert_eq!(
            offered(&request),
            [("allow-once", "Start"), ("deny", "Refuse")]
        );
        assert!(choices(&request).1.is_none(), "no reason to give");

        let later = json!({"kind": "bot", "action": {"kind": "later"}});
        for unknown in [bot(later), bot(work("later"))] {
            assert_eq!(unknown.work(), None);
            assert!(unknown.from_bot());
            assert_eq!(unknown.description(), Some("all of it"));
            assert_eq!(
                offered(&unknown),
                [("allow-once", "Allow once"), ("deny", "Deny")]
            );
        }
    }

    /// What is done to another session is said in words for every action, and
    /// what the agent sends is whole, with nothing in it hidden.
    #[test]
    fn an_approval_says_what_it_does_to_a_session_and_shows_what_it_sends() {
        let named = Some("Port the importer");
        for (action, name, title, sends, shows) in [
            (
                "new",
                None,
                "Start a new session in /w?",
                Some("a\r\n\tb"),
                Some("a\r\n\tb"),
            ),
            (
                "prompt",
                named,
                "Prompt “Port the importer” in /w?",
                Some("<!-- c --> [d](https://e)"),
                Some("<!-- c --> [d](https://e)"),
            ),
            (
                "steer",
                named,
                "Steer “Port the importer” in /w?",
                Some("\u{202e}b\u{200b}\u{1b}[31m x\u{200d}y"),
                Some(r"\u{202e}b\u{200b}\u{1b}[31m x\u{200d}y"),
            ),
            (
                "answer",
                None,
                "Answer the question of a session in /w?",
                Some("👩\u{200d}👧 می\u{200c}خواهم"),
                Some("👩\u{200d}👧 می\u{200c}خواهم"),
            ),
            (
                "cancel",
                named,
                "Stop the turn of “Port the importer” in /w?",
                None,
                None,
            ),
            (
                "archive",
                None,
                "Act on a session in /w?",
                Some("b"),
                Some("b"),
            ),
            // Sent, though it is empty.
            ("steer", None, "Steer a session in /w?", Some(""), Some("")),
            // One that sends nothing does what rho's line says instead, such
            // as pausing a trigger.
            ("new", None, "Allow this in /w?", None, None),
            (
                "prompt",
                named,
                "Allow this for “Port the importer” in /w?",
                None,
                None,
            ),
            (
                "answer",
                None,
                "Allow this for a session in /w?",
                None,
                None,
            ),
        ] {
            let session = (action != "new").then_some("s");
            let request = ask(
                &json!({"kind": "approval", "reason": "as agent \u{202e}x\ny",
                "source": {"kind": "built_in_tool", "name": "sessions"},
                "operation": {"kind": "control_session", "action": action, "session": session,
                    "workspace": "/w", "text": sends}}),
            );
            let control = request.control().expect("it acts on a session");
            assert_eq!(control.title(name), title);
            let neutral = control.question() == "Allow this?";
            assert_eq!(neutral, title.starts_with("Allow this"), "{title}");
            assert_eq!(control.text.as_deref(), shows, "{title}");
            assert_eq!(request.description(), Some(r"as agent \u{202e}x\ny"));
        }
    }

    #[test]
    fn a_plan_approval_offers_each_mode_and_carries_feedback() {
        let request = ask(&json!({"kind": "plan_approval", "plan": "1. Refactor",
            "modes": ["allow_edits", "auto"]}));
        assert!(request.form().is_plan());
        assert_eq!(request.description(), Some("1. Refactor"));
        assert_eq!(
            offered(&request),
            [
                ("approve-allow_edits", "Approve in Allow edits"),
                ("approve-auto", "Approve in Auto"),
                ("keep-planning", "Keep planning"),
            ]
        );
        let (_, text) = choices(&request);
        assert!(
            text.is_some_and(|text| text.enter.is_none()),
            "feedback goes with the answer the user picks"
        );
        assert_eq!(
            choice(&request, "approve-auto").answer("tests first").0,
            InputAnswer::ApprovePlan {
                mode: PermissionMode::Auto,
                feedback: Some("tests first".to_owned())
            }
        );
        assert_eq!(
            choice(&request, "keep-planning").answer("split step 2").0,
            InputAnswer::KeepPlanning {
                feedback: Some("split step 2".to_owned())
            }
        );
    }

    fn question_json(id: &str, selection: &str) -> serde_json::Value {
        json!({"id": id, "prompt": format!("Pick for {id}"), "selection": selection,
            "allow_other": true, "required": false,
            "choices": [{"value": "v1", "label": "One"}, {"value": "v2", "label": "Two"}]})
    }

    #[test]
    fn a_question_carries_every_question_and_can_be_declined() {
        let mut many = question_json("q2", "many");
        many["header"] = json!("Second");
        let request = ask(&json!({"kind": "question", "title": "Which?",
            "questions": [question_json("q1", "one"), many, question_json("q3", "ranked")]}));
        assert_eq!(request.title(), "Which?");
        let form = questions(&request);
        assert_eq!(form.decline.answer("").0, InputAnswer::Decline);
        let questions = &form.questions;
        assert_eq!(questions.len(), 3);
        assert!(!questions[0].multiple && questions[1].multiple);
        assert!(
            !questions[2].multiple,
            "a selection this app doesn't know takes one choice"
        );
        assert_eq!(questions[1].header.as_deref(), Some("Second"));
    }

    /// A suggestion names choices by value and gives text of its own in
    /// the same list; each question gets what it can take.
    #[test]
    fn a_suggestion_splits_into_choices_and_text_the_question_takes() {
        let suggest = |selection: &str, allow_other: bool, values: serde_json::Value| {
            let mut question = question_json("q", selection);
            question["allow_other"] = json!(allow_other);
            question["default"] = json!({"values": values, "style": "focused"});
            let request = ask(&json!({"kind": "question", "title": "T", "questions": [question]}));
            let suggestion = questions(&request).questions[0].suggestion.clone();
            let suggestion = suggestion.expect("the question has a suggestion");
            assert_eq!(suggestion.style, SuggestionStyle::Marked);
            (suggestion.choices, suggestion.own)
        };
        let all = json!(["v2", "mine", "v1"]);
        assert_eq!(
            suggest("many", true, all.clone()),
            (
                vec!["v2".to_owned(), "v1".to_owned()],
                Some("mine".to_owned())
            )
        );
        assert_eq!(
            suggest("one", true, all.clone()),
            (vec!["v2".to_owned()], None),
            "one choice, and no text beside it"
        );
        assert_eq!(
            suggest("one", true, json!(["mine"])),
            (Vec::new(), Some("mine".to_owned()))
        );
        assert_eq!(
            suggest("many", false, all),
            (vec!["v2".to_owned(), "v1".to_owned()], None),
            "no text for a question that takes none"
        );
    }

    /// A secret goes out trimmed, never blank, and never prints, so logging
    /// an answer leaks nothing. A session secret also takes rho's minimum,
    /// counted after the trim.
    #[test]
    fn a_secret_answer_is_trimmed_takes_its_minimum_and_never_prints() {
        use SecretTarget::{McpServer, Session};
        let short = Err(SecretRefusal::Short { min: 8 });
        for (target, typed, sent) in [
            (McpServer, "sk-123", Ok("sk-123")),
            (McpServer, "  sk-123\t", Ok("sk-123")),
            (McpServer, "   ", Err(SecretRefusal::Blank)),
            (Session, "", Err(SecretRefusal::Blank)),
            (Session, " sk-1234 ", short),
            (Session, "sk-12345", Ok("sk-12345")),
        ] {
            let answer = target.answer(typed);
            let expected = sent.map(|value| {
                Answer(InputAnswer::Secret {
                    value: SecretValue::new(value),
                })
            });
            assert_eq!(answer, expected, "{target:?} {typed:?}");
            if let (Ok(answer), Ok(value)) = (answer, sent) {
                assert!(!format!("{answer:?}").contains(value), "{answer:?}");
            }
        }
    }

    #[test]
    fn questions_that_repeat_an_id_or_a_value_are_answered_elsewhere() {
        let mut twice = question_json("q2", "one");
        twice["choices"] = json!([{"value": "v", "label": "A"}, {"value": "v", "label": "B"}]);
        for questions in [
            json!([question_json("q1", "one"), question_json("q1", "many")]),
            json!([twice]),
        ] {
            let request = ask(&json!({"kind": "question", "title": "T", "questions": questions}));
            assert_eq!(request.form(), &Form::Unsupported);
        }
    }

    #[test]
    fn a_timeout_reads_its_fallback_and_the_agents_assumption() {
        let mut second = question_json("q2", "many");
        second["header"] = json!("Second");
        let two = request(&json!({"id": 4,
            "ask": {"kind": "question", "title": "Which?",
                "questions": [question_json("q1", "one"), second]},
            "timeout": {"deadline_ms": 10_000, "reason": "q1: One; Second: Two, mine",
                "answer": {"kind": "answers", "answers": {"q1": ["v1"], "q2": ["v2", "mine"]}}}}));
        let timeout = two.timeout().expect("the request times out");
        assert_eq!(timeout.fallback(), "q1: One; Second: Two, mine");
        let now = UNIX_EPOCH + Duration::from_millis(4_000);
        assert_eq!(timeout.remaining(now), Some(Duration::from_secs(6)));
        let late = UNIX_EPOCH + Duration::from_secs(60);
        assert_eq!(timeout.remaining(late), Some(Duration::ZERO));

        // rho fills `reason` either way; only `assumption` says the agent
        // gave one.
        let safe = "Defaults are safe here";
        for (reason, assumption, shown) in [
            (safe, Some(safe), Some(safe)),
            (safe, None, None),
            ("Two", None, None),
            ("Two", Some("  "), None),
        ] {
            let one = request(&json!({"id": 5,
                "ask": {"kind": "question", "title": "Which?", "questions": [question_json("q1", "one")]},
                "timeout": {"deadline_ms": 1, "reason": reason, "assumption": assumption,
                    "answer": {"kind": "answers", "answers": {"q1": ["v2"]}}}}));
            let timeout = one.timeout().expect("the request times out");
            assert_eq!(timeout.fallback(), "Two");
            assert_eq!(timeout.assumption(), shown, "{reason:?}, {assumption:?}");
        }
    }
}
