//! Messages in a bot chat. Reactions stay in the transcript for search and
//! export; the chat shows them on the original instead.
mod plain;
pub use plain::{parse_markdown, quote_text};
use std::collections::HashMap;

pub use rho_protocol::methods::{AboutAct, AboutAuthor, PromptAbout, SearchLocation};
use rho_protocol::{MessageId, ToolCallId};

use crate::{
    told, Attachment, Daemon, DaemonError, During, Entry, MessageQueue, Prompt, PromptKey,
    Prompted, SessionId, ToolStatus, TurnId, Unqueued, UserMessage,
};

/// The first choices in the reaction bar.
pub const QUICK: [&str; 5] = ["👍", "👎", "❤️", "😂", "🎉"];

/// Whether to draw a mark instead of a message.
pub fn is_reaction(about: Option<&PromptAbout>) -> bool {
    matches!(
        about.map(|a| &a.act),
        Some(AboutAct::Reaction { .. } | AboutAct::ReactionRemoved { .. })
    )
}

/// The quote to show with this message, even without the original loaded.
pub fn quote(about: Option<&PromptAbout>) -> Option<&PromptAbout> {
    about.filter(|a| matches!(a.act, AboutAct::Reply))
}

fn words(message: &UserMessage) -> &str {
    if !message.words().trim().is_empty() {
        return message.words();
    }
    match message.attachments().first() {
        Some(Attachment::File(file)) => file.name(),
        Some(Attachment::Image(_)) => "Image",
        None => "",
    }
}

/// Where the chat is shown, after checking the daemon feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chat {
    /// A private bot chat.
    Private,
    /// A Discord channel.
    Channel,
    /// The daemon predates message actions.
    Unsupported,
}

/// Available only for delivered messages on a Rho that supports `PromptAbout`.
#[derive(Clone, Debug)]
pub struct Actions<'a> {
    id: &'a str,
    text: &'a str,
    author: AboutAuthor,
    private: bool,
    /// Whether the person can react to this message.
    pub react: bool,
}

impl<'a> Actions<'a> {
    /// For a bot chat only. Use [`Chat::Unsupported`] without [`crate::DaemonInfo::prompt_about`].
    pub fn new(entry: &'a Entry, chat: Chat) -> Option<Self> {
        let private = chat == Chat::Private;
        if chat == Chat::Unsupported {
            return None;
        }
        match entry {
            Entry::User(user) if told::from_person(user.origin()) && !is_reaction(user.about()) => {
                Some(Self {
                    id: user.id(),
                    text: words(user),
                    author: AboutAuthor::Person,
                    private,
                    react: false,
                })
            }
            Entry::Tool(tool) if tool.status() == ToolStatus::Done => {
                let post = tool.post()?;
                Some(Self {
                    id: tool.id(),
                    text: &post.text,
                    author: AboutAuthor::Bot,
                    private,
                    react: private && post.destination.is_none(),
                })
            }
            _ => None,
        }
    }

    /// The line to paste into another session.
    pub fn copy_id(&self, session: &SessionId) -> String {
        format!("Rho session {}, message {}", session.as_str(), self.id)
    }

    /// Whether the person can reply here.
    pub fn can_reply(&self) -> bool {
        self.private
    }

    /// Attach this to the draft, then to the prompt with [`Prompt::with_about`].
    pub fn reply(&self) -> Option<PromptAbout> {
        self.private.then(|| {
            let message = if self.author == AboutAuthor::Bot {
                SearchLocation::ToolCall {
                    id: ToolCallId::new(self.id),
                }
            } else {
                SearchLocation::Message {
                    id: MessageId::new(self.id),
                }
            };
            PromptAbout::reply(message, self.author, self.text)
        })
    }

    /// Choose the current emoji again to take it back.
    pub fn reaction(&self, emoji: &str, current: Option<&Mark>) -> Option<Reaction> {
        if !self.react {
            return None;
        }
        let target = SearchLocation::ToolCall {
            id: ToolCallId::new(self.id),
        };
        let about = if current.is_some_and(|mark| mark.emoji == emoji) {
            PromptAbout::reaction_removed(target, self.text, emoji)
        } else {
            PromptAbout::reaction(target, self.text, emoji)
        };
        Some(Reaction {
            prompt: Prompt::default().with_about(about),
            replace: current.and_then(|m| m.queued.as_ref().map(|q| q.turn.clone())),
            read: current.and_then(Mark::read),
            key: PromptKey::generate(),
        })
    }
}

/// A reaction to send, including the key to reuse after a disconnect.
#[derive(Clone, Debug)]
pub struct Reaction {
    prompt: Prompt,
    replace: Option<TurnId>,
    read: Option<String>,
    key: PromptKey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Replacement {
    turn: TurnId,
    read: Option<String>,
}

impl Reaction {
    /// A previous click was acknowledged after this one was made. Resolve
    /// the replacement before sending, not on retries of the same request.
    pub fn follows(&mut self, earlier: &Self, receipt: &Prompted) -> bool {
        if self.about().map(|a| &a.message) != earlier.about().map(|a| &a.message) {
            return false;
        }
        match receipt {
            Prompted::Queued(turn) => {
                self.replace = Some(turn.clone());
                self.read.clone_from(&earlier.read);
            }
            Prompted::Began(_) => {
                self.replace = None;
                self.read = match earlier.about().map(|a| &a.act) {
                    Some(AboutAct::Reaction { emoji }) => Some(emoji.clone()),
                    _ => None,
                };
            }
        }
        true
    }

    fn after_removal(&mut self, removed: Unqueued) -> bool {
        self.replace = None;
        if removed == Unqueued::Removed {
            if let Some(AboutAct::ReactionRemoved { emoji }) =
                self.prompt.about.as_mut().map(|about| &mut about.act)
            {
                let Some(read) = self.read.take() else {
                    return false;
                };
                *emoji = read;
            }
        }
        true
    }

    /// The pending change to show before Rho acknowledges it.
    pub fn about(&self) -> Option<&PromptAbout> {
        self.prompt.about()
    }

    /// Returns `None` if the original left the queue unread.
    ///
    /// # Errors
    /// On connection loss retry the same reaction. Otherwise restore the old mark.
    pub async fn send(
        &mut self,
        daemon: &Daemon,
        session: &SessionId,
    ) -> Result<Option<Prompted>, DaemonError> {
        if !daemon.info().prompt_about() {
            return Err(DaemonError::Refused("Update Rho to react.".into()));
        }
        if let Some(previous) = &self.replace {
            let removed = daemon.remove_queued(session, previous).await?;
            if !self.after_removal(removed) {
                return Ok(None);
            }
        }
        daemon
            .prompt_during(session, &self.prompt, &self.key, During::Steer)
            .await
            .map(Some)
    }
}

/// One reaction on a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// The emoji as sent.
    pub emoji: String,
    /// Who reacted.
    pub author: AboutAuthor,
    /// Whether Rho has acknowledged it, including by queuing it.
    pub taken: bool,
    queued: Option<Replacement>,
}

impl Mark {
    fn read(&self) -> Option<String> {
        match &self.queued {
            Some(waiting) => waiting.read.clone(),
            None if self.taken => Some(self.emoji.clone()),
            None => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Delivery<'a> {
    Pending,
    Queued(&'a TurnId),
    Read,
}

/// Reactions by original entry index, after replaying the queue and local sends.
#[derive(Default, Debug)]
pub struct Marks(HashMap<usize, Mark>);

impl Marks {
    /// Replay in order. A steer can put another person's message between
    /// the beginning of a turn and the bot's `react`.
    pub fn new<'a>(
        entries: &'a [Entry],
        queue: &'a MessageQueue,
        pending: impl IntoIterator<Item = &'a PromptAbout>,
    ) -> Self {
        let mut marks = Self::default();
        let mut posts = HashMap::new();
        let mut latest = None;
        for (ix, entry) in entries.iter().enumerate() {
            match entry {
                Entry::User(user) if is_reaction(user.about()) => {
                    if let Some(about) = user.about() {
                        marks.apply(&posts, about, Delivery::Read);
                    }
                }
                Entry::User(user) if told::from_person(user.origin()) => latest = Some(ix),
                Entry::Tool(tool) => {
                    if tool.post().is_some() {
                        posts.insert(tool.id(), ix);
                    }
                    if let (Some(ix), Some(emoji)) = (latest, tool.reaction()) {
                        marks.0.insert(
                            ix,
                            Mark {
                                emoji: emoji.to_owned(),
                                author: AboutAuthor::Bot,
                                taken: true,
                                queued: None,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        for message in &queue.messages {
            if let Some(about) = &message.about {
                marks.apply(&posts, about, Delivery::Queued(&message.turn));
            }
        }
        for about in pending {
            marks.apply(&posts, about, Delivery::Pending);
        }
        marks
    }

    fn apply(&mut self, posts: &HashMap<&str, usize>, about: &PromptAbout, delivery: Delivery<'_>) {
        let SearchLocation::ToolCall { id } = &about.message else {
            return;
        };
        let Some(&ix) = posts.get(id.as_str()) else {
            return;
        };
        match &about.act {
            AboutAct::Reaction { emoji } => {
                self.0.insert(
                    ix,
                    Mark {
                        emoji: emoji.clone(),
                        author: AboutAuthor::Person,
                        taken: !matches!(delivery, Delivery::Pending),
                        queued: match delivery {
                            Delivery::Queued(turn) => Some(Replacement {
                                turn: turn.clone(),
                                read: self.0.get(&ix).and_then(Mark::read),
                            }),
                            _ => None,
                        },
                    },
                );
            }
            AboutAct::ReactionRemoved { .. } => {
                self.0.remove(&ix);
            }
            _ => {}
        }
    }

    /// What to draw on the entry, if anything.
    pub fn get(&self, entry: usize) -> Option<&Mark> {
        self.0.get(&entry)
    }
}

/// Removing an unread change must not bring back the emoji the bot read.
#[test]
fn withdrawing_a_waiting_change_tells_the_bot_which_mark_to_forget() {
    let post = Actions {
        id: "post",
        text: "Done",
        author: AboutAuthor::Bot,
        private: true,
        react: true,
    };
    let posts = HashMap::from([("post", 0)]);
    let mut marks = Marks::default();
    let turn = TurnId::from_wire(&rho_protocol::TurnId::new("waiting"));
    let first = post.reaction("👍", None).unwrap();
    marks.apply(&posts, first.about().unwrap(), Delivery::Pending);
    let mut quick = post.reaction("👍", marks.get(0)).unwrap();
    assert!(quick.follows(&first, &Prompted::Queued(turn.clone())));
    assert!(!quick.after_removal(Unqueued::Removed));
    let mut marks = Marks::default();
    for (emoji, delivery) in [("👍", Delivery::Read), ("❤️", Delivery::Queued(&turn))] {
        let choice = post.reaction(emoji, marks.get(0)).unwrap();
        marks.apply(&posts, choice.about().unwrap(), delivery);
    }
    let mut undo = post.reaction("❤️", marks.get(0)).unwrap();
    assert!(undo.after_removal(Unqueued::Removed));
    assert_eq!(
        undo.about().unwrap().act,
        AboutAct::ReactionRemoved {
            emoji: "👍".into()
        }
    );
}
