//! A lead's Agents tree and its sidebar summary. A workstream is a session
//! the lead started itself: an orchestrator with workers or a solo worker.
//! Only unfinished workstreams contribute progress to the lead's row.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

use crate::{
    Kind, PullRequestMergeable, PullRequestRollup, PullRequestState, QueuePlace, SessionKey,
    SessionPullRequests, TurnInstant,
};

use super::{family::Families, shelf, Activity, Attention, Row, SessionList, Status};

/// The agent an orchestrator runs as: rho's built-in `orchestrator`.
const ORCHESTRATOR: &str = "orchestrator";

/// A session the lead started and the workers it started in turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    /// Its session's index into the rows.
    pub row: usize,
    /// What leads it.
    pub kind: StreamKind,
    /// Its workers' indices into the rows, newest first.
    pub workers: Vec<usize>,
}

/// What leads a workstream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    /// An orchestrator, which can start workers; or any
    /// session the lead started that started others.
    Orchestrator,
    /// A worker the lead started itself.
    Worker,
}

/// What waits under a lead: the requests for the person, oldest first,
/// then its workstreams at work, most pressing first, then those finished.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LeadTree {
    /// Waiting sessions, including those whose daemon supplied no question text.
    waiting: Vec<usize>,
    lost: usize,
    /// The requests for the person, oldest first.
    pub asks: Vec<AskLine>,
    /// Its workstreams at work, most pressing first.
    pub active: Vec<Stream>,
    /// Its workstreams rho or the user marked Done.
    pub done: Vec<Stream>,
}

/// A lead's active work and outstanding requests under it, as of its last rebuild.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LeadSummary {
    /// Workstreams with a session running, asking another session or queued.
    pub working: usize,
    /// Sessions waiting for the person, excluding the lead itself.
    pub waiting: usize,
    /// Sessions whose runtime can no longer restore their conversation.
    pub lost: usize,
    /// Sessions whose last turn failed ([`Status::Failed`]).
    pub failed: usize,
    /// The session to open when only one is waiting, however many questions it asks.
    pub only_request: Option<SessionKey>,
    /// Merged pull requests.
    pub merged: usize,
    /// Pull requests in active workstreams.
    pub total: usize,
    /// Open or draft pull requests with failing checks, even during a turn.
    pub failing: usize,
}

impl LeadSummary {
    fn count_pr(&mut self, pr: PrState) {
        self.total += 1;
        self.merged += usize::from(pr.state == PullRequestState::Merged);
        self.failing += usize::from(pr.checks() == Some(PullRequestRollup::Failing));
    }
}

/// A request under a lead that waits on the person: one of row `row`'s
/// [`Row::asks`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AskLine {
    /// The asking session's index into the rows.
    pub row: usize,
    /// Its index into the row's asks.
    pub ask: usize,
}

/// What a workstream's rollup reads of a session's pull request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrState {
    /// Its number in its repository.
    pub number: u32,
    /// Whether it is open, a draft, merged or closed.
    pub state: PullRequestState,
    /// How its checks stand.
    pub checks: PullRequestRollup,
}

/// How far a workstream got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Merged pull requests out of all those linked.
    Merged {
        /// How many merged.
        merged: usize,
        /// How many pull requests.
        of: usize,
    },
    /// An orchestrator that started no worker yet.
    NoWorkers,
    /// A worker's own pull request, by number.
    Pr(u32),
}

/// What a workstream is doing; `phase` picks the most pressing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// It or one of its workers waits on the person.
    NeedsYou,
    /// Its session's runtime lost the conversation.
    CantRestore,
    /// rho or the user marked it Done ([`Row::finished`]).
    Done,
    /// A worker's pull request merged.
    Merged,
    /// It or one of its workers runs a turn.
    Working,
    /// It asks the lead, which answers or asks the person itself.
    Asking,
    /// It or a worker waits for a slot in the agent budget: where, once
    /// the daemon places it.
    Queued(Option<QueuePlace>),
    /// Its last turn failed, or one of its workers' did.
    Failed,
    /// An open pull request's checks fail.
    CiFailing,
    /// An open pull request's checks run.
    CiRunning,
    /// Its open pull requests' checks pass.
    CiPassed,
    /// A worker's pull request is a draft.
    Draft,
    /// A worker's pull request closed unmerged.
    Closed,
    /// Its pull request is open, with no checks to say.
    Open,
    /// Nothing runs, and no pull request says anything.
    Idle,
}

/// What a workstream comes to, on its row's second line: "2 of 4 merged ·
/// Working", "#320 · CI running". A worker with no pull request yet says
/// only its phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rollup {
    /// How far it got, if there is progress to report.
    pub progress: Option<Progress>,
    /// What it does.
    pub phase: Phase,
}

impl Row {
    /// Whether it runs as an orchestrator.
    fn runs_orchestrator(&self) -> bool {
        (self.parent.as_ref()).is_some_and(|parent| parent.child.runs(ORCHESTRATOR))
    }

    /// What it comes to as a worker, by its pull request `pr`: on its own
    /// as a workstream, or under its orchestrator in an Agents tab.
    pub fn rollup(&self, pr: Option<PrState>) -> Rollup {
        Rollup {
            progress: pr.map(|pr| Progress::Pr(pr.number)),
            phase: phase(self, &[], pr.as_slice(), StreamKind::Worker),
        }
    }

    /// Whether rho or the user marked it Done, and it has done nothing
    /// since. Unlike [`Row::away`], a session snoozed, or quiet a while,
    /// isn't.
    pub fn finished(&self) -> bool {
        self.activity.is_idle() && shelf::marked_done(self.mark, self.updated)
    }
}

impl SessionList {
    /// A removed worktree can leave a started session's job and links
    /// intact. Never add a row for it or override a listed row's parent.
    pub(super) fn index_unlisted_workers(&mut self) {
        self.unlisted_workers.clear();
        let listed: HashSet<_> = self
            .rows
            .iter()
            .filter(|row| row.saved || row.parent.is_some())
            .map(|row| &row.id)
            .collect();
        for (id, child) in &self.children {
            let Some(starter) = &child.starter else {
                continue;
            };
            let kind = self.kind(id, Kind::Session);
            if listed.contains(id) || !child.folds(kind) {
                continue;
            }
            let parent = SessionKey::new(id.machine.clone(), starter.clone());
            self.unlisted_workers
                .entry(parent)
                .or_default()
                .push(id.clone());
        }
        for workers in self.unlisted_workers.values_mut() {
            workers.sort_unstable();
        }
    }

    /// Sessions whose linked pull requests count for `stream`, even if
    /// only the job listing still has a worker.
    pub fn stream_pr_sessions<'a>(
        &'a self,
        stream: &'a Stream,
    ) -> impl Iterator<Item = &'a SessionKey> {
        let head = &self.rows[stream.row].id;
        std::iter::once(head)
            .chain(stream.workers.iter().map(|&ix| &self.rows[ix].id))
            .chain(self.unlisted_workers.get(head).into_iter().flatten())
    }

    pub(super) fn tree_of(&self, families: &Families, top: usize) -> LeadTree {
        let mut children: HashMap<&SessionKey, Vec<usize>> = HashMap::new();
        let mut asks = Vec::new();
        let mut waiting = Vec::new();
        let mut lost = 0;
        for &ix in families.members(top) {
            let row = &self.rows[ix];
            if row.is_delegated() {
                continue;
            }
            if let Some(parent) = row.folds_under() {
                children.entry(parent).or_default().push(ix);
            }
            if let Activity::Waiting(since) = row.activity {
                waiting.push(ix);
                for ask in 0..row.asks.len() {
                    asks.push((since, AskLine { row: ix, ask }));
                }
            } else if row.activity == Activity::Lost {
                lost += 1;
            }
        }
        let streams = children.remove(&self.rows[top].id).unwrap_or_default();
        let streams = streams.into_iter().map(|row| {
            let workers = children.remove(&self.rows[row].id).unwrap_or_default();
            let kind = if self.rows[row].runs_orchestrator() || !workers.is_empty() {
                StreamKind::Orchestrator
            } else {
                StreamKind::Worker
            };
            Stream { row, kind, workers }
        });
        // Longest first, and before them those that waited already when the
        // app first heard. Stable, so a session's own requests keep their
        // order.
        asks.sort_by_key(|&(since, _)| since.map(TurnInstant::wall));
        let (mut active, done): (Vec<Stream>, Vec<Stream>) =
            streams.partition(|stream| !self.rows[stream.row].finished());
        // Stable, so streams that tie keep their order, newest first.
        active.sort_by_key(|stream| self.stream_attention(stream));
        LeadTree {
            waiting,
            lost,
            asks: asks.into_iter().map(|(_, line)| line).collect(),
            active,
            done,
        }
    }

    /// Lead `id`'s whole tree, whatever the search and the filter show, as
    /// its Agents tab lists it; `None` for a session the list doesn't hold
    /// on its own.
    pub fn lead_tree(&self, id: &SessionKey) -> Option<Cow<'_, LeadTree>> {
        let top = self.rows.iter().position(|row| row.id == *id)?;
        if let Some(tree) = self.lead_trees.get(&top) {
            return Some(Cow::Borrowed(tree));
        }
        let families = Families::of(&self.rows);
        if families.starter(top).is_some() {
            return None;
        }
        Some(Cow::Owned(self.tree_of(&families, top)))
    }

    /// The active workstreams behind a lead row, including all their
    /// workers, even those a search or filter hides.
    ///
    /// # Panics
    /// If `ix` isn't from a current [`super::Item::Lead`].
    pub fn lead_streams(&self, ix: usize) -> &[Stream] {
        &self.lead_trees[&ix].active
    }

    /// Summarizes a lead with one independent PR per session. Use
    /// [`Self::linked_lead_summary`] when link identities are available.
    ///
    /// # Panics
    /// If `ix` isn't from a current [`super::Item::Lead`].
    pub fn lead_summary(
        &self,
        ix: usize,
        pr: impl Fn(&SessionKey) -> Option<PrState>,
    ) -> LeadSummary {
        self.summarize_lead(ix, self.active_pr_sessions(ix).filter_map(pr))
    }

    /// Counts a linked PR once across all active streams, including links
    /// without a summary. Only a confirmed merge counts as merged.
    ///
    /// # Panics
    /// If `ix` isn't from a current [`super::Item::Lead`].
    pub fn linked_lead_summary<'a>(
        &self,
        ix: usize,
        prs: impl Fn(&SessionKey) -> Option<&'a SessionPullRequests>,
    ) -> LeadSummary {
        let mut links = Links::default();
        links.extend(self.active_pr_sessions(ix).filter_map(prs));
        self.summarize_lead(ix, links.states())
    }

    fn active_pr_sessions(&self, ix: usize) -> impl Iterator<Item = &SessionKey> {
        self.lead_trees[&ix]
            .active
            .iter()
            .flat_map(|stream| self.stream_pr_sessions(stream))
    }

    fn summarize_lead(&self, ix: usize, prs: impl IntoIterator<Item = PrState>) -> LeadSummary {
        let tree = &self.lead_trees[&ix];
        let mut summary = LeadSummary {
            waiting: tree.waiting.len(),
            lost: tree.lost,
            only_request: match tree.waiting.as_slice() {
                [ix] => Some(self.rows[*ix].id.clone()),
                _ => None,
            },
            ..LeadSummary::default()
        };
        for stream in &tree.active {
            let mut members = std::iter::once(&stream.row).chain(&stream.workers);
            let failed = |&&ix: &&usize| self.rows[ix].status() == Some(Status::Failed);
            summary.failed += members.clone().filter(failed).count();
            if members.any(|&ix| {
                matches!(
                    self.rows[ix].activity,
                    Activity::Working(_)
                        | Activity::Background
                        | Activity::Asking
                        | Activity::Queued(_)
                )
            }) {
                summary.working += 1;
            }
        }
        for pr in prs {
            summary.count_pr(pr);
        }
        summary
    }

    /// What presses most in `stream`: its session or any of its workers,
    /// as a lead reads them: one Done rests, as the lead reads its
    /// sessions' results itself.
    fn stream_attention(&self, stream: &Stream) -> Attention {
        let under_lead = |ix: usize| self.rows[ix].attention_under(Kind::Lead);
        stream
            .workers
            .iter()
            .map(|&ix| under_lead(ix))
            .fold(under_lead(stream.row), Ord::min)
    }

    /// Rolls up one independent PR per session. Use [`Self::linked_rollup`]
    /// when link identities are available.
    pub fn rollup(&self, stream: &Stream, pr: impl Fn(&SessionKey) -> Option<PrState>) -> Rollup {
        let mut sessions = self.stream_pr_sessions(stream).map(pr);
        let own = sessions.next().flatten();
        let prs: Vec<_> = own.into_iter().chain(sessions.flatten()).collect();
        self.stream_rollup(stream, &prs, usize::from(own.is_some()))
    }

    /// Rolls up all distinct pull requests linked to a stream or its workers.
    pub fn linked_rollup<'a>(
        &self,
        stream: &Stream,
        prs: impl Fn(&SessionKey) -> Option<&'a SessionPullRequests>,
    ) -> Rollup {
        let mut sessions = self.stream_pr_sessions(stream).map(prs);
        let mut links = Links::default();
        links.extend(sessions.next().flatten().into_iter());
        let own = links.distinct.len();
        links.extend(sessions.flatten());
        self.stream_rollup(stream, &links.states().collect::<Vec<_>>(), own)
    }

    fn stream_rollup(&self, stream: &Stream, prs: &[PrState], own: usize) -> Rollup {
        let head = &self.rows[stream.row];
        let workers: Vec<&Row> = stream.workers.iter().map(|&ix| &self.rows[ix]).collect();
        let has_workers = !workers.is_empty() || self.unlisted_workers.contains_key(&head.id);
        // An unlisted child only affects a solo worker if it adds a PR.
        let kind = if prs.len() > own {
            StreamKind::Orchestrator
        } else {
            stream.kind
        };
        let progress = match (kind, prs) {
            (StreamKind::Orchestrator, []) if !has_workers => Some(Progress::NoWorkers),
            (_, []) => None,
            (StreamKind::Worker, [pr]) => Some(Progress::Pr(pr.number)),
            _ => Some(Progress::Merged {
                merged: prs
                    .iter()
                    .filter(|pr| pr.state == PullRequestState::Merged)
                    .count(),
                of: prs.len(),
            }),
        };
        Rollup {
            progress,
            phase: phase(head, &workers, prs, kind),
        }
    }
}

/// A merge is final. Checks, and whether it merges, can change without
/// moving the PR timestamp, so prefer the more urgent live read on a tie,
/// regardless of row order: failing checks, then a conflict, then the more
/// urgent of the other checks, then a read that says it merges.
pub(super) fn read_priority(pr: &crate::PullRequestSummary) -> impl Ord + '_ {
    use PullRequestRollup::{Failing, Passing, Pending};
    use PullRequestState::{Closed, Draft, Merged, Open};
    #[derive(PartialEq, Eq, PartialOrd, Ord)]
    enum Urgency {
        Unknown,
        Closed,
        Open,
        Passing,
        Draft,
        PassingDraft,
        Pending,
        Failing,
    }
    let urgency = match (pr.state, pr.rollup) {
        (Open | Draft, Failing) => Urgency::Failing,
        (Open | Draft, Pending) => Urgency::Pending,
        (Draft, Passing) => Urgency::PassingDraft,
        (Draft, _) => Urgency::Draft,
        (Open, Passing) => Urgency::Passing,
        (Open, _) => Urgency::Open,
        (Closed, _) => Urgency::Closed,
        _ => Urgency::Unknown,
    };
    let conflicts = pr.mergeable == Some(PullRequestMergeable::Conflicting);
    let merges = pr.mergeable == Some(PullRequestMergeable::Clean);
    (
        pr.state == Merged,
        &pr.updated_at,
        urgency == Urgency::Failing,
        conflicts,
        urgency,
        merges,
    )
}

/// Distinct links, including those without a read yet.
#[derive(Default)]
struct Links<'a> {
    distinct: HashMap<crate::PrKey, Option<&'a crate::PullRequestSummary>>,
}

impl<'a> Links<'a> {
    fn extend(&mut self, sets: impl Iterator<Item = &'a SessionPullRequests>) {
        for link in sets.flat_map(|set| &set.linked) {
            let key = crate::PrKey::of(&link.id);
            let summary = self.distinct.entry(key).or_insert(None);
            let Some(read) = &link.summary else { continue };
            if summary.is_none_or(|prev| read_priority(read) > read_priority(prev)) {
                *summary = Some(read);
            }
        }
    }

    fn states(self) -> impl Iterator<Item = PrState> + 'a {
        self.distinct.into_iter().map(|(key, summary)| PrState {
            number: key.number(),
            state: summary.map_or(PullRequestState::Unknown, |pr| pr.state),
            checks: summary.map_or(PullRequestRollup::None, |pr| pr.rollup),
        })
    }
}

/// What a workstream of `kind` is doing, led by `head`, with `workers` and
/// their pull requests `prs` (a worker's own, on its own): the person
/// first, then what stops it, then its own Done or merge, then work, then
/// a failed turn, then how its pull requests stand. A worker's failed turn
/// comes before its merge too.
fn phase(head: &Row, workers: &[&Row], prs: &[PrState], kind: StreamKind) -> Phase {
    let rows = || std::iter::once(head).chain(workers.iter().copied());
    let status_of = |test: fn(Status) -> bool| rows().filter_map(Row::status).find(|&s| test(s));
    let checks = |want: PullRequestRollup| prs.iter().any(|pr| pr.checks() == Some(want));
    let state = |want: PullRequestState| prs.iter().any(|pr| pr.state == want);
    let all_merged = !prs.is_empty() && prs.iter().all(|pr| pr.state == PullRequestState::Merged);
    if status_of(|s| matches!(s, Status::NeedsYou(_))).is_some() {
        Phase::NeedsYou
    } else if head.status() == Some(Status::CantRestore) {
        Phase::CantRestore
    } else if kind == StreamKind::Worker && all_merged && head.status() != Some(Status::Failed) {
        Phase::Merged
    } else if head.finished() {
        Phase::Done
    } else if head.status() == Some(Status::Asking) {
        Phase::Asking
    } else if status_of(|s| matches!(s, Status::Working(_) | Status::Background)).is_some() {
        Phase::Working
    } else if let Some(Status::Queued(place)) = status_of(|s| matches!(s, Status::Queued(_))) {
        Phase::Queued(place)
    } else if status_of(|s| s == Status::Failed).is_some() {
        Phase::Failed
    } else if checks(PullRequestRollup::Failing) {
        Phase::CiFailing
    } else if checks(PullRequestRollup::Pending) {
        Phase::CiRunning
    } else if kind == StreamKind::Worker
        && state(PullRequestState::Closed)
        && prs.iter().all(|pr| {
            matches!(
                pr.state,
                PullRequestState::Closed | PullRequestState::Merged
            )
        })
    {
        Phase::Closed
    } else if kind == StreamKind::Worker && state(PullRequestState::Draft) {
        Phase::Draft
    } else if checks(PullRequestRollup::Passing) {
        Phase::CiPassed
    } else if state(PullRequestState::Open) {
        Phase::Open
    } else {
        Phase::Idle
    }
}

impl Progress {
    /// How it reads: "2 of 4 merged", "No workers yet", "#320".
    pub fn label(self) -> String {
        match self {
            Progress::Merged { merged, of } => format!("{merged} of {of} merged"),
            Progress::NoWorkers => "No workers yet".to_owned(),
            Progress::Pr(number) => format!("#{number}"),
        }
    }
}

impl Phase {
    /// The word a workstream's rollup says it with, as a row says its
    /// status ([`Status::word`]).
    pub fn word(self) -> String {
        let word = match self {
            Phase::NeedsYou => "Needs you",
            Phase::CantRestore => "Can't restore",
            Phase::Done => "Done",
            Phase::Merged => "Merged",
            Phase::Working => "Working",
            Phase::Asking => "Asking",
            Phase::Queued(place) => return super::queued(place),
            Phase::Failed => "Failed",
            Phase::CiFailing => "CI failing",
            Phase::CiRunning => "CI running",
            Phase::CiPassed => "CI passed",
            Phase::Draft => "Draft",
            Phase::Closed => "Closed",
            Phase::Open => "Open",
            Phase::Idle => "Idle",
        };
        word.to_owned()
    }
}

impl Rollup {
    /// How it reads on one line: "2 of 4 merged · Working", or its phase
    /// alone.
    pub fn label(self) -> String {
        match self.progress {
            Some(progress) => format!("{} · {}", progress.label(), self.phase.word()),
            None => self.phase.word(),
        }
    }
}

impl PrState {
    /// How its checks stand, while they say something: a merged or closed
    /// pull request's are history.
    fn checks(self) -> Option<PullRequestRollup> {
        matches!(self.state, PullRequestState::Open | PullRequestState::Draft)
            .then_some(self.checks)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use crate::TurnInstant;

    use crate::{JobActivity, SessionMark};

    use super::*;
    use crate::session_list::{
        tests::{ended, here, id, job, live, mark, rebuild, rebuild_watching, saved, shown},
        Item, JobSession, SavedSession, Section,
    };

    /// Lead "lead", and session `text`, titled by its ID, that `parent`
    /// started as `agent`.
    fn under(text: &str, parent: &str, agent: Option<&str>) -> SavedSession {
        SavedSession {
            parent: Some(id(parent)),
            agent: agent.map(String::from),
            ..saved(text, Some(text), 2)
        }
    }

    fn lead() -> SavedSession {
        SavedSession {
            kind: Kind::Lead,
            ..saved("lead", Some("Lead"), 3)
        }
    }

    fn pr(number: u32, state: PullRequestState, checks: PullRequestRollup) -> PrState {
        PrState {
            number,
            state,
            checks,
        }
    }

    /// Lists `saved`, with `jobs` running as `activity` and `done` marked
    /// Done by rho, as at time 10.
    fn list_of(
        saved: Vec<SavedSession>,
        jobs: &[(&str, JobActivity)],
        done: &[&str],
    ) -> SessionList {
        let mut list = SessionList::default();
        list.set_saved(&here(), saved);
        for text in done {
            mark(&mut list, text, SessionMark::Done { at: 9 });
        }
        let jobs = jobs
            .iter()
            .map(|&(text, activity)| job(text, activity, None))
            .collect();
        list.set_jobs(&here(), jobs, TurnInstant::now(), 10);
        rebuild(&mut list, 10);
        list
    }

    fn stream(list: &SessionList) -> Stream {
        let tree = list.lead_tree(&id("lead")).expect("lead").into_owned();
        tree.active
            .into_iter()
            .chain(tree.done)
            .next()
            .expect("stream")
    }

    fn lead_index(list: &SessionList) -> usize {
        list.items()
            .iter()
            .find_map(|&item| match item {
                Item::Lead(ix) => Some(ix),
                _ => None,
            })
            .expect("lead row")
    }

    /// A rollup case: its name, the jobs running, the sessions rho marked
    /// Done, each worker's PR, and the phase it comes to.
    type Case<'a> = (
        &'a str,
        &'a [(&'a str, JobActivity)],
        &'a [&'a str],
        &'a HashMap<&'a str, PrState>,
        Phase,
    );

    /// An orchestrator's workstream counts its workers' merged PRs, and
    /// says what presses most among it and them: the person, then work,
    /// then a worker waiting for a slot, then failing CI, then running CI.
    /// One rho marked Done is done whatever its workers do, and one with no
    /// worker yet says so.
    #[test]
    fn a_workstream_rolls_up_its_orchestrators_workers() {
        use JobActivity::{Queued, Waiting, Working};
        use PullRequestRollup::{Failing, Passing, Pending};
        use PullRequestState::{Merged, Open};
        let orchestrated = || {
            vec![
                lead(),
                under("orch", "lead", Some(ORCHESTRATOR)),
                under("w1", "orch", Some("pr-worker")),
                under("w2", "orch", Some("pr-worker")),
                under("w3", "orch", Some("pr-worker")),
            ]
        };
        let failing = HashMap::from([
            ("w1", pr(1, Merged, Passing)),
            ("w2", pr(2, Open, Failing)),
            ("w3", pr(3, Open, Pending)),
        ]);
        let mut passing = failing.clone();
        passing.insert("w2", pr(2, Open, Passing));
        let cases: [Case<'_>; 6] = [
            ("at rest", &[], &[], &failing, Phase::CiFailing),
            ("CI passes", &[], &[], &passing, Phase::CiRunning),
            (
                "a worker waits for a slot",
                &[("w3", Queued(None))],
                &[],
                &failing,
                Phase::Queued(None),
            ),
            (
                "a worker works",
                &[("w3", Working)],
                &[],
                &failing,
                Phase::Working,
            ),
            (
                "a worker asks",
                &[("w3", Working), ("w2", Waiting)],
                &[],
                &failing,
                Phase::NeedsYou,
            ),
            (
                "rho marks it done",
                &[("w3", Working)],
                &["orch"],
                &failing,
                Phase::Done,
            ),
        ];
        for (case, jobs, done, prs, phase) in cases {
            let list = list_of(orchestrated(), jobs, done);
            let rollup = list.rollup(&stream(&list), |key| {
                prs.iter()
                    .find(|(text, _)| id(text) == *key)
                    .map(|(_, pr)| *pr)
            });
            let want = Rollup {
                progress: Some(Progress::Merged { merged: 1, of: 3 }),
                phase,
            };
            assert_eq!(rollup, want, "{case}");
        }

        let alone = vec![lead(), under("orch", "lead", Some(ORCHESTRATOR))];
        let list = list_of(alone, &[], &[]);
        let rollup = list.rollup(&stream(&list), |_| None);
        let want = Rollup {
            progress: Some(Progress::NoWorkers),
            phase: Phase::Idle,
        };
        assert_eq!(rollup, want, "an orchestrator with no worker yet");
    }

    /// A worker on its own says its PR's number and what it comes to, on
    /// the same ladder as an orchestrator: the person first, then a merge,
    /// then rho's Done, then its own work, then its PR's checks and state.
    #[test]
    fn a_solo_worker_rolls_up_its_own_pr() {
        use JobActivity::{Waiting, Working};
        use PullRequestRollup::{Failing, None as NoChecks, Passing, Pending};
        use PullRequestState::{Closed, Draft, Merged, Open};
        let cases = [
            (None, false, None, Phase::Idle),
            (None, false, Some(pr(7, Open, NoChecks)), Phase::Open),
            (None, false, Some(pr(7, Open, Pending)), Phase::CiRunning),
            (None, false, Some(pr(7, Open, Passing)), Phase::CiPassed),
            (None, false, Some(pr(7, Draft, NoChecks)), Phase::Draft),
            (None, false, Some(pr(7, Draft, Failing)), Phase::CiFailing),
            (None, false, Some(pr(7, Closed, NoChecks)), Phase::Closed),
            (None, true, None, Phase::Done),
            (None, true, Some(pr(7, Merged, Passing)), Phase::Merged),
            (
                Some(Working),
                false,
                Some(pr(7, Open, Failing)),
                Phase::Working,
            ),
            (
                Some(Waiting),
                false,
                Some(pr(7, Merged, Passing)),
                Phase::NeedsYou,
            ),
        ];
        for (activity, done, pr, phase) in cases {
            let jobs: Vec<_> = activity
                .into_iter()
                .map(|activity| ("s1", activity))
                .collect();
            let done: &[&str] = if done { &["s1"] } else { &[] };
            let solo = vec![lead(), under("s1", "lead", Some("pr-worker"))];
            let list = list_of(solo, &jobs, done);
            let stream = stream(&list);
            let want = Rollup {
                progress: pr.map(|pr| Progress::Pr(pr.number)),
                phase,
            };
            let case = format!("{activity:?}, done {done:?}, {pr:?}");
            assert_eq!(list.rollup(&stream, |_| pr), want, "{case}");
        }
    }

    /// What the daemon says of sessions whose last turn failed, `seen` by a
    /// person since or not.
    fn failed(texts: &[&str], seen: Option<u64>) -> HashMap<SessionKey, crate::LastTurn> {
        let turn = crate::LastTurn {
            seen: crate::SessionSeen::new(Some(5), seen),
            failed: true,
            ..crate::LastTurn::default()
        };
        texts.iter().map(|text| (id(text), turn)).collect()
    }

    /// A failed worker says so over its pull request's state, a merge too,
    /// and its stream does once nothing in it works. Seeing it changes
    /// nothing; its next turn or a Done mark does. A lead's own failure is
    /// a main session's: seeing it clears it, and it doesn't count as Done.
    #[test]
    fn a_failed_worker_says_so_until_its_next_turn() {
        use JobActivity::Working;
        use PullRequestRollup::Passing;
        use PullRequestState::{Merged, Open};
        let saved = || {
            vec![
                lead(),
                under("orch", "lead", Some(ORCHESTRATOR)),
                under("w1", "orch", None),
            ]
        };
        // The case, who works, whether the worker is marked Done, its PR,
        // and what its row and its stream say.
        let open = pr(1, Open, Passing);
        let merged = pr(1, Merged, Passing);
        let cases = [
            ("open", None, false, open, Phase::Failed, Phase::Failed),
            ("merged", None, false, merged, Phase::Failed, Phase::Failed),
            (
                "its orchestrator works",
                Some("orch"),
                false,
                open,
                Phase::Failed,
                Phase::Working,
            ),
            (
                "its next turn",
                Some("w1"),
                false,
                open,
                Phase::Working,
                Phase::Working,
            ),
            (
                "marked Done",
                None,
                true,
                open,
                Phase::Done,
                Phase::CiPassed,
            ),
        ];
        for (case, works, done, pr, worker, stream_phase) in cases {
            let jobs = Vec::from_iter(works.map(|text| (text, Working)));
            let done: &[&str] = if done { &["w1"] } else { &[] };
            for seen in [None, Some(6)] {
                let mut list = list_of(saved(), &jobs, done);
                list.set_last_turns(&here(), failed(&["w1"], seen));
                rebuild(&mut list, 10);
                let of = |key: &SessionKey| (*key == id("w1")).then_some(pr);
                let row = list.row(&id("w1")).expect("the worker");
                assert_eq!(row.rollup(Some(pr)).phase, worker, "{case}");
                let rollup = list.rollup(&stream(&list), of);
                assert_eq!(rollup.phase, stream_phase, "{case}");
                let summary = list.lead_summary(lead_index(&list), of);
                let count = usize::from(worker == Phase::Failed);
                assert_eq!(summary.failed, count, "{case}");
                let unseen = usize::from(worker == Phase::Failed && seen.is_none());
                assert_eq!(list.busy().failed, unseen, "{case}");
            }
        }

        let mut list = list_of(saved(), &[], &[]);
        for (seen, status) in [(None, Some(Status::Failed)), (Some(6), None)] {
            list.set_last_turns(&here(), failed(&["lead"], seen));
            rebuild(&mut list, 10);
            assert_eq!(list.row(&id("lead")).expect("the lead").status(), status);
            let Some(Item::Section(line)) = list.items().first() else {
                panic!("the leads' header");
            };
            let count = usize::from(status.is_some());
            assert_eq!((line.failed, line.done), (count, 0));
        }
    }

    /// The collapsed sidebar counts Done as the open one's headers do: a
    /// main session once, for itself or an agent of its, and a lead for
    /// itself, not for its workers. A settled session doesn't count, nor
    /// one that watches a pull request, unless a person waits on its turn.
    #[test]
    fn only_what_the_list_says_done_of_counts_as_done() {
        let main = |text: &str| saved(text, Some(text), 2);
        for (case, done, count) in [
            ("a main session", &["plain"][..], 1),
            ("a lead", &["lead"], 1),
            ("a session's agent", &["agent"], 1),
            ("a session and its agent", &["plain", "agent"], 1),
            ("a lead's workers", &["orch", "w1"], 0),
            ("a settled session", &["settled"], 0),
        ] {
            let sessions = vec![
                lead(),
                under("orch", "lead", Some(ORCHESTRATOR)),
                under("w1", "orch", None),
                main("plain"),
                under("agent", "plain", None),
                main("settled"),
            ];
            let mut list = list_of(sessions, &[], &["settled"]);
            for (prompted_by, watching, count) in [
                (None, &[][..], count),
                (None, done, 0),
                (Some(crate::PromptedBy::Person), done, count),
            ] {
                let turn = crate::LastTurn {
                    seen: crate::SessionSeen::new(Some(5), None),
                    prompted_by,
                    ..crate::LastTurn::default()
                };
                let turns = done.iter().map(|text| (id(text), turn)).collect();
                list.set_last_turns(&here(), turns);
                rebuild_watching(&mut list, 10, watching);
                let headers = list.items().iter().map(|item| match item {
                    Item::Section(line) => line.done,
                    _ => 0,
                });
                let says = format!("{case}, {prompted_by:?}, watching {watching:?}");
                assert_eq!(headers.sum::<usize>(), count, "the headers: {says}");
                assert_eq!(list.busy().done, count, "the rail: {says}");
            }
        }
    }

    /// Progress skips unlinked workers. Concurrent work doesn't hide failing checks.
    #[test]
    fn a_lead_summarizes_active_streams_even_when_search_hides_them() {
        use JobActivity::{Asking, Queued, Working};
        use PullRequestRollup::Failing;
        use PullRequestState::{Merged, Open};
        let saved = vec![
            lead(),
            under("orch", "lead", Some(ORCHESTRATOR)),
            under("w1", "orch", None),
            under("w2", "orch", None),
            under("w3", "orch", None),
            under("solo", "lead", None),
            under("new", "lead", None),
            under("past", "lead", None),
        ];
        let jobs = [
            ("w2", Working),
            ("w3", Working),
            ("solo", Asking),
            ("new", Queued(None)),
        ];
        let mut list = list_of(saved, &jobs, &["w1", "past"]);
        let tree = list.lead_tree(&id("lead")).expect("lead").into_owned();
        let prs = |key: &SessionKey| match key.id.as_str() {
            "w1" => Some(pr(1, Merged, Failing)),
            "w2" => Some(pr(2, Open, Failing)),
            "solo" => Some(pr(3, Merged, Failing)),
            "past" => Some(pr(4, Open, Failing)),
            _ => None,
        };
        let want = LeadSummary {
            working: 3,
            merged: 2,
            total: 3,
            failing: 1,
            ..LeadSummary::default()
        };
        assert_eq!(shown(&list), ["[Leads]", "Lead"]);
        list.set_query("lead");
        rebuild(&mut list, 10);
        assert_eq!(list.lead_summary(lead_index(&list), prs), want);
        for session in ["orch", "w1", "past"] {
            list.set_query(session);
            rebuild(&mut list, 10);
            assert_eq!(shown(&list), [session]);
            assert_eq!(list.lead_tree(&id("lead")).as_deref(), Some(&tree));
        }
    }

    fn linked(name: &str, number: u32, state: PullRequestState) -> crate::LinkedPullRequest {
        use crate::{LinkedPullRequest, PullRequestId, PullRequestLinkOrigin, PullRequestSummary};
        let id = PullRequestId::new("github.com", "owner", name, number);
        let mut link = LinkedPullRequest::new(id.clone(), "", PullRequestLinkOrigin::Agent, 1);
        link.summary = Some(PullRequestSummary::new(
            id,
            "",
            "",
            state,
            PullRequestRollup::Failing,
            "",
            "",
        ));
        link
    }

    /// Two streams can share a PR. An unread link counts, but a checkout
    /// by itself does not, and a historical stream can't add a failure.
    #[test]
    fn linked_progress_is_distinct_per_repository_and_number() {
        use crate::{BranchLookup, BranchPullRequest};
        use PullRequestState::{Closed, Merged, Open};
        let list = list_of(
            vec![
                lead(),
                under("orch", "lead", Some(ORCHESTRATOR)),
                under("worker", "orch", None),
                under("solo", "lead", None),
                under("old", "lead", None),
            ],
            &[],
            &["worker", "old"],
        );
        let branch = BranchPullRequest::new(
            None,
            BranchLookup::Found {
                pull_request: Box::new(linked("other", 8, Merged).summary.expect("read link")),
            },
            None,
        );
        let mut unread = linked("repo", 9, Merged);
        unread.summary = None;
        let mut passing = linked("other", 7, Open);
        passing.summary.as_mut().expect("read link").rollup = PullRequestRollup::Passing;
        let sets = HashMap::from([
            (
                id("orch"),
                SessionPullRequests::new(
                    None,
                    vec![linked("Repo", 7, Open), unread, passing.clone()],
                ),
            ),
            (
                id("worker"),
                SessionPullRequests::new(
                    Some(branch),
                    vec![linked("repo", 7, Merged), linked("other", 7, Open)],
                ),
            ),
            (
                id("solo"),
                SessionPullRequests::new(None, vec![passing, linked("repo", 8, Closed)]),
            ),
            (
                id("old"),
                SessionPullRequests::new(None, vec![linked("old", 1, Open)]),
            ),
        ]);
        let ix = lead_index(&list);
        let summary = list.linked_lead_summary(ix, |key| sets.get(key));
        let orch = list
            .lead_streams(ix)
            .iter()
            .find(|s| s.kind == StreamKind::Orchestrator)
            .expect("the orchestrator");
        let solo = list
            .lead_streams(ix)
            .iter()
            .find(|s| s.kind == StreamKind::Worker)
            .expect("solo worker");
        let rollup = |s| list.linked_rollup(s, |key| sets.get(key));
        assert_eq!(
            (rollup(orch).phase, rollup(solo).phase),
            (Phase::CiFailing, Phase::CiPassed)
        );
        assert_eq!((summary.merged, summary.total, summary.failing), (1, 4, 1));
        assert_eq!(
            rollup(orch).progress,
            Some(Progress::Merged { merged: 1, of: 3 })
        );
    }

    /// A worker without a catalog row counts only while its machine still
    /// reports the relationship. Cached PRs alone cannot keep it around.
    #[test]
    fn an_unlisted_worker_contributes_links_but_no_row_or_activity() {
        let mut list = list_of(
            vec![lead(), under("orch", "lead", Some(ORCHESTRATOR))],
            &[],
            &[],
        );
        let mut child = crate::Child::started(None);
        child.starter = Some(id("orch").id);
        let remote = crate::MachineId::remote("other");
        let there = SessionKey::new(remote.clone(), id("worker").id);
        list.set_children(&remote, HashMap::from([(there, child.clone())]));
        // A lead the orchestrator started is no worker of its.
        let mut second = crate::Child::started(Some("lead"));
        second.starter.clone_from(&child.starter);
        let children = HashMap::from([(id("worker"), child), (id("second"), second)]);
        list.set_children(&here(), children);
        rebuild(&mut list, 10);
        let set = SessionPullRequests::new(None, vec![linked("repo", 1, PullRequestState::Merged)]);
        let prs = |key: &SessionKey| (key.id.as_str() == "worker").then_some(&set);
        let orch = stream(&list);
        assert_eq!(orch.workers, Vec::<usize>::new());
        assert_eq!(
            list.stream_pr_sessions(&orch).cloned().collect::<Vec<_>>(),
            [id("orch"), id("worker")]
        );
        list.set_live(live("worker", None, Activity::Idle), 0, None, 11);
        rebuild(&mut list, 11);
        let orch = stream(&list);
        assert_eq!(orch.workers, Vec::<usize>::new());
        assert_eq!(
            list.linked_rollup(&orch, prs),
            Rollup {
                progress: Some(Progress::Merged { merged: 1, of: 1 }),
                phase: Phase::Idle
            }
        );
        list.set_children(&here(), HashMap::new());
        rebuild(&mut list, 10);
        assert_eq!(
            list.linked_rollup(&stream(&list), prs).progress,
            Some(Progress::NoWorkers)
        );
        assert_eq!(list.linked_lead_summary(lead_index(&list), prs).total, 0);
    }

    /// An unlinked job-only child shouldn't turn its starter's draft into
    /// an idle orchestration.
    #[test]
    fn a_solo_stream_keeps_its_own_pr_when_a_missing_child_has_no_links() {
        let mut list = list_of(vec![lead(), under("solo", "lead", None)], &[], &[]);
        let mut child = crate::Child::started(None);
        child.starter = Some(id("solo").id);
        list.set_children(&here(), HashMap::from([(id("worker"), child)]));
        rebuild(&mut list, 10);
        let mut draft = linked("repo", 7, PullRequestState::Draft);
        draft.summary.as_mut().expect("read link").rollup = PullRequestRollup::None;
        let set = SessionPullRequests::new(None, vec![draft]);
        let rollup = list.linked_rollup(&stream(&list), |key| (*key == id("solo")).then_some(&set));
        assert_eq!(
            rollup,
            Rollup {
                progress: Some(Progress::Pr(7)),
                phase: Phase::Draft
            }
        );

        let merged = |repo, number| linked(repo, number, PullRequestState::Merged);
        let own = SessionPullRequests::new(None, vec![merged("Repo", 7), merged("repo", 7)]);
        let worker = SessionPullRequests::new(None, vec![merged("repo", 8)]);
        let linked = list.linked_rollup(&stream(&list), |key| match key.id.as_str() {
            "solo" => Some(&own),
            "worker" => Some(&worker),
            _ => None,
        });
        assert_eq!(linked.phase, Phase::Idle);
    }

    /// Two sessions can see different check results at the same forge timestamp.
    #[test]
    fn passing_draft_checks_survive_worker_reordering() {
        let draft = |checks| {
            let mut link = linked("repo", 1, PullRequestState::Draft);
            link.summary.as_mut().expect("read link").rollup = checks;
            SessionPullRequests::new(None, vec![link])
        };
        let passing = draft(PullRequestRollup::Passing);
        let unread = draft(PullRequestRollup::None);
        for [first, second] in [["a", "b"], ["b", "a"]] {
            let list = list_of(
                vec![
                    lead(),
                    under("orch", "lead", Some(ORCHESTRATOR)),
                    under(first, "orch", None),
                    under(second, "orch", None),
                ],
                &[],
                &[],
            );
            let rollup = list.linked_rollup(&stream(&list), |key| match key.id.as_str() {
                "a" => Some(&unread),
                "b" => Some(&passing),
                _ => None,
            });
            assert_eq!(rollup.phase, Phase::CiPassed);
        }
    }

    /// Folded, the leads' header counts the leads that wait on the person
    /// and those whose own turn ended, not one whose session's did, and
    /// keeps only the lead whose family is on screen. Search holds the
    /// heading open.
    #[test]
    fn folded_leads_count_what_wants_the_person() {
        let lead = |text: &str| SavedSession {
            kind: Kind::Lead,
            ..saved(text, Some(text), 3)
        };
        let saved = vec![
            lead("asks"),
            lead("ended"),
            lead("quiet"),
            under("w1", "quiet", Some("pr-worker")),
        ];
        let mut list = SessionList::default();
        list.set_saved(&here(), saved);
        list.set_last_turns(&here(), ended(&["ended", "w1"]));
        let asking = JobSession {
            parent: Some(id("asks")),
            ..job("w2", JobActivity::Waiting, None)
        };
        list.set_jobs(&here(), vec![asking], TurnInstant::now(), 10);
        list.toggle_section(Section::Leads);
        rebuild(&mut list, 10);
        let folded = "[Leads › 3, 1 waiting, 1 done]";
        assert_eq!(shown(&list), [folded]);

        list.set_on_screen(Some(&id("w1")));
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), [folded, "quiet"]);
        assert!(list.represents_on_screen(list.row(&id("quiet")).expect("lead")));

        list.set_on_screen(None);
        list.set_query("asks");
        rebuild(&mut list, 10);
        let found = shown(&list);
        assert_eq!(found[..2], ["[Leads • 1, 1 waiting, 0 done]", "asks"]);
        assert_eq!(
            list.lead_summary(lead_index(&list), |_| None).only_request,
            Some(id("w2"))
        );
    }

    /// A new turn reactivates a finished stream even before rho clears its mark.
    #[test]
    fn a_done_workstream_returns_when_running_or_its_mark_clears() {
        let saved = || vec![lead(), under("orch", "lead", Some(ORCHESTRATOR))];
        let active = |list: &SessionList| list.lead_streams(lead_index(list)).len();
        let mut list = list_of(saved(), &[], &["orch"]);
        assert_eq!(active(&list), 0);
        let running = vec![job("orch", JobActivity::Working, None)];
        list.set_jobs(&here(), running, TurnInstant::now(), 11);
        rebuild(&mut list, 11);
        assert_eq!(active(&list), 1, "its turn runs");

        let mut list = list_of(saved(), &[], &["orch"]);
        list.set_saved(&here(), saved());
        rebuild(&mut list, 11);
        assert_eq!(active(&list), 1, "its mark cleared");
    }

    /// A request the person answers, titled `title`.
    fn question(id: u64, title: &str) -> crate::InputRequest {
        let choice = serde_json::json!({"id": "q", "prompt": title, "selection": "one",
            "allow_other": false, "required": true,
            "choices": [{"value": "y", "label": "Yes"}]});
        let wire = serde_json::json!({"id": id,
            "ask": {"kind": "question", "title": title, "questions": [choice]}});
        crate::InputRequest::from_wire(serde_json::from_value(wire).expect("a request"))
    }

    /// The shortcut targets a single waiting session. The lead shows
    /// its own separately, and a session can ask more than once.
    #[test]
    fn the_shortcut_counts_sessions_while_agents_lists_each_request() {
        let saved = vec![
            lead(),
            under("orch", "lead", Some(ORCHESTRATOR)),
            under("w1", "orch", Some("pr-worker")),
            under("solo", "lead", Some("pr-worker")),
        ];
        let mut list = list_of(saved, &[], &[]);
        let waits = |text: &str, asks: Vec<crate::InputRequest>| JobSession {
            asks,
            ..job(text, JobActivity::Waiting, None)
        };
        let early = TurnInstant::now();
        list.set_jobs(
            &here(),
            vec![
                waits("lead", vec![question(0, "Confirm?")]),
                waits("solo", vec![question(1, "Ship it?"), question(4, "Merge?")]),
            ],
            early,
            11,
        );
        rebuild(&mut list, 11);
        let summary = list.lead_summary(lead_index(&list), |_| None);
        assert_eq!(summary.waiting, 1);
        assert_eq!(summary.only_request, Some(id("solo")));
        let both = vec![
            waits("w1", vec![question(2, "Rebase?"), question(3, "Squash?")]),
            waits("solo", vec![question(1, "Ship it?")]),
        ];
        let later = early
            .checked_add(std::time::Duration::from_secs(1))
            .expect("a second on");
        list.set_jobs(&here(), both, later, 12);
        list.set_query("lead");
        rebuild(&mut list, 12);
        let summary = list.lead_summary(lead_index(&list), |_| None);
        assert_eq!(summary.waiting, 2);
        assert_eq!(summary.only_request, None);
        let tree = list.lead_tree(&id("lead")).expect("lead").into_owned();
        let asks: Vec<_> = tree
            .asks
            .iter()
            .map(|ask| (list.row_at(ask.row).id.id.as_str(), ask.ask))
            .collect();
        assert_eq!(asks, [("solo", 0), ("w1", 0), ("w1", 1)]);
    }
}
