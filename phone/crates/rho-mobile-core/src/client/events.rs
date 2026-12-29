//! News and finished work in the ordinary transcript, not the bot's chat.

use rho_ui_core::{summary, told, Entry, Row, Summary};

use super::{conversation::Ordinary, Client};

impl Client {
    /// Requests for the person on this exact child. A waiting child can have
    /// no question text of its own, as when the request is a subagent’s.
    pub fn agent_questions(&self, machine: &str, child: &str) -> Option<Vec<String>> {
        super::lock(&self.inner.machines)
            .sessions
            .agent_questions(machine, child)
    }

    /// The items still current in this notice. An empty set means a later
    /// update replaced it; None leaves notices outside news alone.
    pub fn current_news(&self, machine: &str, session: &str, entry: u32) -> Option<Vec<usize>> {
        let link = self.inner.machine(machine).ok()?;
        let mut state = link.state();
        let open = state.open(session).ok()?;
        let timeline = open.transcript.ordinary()?;
        let entries = open.transcript.entries(&open.session);
        let ix = usize::try_from(open.transcript.entry_index(entry)?).ok()?;
        let row = timeline.row_of(ix)?;
        let grouping = told::Grouping {
            timeline,
            plain_chat: false,
            tells_ends: true,
            view: &Ordinary,
        };
        let own = grouping.told(row, entries)?;
        if own.news.is_empty() {
            return None;
        }
        Some(
            grouping
                .scope(row, entries)
                .blocks
                .into_values()
                .flat_map(|block| block.news)
                .filter(|item| item.entry == ix)
                .map(|item| item.item)
                .collect(),
        )
    }

    /// A bot shares a seam with its chat, never the model's summary.
    pub fn handoff_summary(&self, machine: &str, session: &str, entry: u32) -> Option<String> {
        let link = self.inner.machine(machine).ok()?;
        let mut state = link.state();
        let open = state.open(session).ok()?;
        open.transcript.ordinary()?;
        let ix = usize::try_from(open.transcript.entry_index(entry)?).ok()?;
        let Entry::Handoff(handoff) = open.transcript.entries(&open.session).get(ix)? else {
            return None;
        };
        handoff.moves.summary.clone()
    }

    /// Count files and calls once across the separate runs in a finished turn.
    pub fn work_summary(&self, machine: &str, session: &str, entry: u32) -> Option<Summary> {
        let link = self.inner.machine(machine).ok()?;
        let mut state = link.state();
        let open = state.open(session).ok()?;
        let timeline = open.transcript.ordinary()?;
        let ix = usize::try_from(open.transcript.entry_index(entry)?).ok()?;
        let turn = timeline.turn_of(timeline.row_of(ix)?)?;
        let work = timeline.working(turn)?;
        let Row::Work(last) = timeline.rows().get(work.end.checked_sub(1)?)? else {
            return None;
        };
        let entries = open.transcript.entries(&open.session);
        Some(summary(entries.get(ix..last.end)?))
    }
}
