//! The notification cards the prompt "cards" sends between its two
//! replies, as rho's daemon builds them: the card a terminal draws, and
//! beside it what the card is about, typed. "older cards" sends the same
//! cards as a rho from before typed notifications does: no time, nothing
//! beside them.

use rho_protocol::{
    display::{
        NotificationAnswer, NotificationCard, NotificationDelivery, NotificationId,
        NotificationInfo, NotificationItem, NotificationOutcome, NotificationPreview,
        NotificationSubject, NotificationTone, NotificationUrgency, NotificationVisibility,
    },
    methods::{DaemonId, SessionId},
    CardTone, PullRequestId, SessionEvent,
};

use super::{FakeDaemon, FakeSession};
use crate::SessionId as UiSessionId;

/// What a [`FakeCard`] is about.
#[derive(Clone, Copy, Debug)]
pub enum FakeSubject {
    /// A pull request on github.com.
    PullRequest {
        /// `owner/name`.
        repo: &'static str,
        /// Its number in `repo`.
        number: u32,
    },
    /// Another of the fake's sessions.
    Session(&'static str),
    /// A subagent run that keeps no session of its own.
    Subagent(&'static str),
    /// A background process, by its id.
    Process(&'static str),
    /// Background processes, by their ids: each item is about its own.
    Processes(&'static [&'static str]),
    /// A trigger, by its name.
    Trigger(&'static str),
    /// The project's hooks, which the session didn't load.
    ProjectHooks,
    /// How work the bot asked its person for ended: with this session, on
    /// the linked machine of this id if not on the bot's own.
    BotApproval(&'static str, Option<&'static str>),
    /// What the person answered on a surface: each question, if it had one,
    /// and the answer. None from a rho that says it as text alone.
    Answer(&'static [(Option<&'static str>, &'static str)]),
    /// That a bot sent nothing in its turn.
    Reminder,
}

impl FakeSubject {
    /// As rho-protocol says it.
    ///
    /// # Panics
    ///
    /// If a pull request's repo isn't `owner/name`, or it is of no process:
    /// the card has a bug.
    fn wire(self) -> NotificationSubject {
        match self {
            Self::PullRequest { repo, number } => {
                let (owner, name) = repo.split_once('/').expect("a repo is owner/name");
                NotificationSubject::PullRequest {
                    id: PullRequestId::new("github.com", owner, name, number),
                    url: format!("https://github.com/{repo}/pull/{number}"),
                }
            }
            Self::Session(id) => NotificationSubject::Session {
                id: SessionId::new(id),
            },
            Self::Subagent(run) => NotificationSubject::Subagent {
                run: run.to_owned(),
                session: None,
            },
            Self::Process(id) | Self::Processes(&[id, ..]) => {
                NotificationSubject::Process { id: id.to_owned() }
            }
            Self::Processes(&[]) => panic!("a card is about something"),
            Self::Trigger(name) => NotificationSubject::Trigger {
                name: name.to_owned(),
            },
            Self::ProjectHooks => NotificationSubject::ProjectHooks,
            Self::BotApproval(session, machine) => NotificationSubject::BotApproval {
                session: Some(SessionId::new(session)),
                machine: machine
                    .map(|id| DaemonId::try_from(id.to_owned()).expect("a daemon's id")),
            },
            Self::Answer(_) => NotificationSubject::Answer,
            Self::Reminder => NotificationSubject::Reminder,
        }
    }

    /// What item `n` of a card about it is about.
    fn of_item(self, n: usize) -> Self {
        match self {
            Self::Processes(ids) => Self::Process(ids[n]),
            one => one,
        }
    }

    /// Who sends a card about it to whom, by which reference, and its
    /// subtitle if it has one, as rho says.
    fn route(
        self,
    ) -> (
        &'static str,
        &'static str,
        Option<String>,
        Option<&'static str>,
    ) {
        match self {
            Self::PullRequest { repo, number } => {
                let reference = format!("{repo}#{number}");
                ("github", "session", Some(reference), Some("head 4f2a91c"))
            }
            Self::Session(id) => (id, "parent", Some(id.to_owned()), None),
            Self::Subagent(run) => ("explorer", "parent", Some(run.to_owned()), None),
            Self::Process(id) => ("process", "parent", Some(id.to_owned()), Some("ran 1m 32s")),
            Self::Processes(_) => ("process", "parent", None, None),
            Self::Trigger(name) => ("trigger", "session", Some(name.to_owned()), None),
            Self::ProjectHooks => {
                let why = "\"Trust projects' hooks\" was never set";
                ("Rho", "you", None, Some(why))
            }
            Self::BotApproval(..) => ("Rho", "you", None, None),
            Self::Answer(_) => ("user", "session", None, Some("on surface plan")),
            Self::Reminder => ("rho", "bot", None, None),
        }
    }
}

/// `card`'s text as rho sends it beside the typed card: under its subtitle,
/// or who sent it to whom where it has none.
pub(super) fn text(card: &NotificationCard) -> String {
    let route = || {
        let reference = card.reference.iter().map(|id| format!(" · {id}"));
        let reference: String = reference.collect();
        format!("{} → {}{reference}", card.sender, card.recipient)
    };
    let first = card.subtitle.clone().unwrap_or_else(route);
    format!("{first}\n{}", card.markdown_body())
}

/// A notification card, as the fake sends it.
#[derive(Clone, Copy, Debug)]
pub struct FakeCard {
    /// Its notification id, the same on every replay.
    pub id: &'static str,
    /// The title rho's terminal shows, which a rho that sends no items
    /// shows alone.
    pub title: &'static str,
    /// What the card is about.
    pub subject: FakeSubject,
    /// One per event the card tells of, about [`Self::subject`]: what
    /// happened, what it asks of the reader, how it reads, and the line
    /// that says it. As rho's do, the card asks what its most urgent item
    /// does, and reads as its most pressing tone, which, as rho's own does
    /// in places, may say otherwise than its urgency.
    pub items: &'static [(
        NotificationOutcome,
        NotificationUrgency,
        NotificationTone,
        &'static str,
    )],
    /// Its body in Markdown, which opens under its row.
    pub body: &'static str,
}

/// The cards, as a lead gets them from its workers, processes, peers and
/// pull requests. Four show: the first three, which fill the four rows the
/// rail always shows and one more, as the second and third each tell of
/// two events, and a peer's question, which needs the user, though rho
/// tones it a warning. The second bundles routine new commits with the
/// failing checks that make the card need the user, and the third, toned a
/// warning, new comments with the watch they stopped, each event in its
/// own tone. The
/// rest fold: a merge, new comments rho tones as an accent, and routine
/// news. A rail that went by the tones instead would show the comments and
/// the subagent that stopped, and fold the question.
pub const CARDS: [FakeCard; 8] = [
    FakeCard {
        id: "n-test",
        title: "Failed (exit 101) · cargo test -j 6 -p rho-ui",
        subject: FakeSubject::Process("p-3"),
        items: &[(
            NotificationOutcome::Failed,
            NotificationUrgency::NeedsYou,
            NotificationTone::Error,
            "Failed (exit 101) · cargo test -j 6 -p rho-ui",
        )],
        body: "test ui_tests::transcript_keeps_scroll_on_resize ... FAILED",
    },
    FakeCard {
        id: "n-pr-99",
        title: "New commits, checks failed · matthewyjiang/rho-ui#99",
        subject: FakeSubject::PullRequest {
            repo: "matthewyjiang/rho-ui",
            number: 99,
        },
        items: &[
            (
                NotificationOutcome::NewCommits,
                NotificationUrgency::Routine,
                NotificationTone::Neutral,
                "New commits: the head is now 4f2a91c",
            ),
            (
                NotificationOutcome::ChecksFailed,
                NotificationUrgency::NeedsYou,
                NotificationTone::Error,
                "2 of 9 checks failed on 4f2a91c",
            ),
        ],
        body: "- New commits: the head is now `4f2a91c`.\n\
               - 2 of 9 checks failed on `4f2a91c`: `clippy`, `test (ubuntu)`.",
    },
    FakeCard {
        id: "n-pr-103",
        title: "New comments, stopped watching (comment loop) · example/distributed-notification-delivery-service-integration-tests#103",
        subject: FakeSubject::PullRequest {
            repo: "example/distributed-notification-delivery-service-integration-tests",
            number: 103,
        },
        items: &[
            (
                NotificationOutcome::NewComments,
                NotificationUrgency::Notable,
                NotificationTone::Accent,
                "2 new comments",
            ),
            (
                NotificationOutcome::WatchStopped,
                NotificationUrgency::Routine,
                NotificationTone::Warning,
                "Stopped watching after 10 comment-only updates in a row",
            ),
        ],
        body: "- 2 new comments:\n  - coderabbitai: \"Nit: rename `look`.\"\n\
               - Stopped watching after 10 comment-only updates in a row.",
    },
    FakeCard {
        id: "n-pr-102",
        title: "Merged · matthewyjiang/rho-ui#102",
        subject: FakeSubject::PullRequest {
            repo: "matthewyjiang/rho-ui",
            number: 102,
        },
        items: &[(
            NotificationOutcome::Merged,
            NotificationUrgency::Notable,
            NotificationTone::Success,
            "Merged into main by matthewyjiang",
        )],
        body: "",
    },
    FakeCard {
        id: "n-question",
        title: "Waiting for an answer · first",
        subject: FakeSubject::Session("s1"),
        items: &[(
            NotificationOutcome::Question,
            NotificationUrgency::NeedsYou,
            NotificationTone::Warning,
            "Waiting for an answer · first",
        )],
        body: "Which branch should the fix go on?",
    },
    FakeCard {
        id: "n-pr-101",
        title: "New comments · matthewyjiang/rho-ui#101",
        subject: FakeSubject::PullRequest {
            repo: "matthewyjiang/rho-ui",
            number: 101,
        },
        items: &[(
            NotificationOutcome::NewComments,
            NotificationUrgency::Notable,
            NotificationTone::Accent,
            "1 new comment",
        )],
        body: "- 1 new comment:\n  - coderabbitai: \"Split the status view out of #10?\"",
    },
    FakeCard {
        id: "n-pr-2040",
        title: "New commits · matthewyjiang/rho#2040",
        subject: FakeSubject::PullRequest {
            repo: "matthewyjiang/rho",
            number: 2040,
        },
        items: &[(
            NotificationOutcome::NewCommits,
            NotificationUrgency::Routine,
            NotificationTone::Neutral,
            "New commits: the head is now 9c0e1d2",
        )],
        body: "",
    },
    FakeCard {
        id: "n-sweep",
        title: "Stopped · lint sweep",
        subject: FakeSubject::Subagent("run-9"),
        items: &[(
            NotificationOutcome::Stopped,
            NotificationUrgency::Routine,
            NotificationTone::Accent,
            "Stopped · lint sweep",
        )],
        body: "",
    },
];

/// A session "w1"'s report, to the one that messaged it.
pub const REPORTED: FakeCard = FakeCard {
    id: "n-scroll",
    title: "Done · Fix laggy session scrolling",
    subject: FakeSubject::Session("w1"),
    items: &[(
        NotificationOutcome::Reported,
        NotificationUrgency::Notable,
        NotificationTone::Success,
        "Done · Fix laggy session scrolling",
    )],
    body: "Every row was measured again on each frame.\n\n\
        - **Before:** 41 ms a frame\n- **After:** 6 ms a frame\n\n\
        The fix is in `transcript/heights.rs`. Shall I open the pull request?",
};

/// What the person answered on a surface, which begins a turn.
pub const ANSWERED: FakeCard = FakeCard {
    id: "n-answer",
    title: "Which color? Blue",
    subject: FakeSubject::Answer(&[]),
    items: &[(
        NotificationOutcome::Update,
        NotificationUrgency::Routine,
        NotificationTone::Neutral,
        "Which color? Blue",
    )],
    body: "",
};

/// Rho's reminder to a bot, once in a turn, that it sent its person nothing.
pub const REMINDED: FakeCard = FakeCard {
    id: "n-reminder",
    title: "Reminded about message_channel",
    subject: FakeSubject::Reminder,
    items: &[(
        NotificationOutcome::Update,
        NotificationUrgency::Routine,
        NotificationTone::Neutral,
        "Reminded about message_channel",
    )],
    body: "",
};

/// The session of the work the bot was let start.
pub(super) const WORK: &str = "work";

/// What stays in the bot's private chat once its person let it start the work
/// of [`super::Pose::Work`], as session [`WORK`].
pub const WORK_STARTED: FakeCard = FakeCard {
    id: "n-work",
    title: "john asked for work in ~/code/shop on workstation: approved",
    subject: FakeSubject::BotApproval(WORK, None),
    items: &[(
        NotificationOutcome::Completed,
        NotificationUrgency::Routine,
        NotificationTone::Neutral,
        "john asked for work in ~/code/shop on workstation: approved",
    )],
    body: "",
};

/// The card of a new session whose project has hooks, while nobody chose
/// whether to trust projects' hooks.
pub const HOOKS_OFF: FakeCard = FakeCard {
    id: "n-hooks-off",
    title: "Project hooks are off (.rho/hooks.toml)",
    subject: FakeSubject::ProjectHooks,
    items: &[(
        NotificationOutcome::NotLoaded,
        NotificationUrgency::Notable,
        NotificationTone::Neutral,
        "Project hooks are off (.rho/hooks.toml)",
    )],
    body: "",
};

impl FakeCard {
    /// The card's event, as every rho sends it.
    pub(super) fn event(&self) -> SessionEvent {
        let display_tone = self.tone();
        let tone = match display_tone {
            NotificationTone::Accent => CardTone::Accent,
            NotificationTone::Success => CardTone::Success,
            NotificationTone::Warning => CardTone::Warning,
            NotificationTone::Error => CardTone::Error,
            _ => CardTone::Neutral,
        };
        let (sender, recipient, reference, subtitle) = self.subject.route();
        let card = NotificationCard {
            title: self.title.to_owned(),
            sender: sender.to_owned(),
            recipient: recipient.to_owned(),
            delivery: NotificationDelivery::Received,
            tone: display_tone,
            preview: NotificationPreview::Truncated,
            visibility: NotificationVisibility::Conversation,
            reference,
            subtitle: subtitle.map(str::to_owned),
            body: self.body.to_owned(),
            output: None,
            details: Vec::new(),
        };
        let text = text(&card);
        SessionEvent::Card {
            title: card.title.clone(),
            markdown: text.clone(),
            plain: text,
            tone,
            display: Some(Box::new(card)),
        }
    }

    /// What the card is about, as a rho that types notifications sends it
    /// beside the card.
    pub(super) fn info(&self) -> Box<NotificationInfo> {
        let subject = self.subject.wire();
        let items = self
            .items
            .iter()
            .enumerate()
            .map(|(n, &(outcome, urgency, tone, text))| {
                let subject = self.subject.of_item(n).wire();
                NotificationItem::new(outcome, urgency, tone, subject, text)
            })
            .collect();
        let mut info =
            NotificationInfo::new(NotificationId::new(self.id), self.urgency(), subject, items);
        if let FakeSubject::Answer(answers) = self.subject {
            let answer = |&(question, reply): &(Option<&str>, &str)| {
                NotificationAnswer::new(question.map(str::to_owned), reply)
            };
            info.answers = answers.iter().map(answer).collect();
        }
        Box::new(info)
    }

    /// What the card asks of the reader: what its most urgent item does,
    /// as rho says.
    fn urgency(&self) -> NotificationUrgency {
        let rank = |urgency: NotificationUrgency| match urgency {
            NotificationUrgency::NeedsYou => 2,
            NotificationUrgency::Notable => 1,
            _ => 0,
        };
        self.items
            .iter()
            .map(|&(_, urgency, _, _)| urgency)
            .max_by_key(|&urgency| rank(urgency))
            .unwrap_or(NotificationUrgency::Routine)
    }

    /// How the card reads: as its most pressing item, as rho's pull
    /// request news says.
    fn tone(&self) -> NotificationTone {
        let pressing = |tone: NotificationTone| match tone {
            NotificationTone::Error => 4,
            NotificationTone::Warning => 3,
            NotificationTone::Accent => 2,
            NotificationTone::Success => 1,
            _ => 0,
        };
        self.items
            .iter()
            .map(|&(_, _, tone, _)| tone)
            .max_by_key(|&tone| pressing(tone))
            .unwrap_or(NotificationTone::Neutral)
    }
}

/// Which rho sends a card.
#[derive(Clone, Copy, Debug)]
pub(super) enum Sender {
    /// One that types notifications: each card with when it happened and
    /// what it is about.
    Typed,
    /// One from before that: the card alone, untimed.
    Older,
}

impl FakeDaemon {
    /// Sends `card` to `session`, as work of its own that ended does.
    ///
    /// # Panics
    ///
    /// If the daemon has no such session: the test has a bug.
    pub fn send_card(&self, session: &UiSessionId, card: &FakeCard) {
        let mut state = self.service.lock();
        state.session_mut(session).notify(card, Sender::Typed);
    }
}

impl FakeSession {
    /// Says it looks, as message `id`'s first part, then sends [`CARDS`]
    /// as `sender` does.
    pub(super) fn say_cards(&mut self, id: &str, sender: Sender) {
        self.say(
            &format!("{id}-a"),
            "Six workers running. Watching their PRs.",
        );
        for card in &CARDS {
            self.notify(card, sender);
        }
    }
}
