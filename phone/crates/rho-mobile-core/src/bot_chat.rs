//! A bot's session as a chat: what the person and people on Discord wrote,
//! and a box for each message the bot sent. What it did for that stays out
//! while details are hidden.

use std::collections::HashSet;

use rho_ui_core::chat::{is_reaction, AboutAuthor, Marks};
use rho_ui_core::{CutShort, Entry, Row, Session, Timeline, ToolStatus};

use crate::{
    handoff::ModelNames,
    image,
    timeline::{
        index, BotChat, BotChatActivity, BotChatRow, BotReaction, DiscordChatLine, TimelineRow,
        TurnState,
    },
};

/// How many of the messages a turn read show before the rest open.
const SHOWN: usize = 4;

/// How much of a reaction the bubble shows.
const REACTION: usize = 12;

/// Where the bot speaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Seat {
    /// The replay arrived before the roster.
    Reading,
    /// To its person alone.
    Private(
        Option<crate::BotHeader>,
        std::collections::HashMap<String, String>,
    ),
    /// The bot answering in this Discord channel.
    Channel(Option<crate::BotHeader>),
}

/// Whether older history is still unloaded.
#[derive(Clone, Copy)]
pub(crate) enum History {
    /// The loaded window starts at the beginning.
    Complete,
    /// Older entries are still to load.
    Older,
}

/// Whether a post on its way is being written.
#[derive(Clone, Copy)]
pub(crate) enum Writing {
    No,
    Yes,
}

/// Whether this update is the attach replay or a live change.
#[derive(Clone, Copy)]
pub(crate) enum Update {
    Replay,
    Live,
}

/// What a chat projection reads.
pub(crate) struct View<'a> {
    pub marks: Marks,
    pub timeline: &'a Timeline,
    pub entries: &'a [Entry],
    pub base: usize,
    pub names: &'a ModelNames,
    pub seat: &'a Seat,
    pub history: History,
    pub arrived: &'a HashSet<String>,
}

/// The chat of `session`, whose rows `view` holds.
pub(crate) fn chat(view: &View<'_>, session: &Session, writing: Writing) -> BotChat {
    BotChat {
        header: match view.seat {
            Seat::Private(header, _) | Seat::Channel(header) => header.clone(),
            Seat::Reading => None,
        },
        rows: rows(view),
        activity: activity(session, writing),
    }
}

fn activity(session: &Session, writing: Writing) -> Option<BotChatActivity> {
    match session.state() {
        rho_ui_core::RunState::Running => Some(match writing {
            Writing::Yes => BotChatActivity::Typing,
            Writing::No => BotChatActivity::Working,
        }),
        rho_ui_core::RunState::Idle
        | rho_ui_core::RunState::NeedsAction
        | rho_ui_core::RunState::Cancelled
        | rho_ui_core::RunState::Failed(_)
        | rho_ui_core::RunState::Unauthenticated(_)
        | rho_ui_core::RunState::NotRestored(_) => None,
    }
}

fn rows(view: &View<'_>) -> Vec<BotChatRow> {
    let source = view.timeline.rows();
    let mut rows = Vec::new();
    for (at, row) in source.iter().enumerate() {
        match row {
            Row::Message(ix) => {
                if let Some(chat) = message(*ix, at, source, view) {
                    rows.push(chat);
                }
            }
            Row::Work(run) => {
                for ix in run.clone() {
                    if let Some(post) = sent_post(ix, view) {
                        rows.push(post);
                    }
                }
            }
        }
        if let Some(ending) = ending_after(at, view) {
            rows.push(ending);
        }
    }
    rows
}

fn message(ix: usize, at: usize, source: &[Row], view: &View<'_>) -> Option<BotChatRow> {
    let entries = view.entries;
    let entry = entries.get(ix)?;
    let id = index(view.base + ix);
    match entry {
        Entry::User(message) if is_reaction(message.about()) => None,
        Entry::User(message) if message.asked().is_some() => {
            let asked = message.asked()?;
            let reaction = view.mark(ix);
            Some(BotChatRow::Discord {
                entry: id,
                messages: asked
                    .messages
                    .iter()
                    .cloned()
                    .map(DiscordChatLine::from)
                    .collect(),
                folded: index(asked.messages.len().saturating_sub(SHOWN)),
                older_left_out: asked.older_left_out,
                approval: asked
                    .approved
                    .then(|| format!("Asked for by {} on Discord, approved by you", asked.name)),
                reaction,
            })
        }
        Entry::User(message) if message.origin().is_none() => Some(BotChatRow::Person {
            entry: id,
            at: message.arrived().map(Into::into),
            text: message.text().to_owned(),
            images: image::attached(view.base + ix, message),
            files: image::file_names(message),
            reaction: view.mark(ix),
        }),
        Entry::Surface(_) | Entry::Handoff(_) => Some(BotChatRow::Detail {
            row: TimelineRow::of(&source[at], &source[..at], entries, view.base, view.names),
        }),
        Entry::Notice(notice) if notice.ends_bot_approval() => Some(BotChatRow::Detail {
            row: TimelineRow::of(&source[at], &source[..at], entries, view.base, view.names),
        }),
        // A post is a row of its own: rho-ui-core leaves it out of the work.
        Entry::Tool(_) => sent_post(ix, view),
        Entry::User(_)
        | Entry::Agent(_)
        | Entry::Notice(_)
        | Entry::Compaction(_)
        | Entry::Child(_)
        | Entry::Wake(_)
        | Entry::Thought(_) => None,
    }
}

fn sent_post(ix: usize, view: &View<'_>) -> Option<BotChatRow> {
    let Entry::Tool(tool) = view.entries.get(ix)? else {
        return None;
    };
    let post = tool.post()?;
    let mut labels = Vec::new();
    if let (Seat::Private(_, channels), Some(id)) = (view.seat, &post.destination) {
        let channel = channels.get(id).unwrap_or(id);
        if tool.status() == ToolStatus::Failed {
            return Some(BotChatRow::Ending {
                entry: index(view.base + ix),
                text: format!("Couldn't post to #{channel}"),
                failed: true,
            });
        }
        labels.push(format!("To #{channel}"));
    }
    if tool.status() != ToolStatus::Done {
        return None;
    }
    Some(BotChatRow::Post {
        entry: index(view.base + ix),
        at: tool.updated().map(Into::into),
        text: post.text.clone(),
        mentions: labels
            .into_iter()
            .chain(post.mentions.iter().map(|name| format!("@{name}")))
            .collect::<Vec<_>>()
            .join(" "),
        reaction: view.mark(ix),
        arrived: view.arrived.contains(tool.id()),
    })
}

fn ending_after(at: usize, view: &View<'_>) -> Option<BotChatRow> {
    let timeline = view.timeline;
    let turn = timeline.turn_of(at)?;
    let joined = timeline.joined(turn, view.entries);
    if joined.end != turn + 1 || timeline.turn_rows(turn).end != at + 1 {
        return None;
    }
    let (text, failed) = match timeline.cut_short(turn, view.entries) {
        Some(CutShort::Failed { reason }) => (failure(reason.as_deref()), true),
        Some(cut) => (cut_words(cut), false),
        None => {
            let whole = joined.start > 0 || matches!(view.history, History::Complete);
            if matches!(view.seat, Seat::Private(..))
                || !whole
                || !timeline.is_answered(turn, view.entries)
                || !asked_here(view, &joined)
            {
                return None;
            }
            let mut ran = view.entries[timeline.entries_of(joined)].iter();
            if ran.any(|entry| sent(entry).is_some() || reaction(entry).is_some()) {
                return None;
            }
            ("Ended without an answer.".to_owned(), false)
        }
    };
    let entry = timeline
        .rows()
        .get(at)
        .map_or(0, |row| index(view.base + row_start(row)));
    Some(BotChatRow::Ending {
        entry,
        text,
        failed,
    })
}

fn failure(reason: Option<&str>) -> String {
    reason
        .map(str::trim)
        .filter(|why| !why.is_empty())
        .map_or_else(
            || "Couldn't answer.".to_owned(),
            |why| format!("Couldn't answer. {}", in_short(why)),
        )
}

impl BotChat {
    /// A new turn can fail before it adds any rows of its own.
    #[must_use]
    pub fn shows_cut(&self, state: &TurnState) -> bool {
        let Some(BotChatRow::Ending { text, .. }) = self.rows.last() else {
            return false;
        };
        match state {
            TurnState::Cancelled => *text == cut_words(&CutShort::Stopped),
            TurnState::Failed { message } => *text == failure(Some(message)),
            _ => false,
        }
    }
}

// As in rho-ui's daemon_turn, adjacent cards belong to the turn they open,
// not to the preceding turn whose last row they can share on replay.
fn asked_here(view: &View<'_>, joined: &std::ops::Range<usize>) -> bool {
    let rows = view.timeline.rows();
    let start = |turn| {
        let Some(&opener) = view.timeline.turns().get(turn) else {
            return rows.len();
        };
        let news = (0..opener).rev().take_while(|&row| {
            matches!(rows[row], Row::Message(ix) if matches!(&view.entries[ix], Entry::Notice(n) if n.is_card() && !n.ends_bot_approval()))
        }).count();
        opener - news
    };
    rows[start(joined.start)..start(joined.end)]
        .iter()
        .any(|row| {
            let Row::Message(ix) = row else { return false };
            match &view.entries[*ix] {
                Entry::User(m) => m.origin().is_none() || m.asked().is_some(),
                Entry::Notice(n) => n.is_answer(),
                _ => false,
            }
        })
}

impl View<'_> {
    fn mark(&self, ix: usize) -> Option<BotReaction> {
        let mark = self.marks.get(ix)?;
        let mine = mark.author == AboutAuthor::Person;
        let words = if mine {
            "You reacted with"
        } else {
            "Reacted with"
        };
        Some(BotReaction {
            mine,
            taken: mark.taken,
            shown: mark.emoji.chars().take(REACTION).collect(),
            label: format!("{words} {}", mark.emoji),
        })
    }
}

fn sent(entry: &Entry) -> Option<&rho_ui_core::Post> {
    match entry {
        Entry::Tool(tool) if tool.status() == ToolStatus::Done => tool.post(),
        _ => None,
    }
}

fn reaction(entry: &Entry) -> Option<&str> {
    match entry {
        Entry::Tool(tool) => tool.reaction(),
        _ => None,
    }
}

fn row_start(row: &Row) -> usize {
    match row {
        Row::Message(ix) => *ix,
        Row::Work(run) => run.start,
    }
}

fn cut_words(cut: &CutShort) -> String {
    match cut {
        CutShort::Stopped => "Stopped".to_owned(),
        CutShort::Refused => "Stopped: content filter".to_owned(),
        CutShort::TokenLimit => "Stopped: token limit".to_owned(),
        CutShort::StepLimit => "Stopped: step limit".to_owned(),
        CutShort::TimedOut => "Stopped: time limit".to_owned(),
        CutShort::Failed { .. } => "Failed".to_owned(),
    }
}

/// The first line of `reason`, without a JSON body a provider answered with.
fn in_short(reason: &str) -> &str {
    let line = reason.lines().next().unwrap_or(reason).trim();
    let cut = line.char_indices().find_map(|(at, _)| {
        let rest = line[at..].strip_prefix('[').unwrap_or(&line[at..]);
        let key = rest.trim_start().strip_prefix('{')?.trim_start();
        (key.starts_with('"') || (key.is_empty() && (at == 0 || line[..at].ends_with(": "))))
            .then_some(at)
    });
    cut.map_or(line, |at| line[..at].trim_end_matches([' ', ':', '(']))
}

/// Posts still on their way, and whether each is typing.
pub(crate) fn note_posts(
    sending: &mut std::collections::HashMap<String, bool>,
    arrived: &mut HashSet<String>,
    known: &mut HashSet<String>,
    entries: &[Entry],
    update: Update,
) {
    let live = matches!(update, Update::Live);
    let mut seen = HashSet::new();
    for entry in entries {
        let Entry::Tool(tool) = entry else { continue };
        if tool.post().is_none() {
            continue;
        }
        match tool.status() {
            ToolStatus::Pending => {
                sending.insert(tool.id().to_owned(), true);
                seen.insert(tool.id().to_owned());
            }
            ToolStatus::Running => {
                sending.entry(tool.id().to_owned()).or_insert(false);
                seen.insert(tool.id().to_owned());
            }
            ToolStatus::Done | ToolStatus::Failed | ToolStatus::Cancelled => {
                let was = sending.remove(tool.id()).is_some();
                let fresh = known.insert(tool.id().to_owned());
                if live && (was || fresh) && tool.status() == ToolStatus::Done {
                    arrived.insert(tool.id().to_owned());
                }
            }
        }
    }
    sending.retain(|id, _| seen.contains(id));
}

/// Whether a post still on its way is being written.
pub(crate) fn typing(sending: &std::collections::HashMap<String, bool>, entries: &[Entry]) -> bool {
    !sending.is_empty()
        && entries.iter().any(
            |entry| matches!(entry, Entry::Tool(tool) if sending.get(tool.id()) == Some(&true)),
        )
}
