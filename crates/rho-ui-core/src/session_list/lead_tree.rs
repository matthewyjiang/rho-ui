//! An active lead's tree, as its card in the sidebar lays it out under the
//! lead's own row: first a row for each request anywhere under the lead
//! that waits on the person, oldest first; then one row per workstream, a
//! session the lead started itself, either an orchestrator, which runs
//! workers, or a worker on its own, each with what it comes to
//! ([`Rollup`]); then a line over the finished workstreams, which rho
//! marked Done (as it does once a session's last pull request merges) or
//! the user did ([`Row::finished`]). Workers never show here: an
//! orchestrator's or a lead's Agents tab lists them.

use web_time::Instant;

use crate::{PullRequestRollup, PullRequestState, QueuePlace, SessionKey};

use super::shelf;
use super::{Activity, Attention, Fold, Item, Passes, Row, SessionList, Status};
use crate::Kind;

use super::family::Families;

/// The agent an orchestrator runs as: rho's built-in `orchestrator`.
const ORCHESTRATOR: &str = "orchestrator";

/// A workstream under a lead: the session the lead started, and the
/// workers it started in turn, which its rollup and its rank read; the
/// sidebar never lists them.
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
    /// An orchestrator, which starts a worker per pull request; or any
    /// session the lead started that started others.
    Orchestrator,
    /// A worker the lead started itself, for one pull request.
    Worker,
}

/// What waits under a lead: the requests for the person, oldest first,
/// then its workstreams at work, most pressing first, then those finished.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LeadTree {
    /// The requests for the person, oldest first.
    pub asks: Vec<AskLine>,
    /// Its workstreams at work, most pressing first.
    pub active: Vec<Stream>,
    /// Its workstreams rho or the user marked Done.
    pub done: Vec<Stream>,
}

/// The line in a lead's card over its workstreams rho or the user marked
/// Done ([`Row::finished`]), and whether they show under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DoneLine {
    /// The lead's index into the rows.
    pub lead: usize,
    /// How many it holds.
    pub count: usize,
    /// Whether they show: opened by the user, or held open
    /// ([`Fold::Showing`]) while a search runs or one of them is on
    /// screen, when a click can't close it.
    pub fold: Fold,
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
    /// An orchestrator's workers whose pull requests merged, of all.
    Merged {
        /// How many merged.
        merged: usize,
        /// How many workers it started.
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
    /// How far it got, when it has a pull request or is an orchestrator.
    pub progress: Option<Progress>,
    /// What it does.
    pub phase: Phase,
}

impl Row {
    /// Whether it runs as an orchestrator.
    fn runs_orchestrator(&self) -> bool {
        let child = self.parent.as_ref().map(|parent| &parent.child);
        child.and_then(|child| child.label(self.runtime)) == Some(ORCHESTRATOR)
    }

    /// When it began to wait on the person, while it has requests for them
    /// ([`Row::asks`]). An answer here takes it out of waiting at once,
    /// before the daemon's next job listing drops the request.
    fn waiting_since(&self) -> Option<Instant> {
        match self.activity {
            Activity::Waiting(since) if !self.asks.is_empty() => Some(since),
            _ => None,
        }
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
    /// Lead `top`'s tree: its workstreams that `shows`, by row, and that
    /// `searched`, or that have a worker that does, and the requests for
    /// the person of the sessions under it that `searched`. A workstream's
    /// workers are all of its own, so its rollup doesn't change with the
    /// filter.
    fn tree_of(
        &self,
        families: &Families,
        top: usize,
        shows: impl Fn(usize) -> bool,
        searched: impl Fn(usize) -> bool,
    ) -> LeadTree {
        let lead = &self.rows[top].id;
        let members: Vec<usize> = families
            .members(top)
            .iter()
            .copied()
            .filter(|&ix| !self.rows[ix].is_delegated())
            .collect();
        let stream_of = |row: usize| -> Stream {
            let id = &self.rows[row].id;
            let workers: Vec<usize> = members
                .iter()
                .copied()
                .filter(|&ix| self.rows[ix].parent_id() == Some(id))
                .collect();
            let kind = if self.rows[row].runs_orchestrator() || !workers.is_empty() {
                StreamKind::Orchestrator
            } else {
                StreamKind::Worker
            };
            Stream { row, kind, workers }
        };
        let streams: Vec<Stream> = members
            .iter()
            .copied()
            .filter(|&ix| self.rows[ix].parent_id() == Some(lead) && shows(ix))
            .map(stream_of)
            .filter(|stream| searched(stream.row) || stream.workers.iter().any(|&ix| searched(ix)))
            .collect();
        let mut asks: Vec<(Instant, AskLine)> = members
            .iter()
            .copied()
            .filter(|&row| searched(row))
            .filter_map(|row| Some((row, self.rows[row].waiting_since()?)))
            .flat_map(|(row, since)| {
                (0..self.rows[row].asks.len()).map(move |ask| (since, AskLine { row, ask }))
            })
            .collect();
        // Stable, so a session's own requests keep their order.
        asks.sort_by_key(|&(since, _)| since);
        let (mut active, done): (Vec<Stream>, Vec<Stream>) = streams
            .into_iter()
            .partition(|stream| !self.rows[stream.row].finished());
        // Stable, so streams that tie keep their order, newest first.
        active.sort_by_key(|stream| self.stream_attention(stream));
        LeadTree {
            asks: asks.into_iter().map(|(_, line)| line).collect(),
            active,
            done,
        }
    }

    /// Lead `id`'s whole tree, whatever the search and the filter show, as
    /// its Agents tab lists it; `None` for a session the list doesn't hold
    /// on its own.
    pub fn lead_tree(&self, id: &SessionKey) -> Option<LeadTree> {
        let families = Families::of(&self.rows);
        let top = self.rows.iter().position(|row| row.id == *id)?;
        if families.starter(top).is_some() {
            return None;
        }
        Some(self.tree_of(&families, top, |_| true, |_| true))
    }

    /// Pushes lead `top`'s tree under its row, of the sessions under it
    /// that the filter shows and that match the search, or whose lead or
    /// workstream does, by `passes`; see the module's docs. Its
    /// workstreams go in `streams`, which [`Item::Stream`] indexes. The
    /// done line shows its workstreams while the user opened it, and holds
    /// them open during a search or while one of them, or a worker of one,
    /// is on screen.
    pub(super) fn push_lead_tree(
        &self,
        items: &mut Vec<Item>,
        streams: &mut Vec<Stream>,
        families: &Families,
        top: usize,
        passes: &[Passes],
    ) {
        let tree = self.tree_of(
            families,
            top,
            |ix| passes[ix].filter,
            |ix| passes[ix].search || passes[top].search,
        );
        items.extend(tree.asks.into_iter().map(Item::Ask));
        for stream in tree.active {
            items.push(Item::Stream(streams.len()));
            streams.push(stream);
        }
        if tree.done.is_empty() {
            return;
        }
        let on_screen = |stream: &Stream| {
            let shown = |ix: usize| self.on_screen() == Some(&self.rows[ix].id);
            shown(stream.row) || stream.workers.iter().copied().any(shown)
        };
        let fold = if !self.query.is_empty() || tree.done.iter().any(on_screen) {
            Fold::Showing
        } else if self.open_settled.contains(&self.rows[top].id) {
            Fold::Open
        } else {
            Fold::Closed
        };
        items.push(Item::LeadDone(DoneLine {
            lead: top,
            count: tree.done.len(),
            fold,
        }));
        if fold != Fold::Closed {
            for stream in tree.done {
                items.push(Item::Stream(streams.len()));
                streams.push(stream);
            }
        }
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

    /// The workstream an [`Item::Stream`] points at.
    pub fn stream_at(&self, ix: usize) -> &Stream {
        &self.streams[ix]
    }

    /// What `stream` comes to, by each session's pull request as `pr`
    /// says: an orchestrator's by its workers', a worker's by its own.
    pub fn rollup(&self, stream: &Stream, pr: impl Fn(&SessionKey) -> Option<PrState>) -> Rollup {
        let head = &self.rows[stream.row];
        let workers: Vec<&Row> = stream.workers.iter().map(|&ix| &self.rows[ix]).collect();
        match stream.kind {
            StreamKind::Worker => head.rollup(pr(&head.id)),
            StreamKind::Orchestrator => {
                let prs: Vec<PrState> = workers.iter().filter_map(|row| pr(&row.id)).collect();
                let merged = prs.iter().filter(|pr| pr.state == PullRequestState::Merged);
                let progress = if workers.is_empty() {
                    Progress::NoWorkers
                } else {
                    Progress::Merged {
                        merged: merged.count(),
                        of: workers.len(),
                    }
                };
                Rollup {
                    progress: Some(progress),
                    phase: phase(head, &workers, &prs, stream.kind),
                }
            }
        }
    }
}

/// What a workstream of `kind` is doing, led by `head`, with `workers` and
/// their pull requests `prs` (a worker's own, on its own): the person
/// first, then what stops it, then its own Done or merge, then work, then
/// how its pull requests stand.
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
    } else if kind == StreamKind::Worker && all_merged {
        Phase::Merged
    } else if head.finished() {
        Phase::Done
    } else if head.status() == Some(Status::Asking) {
        Phase::Asking
    } else if status_of(|s| matches!(s, Status::Working(_) | Status::Background)).is_some() {
        Phase::Working
    } else if let Some(Status::Queued(place)) = status_of(|s| matches!(s, Status::Queued(_))) {
        Phase::Queued(place)
    } else if checks(PullRequestRollup::Failing) {
        Phase::CiFailing
    } else if checks(PullRequestRollup::Pending) {
        Phase::CiRunning
    } else if kind == StreamKind::Worker && state(PullRequestState::Closed) {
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

    use web_time::Instant;

    use crate::{JobActivity, SessionMark};

    use super::*;
    use crate::session_list::{
        tests::{ended, here, id, job, mark, rebuild, saved, shown},
        JobSession, SavedSession,
    };
    use crate::Kind;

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
        list.set_jobs(&here(), jobs, Instant::now(), 10);
        rebuild(&mut list, 10);
        list
    }

    /// The workstreams the list shows under lead "lead", with its finished
    /// ones open.
    fn streams(list: &mut SessionList) -> Vec<Stream> {
        list.toggle_settled(&id("lead"));
        rebuild(list, 10);
        list.items()
            .iter()
            .filter_map(|&item| match item {
                Item::Stream(ix) => Some(list.stream_at(ix).clone()),
                _ => None,
            })
            .collect()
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
            let mut list = list_of(orchestrated(), jobs, done);
            let [stream] = &streams(&mut list)[..] else {
                panic!("{case}: one workstream");
            };
            let rollup = list.rollup(stream, |key| {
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
        let mut list = list_of(alone, &[], &[]);
        let stream = streams(&mut list).remove(0);
        let rollup = list.rollup(&stream, |_| None);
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
            let mut list = list_of(solo, &jobs, done);
            let stream = streams(&mut list).remove(0);
            let want = Rollup {
                progress: pr.map(|pr| Progress::Pr(pr.number)),
                phase,
            };
            let case = format!("{activity:?}, done {done:?}, {pr:?}");
            assert_eq!(list.rollup(&stream, |_| pr), want, "{case}");
        }
    }

    /// A lead's card lists its workstreams, what presses most first, and
    /// never their workers; those rho marked Done fold into a line that
    /// counts them and opens to list them, or shows them while a search
    /// finds them. A quiet one, unmarked, stays.
    #[test]
    fn a_leads_card_lists_its_workstreams_and_folds_the_done() {
        let saved = vec![
            lead(),
            under("orch", "lead", Some(ORCHESTRATOR)),
            under("w1", "orch", Some("pr-worker")),
            under("quiet", "lead", Some("pr-worker")),
            under("merged", "lead", Some("pr-worker")),
        ];
        let mut list = list_of(saved, &[("w1", JobActivity::Working)], &["merged"]);
        let card = ["[Leads]", "Lead", "= orch", "= quiet", "› 1 done", "--"];
        assert_eq!(shown(&list)[..card.len()], card);

        list.toggle_settled(&id("lead"));
        rebuild(&mut list, 10);
        let open = [
            "[Leads]",
            "Lead",
            "= orch",
            "= quiet",
            "⌄ 1 done",
            "= merged",
            "--",
        ];
        assert_eq!(shown(&list)[..open.len()], open);

        // A week on, the quiet one is no less at work: only a Done mark
        // folds a workstream.
        list.toggle_settled(&id("lead"));
        rebuild(&mut list, 10 + shelf::QUIET_AFTER);
        assert_eq!(shown(&list)[..card.len()], card);

        // A search that finds a finished one shows it, its line held open.
        list.set_query("merged");
        rebuild(&mut list, 10);
        let found = [
            "[Leads • 1, 0 waiting, 0 done]",
            "Lead",
            "• 1 done",
            "= merged",
            "--",
        ];
        assert_eq!(shown(&list), found);
    }

    /// Folded, the leads' header counts the leads that wait on the person
    /// and those whose own turn ended, not one whose session's did, and
    /// draws only the card of the lead whose family is on screen. A search
    /// holds them open.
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
        list.set_seen(&here(), ended(&["ended", "w1"]));
        let asking = JobSession {
            parent: Some(id("asks")),
            ..job("w2", JobActivity::Waiting, None)
        };
        list.set_jobs(&here(), vec![asking], Instant::now(), 10);
        list.toggle_leads();
        rebuild(&mut list, 10);
        let folded = "[Leads › 3, 1 waiting, 1 done]";
        assert_eq!(shown(&list), [folded]);

        list.set_on_screen(Some(&id("w1")));
        rebuild(&mut list, 10);
        assert_eq!(shown(&list), [folded, "quiet", "= w1", "--"]);

        list.set_on_screen(None);
        list.set_query("asks");
        rebuild(&mut list, 10);
        let found = shown(&list);
        assert_eq!(found[..2], ["[Leads • 1, 1 waiting, 0 done]", "asks"]);
    }

    /// rho marks an orchestrator Done when it reports done, and a later
    /// report clears the mark: its workstream folds while the mark holds,
    /// and comes back to its live row once it clears, or at once while the
    /// later report's turn runs.
    #[test]
    fn a_done_workstream_unfolds_once_its_mark_clears() {
        let saved = || vec![lead(), under("orch", "lead", Some(ORCHESTRATOR))];
        let mut list = list_of(saved(), &[], &["orch"]);
        let folded = ["[Leads]", "Lead", "› 1 done", "--"];
        assert_eq!(shown(&list)[..folded.len()], folded);

        let live = ["[Leads]", "Lead", "= orch", "--"];
        let running = vec![job("orch", JobActivity::Working, None)];
        list.set_jobs(&here(), running, Instant::now(), 11);
        rebuild(&mut list, 11);
        assert_eq!(shown(&list)[..live.len()], live, "its turn runs");

        let mut list = list_of(saved(), &[], &["orch"]);
        list.set_saved(&here(), saved());
        rebuild(&mut list, 11);
        assert_eq!(shown(&list)[..live.len()], live, "its mark cleared");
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

    /// The card's needs-you rows come oldest wait first, a session's own
    /// requests in their order. A finished workstream on screen, or one of
    /// its workers, holds the done line open, which a click can't close;
    /// once it leaves the screen the line folds as the user left it.
    #[test]
    fn asks_come_oldest_first_and_an_open_done_stream_holds_its_line() {
        let saved = vec![
            lead(),
            under("orch", "lead", Some(ORCHESTRATOR)),
            under("w1", "orch", Some("pr-worker")),
            under("solo", "lead", Some("pr-worker")),
            under("merged", "lead", Some("pr-worker")),
            under("w2", "merged", Some("pr-worker")),
        ];
        let mut list = list_of(saved, &[], &["merged"]);
        let waits = |text: &str, asks: Vec<crate::InputRequest>| JobSession {
            asks,
            ..job(text, JobActivity::Waiting, None)
        };
        let early = Instant::now();
        list.set_jobs(
            &here(),
            vec![waits("solo", vec![question(1, "Ship it?")])],
            early,
            11,
        );
        let both = vec![
            waits("w1", vec![question(2, "Rebase?"), question(3, "Squash?")]),
            waits("solo", vec![question(1, "Ship it?")]),
        ];
        let later = early + std::time::Duration::from_secs(1);
        list.set_jobs(&here(), both, later, 12);
        rebuild(&mut list, 12);
        let asks: Vec<String> = shown(&list)
            .into_iter()
            .filter(|item| item.starts_with('!'))
            .collect();
        assert_eq!(
            asks,
            ["! Ship it? (solo)", "! Rebase? (w1)", "! Squash? (w1)"]
        );

        list.set_on_screen(Some(&id("w2")));
        rebuild(&mut list, 12);
        let held = ["• 1 done", "= merged", "--"];
        assert_eq!(shown(&list)[shown(&list).len() - 3..], held, "held open");
        list.set_on_screen(None);
        rebuild(&mut list, 12);
        assert!(
            shown(&list).contains(&"› 1 done".to_owned()),
            "folded as left"
        );
    }
}
