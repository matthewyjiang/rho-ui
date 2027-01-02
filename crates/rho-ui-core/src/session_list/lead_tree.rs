//! A lead's Agents tree and its sidebar summary. A workstream is a session
//! the lead started itself: an orchestrator with workers or a solo worker.
//! Only unfinished workstreams contribute progress to the lead's row.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

use crate::{
    Kind, PullRequestMergeable, PullRequestRollup, PullRequestState, PullRequestSummary,
    SessionKey, SessionPullRequests, TurnInstant,
};

use super::{
    family::{Counts, Families},
    pr_tree::{self, Check, Note, Standing},
    shelf, Activity, Attention, Row, SessionList, Status,
};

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
    pub waiting: Vec<usize>,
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
    /// Workstreams with a session running, waiting on background work,
    /// asking another session or queued.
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
        self.failing += usize::from(pr.check == Some(Check::Failing));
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
    number: u32,
    /// Whether it is open, a draft, merged or closed.
    state: PullRequestState,
    /// How its checks stand, while they say something.
    check: Option<Check>,
    /// How it stands.
    standing: Standing,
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

/// What a session's row in an Agents tab says of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Says {
    /// What its row in the sidebar says, but never Done.
    Status(Status),
    /// How its pull request stands, where the sidebar's row says only its
    /// age.
    Note(Note),
    /// The state of its pull request: one with nothing to note, or a draft
    /// that nothing blocks.
    State(PullRequestState),
    /// It is at rest, with no pull request.
    Idle,
}

/// What a session's row in an Agents tab comes to: "2 of 4 merged ·
/// Working", "#320 · CI running". `says` is its own session's
/// alone; `progress` and `under` count the sessions under it too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rollup {
    /// How far it got, if there is progress to report.
    pub progress: Option<Progress>,
    /// The state of the one pull request `progress` names, unless `says` is
    /// how it stands.
    pub state: Option<PullRequestState>,
    /// How the checks of the pull requests `progress` counts stand, unless
    /// `says` is that.
    pub check: Option<Check>,
    /// What it does; at rest, how its pull request stands, unless it is an
    /// orchestrator or has `under` to say.
    pub says: Option<Says>,
    /// What it says of the sessions under its own, if anything.
    pub under: Option<Counts>,
}

impl Row {
    /// Whether it runs as an orchestrator.
    fn runs_orchestrator(&self) -> bool {
        (self.parent.as_ref()).is_some_and(|parent| parent.child.runs(ORCHESTRATOR))
    }

    /// Whether rho or the user marked it Done, and it has done nothing
    /// since. Unlike [`Row::away`], a session snoozed, or quiet a while,
    /// isn't.
    pub fn finished(&self) -> bool {
        self.activity.is_idle() && shelf::marked_done(self.mark, self.updated)
    }

    /// Its [`Row::status`] in the list of the session that started it. Never
    /// Done, which marks a result the user has yet to read: the starter
    /// reads this one.
    pub fn status_for_starter(&self) -> Option<Status> {
        match self.status() {
            Some(Status::Done) => self.watching.then_some(Status::Watching),
            status => status,
        }
    }

    /// Whether it goes on without the user: it works, waits, watches, asks
    /// its starter or is queued.
    pub(super) fn in_progress(&self) -> bool {
        matches!(
            self.status_for_starter(),
            Some(
                Status::Working(_)
                    | Status::Background
                    | Status::Watching
                    | Status::Asking
                    | Status::Queued(_)
            )
        )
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
            .filter(|id| self.children.contains_key(id))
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

    /// What `row` comes to by its pull request `pr`, as a row of its own in
    /// an Agents tab.
    pub fn session_rollup(&self, row: &Row, pr: Option<PrState>) -> Rollup {
        let progress = pr.map(|pr| Progress::Pr(pr.number));
        let prs = pr.as_slice();
        self.rolled_up(row, progress, prs, stands(prs))
    }

    /// `row`'s rollup, which says its status and what is under it, and only
    /// without either what its pull requests come to, `stands`, or with none
    /// that it is idle. `progress` counts `prs`.
    fn rolled_up(
        &self,
        row: &Row,
        progress: Option<Progress>,
        prs: &[PrState],
        stands: Option<Says>,
    ) -> Rollup {
        let status = row.status_for_starter();
        let under = self.counts_shown(row, status);
        // No agent started a bot's channel.
        let idle = (prs.is_empty() && !row.is_channels()).then_some(Says::Idle);
        let rests = stands.or(idle).filter(|_| under.is_none());
        let says = status.map(Says::Status).or(rests);
        let said = match says {
            Some(Says::Note(note)) => note.check(),
            Some(Says::Status(_) | Says::State(_) | Says::Idle) | None => None,
        };
        let state = match (progress, says, prs) {
            // One not read yet has none to show.
            (Some(Progress::Pr(_)), None | Some(Says::Status(_)), [pr])
                if pr.state != PullRequestState::Unknown =>
            {
                Some(pr.state)
            }
            _ => None,
        };
        Rollup {
            progress,
            state,
            check: (prs.iter().filter_map(|pr| pr.check).min())
                .filter(|&check| Some(check) != said),
            says,
            under,
        }
    }

    /// [`Self::linked_rollup`] by one independent PR per session, where
    /// link identities aren't available.
    pub fn rollup(&self, stream: &Stream, pr: impl Fn(&SessionKey) -> Option<PrState>) -> Rollup {
        let mut sessions = self.stream_pr_sessions(stream).map(pr);
        let own = sessions.next().flatten();
        let prs: Vec<_> = own.into_iter().chain(sessions.flatten()).collect();
        self.stream_rollup(stream, &prs, usize::from(own.is_some()))
    }

    /// What `stream`'s row says: what its session does, beside the progress
    /// of all distinct pull requests linked to it or its workers.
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

    /// `stream`'s rollup by `prs`, `own` of which are its own session's.
    /// How an orchestrator's stand together is its progress's to say.
    fn stream_rollup(&self, stream: &Stream, prs: &[PrState], own: usize) -> Rollup {
        let head = &self.rows[stream.row];
        let has_workers =
            !stream.workers.is_empty() || self.unlisted_workers.contains_key(&head.id);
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
        let stands = match kind {
            StreamKind::Orchestrator => None,
            StreamKind::Worker => stands(prs),
        };
        self.rolled_up(head, progress, prs, stands)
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
        self.distinct
            .into_iter()
            .map(|(key, summary)| PrState::of(key.number(), summary))
    }
}

/// How `prs`, a session's own pull requests, stand: as the most pressing by
/// [`Standing`]. Links come in no order, so what presses alike needs one: the
/// worse checks, none last, then closed before merged.
fn stands(prs: &[PrState]) -> Option<Says> {
    let pressing = prs.iter().min_by_key(|pr| {
        let merged = pr.state == PullRequestState::Merged;
        (pr.standing.urgency, pr.check.is_none(), pr.check, merged)
    })?;
    pressing.says()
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

impl PrState {
    /// The pull request `number`, as `summary` has it; `None` before it is
    /// read.
    pub fn of(number: u32, summary: Option<&PullRequestSummary>) -> Self {
        Self {
            number,
            state: summary.map_or(PullRequestState::Unknown, |pr| pr.state),
            check: summary.and_then(Check::of),
            standing: Standing::of(summary, None),
        }
    }

    /// How it stands: what its row in the Pull request panel notes, else its
    /// state.
    fn says(self) -> Option<Says> {
        // On purpose unlike the panel, whose row shows the state beside the
        // note: a draft that nothing blocks is a draft, whatever its checks,
        // which have their dot.
        let quiet_draft = self.standing.urgency == pr_tree::Urgency::Draft;
        let note = self.standing.note.filter(|_| !quiet_draft);
        let state = (self.state != PullRequestState::Unknown).then_some(Says::State(self.state));
        note.map(Says::Note).or(state)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::HashMap;

    use crate::TurnInstant;

    use crate::{JobActivity, PullRequestReview, SessionMark};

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
        let mut link = linked("repo", number, state);
        link.summary.as_mut().expect("read link").rollup = checks;
        PrState::of(number, link.summary.as_ref())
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

    /// An orchestrator's workstream counts its workers' merged PRs, with
    /// how the checks of the open ones stand, and says what the
    /// orchestrator does, never what its workers do.
    #[test]
    fn a_workstream_counts_its_workers_prs_and_says_its_own_status() {
        use JobActivity::{Background, Queued, Waiting, Working};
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
        let mut running = failing.clone();
        running.insert("w2", pr(2, Open, Passing));
        let says = |status| Some(Says::Status(status));
        let under_it = |waiting, working| {
            Some(Counts {
                agents: 3,
                waiting,
                working,
                in_progress: working,
                ..Counts::default()
            })
        };
        let cases = [
            (vec![], &failing, Check::Failing, None, None),
            (vec![], &running, Check::Running, None, None),
            (
                vec![("w1", Queued(None)), ("w2", Waiting), ("w3", Working)],
                &failing,
                Check::Failing,
                None,
                under_it(1, 2),
            ),
            (
                vec![("orch", Background), ("w2", Waiting)],
                &failing,
                Check::Failing,
                says(Status::Background),
                under_it(1, 0),
            ),
            (
                vec![("orch", Background), ("w2", Working)],
                &failing,
                Check::Failing,
                says(Status::Background),
                None,
            ),
        ];
        for (jobs, prs, check, says, under) in cases {
            let list = list_of(orchestrated(), &jobs, &[]);
            let rollup = list.rollup(&stream(&list), |key| prs.get(key.id.as_str()).copied());
            let want = Rollup {
                progress: Some(Progress::Merged { merged: 1, of: 3 }),
                state: None,
                check: Some(check),
                says,
                under,
            };
            assert_eq!(rollup, want, "{jobs:?}");
        }

        let alone = vec![lead(), under("orch", "lead", Some(ORCHESTRATOR))];
        let list = list_of(alone, &[], &[]);
        let rollup = list.rollup(&stream(&list), |_| None);
        let want = Rollup {
            progress: Some(Progress::NoWorkers),
            state: None,
            check: None,
            says: Some(Says::Idle),
            under: None,
        };
        assert_eq!(rollup, want, "an orchestrator with no worker yet");
    }

    /// A worker on its own says its PR's number and what it does itself,
    /// and at rest how its PR stands. Whichever it says, how the checks
    /// stand isn't lost, nor said twice.
    #[test]
    fn a_solo_worker_says_its_status_then_its_pr() {
        use JobActivity::{Waiting, Working};
        use PullRequestMergeable::{Clean, Conflicting};
        use PullRequestRollup::{Failing, None as NoChecks, Passing};
        use PullRequestState::{Draft, Merged, Open, Unknown};
        let passed = Some(Check::Passed);
        let note = |note| Some(Says::Note(note));
        let state = |state| Some(Says::State(state));
        let needs_you = Some(Says::Status(Status::NeedsYou(None)));
        let works = Some(Says::Status(Status::Working(None)));
        let cases = [
            (None, None, None, Some(Says::Idle)),
            (
                None,
                Some((Open, Passing, None)),
                None,
                note(Note::Checks(Check::Passed)),
            ),
            (
                None,
                Some((Open, Passing, Some(Clean))),
                None,
                note(Note::Ready),
            ),
            (
                None,
                Some((Open, Passing, Some(Conflicting))),
                passed,
                note(Note::Conflicts),
            ),
            (None, Some((Draft, Passing, None)), passed, state(Draft)),
            (None, Some((Merged, Failing, None)), None, state(Merged)),
            (None, Some((Unknown, NoChecks, None)), None, None),
            (
                Some(Working),
                Some((Open, Failing, None)),
                Some(Check::Failing),
                works,
            ),
            (
                Some(Waiting),
                Some((Merged, Passing, None)),
                None,
                needs_you,
            ),
            (Some(Working), Some((Unknown, NoChecks, None)), None, works),
        ];
        for (activity, read, check, says) in cases {
            let jobs = Vec::from_iter(activity.map(|activity| ("s1", activity)));
            let solo = vec![lead(), under("s1", "lead", Some("pr-worker"))];
            let list = list_of(solo, &jobs, &[]);
            let pr = read.map(|(state, checks, mergeable)| {
                let mut summary = linked("repo", 7, state).summary.expect("read link");
                (summary.rollup, summary.mergeable) = (checks, mergeable);
                summary.review = Some(PullRequestReview::None);
                PrState::of(7, Some(&summary))
            });
            let mut got = list.rollup(&stream(&list), |_| pr);
            // When it began is the list's.
            if let Some(Says::Status(Status::Working(at) | Status::NeedsYou(at))) = &mut got.says {
                *at = None;
            }
            let want = Rollup {
                progress: pr.map(|pr| Progress::Pr(pr.number)),
                // What it does leaves out that its PR merged or closed.
                state: (pr.filter(|pr| activity.is_some() && pr.state != Unknown))
                    .map(|pr| pr.state),
                check,
                says,
                under: None,
            };
            assert_eq!(got, want, "{activity:?}, {pr:?}");
        }
    }

    /// A worker with several PRs says how the most pressing stands, by the
    /// order the Pull request panel lists them in, whichever comes first.
    #[test]
    fn a_worker_says_what_presses_most_of_its_prs() {
        use PullRequestRollup::{Failing, None as NoChecks, Passing, Pending};
        use PullRequestState::{Closed, Draft, Merged, Open};
        let passed = Says::Note(Note::Checks(Check::Passed));
        for (one, other, want) in [
            ((Open, Passing), (Open, Pending), passed),
            ((Open, Passing), (Open, NoChecks), passed),
            ((Draft, Passing), (Merged, Passing), Says::State(Draft)),
            ((Closed, Passing), (Merged, Passing), Says::State(Closed)),
        ] {
            let (one, other) = (pr(1, one.0, one.1), pr(2, other.0, other.1));
            for prs in [[one, other], [other, one]] {
                assert_eq!(stands(&prs), Some(want), "{prs:?}");
            }
        }

        let mut conflicts = linked("repo", 1, Draft).summary.expect("read link");
        conflicts.rollup = Passing;
        conflicts.mergeable = Some(PullRequestMergeable::Conflicting);
        let conflicts = PrState::of(1, Some(&conflicts));
        let fails = pr(2, Draft, Failing);
        for prs in [[conflicts, fails], [fails, conflicts]] {
            let want = Says::Note(Note::Checks(Check::Failing));
            assert_eq!(stands(&prs), Some(want), "{prs:?}");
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
    /// and its lead counts it. Seeing it changes nothing; its next turn or
    /// a Done mark does. A lead's own failure is a main session's: seeing
    /// it clears it, and it doesn't count as Done.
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
        let open = pr(1, Open, Passing);
        let merged = pr(1, Merged, Passing);
        // The case, who works, whether the worker is marked Done, its PR,
        // and whether it says it failed.
        let cases = [
            ("open", None, false, open, true),
            ("merged", None, false, merged, true),
            ("its orchestrator works", Some("orch"), false, open, true),
            ("its next turn", Some("w1"), false, open, false),
            ("marked Done", None, true, open, false),
        ];
        for (case, works, done, pr, fails) in cases {
            let jobs = Vec::from_iter(works.map(|text| (text, Working)));
            let done: &[&str] = if done { &["w1"] } else { &[] };
            for seen in [None, Some(6)] {
                let mut list = list_of(saved(), &jobs, done);
                list.set_last_turns(&here(), failed(&["w1"], seen));
                rebuild(&mut list, 10);
                let of = |key: &SessionKey| (*key == id("w1")).then_some(pr);
                let row = list.row(&id("w1")).expect("the worker");
                let says = list.session_rollup(row, Some(pr)).says;
                let failed = says == Some(Says::Status(Status::Failed));
                assert_eq!(failed, fails, "{case}");
                let summary = list.lead_summary(lead_index(&list), of);
                assert_eq!(summary.failed, usize::from(fails), "{case}");
                let unseen = usize::from(fails && seen.is_none());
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

    /// The starter reads what its sessions come to, so none of them says
    /// Done to it: at rest one says how its pull request stands, or that it
    /// is idle, seen by a person or not, and how many under it go on. One
    /// that needs the person comes first.
    #[test]
    fn a_session_never_says_done_to_its_starter() {
        use JobActivity::{Asking, Background, Waiting, Working};
        use PullRequestState::Merged;
        // The case, what the workers do, who watches a pull request, the
        // session asked of, its pull request, and what it says of itself and
        // of how many under it: those that need the person, and go on.
        type Case<'a> = (
            &'a str,
            &'a [(&'a str, JobActivity)],
            &'a [&'a str],
            (&'a str, Option<PrState>),
            (Option<Says>, Option<(usize, usize)>),
        );
        let merged = Some(pr(1, Merged, PullRequestRollup::Passing));
        let idle = Some(Says::Idle);
        let cases: [Case<'_>; 9] = [
            ("no PR", &[], &[], ("w1", None), (idle, None)),
            (
                "merged",
                &[],
                &[],
                ("w1", merged),
                (Some(Says::State(Merged)), None),
            ),
            (
                "watching",
                &[],
                &["w1"],
                ("w1", merged),
                (Some(Says::Status(Status::Watching)), None),
            ),
            ("all at rest", &[], &[], ("orch", None), (idle, None)),
            (
                "two go on",
                &[("w1", Working), ("w2", Background)],
                &[],
                ("orch", merged),
                (None, Some((0, 2))),
            ),
            (
                "one needs the person",
                &[("w1", Asking), ("w2", Waiting)],
                &["w3"],
                ("orch", merged),
                (None, Some((1, 2))),
            ),
            (
                "one goes on further down",
                &[("helper", Working)],
                &[],
                ("orch", merged),
                (None, Some((0, 1))),
            ),
            ("a started lead", &[], &[], ("second", None), (idle, None)),
            (
                "a started lead's worker goes on",
                &[("deep", Working)],
                &[],
                ("second", None),
                (None, Some((0, 1))),
            ),
        ];
        let sessions = [
            "orch", "w1", "w2", "w3", "helper", "second", "stream", "deep",
        ];
        for (case, jobs, watching, (asked, pr), want) in cases {
            for seen in [None, Some(6)] {
                let saved = vec![
                    lead(),
                    under("orch", "lead", Some(ORCHESTRATOR)),
                    under("w1", "orch", None),
                    under("w2", "orch", None),
                    under("w3", "orch", None),
                    under("helper", "w1", None),
                    SavedSession {
                        kind: Kind::Lead,
                        ..under("second", "lead", Some("lead"))
                    },
                    under("stream", "second", Some(ORCHESTRATOR)),
                    under("deep", "stream", None),
                ];
                let mut list = list_of(saved, jobs, &[]);
                let turn = crate::LastTurn {
                    seen: crate::SessionSeen::new(Some(5), seen),
                    prompted_by: Some(crate::PromptedBy::Person),
                    ..crate::LastTurn::default()
                };
                let turns = sessions.map(|text| (id(text), turn));
                list.set_last_turns(&here(), HashMap::from(turns));
                rebuild_watching(&mut list, 10, watching);
                let row = list.row(&id(asked)).expect("listed");
                if seen.is_none() {
                    assert_eq!(row.status(), Some(Status::Done), "{case}: the sidebar");
                }
                let rollup = list.session_rollup(row, pr);
                let under = rollup.under.map(|under| (under.waiting, under.in_progress));
                assert_eq!((rollup.says, under), want, "{case}, seen {seen:?}");
            }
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
            (rollup(orch).says, rollup(orch).check),
            (None, Some(Check::Failing)),
            "never as if one of its own pull requests spoke for all"
        );
        assert_eq!(
            rollup(solo).says,
            Some(Says::Note(Note::Checks(Check::Passed)))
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
                state: None,
                check: None,
                says: None,
                under: None,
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
                state: None,
                check: None,
                says: Some(Says::State(PullRequestState::Draft)),
                under: None,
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
        assert_eq!(linked.says, None);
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
            assert_eq!(rollup.check, Some(Check::Passed));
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
    pub(in crate::session_list) fn question(id: u64, title: &str) -> crate::InputRequest {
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
