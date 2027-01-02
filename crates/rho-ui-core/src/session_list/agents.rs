//! What a session's Agents list holds: its parts, in order, and which part
//! each session it started falls in ([`Stage`]).

use std::collections::{HashMap, HashSet};

use crate::{PullRequestState, SessionKey};

use super::{Kind, LeadTree, Row, SessionList, Status, Stream};

/// How far a session's agent has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    /// It waits for the user, or can't go on without them.
    NeedsYou,
    /// It goes on without the user, or is still to be finished.
    InProgress,
    /// A subagent's run is over, or a session does nothing more and its PR
    /// merged or closed, or it is at rest with none; and so has all under it.
    Finished,
}

impl Stage {
    /// Every stage, in the order they show.
    pub const ALL: [Self; 3] = [Self::NeedsYou, Self::InProgress, Self::Finished];

    /// What a session's `status` and its `pr` come to, by itself. Whether it
    /// needs the user is as the sidebar says, and one that works, waits,
    /// watches, asks or is queued is in progress, whatever its PR says. The
    /// PR decides only for one that does nothing more by itself: it is
    /// finished unless the PR is still open, or its last turn failed with
    /// none merged or closed, as its work isn't done.
    fn own(status: Option<Status>, pr: Option<PullRequestState>) -> Self {
        let pr_ended =
            pr.map(|pr| matches!(pr, PullRequestState::Merged | PullRequestState::Closed));
        match status {
            Some(Status::NeedsYou(_) | Status::CantRestore) => Self::NeedsYou,
            Some(Status::Ended(_)) => Self::Finished,
            Some(Status::Failed) if pr_ended == Some(true) => Self::Finished,
            Some(Status::Done) | None if pr_ended != Some(false) => Self::Finished,
            Some(
                Status::Working(_)
                | Status::Asking
                | Status::Background
                | Status::Watching
                | Status::Queued(_)
                | Status::Failed
                | Status::Done,
            )
            | None => Self::InProgress,
        }
    }
}

/// The [`Stage`] of every session another started, as of one draw.
#[derive(Debug, Default)]
pub struct Stages<'a>(HashMap<&'a SessionKey, Stage>);

impl Stages<'_> {
    /// Session `id`'s stage; finished for one that no session started.
    pub fn of(&self, id: &SessionKey) -> Stage {
        self.0.get(id).copied().unwrap_or(Stage::Finished)
    }
}

/// A part of an Agents list, in the order they show: a [`Stage`]'s agents, a
/// lead's workstreams, the leads it started, or a bot's channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentsPart {
    /// What waits for the user.
    NeedsYou,
    /// A lead's workstreams, each over its workers.
    Workstreams,
    /// Agents that go on without the user.
    InProgress,
    /// The leads it started.
    Leads,
    /// A bot's channels, which are never finished.
    Channels,
    /// Finished agents and workstreams.
    Finished,
}

impl AgentsPart {
    /// Every part, in the order they show.
    const ALL: [Self; 6] = [
        Self::NeedsYou,
        Self::Workstreams,
        Self::InProgress,
        Self::Leads,
        Self::Channels,
        Self::Finished,
    ];

    /// What heads it.
    pub fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Workstreams => "Workstreams",
            Self::InProgress => "In progress",
            Self::Leads => "Leads",
            Self::Channels => "Channels",
            Self::Finished => "Finished",
        }
    }
}

impl From<Stage> for AgentsPart {
    fn from(stage: Stage) -> Self {
        match stage {
            Stage::NeedsYou => Self::NeedsYou,
            Stage::InProgress => Self::InProgress,
            Stage::Finished => Self::Finished,
        }
    }
}

/// What a part lists.
#[derive(Clone, Debug)]
pub enum AgentsLine<'a> {
    /// A request that waits on the user: the asking session's, by its index
    /// into [`Row::asks`].
    Ask(&'a Row, usize),
    /// A workstream, over its workers.
    Stream(Stream),
    /// A session, or a subagent, that another started.
    Agent(&'a Row),
    /// A lead it started. Under a bot, with that lead's own work, which is
    /// of these kinds too.
    Lead(&'a Row, Vec<AgentsLine<'a>>),
}

impl SessionList {
    /// How far each session another started has come. `pr` is the state of
    /// the pull request that marks a session.
    pub fn stages(&self, pr: impl Fn(&SessionKey) -> Option<PullRequestState>) -> Stages<'_> {
        let rows: HashMap<_, _> = self.rows().map(|row| (&row.id, row)).collect();
        let mut stages: HashMap<_, _> = rows
            .values()
            .filter(|row| row.parent.is_some())
            .map(|row| {
                // A subagent's PR is its parent's.
                let pr = (!row.is_delegated()).then(|| pr(&row.id)).flatten();
                let own = Stage::own(row.status_for_starter(), pr);
                let marked_done = row.finished();
                (&row.id, if marked_done { Stage::Finished } else { own })
            })
            .collect();
        // Nothing is finished over work that isn't, however deep.
        let mut above = HashSet::new();
        for (id, _) in stages.iter().filter(|(_, own)| **own != Stage::Finished) {
            let mut next = rows[*id].folds_under();
            // Those above one that has some already do too.
            while let Some(up) = next.filter(|up| above.insert(*up)) {
                next = rows.get(up).and_then(|row| row.folds_under());
            }
        }
        for (id, stage) in &mut stages {
            if *stage == Stage::Finished && above.contains(*id) {
                *stage = Stage::InProgress;
            }
        }
        Stages(stages)
    }

    /// What session `id`'s Agents list holds, a part with nothing left out.
    /// A lead's work is by workstream. A bot's own is by stage, with its
    /// channels apart and each lead's work under that lead. Any other
    /// session's is by stage.
    pub fn agents_parts<'a>(
        &'a self,
        id: &'a SessionKey,
        stages: &Stages<'_>,
    ) -> Vec<(AgentsPart, Vec<AgentsLine<'a>>)> {
        let Some(session) = self.row(id) else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        let tree = (session.kind == Kind::Lead)
            .then(|| self.lead_tree(id))
            .flatten();
        if let Some(tree) = &tree {
            lines.extend(self.asks_of(tree));
            lines.extend(streams_of(tree).map(|stream| {
                let head = self.row_at(stream.row);
                // At rest isn't finished: only its lead or the user says so.
                let finished = head.finished() && stages.of(&head.id) == Stage::Finished;
                let part = if finished {
                    AgentsPart::Finished
                } else {
                    AgentsPart::Workstreams
                };
                (part, AgentsLine::Stream(stream.clone()))
            }));
        }
        for row in self.agents_of(id) {
            // The sessions a lead started show in its tree.
            if tree.is_some() && !row.is_delegated() {
                continue;
            }
            let part = match stages.of(&row.id) {
                Stage::InProgress | Stage::Finished if row.is_channels() => AgentsPart::Channels,
                stage => stage.into(),
            };
            lines.push((part, AgentsLine::Agent(row)));
        }
        let is_bot = session.bot.is_some();
        if tree.is_some() || is_bot {
            for lead in self.leads_started_by(id) {
                lines.extend(own_asks(lead, stages));
                let mut under = Vec::new();
                if is_bot {
                    for row in self.agents_of(&lead.id).filter(|row| row.is_delegated()) {
                        lines.extend(own_asks(row, stages));
                        under.push(AgentsLine::Agent(row));
                    }
                    if let Some(tree) = self.lead_tree(&lead.id) {
                        lines.extend(self.asks_of(&tree));
                        under.extend(streams_of(&tree).cloned().map(AgentsLine::Stream));
                    }
                }
                lines.push((AgentsPart::Leads, AgentsLine::Lead(lead, under)));
            }
        }
        let mut parts = AgentsPart::ALL.map(|part| (part, Vec::new()));
        for (part, line) in lines {
            if let Some((_, held)) = parts.iter_mut().find(|(shown, _)| *shown == part) {
                held.push(line);
            }
        }
        let shown = parts.into_iter().filter(|(_, lines)| !lines.is_empty());
        shown.collect()
    }

    /// The rows of the leads session `starter` started, which are main
    /// sessions and none of its children.
    pub fn leads_started_by<'a>(
        &'a self,
        starter: &'a SessionKey,
    ) -> impl Iterator<Item = &'a Row> + 'a {
        self.rows()
            .filter(move |row| row.parent_id() == Some(starter) && row.folds_under().is_none())
    }

    /// What the sessions in `tree` wait on the user for.
    fn asks_of<'a>(&'a self, tree: &LeadTree) -> Vec<(AgentsPart, AgentsLine<'a>)> {
        let asks = tree.asks.iter();
        asks.map(|line| {
            let asks = AgentsLine::Ask(self.row_at(line.row), line.ask);
            (AgentsPart::NeedsYou, asks)
        })
        .collect()
    }
}

/// What `row` itself waits on the user for, in no lead's tree.
fn own_asks<'a>(
    row: &'a Row,
    stages: &Stages<'_>,
) -> impl Iterator<Item = (AgentsPart, AgentsLine<'a>)> {
    let waits = stages.of(&row.id) == Stage::NeedsYou;
    let asks = 0..if waits { row.asks.len() } else { 0 };
    asks.map(move |ask| (AgentsPart::NeedsYou, AgentsLine::Ask(row, ask)))
}

/// `tree`'s workstreams, those at work first.
fn streams_of(tree: &LeadTree) -> impl Iterator<Item = &Stream> {
    tree.active.iter().chain(&tree.done)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use crate::{JobActivity, RunEnd, SessionMark, TurnInstant};

    use super::*;
    use crate::session_list::{
        lead_tree::tests::question,
        tests::{here, id, job, mark, rebuild, saved},
        JobSession, SavedSession,
    };

    /// An agent waiting for the user, or that can't go on without them, needs
    /// you; one that still does something is in progress, merged PR or not; a
    /// subagent whose run is over, a session at rest whose PR merged or
    /// closed, or with none, is finished; a session at rest with an open PR
    /// and one whose last turn failed are in progress.
    #[test]
    fn a_stage_goes_by_what_the_agent_does_before_its_pr() {
        use PullRequestState::{Closed, Merged, Open};
        use Stage::{Finished, InProgress, NeedsYou};
        let busy = [
            Status::Working(None),
            Status::Background,
            Status::Watching,
            Status::Asking,
            Status::Queued(None),
        ];
        // With no PR, an open one, and one that ended.
        let cases = [
            (Some(Status::NeedsYou(None)), [NeedsYou; 3]),
            (Some(Status::CantRestore), [NeedsYou; 3]),
            (Some(Status::Ended(RunEnd::Failed)), [Finished; 3]),
            (Some(Status::Failed), [InProgress, InProgress, Finished]),
            (Some(Status::Done), [Finished, InProgress, Finished]),
            (None, [Finished, InProgress, Finished]),
        ];
        let busy = busy.map(|status| (Some(status), [InProgress; 3]));
        for (status, want) in cases.into_iter().chain(busy) {
            for ended in [Merged, Closed] {
                let got = [None, Some(Open), Some(ended)].map(|pr| Stage::own(status, pr));
                assert_eq!(got, want, "{status:?}, {ended:?}");
            }
        }
    }

    /// A lead over an orchestrator marked Done, whose worker still works, and
    /// over a worker marked Done with its PR open: only the second is
    /// finished. The lead it started is apart, and what that waits on the
    /// user for is under Needs you.
    #[test]
    fn nothing_is_finished_over_work_that_is_not() {
        let under = |text: &str, parent: &str, agent: &str| SavedSession {
            parent: Some(id(parent)),
            agent: Some(agent.to_owned()),
            kind: Kind::of(agent),
            ..saved(text, Some(text), 2)
        };
        let mut list = SessionList::default();
        let lead = SavedSession {
            kind: Kind::Lead,
            ..saved("lead", Some("lead"), 3)
        };
        list.set_saved(
            &here(),
            vec![
                lead,
                under("orch", "lead", "orchestrator"),
                under("worker", "orch", "pr-worker"),
                under("solo", "lead", "pr-worker"),
                under("other", "lead", "lead"),
            ],
        );
        for text in ["orch", "solo"] {
            mark(&mut list, text, SessionMark::Done { at: 9 });
        }
        let jobs = vec![
            job("worker", JobActivity::Working, None),
            JobSession {
                asks: vec![question(0, "Ship it?")],
                ..job("other", JobActivity::Waiting, None)
            },
        ];
        list.set_jobs(&here(), jobs, TurnInstant::now(), 10);
        rebuild(&mut list, 10);

        let prs = HashSet::from([id("solo")]);
        let stages = list.stages(|id| prs.contains(id).then_some(PullRequestState::Open));
        assert_eq!(
            ["orch", "worker", "solo"].map(|text| stages.of(&id(text))),
            [Stage::InProgress, Stage::InProgress, Stage::Finished]
        );
        let lead = id("lead");
        let parts = list.agents_parts(&lead, &stages);
        let shown: Vec<_> = parts
            .iter()
            .map(|(part, lines)| {
                let titles = lines.iter().map(|line| match line {
                    AgentsLine::Ask(row, _) | AgentsLine::Agent(row) | AgentsLine::Lead(row, _) => {
                        row.display_title()
                    }
                    AgentsLine::Stream(stream) => list.row_at(stream.row).display_title(),
                });
                (
                    *part,
                    titles.map(|title| title.to_string()).collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (AgentsPart::NeedsYou, vec!["job other".to_owned()]),
                (AgentsPart::Workstreams, vec!["orch".to_owned()]),
                (AgentsPart::Leads, vec!["job other".to_owned()]),
                (AgentsPart::Finished, vec!["solo".to_owned()]),
            ]
        );
    }
}
