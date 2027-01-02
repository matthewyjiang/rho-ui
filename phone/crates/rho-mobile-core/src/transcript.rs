//! What the client keeps of each session it follows to show it: the
//! rho-ui-core [`Timeline`] over its entries, and the [`TurnClock`] that
//! says which turn runs, and since when. A finished turn's time is the
//! daemon's ([`Timeline::worked`]). It makes the records `timeline.rs`
//! defines: the whole [`SessionTimeline`] after an attach, then a
//! [`TimelineChange`] for the rows and turns that changed.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use rho_ui_core::{
    Continuity, Delay, Entry, RunState, Session, Timeline, TurnChange, TurnClock, TurnInstant,
    TurnState as Busy,
};

use crate::{
    bot_chat,
    handoff::{Listed, ModelNames},
    snapshot::InputPrompt,
    timeline::{
        index, joined_rows, span, BotChat, Composing, RunningTurn, SessionTimeline, TimelineChange,
        TimelinePage, TimelineRow, Turn, TurnDelay, TurnState,
    },
};

/// A followed session's timeline and turn clock. Both follow the
/// session's entries only once an attach's replay caught up
/// ([`Self::sync`]), as rho-ui's desktop builds a saved session's rows only
/// once its replay is all there.
#[derive(Debug, Default)]
pub(crate) struct Transcript {
    timeline: Timeline,
    /// Windowed sessions start halfway through the entry ID space, so
    /// adding at either end leaves fold and picture keys alone.
    base: usize,
    earlier: Option<u64>,
    clock: TurnClock,
    /// The first entry changed in place since [`Self::sync`] last ran.
    touched: Option<usize>,
    /// The entries the rows were built from, while the daemon replays the
    /// session over them ([`Continuity::Replaced`]), as rho-ui's desktop
    /// keeps them: the session's own were cut back for the replay.
    shown: Option<Vec<Entry>>,
    /// What its handoffs' rows name models by.
    names: ModelNames,
    chat: Option<bot_chat::Seat>,
    pub(crate) reactions: crate::client::reactions::Sending,
    queued_marks: Vec<rho_ui_core::TurnId>,
    /// Posts still sending, and whether each is typing.
    sending: HashMap<String, bool>,
    /// Posts that finished on a live update, so they may rise in once.
    arrived: HashSet<String>,
    /// Posts already seen, so a replay does not count as an arrival.
    known_posts: HashSet<String>,
    /// The next sync is the attach replay, which does not animate.
    replay: bool,
}

/// What [`Transcript::sync`] changed: the rows from `rows`, and the turns
/// from `turns`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Changed {
    rows: usize,
    truncated: Option<usize>,
    turns: usize,
}

/// What placing the entries changed: the first row, and the first entry
/// cut back, if entries went or moved.
struct RowsChange {
    row: Option<usize>,
    truncated: Option<usize>,
}

impl Transcript {
    pub(crate) fn ordinary(&self) -> Option<&Timeline> {
        self.chat.is_none().then_some(&self.timeline)
    }

    pub(crate) fn earlier(&self) -> Option<u64> {
        self.earlier
    }

    pub(crate) fn entry_index(&self, id: u32) -> Option<u32> {
        id.checked_sub(index(self.base))
    }

    pub(crate) fn replayed(&mut self, session: &Session) {
        self.page_key(session);
        // A restarted daemon can replay from the last saved entry, keeping
        // pages already loaded. Their numbers must not move on that reset.
        if self.base == 0 && self.earlier.is_some() {
            self.base = 1 << (u32::BITS - 1);
        }
    }

    fn page_key(&mut self, session: &Session) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.earlier = session
            .earlier()
            .map(|_| NEXT.fetch_add(1, Ordering::Relaxed));
    }

    /// Rebuild across the seam: two partial work runs may now be one row.
    pub(crate) fn prepend(&mut self, session: &Session, added: usize, key: u64) -> TimelinePage {
        self.base -= added;
        let old_rows = self.timeline.rows().len();
        let old_turns = self.timeline.turns().len();
        let entries = session.entries();
        self.names.prepended(entries, added);
        self.timeline = Timeline::default();
        let _ = self.timeline.sync(entries);
        let turns = self.timeline.turns().len() - old_turns;
        self.clock.prepend(turns);
        self.page_key(session);

        let rows = self.timeline.rows();
        let new_rows = rows.len() - old_rows;
        let replaces = joined_rows(&rows[new_rows..], entries);
        TimelinePage {
            key,
            earlier: self.earlier,
            replaces: index(replaces),
            rows: rows[..new_rows + replaces]
                .iter()
                .enumerate()
                .map(|(at, row)| TimelineRow::of(row, &rows[..at], entries, self.base, &self.names))
                .collect(),
            turns: (0..turns).map(|turn| self.turn(turn, entries)).collect(),
            state: self.state(session),
            bot_chat: self.bot_chat(session),
        }
    }

    pub(crate) fn new() -> Self {
        Self {
            chat: Some(bot_chat::Seat::Reading),
            ..Self::default()
        }
    }

    /// A reconnect can lose the roster, but not which session this is.
    pub(crate) fn set_chat(&mut self, chat: Option<bot_chat::Seat>) -> bool {
        use bot_chat::Seat;
        if self.chat == chat
            || matches!(chat, Some(Seat::Reading))
            || matches!(
                (&self.chat, &chat),
                (Some(Seat::Channel(Some(_))), Some(Seat::Channel(None)))
            )
            || (chat.is_none() && matches!(self.chat, Some(Seat::Private(..) | Seat::Channel(_))))
        {
            return false;
        }
        self.chat = chat;
        true
    }

    pub(crate) fn note_workspace(&mut self, path: &std::path::Path) {
        if matches!(self.chat, None | Some(bot_chat::Seat::Reading))
            && rho_ui_core::session_list::is_in_bot_folder(path)
        {
            let path = path.to_string_lossy();
            let mut parts = path.rsplit(['/', '\\']);
            let leaf = parts.next().unwrap_or_default();
            let channel = leaf.parse::<u64>().is_ok() && parts.next() != Some("bots");
            self.chat = Some(if channel {
                bot_chat::Seat::Channel(None)
            } else {
                bot_chat::Seat::Private(None, HashMap::new())
            });
        }
    }

    /// The attach replay has been shown: later posts may arrive.
    pub(crate) fn shown_replay(&mut self) {
        self.replay = false;
        self.arrived.clear();
    }

    /// A change that leaves the rows as they are and replaces the bot chat.
    pub(crate) fn chat_change(&self, session: &Session) -> TimelineChange {
        let rows = self.timeline.rows().len();
        let turns = self.timeline.turns().len();
        self.change(
            session,
            Changed {
                rows,
                truncated: None,
                turns,
            },
        )
    }

    /// Who speaks for the agent here; `None` while it isn't known whether
    /// this is a bot's chat.
    pub(crate) fn voice(&self) -> Option<rho_ui_core::shared::Voice> {
        use rho_ui_core::shared::Voice;
        match self.chat.as_ref() {
            None => Some(Voice::Replies),
            Some(bot_chat::Seat::Reading) => None,
            Some(bot_chat::Seat::Private(..) | bot_chat::Seat::Channel(_)) => Some(Voice::Posts),
        }
    }

    pub(crate) fn chat_kind(&self) -> Option<rho_ui_core::chat::Chat> {
        use rho_ui_core::chat::Chat;
        match self.chat.as_ref()? {
            bot_chat::Seat::Private(..) => Some(Chat::Private),
            bot_chat::Seat::Channel(_) => Some(Chat::Channel),
            bot_chat::Seat::Reading => None,
        }
    }

    fn bot_chat(&self, session: &Session) -> Option<BotChat> {
        let seat = self.chat.as_ref()?;
        if matches!(seat, bot_chat::Seat::Reading) {
            return Some(BotChat {
                header: None,
                rows: Vec::new(),
                activity: Some(crate::timeline::BotChatActivity::Loading),
            });
        }
        let entries = self.entries(session);
        let writing = if bot_chat::typing(&self.sending, entries) {
            bot_chat::Writing::Yes
        } else {
            bot_chat::Writing::No
        };
        Some(bot_chat::chat(
            &bot_chat::View {
                marks: self.reactions.marks(entries, session),
                timeline: &self.timeline,
                entries,
                base: self.base,
                names: &self.names,
                seat,
                history: if self.earlier.is_some() {
                    bot_chat::History::Older
                } else {
                    bot_chat::History::Complete
                },
                arrived: &self.arrived,
            },
            session,
            writing,
        ))
    }

    /// Entry `index` was added or changed.
    pub(crate) fn touch(&mut self, index: usize) {
        self.touched = Some(self.touched.map_or(index, |touched| touched.min(index)));
    }

    /// Brings what names `session`'s handoffs up to date with it and
    /// `listed`, before [`Self::sync`]: their rows change when it changes.
    pub(crate) fn name_models(&mut self, session: &Session, listed: &Arc<Listed>) {
        if let Some(first) = self.names.follow(session, listed) {
            self.touch(first);
        }
    }

    /// Whether it has a handoff, as last synced.
    pub(crate) fn handed_off(&self) -> bool {
        self.names.latest.is_some()
    }

    /// The session was attached at `now`, with a turn under way for
    /// `elapsed`, if one was: it is the newest, once the replay caught up.
    /// The attach says anew whether a turn runs, and since when, so the
    /// one that ran before stops running until the replay says it still
    /// does. The rows stand on the entries they were built from until the
    /// replay caught up.
    pub(crate) fn attached(
        &mut self,
        elapsed: Option<Duration>,
        now: TurnInstant,
        continuity: Continuity,
    ) {
        self.clock.forget();
        self.clock.attached(elapsed, now);
        self.sending.clear();
        self.arrived.clear();
        self.known_posts.clear();
        self.replay = true;
        // An attach again before the replay caught up leaves the rows on
        // the entries they were built from.
        if let (Continuity::Replaced { shown, .. }, None) = (continuity, &self.shown) {
            self.shown = Some(shown);
        }
    }

    /// Brings the rows and turns up to date with `session`, caught up, at
    /// `now`, and ends the turns that ended. Returns what changed, if
    /// anything did.
    pub(crate) fn sync(&mut self, session: &mut Session, now: TurnInstant) -> Option<Changed> {
        let placed = self.place_rows(session);
        let turns = self.follow_turns(session, now);
        let update = if self.replay {
            bot_chat::Update::Replay
        } else {
            bot_chat::Update::Live
        };
        let entries = self.entries(session).to_vec();
        bot_chat::note_posts(
            &mut self.sending,
            &mut self.arrived,
            &mut self.known_posts,
            &entries,
            update,
        );
        // A queue-only update can move a mark without changing any entry.
        let queued = session
            .queue()
            .messages
            .iter()
            .filter(|m| rho_ui_core::chat::is_reaction(m.about.as_deref()))
            .map(|m| &m.turn);
        let changed = self.chat_kind().is_some() && self.queued_marks.iter().ne(queued.clone());
        if changed {
            self.queued_marks = queued.cloned().collect();
        }
        if placed.row.is_none() && turns.is_none() && !changed {
            return None;
        }
        let rows = placed.row.map_or(self.timeline.rows().len(), |row| {
            row.min(self.timeline.rows().len())
        });
        // The turn holding the row before the first that changed ends at
        // the end of the rows, and its working may grow.
        let holding = rows
            .checked_sub(1)
            .and_then(|row| self.timeline.turn_of(row))
            .unwrap_or(0);
        Some(Changed {
            rows,
            truncated: placed.truncated,
            turns: turns
                .map_or(holding, |turn| turn.min(holding))
                .min(self.timeline.turns().len()),
        })
    }

    /// Places the entries `session` added, changed or removed in rows.
    fn place_rows(&mut self, session: &mut Session) -> RowsChange {
        let removed = session.take_removed();
        // After a replay over the entries shown, only those that differ
        // from what they replaced are new, so the turns before stay as
        // they were.
        let truncated = match self.shown.take() {
            Some(shown) => Some(session.keep_arrivals(&shown)),
            None => removed,
        };
        let removed_row = truncated.map(|from| {
            let left = self.timeline.truncate(from);
            self.clock.truncate(self.timeline.turns().len());
            // The last row left may be a work row that lost steps.
            left.saturating_sub(1)
        });
        let before = self.timeline.rows().len();
        let synced = self.timeline.sync(session.entries());
        let touched = self
            .touched
            .take()
            .and_then(|entry| self.timeline.row_of(entry));
        let added = (synced.added > 0).then_some(before);
        let row = [removed_row, added, synced.grew, touched]
            .into_iter()
            .flatten()
            .min();
        RowsChange { row, truncated }
    }

    /// Follows the turns that began and ended, from `session`'s state at
    /// `now`, as rho-ui's desktop does (its `transcript.rs` and
    /// `session_view.rs`). Returns the first turn that ended, if any did:
    /// it shows its time now.
    // rho-ui-core: this glue between `Timeline` and `TurnClock` (a split
    // at each steer or wake) repeats rho-ui's desktop: asked to move to
    // rho-ui-core as one clock both apps use.
    fn follow_turns(&mut self, session: &Session, now: TurnInstant) -> Option<usize> {
        let entries = session.entries();
        let mut ended = Vec::new();
        let known = self.clock.turns();
        let count = self.timeline.turns().len();
        self.clock.extend(count.saturating_sub(known));
        // The daemon's replay can't tell a steer from a prompt, so each
        // opens a turn of its own, as a wake does: the turn it joined ends.
        for turn in known..count {
            let opener = self.timeline.opener(turn, entries);
            let steer = matches!(opener, Some(Entry::User(prompt)) if prompt.is_steer());
            if steer || matches!(opener, Some(Entry::Wake(_))) {
                ended.extend(self.clock.split(turn, now));
            }
        }
        let busy = if session.state().is_busy() {
            Busy::Running
        } else {
            Busy::Idle
        };
        if let Some(TurnChange::Ended(turn)) = self.clock.caught_up(busy, now) {
            ended.extend(turn);
        }
        ended.into_iter().min()
    }

    /// The whole timeline, with `inputs`, `state` and `composing`.
    pub(crate) fn whole(
        &self,
        session: &Session,
        inputs: Vec<InputPrompt>,
        state: TurnState,
        composing: Composing,
    ) -> SessionTimeline {
        let change = self.change(
            session,
            Changed {
                rows: 0,
                truncated: None,
                turns: 0,
            },
        );
        SessionTimeline {
            rows: change.rows,
            turns: change.turns,
            inputs,
            state,
            composing,
            earlier: self.earlier,
            bot_chat: change.bot_chat,
        }
    }

    /// The entries the rows stand on: `session`'s, or while the daemon
    /// replays it, those the rows were built from.
    pub(crate) fn entries<'a>(&'a self, session: &'a Session) -> &'a [Entry] {
        self.shown.as_deref().unwrap_or(session.entries())
    }

    /// The rows and turns `changed` names, as records.
    pub(crate) fn change(&self, session: &Session, changed: Changed) -> TimelineChange {
        let entries = self.entries(session);
        let rows = self.timeline.rows();
        let turns = changed.turns..self.timeline.turns().len();
        TimelineChange {
            rows_from: index(changed.rows),
            rows: rows
                .iter()
                .enumerate()
                .skip(changed.rows)
                .map(|(at, row)| TimelineRow::of(row, &rows[..at], entries, self.base, &self.names))
                .collect(),
            truncated_entry: changed.truncated.map(|ix| index(self.base + ix)),
            turns_from: index(changed.turns),
            turns: turns.map(|turn| self.turn(turn, entries)).collect(),
            bot_chat: self.bot_chat(session),
        }
    }

    /// When the running turn began, while one runs, as [`Self::sync`]
    /// last timed it.
    pub(crate) fn running_since(&self) -> Option<TurnInstant> {
        self.clock.running_since()
    }

    /// Where `session`'s turn stands, with the turn that runs, as
    /// [`Self::sync`] last timed it. A busy session's turn is timed once
    /// synced; before, as while an attach replays, it reads as idle.
    pub(crate) fn state(&self, session: &Session) -> TurnState {
        let running = self.clock.running_since().map(|since| RunningTurn {
            key: session
                .running_turn()
                .cloned()
                .map(crate::TurnKey)
                .map(std::sync::Arc::new),
            index: self
                .clock
                .running_turn()
                .filter(|&turn| turn < self.timeline.turns().len())
                .map(index),
            since: since.wall(),
            delay: session.delay().map(|delay| match delay {
                Delay::Queued => TurnDelay::Queued,
                Delay::Compacting => TurnDelay::Compacting,
                Delay::Retrying { reason, until } => TurnDelay::Retrying {
                    reason,
                    until: until.map(TurnInstant::wall),
                },
            }),
        });
        match (session.state(), running) {
            (RunState::Running, Some(turn)) => TurnState::Running { turn },
            (RunState::NeedsAction, Some(turn)) => TurnState::NeedsYou { turn },
            (RunState::Idle | RunState::Running | RunState::NeedsAction, _) => TurnState::Idle,
            (RunState::Cancelled, _) => TurnState::Cancelled,
            (RunState::Failed(message) | RunState::Unauthenticated(message), _) => {
                TurnState::Failed {
                    message: message.clone(),
                }
            }
            (RunState::NotRestored(message), _) => TurnState::NotRestored {
                title: format!(
                    "{} couldn't restore this conversation",
                    (session.engine().runtime()).map_or("Its runtime", rho_ui_core::Runtime::name)
                ),
                message: message.clone(),
            },
        }
    }

    fn turn(&self, turn: usize, entries: &[Entry]) -> Turn {
        let working = self.timeline.working(turn);
        Turn {
            rows: span(self.timeline.turn_rows(turn)),
            pinned: working
                .clone()
                .into_iter()
                .flatten()
                .filter(|&row| !self.timeline.folds_in_working(turn, row, entries))
                .map(index)
                .collect(),
            working: working.map(span),
            took: self
                .clock
                .is_finished(turn)
                .then(|| self.timeline.worked(turn, entries))
                .flatten(),
        }
    }
}
