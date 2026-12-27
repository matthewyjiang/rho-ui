//! A transcript's rows and turns. A user message, a reply, a notice, a
//! compaction, a handoff, a surface or a child's card is a row of its own,
//! but for a result its child's card shows, which has none, and which work
//! goes on across; each run of tool calls and thoughts between them is one
//! work row, which a UI draws as a single line that expands. A surface's
//! row comes right after the work row its `ui` call ends, and lies within
//! its turn's working: a UI that folds the working keeps the surface
//! showing. Each prompt starts a turn, as does each turn the daemon began
//! itself ([`Entry::Wake`]); a UI can fold a turn's working once it
//! finishes.

use std::{collections::HashSet, ops::Range, path::Path, time::Duration};

use chrono::{DateTime, Utc};

use crate::{CutShort, Entry, Message, SessionId, ToolCall, ToolKind, ToolStatus};

/// An entry a work row holds.
#[derive(Clone, Copy, Debug)]
pub enum Step<'a> {
    /// The agent's visible reasoning.
    Thought(&'a Message),
    /// A tool call.
    Tool(&'a ToolCall),
}

impl Entry {
    /// The entry as a work step, if it is one. A call that posts in a
    /// bot's channel is none, nor is one that said something to another
    /// session: what they say shows by itself.
    pub fn as_step(&self) -> Option<Step<'_>> {
        match self {
            Entry::Thought(thought) => Some(Step::Thought(thought)),
            Entry::Tool(tool) => {
                (tool.post().is_none() && tool.sent().is_none()).then_some(Step::Tool(tool))
            }
            Entry::User(_)
            | Entry::Agent(_)
            | Entry::Notice(_)
            | Entry::Compaction(_)
            | Entry::Handoff(_)
            | Entry::Surface(_)
            | Entry::Child(_)
            | Entry::Wake(_) => None,
        }
    }
}

/// One transcript row: entry indices into the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// A user message, a reply, a notice, a compaction, a handoff, a
    /// surface, a child's card, or a turn's wake.
    Message(usize),
    /// Consecutive tool calls and thoughts, with any result between them
    /// that its child's card shows, which has no row.
    Work(Range<usize>),
}

impl Row {
    fn start(&self) -> usize {
        match self {
            Row::Message(ix) => *ix,
            Row::Work(entries) => entries.start,
        }
    }
}

/// The rows for a session's entries, kept up to date as entries arrive.
#[derive(Debug, Default)]
pub struct Timeline {
    rows: Vec<Row>,
    /// Each turn's prompt, as a row index, in order.
    turns: Vec<usize>,
    /// Entries already placed in a row.
    seen: usize,
    /// The entries placed in none, in order: results their children's
    /// cards show, and messages the line of their turn's first one shows.
    /// Work before and after one is one row.
    rowless: Vec<usize>,
}

/// What [`Timeline::sync`] changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Synced {
    /// The last row took new entries, so its height changed.
    pub grew: Option<usize>,
    /// Rows added at the end.
    pub added: usize,
}

impl Timeline {
    /// Places entries added since the last call. Entries are appended or
    /// changed in place, so only the last row can grow; see
    /// [`Self::truncate`] for those that go.
    pub fn sync(&mut self, entries: &[Entry]) -> Synced {
        let before = self.rows.len();
        let mut grew = None;
        for (ix, entry) in entries.iter().enumerate().skip(self.seen) {
            let is_absorbed = matches!(entry, Entry::Notice(notice) if notice.is_absorbed());
            if is_absorbed || (entry.sent_to().is_some() && self.has_line(entries)) {
                self.rowless.push(ix);
                continue;
            }
            let rowless = &self.rowless;
            match self.rows.last_mut() {
                Some(Row::Work(run))
                    if is_work(entry)
                        && (run.end..ix).all(|gap| rowless.binary_search(&gap).is_ok()) =>
                {
                    run.end = ix + 1;
                    // A row added in this call is counted as added instead.
                    if self.rows.len() == before {
                        grew = Some(before - 1);
                    }
                }
                _ if is_work(entry) => self.rows.push(Row::Work(ix..ix + 1)),
                _ => {
                    if matches!(entry, Entry::User(_) | Entry::Wake(_)) {
                        self.turns.push(self.rows.len());
                    }
                    self.rows.push(Row::Message(ix));
                }
            }
        }
        self.seen = entries.len();
        Synced {
            grew,
            added: self.rows.len() - before,
        }
    }

    /// Whether the newest turn has the line of the messages it sent to other
    /// sessions, which stands where the first went and takes the rest.
    fn has_line(&self, entries: &[Entry]) -> bool {
        let turn = self.turns.last().copied().unwrap_or_default();
        self.rows[turn..]
            .iter()
            .any(|row| matches!(row, Row::Message(ix) if entries[*ix].sent_to().is_some()))
    }

    /// The sessions that the messages of the line at `row` went to, each once,
    /// in the order they were first sent one.
    pub fn sent_to<'a>(&self, row: usize, entries: &'a [Entry]) -> Vec<&'a SessionId> {
        let run = match self.turn_of(row) {
            Some(turn) => self.entries_of(turn..turn + 1),
            None => 0..self.entries_of(0..0).start,
        };
        let mut to = Vec::new();
        for session in entries[run].iter().filter_map(Entry::sent_to) {
            if !to.contains(&session) {
                to.push(session);
            }
        }
        to
    }

    /// Forgets the rows of entries from `from` on, as when entries there
    /// went or moved; [`Self::sync`] then places what is there now.
    /// Returns how many rows are left. Turns opened by forgotten rows go
    /// too.
    pub fn truncate(&mut self, from: usize) -> usize {
        if from < self.seen {
            while let Some(row) = self.rows.last_mut() {
                if row.start() >= from {
                    self.rows.pop();
                    continue;
                }
                if let Row::Work(run) = row {
                    run.end = run.end.min(from);
                }
                break;
            }
            let rows = self.rows.len();
            self.turns.retain(|&prompt| prompt < rows);
            self.rowless.retain(|&ix| ix < from);
            self.seen = from;
        }
        self.rows.len()
    }

    /// Every row, in order.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Each turn's prompt row, oldest first.
    pub fn turns(&self) -> &[usize] {
        &self.turns
    }

    /// The turn row `row` belongs to; rows before the first prompt have none.
    pub fn turn_of(&self, row: usize) -> Option<usize> {
        self.turns
            .partition_point(|&prompt| prompt <= row)
            .checked_sub(1)
    }

    /// The entry that opens `turn`, as its first row: its prompt, a steer,
    /// or the wake of a turn rho began itself ([`Entry::Wake`]).
    #[must_use]
    pub fn opener<'a>(&self, turn: usize, entries: &'a [Entry]) -> Option<&'a Entry> {
        let row = *self.turns.get(turn)?;
        let Row::Message(ix) = self.rows.get(row)? else {
            return None;
        };
        entries.get(*ix)
    }

    /// The rows of `turn`, its prompt included.
    pub fn turn_rows(&self, turn: usize) -> Range<usize> {
        let end = self.turns.get(turn + 1).copied().unwrap_or(self.rows.len());
        self.turns.get(turn).map_or(end..end, |&prompt| prompt..end)
    }

    /// A turn's working, which a UI folds once the turn finishes: the rows
    /// after its prompt through its last tool call or thought. What follows,
    /// such as the answer and any notices, stays out. A turn with no work
    /// has nothing to fold.
    pub fn working(&self, turn: usize) -> Option<Range<usize>> {
        let rows = self.turn_rows(turn);
        let first = rows.start + 1;
        let last = self
            .rows
            .get(first..rows.end)?
            .iter()
            .rposition(|row| matches!(row, Row::Work(_)))?;
        Some(first..first + last + 1)
    }

    /// How long `turn` worked, by the daemon's clock: from when it began, as
    /// its prompt or wake says, to the last time the daemon sent of its
    /// replies, thoughts or calls, or to when it ended, if this client saw
    /// that or the daemon says how long the turn ran. Live and replayed alike,
    /// whoever began the turn and whichever client watched it.
    /// `None` when the daemon said no time for its start, as one from before
    /// it timed its events does in a replay.
    #[must_use]
    pub fn worked(&self, turn: usize, entries: &[Entry]) -> Option<Duration> {
        let opener = self.opener(turn, entries)?;
        let began = opener.began()?;
        let end = opener.end();
        let took = |until: DateTime<Utc>| (until - began).to_std().unwrap_or_default();
        if let Some(at) = end.and_then(|end| end.at) {
            return Some(took(at));
        }
        let rows = self.rows.get(self.turn_rows(turn))?;
        let until = rows
            .iter()
            .flat_map(|row| match row {
                Row::Message(ix) => *ix..*ix + 1,
                Row::Work(run) => run.clone(),
            })
            .filter_map(|ix| entries.get(ix)?.worked_until())
            .max()
            // One cut short out of sight, before any output: when, no one
            // says.
            .or_else(|| end.is_none_or(|end| end.cut.is_none()).then_some(began))?;
        Some(took(until))
    }

    /// Why `turn` ended short of its answer, if it did and the session
    /// knows: it saw the turn end, or the daemon's replay said so. A rho from
    /// before 3.33 says so of the latest turn alone.
    #[must_use]
    pub fn cut_short<'a>(&self, turn: usize, entries: &'a [Entry]) -> Option<&'a CutShort> {
        self.opener(turn, entries)?.end()?.cut.as_ref()
    }

    /// Whether the model ended `turn` with its answer, if only an empty one.
    #[must_use]
    pub fn is_answered(&self, turn: usize, entries: &[Entry]) -> bool {
        let end = self.opener(turn, entries).and_then(Entry::end);
        end.is_some_and(|end| end.answered && end.cut.is_none())
    }

    /// The turns here that are one turn of the daemon's with `turn`: a
    /// steer opens its own here, but joins the one that runs. Only the last
    /// has the end ([`Self::cut_short`], [`Self::is_answered`]), if this
    /// client knows of it.
    #[must_use]
    pub fn joined(&self, turn: usize, entries: &[Entry]) -> Range<usize> {
        let ended = |turn: &usize| {
            self.opener(*turn, entries)
                .is_some_and(|opener| opener.end().is_some())
        };
        let start = (0..turn).rev().find(ended).map_or(0, |before| before + 1);
        let last = (turn..self.turns.len()).find(ended);
        start..last.map_or(self.turns.len(), |last| last + 1)
    }

    /// The entries of `turns`, from what opens the first to the end of the
    /// last.
    #[must_use]
    pub fn entries_of(&self, turns: Range<usize>) -> Range<usize> {
        let opens = |turn: usize| Some(self.rows.get(*self.turns.get(turn)?)?.start());
        let end = opens(turns.end).unwrap_or(self.seen);
        opens(turns.start).unwrap_or(end)..end
    }

    /// Whether `row` of `turn` folds behind the turn's line once the
    /// turn ends: it lies in the turn's [`Self::working`]. A
    /// compaction or a handoff stays out, as the model sees what came
    /// before it only as a summary, which matters after the turn too; so
    /// does a child's card, as the child goes on after the turn, a
    /// surface, which stays usable, and what a bot said in its channel.
    #[must_use]
    pub fn folds_in_working(&self, turn: usize, row: usize, entries: &[Entry]) -> bool {
        let stays = matches!(
            self.rows.get(row),
            Some(Row::Message(entry))
                if matches!(
                    entries.get(*entry),
                    Some(
                        Entry::Compaction(_)
                            | Entry::Handoff(_)
                            | Entry::Child(_)
                            | Entry::Surface(_)
                            | Entry::Tool(_)
                    )
                )
        );
        self.working(turn).is_some_and(|rows| rows.contains(&row)) && !stays
    }

    /// The row holding entry `ix`; none for one that has no row, as a
    /// result its child's card shows.
    pub fn row_of(&self, ix: usize) -> Option<usize> {
        let after = self.rows.partition_point(|row| row.start() <= ix);
        let row = after.checked_sub(1).filter(|_| ix < self.seen)?;
        let holds = match &self.rows[row] {
            Row::Message(entry) => *entry == ix,
            Row::Work(entries) => entries.contains(&ix),
        };
        (holds && self.rowless.binary_search(&ix).is_err()).then_some(row)
    }
}

fn is_work(entry: &Entry) -> bool {
    entry.as_step().is_some()
}

/// Whether a tool call reads as thinking rather than an action.
fn is_thinking(tool: &ToolCall) -> bool {
    tool.kind() == ToolKind::Think
}

/// A finished work row in one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// As T3 Code words it: "Ran 3 commands and read 2 files".
    pub text: String,
    /// The first kind of action named, for an icon; `None` for thoughts.
    pub lead: Option<Lead>,
}

/// A kind of action a [`Summary`] names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lead {
    /// Working with other sessions: calls that name the session they acted
    /// on ([`ToolCall::session`]), counted by session.
    Sessions,
    /// Tool calls of a kind, counted by call; reads by the file each names,
    /// a read that names none as a file of its own.
    Tool(ToolKind),
}

impl Lead {
    /// The kind of action `tool` is.
    pub fn of(tool: &ToolCall) -> Self {
        match tool.session() {
            Some(_) => Self::Sessions,
            None => Self::Tool(tool.kind()),
        }
    }
}

/// Sums up a run of steps, as a work row or a finished turn's line says it.
/// Names the first two kinds of action in a fixed order (sessions,
/// subagents, edits, commands, reads, searches, fetches, others), and says
/// "and more" for the rest; thoughts alone are "Thought (×2)". The calls that
/// name a session count once per session they name, as "worked with 2
/// sessions": a lead prompts and waits on the same worker; those of a
/// subagent once per run. Reads count once per file, as "read 1 file" for
/// three reads of one; edits count by call, as "made 4 edits" for four of one
/// file.
pub fn summary(entries: &[Entry]) -> Summary {
    let mut counts = [0usize; ORDER.len()];
    let mut counted = HashSet::new();
    let mut thoughts = 0;
    for step in entries.iter().filter_map(Entry::as_step) {
        match step {
            Step::Tool(tool) if is_thinking(tool) => thoughts += 1,
            Step::Tool(tool) => {
                if Unit::of(tool).is_some_and(|unit| !counted.insert(unit)) {
                    continue;
                }
                counts[Kind::of(tool).slot()] += 1;
            }
            Step::Thought(_) => thoughts += 1,
        }
    }
    let Some(lead) = counts.iter().position(|&count| count > 0) else {
        let text = match thoughts {
            0 | 1 => "Thought".to_owned(),
            n => format!("Thought (×{n})"),
        };
        return Summary { text, lead: None };
    };
    let mut kinds = counts
        .iter()
        .enumerate()
        .filter(|(_, count)| **count > 0)
        .map(|(ix, &count)| phrase(ix, count));
    let mut line = match (kinds.next(), kinds.next(), kinds.next()) {
        (Some(a), Some(b), Some(_)) => format!("{a}, {b}, and more"),
        (Some(a), Some(b), None) => format!("{a} and {b}"),
        (one, ..) => one.unwrap_or_default(),
    };
    if let Some(first) = line.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    Summary {
        text: line,
        lead: Some(ORDER[lead].0.lead()),
    }
}

/// What [`summary`] counts a call once per, where it isn't per call.
#[derive(PartialEq, Eq, Hash)]
enum Unit<'a> {
    /// The session the call acted on.
    Session(&'a SessionId),
    /// The subagent's run it started.
    Run(&'a str),
    /// The file a read names.
    File(&'a Path),
}

impl<'a> Unit<'a> {
    fn of(tool: &'a ToolCall) -> Option<Self> {
        match (tool.session(), tool.subagent()) {
            (Some(session), _) => Some(Self::Session(session)),
            (None, Some(run)) => Some(Self::Run(run)),
            (None, None) => tool.file().map(Self::File),
        }
    }
}

/// A kind of action [`summary`] counts by itself.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Calls that started a subagent.
    Subagents,
    Of(Lead),
}

impl Kind {
    fn of(tool: &ToolCall) -> Self {
        match tool.subagent() {
            Some(_) => Self::Subagents,
            None => Self::Of(Lead::of(tool)),
        }
    }

    /// What [`Lead::of`] says of its calls.
    fn lead(self) -> Lead {
        match self {
            Self::Subagents => Lead::Tool(ToolKind::Other),
            Self::Of(lead) => lead,
        }
    }

    /// Its place in [`ORDER`]; a tool kind that doesn't name counts as
    /// another tool.
    fn slot(self) -> usize {
        ORDER
            .iter()
            .position(|(known, ..)| *known == self)
            .unwrap_or(ORDER.len() - 1)
    }
}

/// The kinds of action in the order [`summary`] names them, each with its
/// verb and what it counts.
const ORDER: [(Kind, &str, &str); 8] = [
    (Kind::Of(Lead::Sessions), "worked with", "session"),
    (Kind::Subagents, "started", "subagent"),
    // Calls, not files: four edits of one file are "made 4 edits".
    (Kind::Of(Lead::Tool(ToolKind::Edit)), "made", "edit"),
    (Kind::Of(Lead::Tool(ToolKind::Execute)), "ran", "command"),
    // Files: three reads of one file are "read 1 file".
    (Kind::Of(Lead::Tool(ToolKind::Read)), "read", "file"),
    (
        Kind::Of(Lead::Tool(ToolKind::Search)),
        "searched code",
        "time",
    ),
    (Kind::Of(Lead::Tool(ToolKind::Fetch)), "fetched", "page"),
    (Kind::Of(Lead::Tool(ToolKind::Other)), "used", "tool"),
];

fn phrase(slot: usize, count: usize) -> String {
    match ORDER[slot] {
        // "Once" says nothing more.
        (Kind::Of(Lead::Tool(ToolKind::Search)), verb, _) if count == 1 => verb.to_owned(),
        (_, verb, noun) => format!("{verb} {count} {}", plural(count, noun)),
    }
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        noun.to_owned()
    } else {
        format!("{noun}s")
    }
}

/// How the worst-ended tool call in `entries` ended, if any ended badly:
/// [`ToolStatus::Failed`] when one failed, else [`ToolStatus::Cancelled`]
/// when a cancel stopped one.
pub fn worst_ending(entries: &[Entry]) -> Option<ToolStatus> {
    let any = |status: ToolStatus| {
        entries
            .iter()
            .any(|entry| matches!(entry, Entry::Tool(tool) if tool.status() == status))
    };
    [ToolStatus::Failed, ToolStatus::Cancelled]
        .into_iter()
        .find(|&status| any(status))
}

/// A thought in one line: its bold heading if it opens with one, else its
/// first sentence, without Markdown marks.
pub fn thought_line(text: &str) -> String {
    let text = text.trim_start();
    if let Some(heading) = text
        .strip_prefix("**")
        .and_then(|rest| rest.split_once("**"))
        .map(|(heading, _)| heading.trim())
        .filter(|heading| !heading.is_empty())
    {
        return heading.to_owned();
    }
    let line = text.lines().next().unwrap_or_default();
    let line = line.trim_start_matches(['#', '-', '*', '>', ' ']);
    let sentence = line
        .match_indices(['.', '?', '!'])
        .find(|(at, _)| line[at + 1..].starts_with(' '))
        .map_or(line, |(at, _)| &line[..=at]);
    sentence.replace(['*', '`'], "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Session, SessionId, SessionUpdate};

    /// A session built from daemon events: `("tool", kind)`, `("read",
    /// path)` for a read whose location is `path`,
    /// `("session", id)` for a finished call that names session `id`,
    /// `("thought", text)`, `("agent", text)`, `("notice", text)`,
    /// `("card", title)`, `("user", text)`, or `("runs", "")` and
    /// `("answered", text)` for the daemon's turn beginning and ending.
    fn entries(script: &[(&str, &str)]) -> Vec<Entry> {
        let timed: Vec<_> = script
            .iter()
            .map(|&(what, text)| (what, text, None))
            .collect();
        timed_entries(&timed)
    }

    /// [`entries`], each event at its time, in seconds, if it has one.
    fn timed_entries(script: &[(&str, &str, Option<i64>)]) -> Vec<Entry> {
        let mut session = Session::following(SessionId::from("s"));
        for (n, (what, text, at)) in script.iter().enumerate() {
            let event = match *what {
                "tool" => serde_json::json!({"type": "tool_call",
                    "id": format!("t{n}"), "title": "x", "kind": text}),
                "read" => serde_json::json!({"type": "tool_call",
                    "id": format!("t{n}"), "title": "x", "kind": "read",
                    "locations": [{"path": text}]}),
                "session" => serde_json::json!({"type": "tool_call",
                    "id": format!("t{n}"), "title": "x", "kind": "other", "status": "completed",
                    "content": [{"type": "session", "session": text}]}),
                "agent run" => serde_json::json!({"type": "tool_call",
                    "id": format!("t{n}"), "title": "x", "kind": "other", "status": "completed",
                    "content": [{"type": "subagent", "run": text}]}),
                "thought" => serde_json::json!({"type": "thought_chunk",
                    "message": format!("m{n}"), "text": text}),
                "runs" => serde_json::json!({"type": "state", "state": "running",
                    "turn": "t"}),
                "answered" => serde_json::json!({"type": "turn_ended", "turn": "t",
                    "outcome": {"type": "answered", "text": text, "stop": "end_turn"}}),
                "notice" => serde_json::json!({"type": "notice", "text": text}),
                "card" => serde_json::json!({"type": "card", "title": text,
                    "markdown": "", "plain": "", "tone": "neutral"}),
                "agent" => serde_json::json!({"type": "agent_message_chunk",
                    "message": format!("m{n}"), "text": text}),
                _ => serde_json::json!({"type": "user_message",
                    "message": format!("m{n}"), "content": [{"type": "text", "text": text}]}),
            };
            session.apply(SessionUpdate {
                seq: rho_protocol::Seq(0),
                event: serde_json::from_value(event).expect("the script is a valid event"),
                at: at.and_then(|secs| chrono::DateTime::from_timestamp(secs, 0)),
                notification: None,
                after_entry: None,
                origin: None,
            });
        }
        session.entries().to_vec()
    }

    /// A turn works from its prompt, or the result its wake delivered, to
    /// the model's last output, by the daemon's times: a notice or a card
    /// after it, which may come long after and wake nothing, doesn't
    /// stretch it or the next.
    #[test]
    fn a_turn_works_from_its_opening_to_its_last_output() {
        let entries = timed_entries(&[
            ("user", "go", Some(0)),
            ("thought", "hmm", Some(2)),
            ("tool", "read", Some(4)),
            ("agent", "done", Some(9)),
            ("notice", "settings changed", Some(600)),
            ("card", "Queued", Some(1800)),
            ("card", "Done", Some(3600)),
            ("thought", "reading", Some(3605)),
            ("agent", "ok", Some(3612)),
        ]);
        let mut timeline = Timeline::default();
        let _ = timeline.sync(&entries);
        let secs = Duration::from_secs;
        assert_eq!(timeline.worked(0, &entries), Some(secs(9)));
        assert_eq!(timeline.worked(1, &entries), Some(secs(12)), "the wake's");
        assert!(matches!(timeline.opener(0, &entries), Some(Entry::User(_))));
        assert!(matches!(timeline.opener(1, &entries), Some(Entry::Wake(_))));
    }

    #[test]
    fn runs_of_tools_and_thoughts_become_one_row_that_grows() {
        let mut timeline = Timeline::default();
        let mut script = vec![("user", "go"), ("thought", "hmm"), ("tool", "read")];
        let synced = timeline.sync(&entries(&script));
        assert_eq!(
            synced,
            Synced {
                grew: None,
                added: 2
            }
        );
        assert_eq!(timeline.rows(), [Row::Message(0), Row::Work(1..3)]);

        script.push(("tool", "execute"));
        let synced = timeline.sync(&entries(&script));
        assert_eq!(
            synced,
            Synced {
                grew: Some(1),
                added: 0
            },
            "the run grows"
        );

        script.extend([("agent", "done"), ("tool", "edit")]);
        timeline.sync(&entries(&script));
        assert_eq!(
            timeline.rows(),
            [
                Row::Message(0),
                Row::Work(1..4),
                Row::Message(4),
                Row::Work(5..6)
            ]
        );
        assert_eq!(timeline.row_of(3), Some(1));
        assert_eq!(timeline.row_of(5), Some(3));
        assert_eq!(timeline.row_of(6), None);
    }

    fn summary_text(entries: &[Entry]) -> String {
        summary(entries).text
    }

    #[test]
    fn turns_split_at_prompts_and_their_working_stops_at_the_reply() {
        let script = [
            ("user", "one"),
            ("thought", "a"),
            ("agent", "looking"),
            ("tool", "read"),
            ("agent", "answer"),
            ("user", "two"),
            ("agent", "just a reply"),
            ("user", "three"),
            ("tool", "execute"),
            ("user", "four"),
            ("tool", "read"),
            ("agent", "answer"),
            ("notice", "Context compacted"),
        ];
        let entries = entries(&script);
        let mut timeline = Timeline::default();
        let _ = timeline.sync(&entries);
        // Rows: prompt, work, commentary, work, answer, prompt, reply,
        // prompt, work, prompt, work, answer, notice.
        assert_eq!(timeline.turns(), [0, 5, 7, 9]);
        assert_eq!(timeline.turn_of(4), Some(0));
        assert_eq!(timeline.turn_of(7), Some(2));
        assert_eq!(timeline.turn_rows(1), 5..7);
        assert_eq!(timeline.working(0), Some(1..4), "the answer stays out");
        assert_eq!(timeline.working(1), None, "a reply alone");
        assert_eq!(
            timeline.working(2),
            Some(8..9),
            "no final reply: every row after the prompt"
        );
        assert_eq!(
            timeline.working(3),
            Some(10..11),
            "a notice after the answer leaves the answer out"
        );
        assert_eq!(timeline.working(4), None, "no such turn");
    }

    #[test]
    fn summaries_name_two_kinds_and_more() {
        let tools = |kinds: &[&'static str]| {
            entries(&kinds.iter().map(|kind| ("tool", *kind)).collect::<Vec<_>>())
        };
        assert_eq!(summary_text(&tools(&["read"])), "Read 1 file");
        assert_eq!(
            summary_text(&tools(&["edit"; 4])),
            "Made 4 edits",
            "edits count by call, as four of one file are"
        );
        assert_eq!(
            summary_text(&entries(&[
                ("read", "/w/src/a.rs"),
                ("read", "/w/./src/a.rs"),
                ("read", "/w/src/b/../a.rs"),
            ])),
            "Read 1 file",
            "reads count by the file they name, however it is written"
        );
        assert_eq!(
            summary_text(&tools(&["read", "execute", "execute", "read"])),
            "Ran 2 commands and read 2 files",
            "a read that names no file, as an MCP tool's, counts as a file of its own"
        );
        assert_eq!(
            summary_text(&tools(&["fetch", "search", "edit", "read", "other"])),
            "Made 1 edit, read 1 file, and more"
        );
        assert_eq!(
            summary_text(&entries(&[
                ("thought", "a"),
                ("tool", "read"),
                ("thought", "b")
            ])),
            "Read 1 file",
            "thoughts aren't actions"
        );
        assert_eq!(summary_text(&entries(&[("thought", "a")])), "Thought");
        assert_eq!(
            summary(&tools(&["read", "edit"])).lead,
            Some(Lead::Tool(ToolKind::Edit))
        );
        assert_eq!(summary(&entries(&[("thought", "a")])).lead, None);
        let lead = entries(&[
            ("session", "w1"),
            ("tool", "other"),
            ("session", "w1"),
            ("session", "w2"),
            ("tool", "read"),
        ]);
        assert_eq!(
            summary_text(&lead),
            "Worked with 2 sessions, read 1 file, and more",
            "sessions count once each, ahead of every other kind"
        );
        assert_eq!(summary(&lead).lead, Some(Lead::Sessions));
        assert_eq!(
            summary_text(&entries(&[("thought", "a"), ("tool", "think")])),
            "Thought (×2)"
        );
        assert_eq!(summary_text(&tools(&["search"])), "Searched code");
        assert_eq!(
            summary_text(&tools(&["search", "search"])),
            "Searched code 2 times"
        );
        let subagents = entries(&[("tool", "edit"), ("agent run", "r1"), ("agent run", "r2")]);
        assert_eq!(
            summary_text(&subagents),
            "Started 2 subagents and made 1 edit"
        );
    }

    /// A steer opens a turn here, but it is the daemon's one that ran on.
    #[test]
    fn a_steer_joins_the_turn_that_ran() {
        let entries = entries(&[
            ("runs", ""),
            ("user", "one"),
            ("agent", "looking"),
            ("user", "a steer"),
            ("answered", "done"),
            ("runs", ""),
            ("user", "two"),
            ("agent", "still at it"),
            ("user", "another steer"),
        ]);
        let mut timeline = Timeline::default();
        let _ = timeline.sync(&entries);
        assert_eq!(timeline.joined(0, &entries), 0..2);
        assert_eq!(timeline.joined(1, &entries), 0..2);
        assert_eq!(timeline.joined(2, &entries), 2..4, "it runs");
        let of_two = &entries[timeline.entries_of(2..4)];
        assert_eq!(of_two.len(), 3);
        assert!(matches!(&of_two[0], Entry::User(message) if message.text() == "two"));
    }

    #[test]
    fn a_thought_line_is_its_heading_or_first_sentence() {
        assert_eq!(
            thought_line("**Finding the walker**\n\nIt is in src."),
            "Finding the walker"
        );
        assert_eq!(
            thought_line("The `walk` fn is slow. It copies."),
            "The walk fn is slow."
        );
        assert_eq!(thought_line("- v1.2 looks fine\nmore"), "v1.2 looks fine");
    }
}
