//! The pull requests of a session's whole tree, as its Pull request panel
//! lists them: whose sessions they come from ([`PrTree`]), which session
//! each belongs to ([`PrTree::pull_requests`]), how each stands
//! ([`Standing`]), and what folds away ([`PrList`]).

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    sync::Arc,
};

use crate::{
    pr_set::{set_prs, PrFrom},
    LinkedPullRequest, PrKey, PullRequestId, PullRequestLinkOrigin, PullRequestMergeable,
    PullRequestReview, PullRequestRollup, PullRequestState, PullRequestSummary, PullRequestTrouble,
    SessionKey, SessionPullRequests, SetPr,
};

use super::{lead_tree::read_priority, plain_title, Row, SessionList, UNTITLED};

/// A session whose pull requests the panel lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrMember {
    /// The session.
    pub id: SessionKey,
    /// Its title, as an agent's row shows it.
    pub title: Arc<str>,
    /// How far under the panel's session it is: 0 for that one itself.
    pub depth: usize,
    /// The child of the panel's session it is or is under, as an index
    /// into [`PrTree::members`]; `None` for the panel's session.
    pub stream: Option<usize>,
    /// What still lists it.
    pub listed: Listing,
}

/// What still lists a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listing {
    /// It has a row, so it can be opened.
    Row,
    /// Only its job: its worktree was removed, or it was deleted.
    Job,
    /// Only the machine that started it, which calls the session's own
    /// machine this ([`super::Row::only_heard`]).
    Heard(Arc<str>),
}

/// A session and every session under it, however deep. A lead started by
/// any of them keeps its work to itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrTree {
    /// The panel's session, then each session before those it started, in
    /// the list's order.
    pub members: Vec<PrMember>,
    /// The titles of the leads any of them started.
    pub leads: Vec<Arc<str>>,
}

/// A pull request of a tree, under the one session it belongs to.
#[derive(Clone, Copy, Debug)]
pub struct TreePr<'a> {
    /// Its session, as an index into [`PrTree::members`].
    pub owner: usize,
    /// Which pull request it is, as its session names it.
    pub id: &'a PullRequestId,
    /// The newest read of it any session of the tree has.
    pub summary: Option<&'a PullRequestSummary>,
    /// Its session's link to it; `None` for one only a branch finds.
    pub link: Option<&'a LinkedPullRequest>,
    /// Whether only the repositories in some folders have it, so it is no
    /// session's: its owner is just the nearest that works in one.
    pub in_folder: bool,
    /// How it stands.
    pub standing: Standing,
}

impl<'a> TreePr<'a> {
    /// `pr`, of the tree's member `owner`.
    pub fn new(owner: usize, pr: SetPr<'a>) -> Self {
        let SetPr {
            id,
            summary,
            link,
            from,
        } = pr;
        Self {
            owner,
            id,
            summary,
            link,
            in_folder: matches!(from, PrFrom::Repo(_)),
            standing: Standing::of(summary, link.and_then(|link| link.trouble.as_ref())),
        }
    }
}

/// How a pull request stands: what its row says beside its state's icon, and
/// where that puts it. [`Self::of`] alone decides both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    /// Where it goes in a list.
    pub urgency: Urgency,
    /// What its row says; `None` for nothing.
    pub note: Option<Note>,
}

/// Where a pull request goes in a list, most pressing first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Urgency {
    /// Open, with failing checks.
    Failing,
    /// Open, and it conflicts with its base.
    Conflicting,
    /// A draft with failing checks, or that conflicts with its base.
    BlockedDraft,
    /// Open, and nothing keeps it from being merged.
    Ready,
    /// Open, and no check holds it up.
    Open,
    /// Open, with checks running.
    Running,
    /// In a state a newer rho sends.
    Unknown,
    /// Any other draft.
    Draft,
    /// Its summary couldn't be read.
    Unread,
    /// Its summary is on its way.
    Loading,
    /// Merged or closed.
    Ended,
}

/// What a pull request's row says beside its state's icon: one thing, the
/// one that stops it first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// How its checks stand.
    Checks(Check),
    /// It conflicts with its base.
    Conflicts,
    /// Its checks passed, it merges cleanly, and it lacks no review.
    Ready,
}

impl Note {
    /// `pr`'s. Failing checks come before a conflict. What rho doesn't know
    /// or doesn't say of the merge or the review adds nothing to the checks.
    fn of(pr: &PullRequestSummary) -> Option<Self> {
        let is_open = match pr.state {
            PullRequestState::Open => true,
            PullRequestState::Draft => false,
            _ => return None,
        };
        let check = Check::of(pr);
        let is_reviewed = matches!(
            pr.review,
            Some(PullRequestReview::None | PullRequestReview::Approved)
        );
        match (check, pr.mergeable) {
            (Some(Check::Failing), _) => Some(Self::Checks(Check::Failing)),
            (_, Some(PullRequestMergeable::Conflicting)) => Some(Self::Conflicts),
            (Some(Check::Passed), Some(PullRequestMergeable::Clean)) if is_open && is_reviewed => {
                Some(Self::Ready)
            }
            _ => check.map(Self::Checks),
        }
    }

    /// How the checks stand, if it says that.
    pub(super) fn check(self) -> Option<Check> {
        match self {
            Self::Checks(check) => Some(check),
            Self::Ready => Some(Check::Passed),
            Self::Conflicts => None,
        }
    }
}

/// How an open pull request's checks stand, worst first: those of several
/// come to the worst.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Check {
    /// One failed.
    Failing,
    /// Some still run.
    Running,
    /// All passed.
    Passed,
    /// The forge couldn't tell, or a value a newer rho sends.
    Unknown,
}

impl Check {
    /// `pr`'s, while they say something: one that ended has them as
    /// history, and one with no checks has none to show.
    pub fn of(pr: &PullRequestSummary) -> Option<Self> {
        if !matches!(pr.state, PullRequestState::Open | PullRequestState::Draft) {
            return None;
        }
        match pr.rollup {
            PullRequestRollup::Failing => Some(Self::Failing),
            PullRequestRollup::Pending => Some(Self::Running),
            PullRequestRollup::Passing => Some(Self::Passed),
            PullRequestRollup::None => None,
            _ => Some(Self::Unknown),
        }
    }

    /// How they stand, as a pull request's mark says it.
    pub fn words(self) -> &'static str {
        match self {
            Self::Failing => "checks failing",
            Self::Running => "checks running",
            Self::Passed => "checks passing",
            Self::Unknown => "checks unknown",
        }
    }
}

impl Standing {
    /// How the pull request `summary` is of stands; with no summary, `trouble`
    /// is why, if anything is.
    pub fn of(summary: Option<&PullRequestSummary>, trouble: Option<&PullRequestTrouble>) -> Self {
        let Some(pr) = summary else {
            let urgency = trouble.map_or(Urgency::Loading, |_| Urgency::Unread);
            return Self {
                urgency,
                note: None,
            };
        };
        let note = Note::of(pr);
        let urgency = match (pr.state, note) {
            (PullRequestState::Open, Some(Note::Checks(Check::Failing))) => Urgency::Failing,
            (PullRequestState::Open, Some(Note::Conflicts)) => Urgency::Conflicting,
            (PullRequestState::Open, Some(Note::Ready)) => Urgency::Ready,
            (PullRequestState::Open, Some(Note::Checks(Check::Running))) => Urgency::Running,
            (PullRequestState::Open, _) => Urgency::Open,
            (PullRequestState::Draft, Some(Note::Checks(Check::Failing) | Note::Conflicts)) => {
                Urgency::BlockedDraft
            }
            (PullRequestState::Draft, _) => Urgency::Draft,
            (PullRequestState::Merged | PullRequestState::Closed, _) => Urgency::Ended,
            _ => Urgency::Unknown,
        };
        Self { urgency, note }
    }
}

/// How strongly a session claims a pull request, strongest last.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Claim {
    /// Its folder holds a repository on the pull request's branch, which
    /// makes it no session's: the one least deep has it.
    Folder(Reverse<usize>),
    /// It links it: the deeper session, then the earlier link.
    Link(usize, Reverse<u64>),
    /// It is its branch's: likewise.
    Branch(usize, Reverse<u64>),
}

impl Claim {
    /// That of a session `depth` under the panel's to `pr`.
    fn of(pr: &SetPr<'_>, depth: usize) -> Self {
        let linked_at = Reverse(pr.link.map_or(u64::MAX, |link| link.linked_at));
        let for_branch = (pr.link).is_some_and(|link| link.origin == PullRequestLinkOrigin::Branch);
        match pr.from {
            PrFrom::Repo(_) => Self::Folder(Reverse(depth)),
            PrFrom::Link if !for_branch => Self::Link(depth, linked_at),
            PrFrom::Link | PrFrom::Branch => Self::Branch(depth, linked_at),
        }
    }
}

impl PrTree {
    /// Whether the session is alone: nothing is under it, and it started
    /// no lead.
    pub fn is_lone(&self) -> bool {
        self.members.len() <= 1 && self.leads.is_empty()
    }

    /// Every pull request of the tree once, most pressing first, each under
    /// the session whose branch it is, else the one deepest in the tree,
    /// else the one that linked it first; one that only the repositories in
    /// some folders have, under the session nearest the panel's. Those that
    /// ended come last, the one that changed last first; others that tie
    /// keep the order of their sessions, the panel's own first. `sets` gives
    /// each session's pull requests, once known.
    pub fn pull_requests<'a>(
        &self,
        sets: impl Fn(&SessionKey) -> Option<&'a SessionPullRequests>,
    ) -> Vec<TreePr<'a>> {
        let mut at: HashMap<PrKey, usize> = HashMap::new();
        let mut found: Vec<(Claim, usize, SetPr<'a>)> = Vec::new();
        for (owner, member) in self.members.iter().enumerate() {
            for pr in sets(&member.id).into_iter().flat_map(set_prs) {
                let claim = Claim::of(&pr, member.depth);
                let ix = *at.entry(PrKey::of(pr.id)).or_insert(found.len());
                let Some(kept) = found.get_mut(ix) else {
                    found.push((claim, owner, pr));
                    continue;
                };
                let newest = match (kept.2.summary, pr.summary) {
                    (Some(a), Some(b)) if read_priority(b) > read_priority(a) => Some(b),
                    (a, b) => a.or(b),
                };
                if claim > kept.0 {
                    *kept = (claim, owner, pr);
                }
                kept.2.summary = newest;
            }
        }
        let mut prs: Vec<TreePr<'a>> = found
            .into_iter()
            .map(|(_, owner, pr)| TreePr::new(owner, pr))
            .collect();
        prs.sort_by(|a, b| {
            let ended = |pr: &TreePr<'a>| {
                let summary = pr.summary.filter(|_| pr.standing.urgency == Urgency::Ended);
                Reverse(summary.map(|pr| pr.updated_at.as_str()))
            };
            (a.standing.urgency, ended(a), a.owner).cmp(&(b.standing.urgency, ended(b), b.owner))
        });
        prs
    }
}

/// How a row names its pull request: as short as is still clear among those
/// it is listed with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Naming {
    /// By its number: all are of one repository.
    Number,
    /// By its repository's name and its number.
    Repository,
    /// In full: two owners or hosts share a repository's name.
    Full,
}

impl Naming {
    /// How to name each of `prs`.
    pub fn of(prs: &[TreePr<'_>]) -> Self {
        let lower = |text: &str| text.to_ascii_lowercase();
        let repos: HashSet<_> = prs
            .iter()
            .map(|pr| (lower(&pr.id.name), lower(&pr.id.owner), lower(&pr.id.host)))
            .collect();
        let names: HashSet<&String> = repos.iter().map(|(name, ..)| name).collect();
        if repos.len() <= 1 {
            Self::Number
        } else if names.len() == repos.len() {
            Self::Repository
        } else {
            Self::Full
        }
    }
}

/// How a list folds the pull requests that ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldEnded {
    /// One fold for each child of the panel's session, as a lead's
    /// workstreams, one for its own, and one for those in folders alone.
    ByStream,
    /// One fold for all.
    Together,
}

/// A tree's pull requests as its list shows them.
#[derive(Clone, Debug, Default)]
pub struct PrList<'a> {
    /// Those that ask for something, most pressing first.
    pub open: Vec<TreePr<'a>>,
    /// The drafts that nothing blocks.
    pub drafts: Vec<TreePr<'a>>,
    /// Those whose summary couldn't be read.
    pub unread: Vec<TreePr<'a>>,
    /// Those merged and closed.
    pub ended: Vec<EndedPrs<'a>>,
    /// Whether summaries are still on their way, so a count may change.
    pub loading: bool,
}

/// Whose the merged and closed pull requests of one fold are, in the order
/// the folds go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EndedOf {
    /// All of them, folded [together](FoldEnded::Together).
    Tree,
    /// The panel's session's own.
    Own,
    /// Those of a child of the panel's session and the sessions under it,
    /// as an index into [`PrTree::members`].
    Stream(usize),
    /// No session's ([`TreePr::in_folder`]).
    Folder,
}

/// The merged and closed pull requests that fold into one line.
#[derive(Clone, Debug)]
pub struct EndedPrs<'a> {
    /// Whose they are.
    pub of: EndedOf,
    /// The pull requests.
    pub prs: Vec<TreePr<'a>>,
    /// Whether summaries that may add to them are still on their way.
    pub loading: bool,
}

impl<'a> PrList<'a> {
    /// Lays out `prs`, as [`PrTree::pull_requests`] of `tree` orders them.
    /// The folds of ended ones follow the order of `tree`, the folders' last.
    pub fn of(prs: Vec<TreePr<'a>>, tree: &PrTree, fold: FoldEnded) -> Self {
        let mut list = Self::default();
        let mut ended: HashMap<EndedOf, Vec<TreePr<'a>>> = HashMap::new();
        let mut loading = HashSet::new();
        for pr in prs {
            let of = match (fold, tree.members[pr.owner].stream) {
                (FoldEnded::Together, _) => EndedOf::Tree,
                (FoldEnded::ByStream, _) if pr.in_folder => EndedOf::Folder,
                (FoldEnded::ByStream, Some(stream)) => EndedOf::Stream(stream),
                (FoldEnded::ByStream, None) => EndedOf::Own,
            };
            match pr.standing.urgency {
                Urgency::Failing
                | Urgency::Conflicting
                | Urgency::BlockedDraft
                | Urgency::Ready
                | Urgency::Open
                | Urgency::Running
                | Urgency::Unknown => list.open.push(pr),
                Urgency::Draft => list.drafts.push(pr),
                Urgency::Unread => list.unread.push(pr),
                Urgency::Loading => {
                    loading.insert(of);
                }
                Urgency::Ended => ended.entry(of).or_default().push(pr),
            }
        }
        list.ended = ended
            .into_iter()
            .map(|(of, prs)| EndedPrs {
                of,
                prs,
                loading: loading.contains(&of),
            })
            .collect();
        list.ended.sort_by_key(|ended| ended.of);
        list.loading = !loading.is_empty();
        list
    }
}

impl SessionList {
    /// The tree of `top`, whatever the search and the filter show.
    pub fn pr_tree(&self, top: &SessionKey) -> PrTree {
        let mut children: HashMap<&SessionKey, Vec<&SessionKey>> = HashMap::new();
        let mut leads: HashMap<&SessionKey, Vec<Arc<str>>> = HashMap::new();
        let mut rows: HashMap<&SessionKey, &Row> = HashMap::new();
        for row in self.rows() {
            rows.insert(&row.id, row);
            if row.is_delegated() {
                continue;
            }
            if let Some(parent) = row.folds_under() {
                children.entry(parent).or_default().push(&row.id);
            } else if let Some(starter) = row.parent_id() {
                leads.entry(starter).or_default().push(row.display_title());
            }
        }
        for (parent, workers) in &self.unlisted_workers {
            children.entry(parent).or_default().extend(workers);
        }
        let mut tree = PrTree::default();
        let mut seen = HashSet::new();
        // Those still to visit, the next one last.
        let mut left = vec![(top, 0, None)];
        while let Some((id, depth, stream)) = left.pop() {
            if !seen.insert(id) {
                continue;
            }
            let ix = tree.members.len();
            let stream = stream.or((depth > 0).then_some(ix));
            tree.members
                .push(self.pr_member(id, rows.get(id).copied(), depth, stream));
            tree.leads.extend(leads.remove(id).unwrap_or_default());
            let children = children.get(id).into_iter().flatten().rev();
            left.extend(children.map(|child| (*child, depth + 1, stream)));
        }
        tree
    }

    fn pr_member(
        &self,
        id: &SessionKey,
        row: Option<&Row>,
        depth: usize,
        stream: Option<usize>,
    ) -> PrMember {
        let (title, listed) = if let Some(row) = row {
            let heard = row.heard.as_ref().filter(|heard| heard.only);
            let listed = heard.map_or(Listing::Row, |heard| {
                Listing::Heard(Arc::clone(&heard.machine))
            });
            (row.display_title(), listed)
        } else {
            let child = self.children.get(id);
            let title = child.and_then(|child| child.title.as_deref());
            (plain_title(title.unwrap_or(UNTITLED).into()), Listing::Job)
        };
        PrMember {
            id: id.clone(),
            title,
            depth,
            stream,
            listed,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        session_list::{
            tests::{here, id, rebuild, saved},
            Child, SavedSession,
        },
        BranchLookup, BranchPullRequest, HostPath, Kind, RepoPullRequest,
    };

    use super::*;

    fn under(text: &str, parent: &str, agent: &str) -> SavedSession {
        SavedSession {
            parent: Some(id(parent)),
            agent: Some(agent.to_owned()),
            kind: Kind::of(agent),
            ..saved(text, Some(text), 2)
        }
    }

    /// A lead over two workstreams, three levels deep, one of whose workers
    /// lost its worktree, and a second lead with work of its own.
    fn list() -> SessionList {
        let mut list = SessionList::default();
        let lead = SavedSession {
            kind: Kind::Lead,
            ..saved("lead", Some("Lead"), 3)
        };
        list.set_saved(
            &here(),
            vec![
                lead,
                under("orch", "lead", "orchestrator"),
                under("worker", "orch", "pr-worker"),
                under("helper", "worker", "pr-worker"),
                under("solo", "lead", "pr-worker"),
                under("second", "orch", "lead"),
                under("theirs", "second", "pr-worker"),
            ],
        );
        let mut removed = Child::started(Some("pr-worker"));
        removed.starter = Some("orch".into());
        removed.title = Some("# Removed".to_owned());
        let children = HashMap::from([
            (id("removed"), removed),
            (id("subagent"), Child::subagent("explorer")),
        ]);
        list.set_children(&here(), children);
        rebuild(&mut list, 10);
        list
    }

    fn owner_of(tree: &PrTree, text: &str) -> usize {
        let is = |member: &PrMember| member.id == id(text);
        tree.members.iter().position(is).expect("a member")
    }

    /// Every session under a lead counts, however deep, also one that only
    /// its job still lists; a lead started under it is named and no more.
    #[test]
    fn a_tree_holds_every_session_under_it_but_another_leads() {
        let tree = list().pr_tree(&id("lead"));
        let mut members: Vec<_> = tree
            .members
            .iter()
            .map(|member| {
                let stream = member.stream.map(|ix| tree.members[ix].title.to_string());
                (
                    member.title.to_string(),
                    member.depth,
                    stream,
                    member.listed.clone(),
                )
            })
            .collect();
        assert_eq!(members[0].0, "Lead", "the panel's session comes first");
        members.sort_by(|a, b| a.0.cmp(&b.0));
        let member = |title: &str, depth, stream: Option<&str>, listed| {
            (title.to_owned(), depth, stream.map(str::to_owned), listed)
        };
        assert_eq!(
            members,
            [
                member("Lead", 0, None, Listing::Row),
                member("Removed", 2, Some("orch"), Listing::Job),
                member("helper", 3, Some("orch"), Listing::Row),
                member("orch", 1, Some("orch"), Listing::Row),
                member("solo", 1, Some("solo"), Listing::Row),
                member("worker", 2, Some("orch"), Listing::Row),
            ]
        );
        assert_eq!(tree.leads, ["second".into()]);
        assert!(list().pr_tree(&id("solo")).is_lone());
    }

    fn summary(
        name: &str,
        number: u32,
        state: PullRequestState,
        rollup: PullRequestRollup,
        updated: &str,
    ) -> PullRequestSummary {
        let id = PullRequestId::new("github.com", "acme", name, number);
        PullRequestSummary::new(id, "", "", state, rollup, "", updated)
    }

    fn link_at(pr: &PullRequestSummary, at: u64) -> LinkedPullRequest {
        let origin = PullRequestLinkOrigin::Agent;
        let mut link = LinkedPullRequest::new(pr.id.clone(), "", origin, at);
        link.summary = Some(pr.clone());
        link
    }

    fn linking(links: Vec<LinkedPullRequest>) -> SessionPullRequests {
        SessionPullRequests::new(None, links)
    }

    fn found(pr: &PullRequestSummary) -> BranchPullRequest {
        let pull_request = Box::new(pr.clone());
        BranchPullRequest::new(None, BranchLookup::Found { pull_request }, None)
    }

    fn branch(pr: &PullRequestSummary) -> SessionPullRequests {
        SessionPullRequests::new(Some(found(pr)), Vec::new())
    }

    /// A pull request several sessions have shows once: under the one whose
    /// branch it is, else the deepest, else the first to link it. It shows
    /// as the newest read of it says, whoever's that is, and of two as new
    /// as the one that knows of a conflict, unless the other's checks fail.
    #[test]
    fn a_shared_pull_request_belongs_to_one_session() {
        use PullRequestRollup::{Failing, Passing, Pending};
        use PullRequestState::{Merged, Open};
        let tree = list().pr_tree(&id("lead"));
        let pr = summary("widgets", 1, Open, Passing, "2026-01-01T00:00:00Z");
        let merged = summary("Widgets", 1, Merged, Passing, "2026-01-02T00:00:00Z");
        let mut of_branch = link_at(&pr, 9);
        of_branch.origin = PullRequestLinkOrigin::Branch;
        let cases = [
            (
                "the branch's",
                vec![
                    ("orch", branch(&pr)),
                    ("helper", linking(vec![link_at(&merged, 1)])),
                ],
                "orch",
            ),
            (
                "linked for its branch",
                vec![
                    ("solo", linking(vec![of_branch])),
                    ("helper", linking(vec![link_at(&merged, 1)])),
                ],
                "solo",
            ),
            (
                "the deepest",
                vec![
                    ("lead", linking(vec![link_at(&merged, 1)])),
                    ("worker", linking(vec![link_at(&pr, 3)])),
                ],
                "worker",
            ),
            (
                "the first to link it",
                vec![
                    ("orch", linking(vec![link_at(&merged, 5)])),
                    ("solo", linking(vec![link_at(&pr, 4)])),
                ],
                "solo",
            ),
        ];
        for (case, sets, owner) in cases {
            let sets: HashMap<_, _> = sets
                .into_iter()
                .map(|(text, set)| (id(text), set))
                .collect();
            let prs = tree.pull_requests(|session| sets.get(session));
            let [found] = prs.as_slice() else {
                panic!("{case}: {prs:?}");
            };
            assert_eq!(found.owner, owner_of(&tree, owner), "{case}");
            assert_eq!(found.standing.urgency, Urgency::Ended, "{case}");
        }
        // A base that moves changes no timestamp, nor do checks.
        let read = |rollup, mergeable| {
            let mut pr = pr.clone();
            (pr.rollup, pr.mergeable) = (rollup, mergeable);
            linking(vec![link_at(&pr, 1)])
        };
        let clean = Some(PullRequestMergeable::Clean);
        for (rollup, mergeable, want) in [
            (Passing, None, Urgency::Conflicting),
            (Passing, clean, Urgency::Conflicting),
            (Pending, None, Urgency::Conflicting),
            (Failing, None, Urgency::Failing),
        ] {
            for (one, other) in [("lead", "solo"), ("solo", "lead")] {
                let sets = HashMap::from([
                    (id(one), read(rollup, mergeable)),
                    (
                        id(other),
                        read(Passing, Some(PullRequestMergeable::Conflicting)),
                    ),
                ]);
                let prs = tree.pull_requests(|session| sets.get(session));
                let urgency = prs[0].standing.urgency;
                let case = (rollup, mergeable, one);
                assert_eq!(urgency, want, "{case:?}");
            }
        }
    }

    /// A pull request that repositories in a session's folder have on their
    /// branches is any session's before it is that one's, and of several such
    /// sessions the panel's own, else the nearest to it. Ended, it is in
    /// none's fold but one for folders, last.
    #[test]
    fn a_folder_claims_a_pull_request_last() {
        let tree = list().pr_tree(&id("lead"));
        let (state, rollup) = (PullRequestState::Open, PullRequestRollup::Passing);
        let pr = summary("widgets", 1, state, rollup, "");
        // Two clones have it checked out.
        let holding = || {
            let repo = |folder| RepoPullRequest::new(HostPath::new(folder), found(&pr));
            linking(Vec::new()).with_repos(vec![repo("/w/a"), repo("/w/b")], 0, false)
        };
        let repos = holding().repos;
        // Not read yet itself.
        let mut linked = linking(vec![link_at(&pr, 1)]).with_repos(repos, 0, false);
        linked.linked[0].summary = None;
        let cases = [
            (
                vec![("lead", holding()), ("orch", linked), ("helper", holding())],
                "orch",
            ),
            (vec![("lead", holding()), ("helper", branch(&pr))], "helper"),
            (vec![("lead", holding()), ("worker", holding())], "lead"),
            (vec![("helper", holding()), ("solo", holding())], "solo"),
        ];
        for (sets, owner) in cases {
            let sets: HashMap<_, _> = sets
                .into_iter()
                .map(|(text, set)| (id(text), set))
                .collect();
            let prs = tree.pull_requests(|session| sets.get(session));
            let owners: Vec<usize> = prs.iter().map(|pr| pr.owner).collect();
            assert_eq!(owners, [owner_of(&tree, owner)], "{owner}");
            assert!(prs[0].summary.is_some(), "{owner}");
        }

        let merged = |number| summary("widgets", number, PullRequestState::Merged, rollup, "");
        let both = |linked, held| {
            let repo = RepoPullRequest::new(HostPath::new("/w/a"), found(&merged(held)));
            linking(vec![link_at(&merged(linked), 1)]).with_repos(vec![repo], 0, false)
        };
        let sets = HashMap::from([(id("lead"), both(1, 2)), (id("solo"), both(3, 4))]);
        let prs = tree.pull_requests(|session| sets.get(session));
        let folds = PrList::of(prs, &tree, FoldEnded::ByStream).ended;
        let folds: Vec<(EndedOf, Vec<u32>)> = folds
            .iter()
            .map(|fold| (fold.of, fold.prs.iter().map(|pr| pr.id.number).collect()))
            .collect();
        let solo = EndedOf::Stream(owner_of(&tree, "solo"));
        assert_eq!(
            folds,
            [
                (EndedOf::Own, vec![1]),
                (solo, vec![3]),
                (EndedOf::Folder, vec![2, 4]),
            ]
        );
    }

    /// A row says one thing, what stops its pull request first, and only
    /// what is known: a merge or a review rho leaves open, or an older rho
    /// leaves out, changes nothing.
    #[test]
    fn a_pull_request_stands_as_what_is_known_of_it() {
        use PullRequestMergeable::{Clean, Conflicting, Undetermined};
        use PullRequestReview::{Approved, ChangesRequested, Required};
        use PullRequestRollup::{Failing, None as NoChecks, Passing, Pending};
        use PullRequestState::{Closed, Draft, Merged, Open};
        let unreviewed = Some(PullRequestReview::None);
        let unknown_merge = Some(PullRequestMergeable::Unknown);
        let unknown_review = Some(PullRequestReview::Unknown);
        let (clean, conflicting) = (Some(Clean), Some(Conflicting));
        let (approved, asks) = (Some(Approved), Some(ChangesRequested));
        let check = |check| Some(Note::Checks(check));
        let cases = [
            (
                (Urgency::Ready, Some(Note::Ready)),
                vec![
                    (Open, Passing, clean, unreviewed),
                    (Open, Passing, clean, approved),
                ],
            ),
            (
                (Urgency::Open, check(Check::Passed)),
                vec![
                    (Open, Passing, clean, Some(Required)),
                    (Open, Passing, clean, asks),
                    (Open, Passing, clean, unknown_review),
                    (Open, Passing, clean, None),
                    (Open, Passing, Some(Undetermined), approved),
                    (Open, Passing, unknown_merge, approved),
                    (Open, Passing, None, None),
                ],
            ),
            (
                (Urgency::Open, None),
                vec![(Open, NoChecks, clean, approved)],
            ),
            (
                (Urgency::Running, check(Check::Running)),
                vec![(Open, Pending, clean, approved)],
            ),
            (
                (Urgency::Conflicting, Some(Note::Conflicts)),
                vec![
                    (Open, Passing, conflicting, approved),
                    (Open, Pending, conflicting, None),
                    (Open, NoChecks, conflicting, None),
                ],
            ),
            (
                (Urgency::Failing, check(Check::Failing)),
                vec![(Open, Failing, conflicting, None)],
            ),
            (
                (Urgency::Draft, check(Check::Passed)),
                vec![(Draft, Passing, clean, approved)],
            ),
            (
                (Urgency::BlockedDraft, Some(Note::Conflicts)),
                vec![(Draft, Passing, conflicting, None)],
            ),
            (
                (Urgency::BlockedDraft, check(Check::Failing)),
                vec![(Draft, Failing, conflicting, None)],
            ),
            (
                (Urgency::Ended, None),
                vec![
                    (Merged, Passing, clean, approved),
                    (Closed, Passing, conflicting, None),
                ],
            ),
        ];
        for ((urgency, note), all) in cases {
            for says in all {
                let (state, rollup, mergeable, review) = says;
                let mut pr = summary("widgets", 1, state, rollup, "");
                (pr.mergeable, pr.review) = (mergeable, review);
                let want = Standing { urgency, note };
                assert_eq!(Standing::of(Some(&pr), None), want, "{says:?}");
            }
        }
    }

    /// What asks for something comes first: failing, conflicting, blocked
    /// drafts, ready, other open ones, then running. Quiet drafts, unread
    /// ones and ended ones fold, the ended ones by workstream, whose count
    /// waits while one is on its way.
    #[test]
    fn a_list_puts_what_presses_first_and_folds_the_rest() {
        use PullRequestRollup::{Failing, None as NoChecks, Passing, Pending};
        use PullRequestState::{Closed, Draft, Merged, Open};
        let tree = list().pr_tree(&id("lead"));
        let read = |number, state, rollup, updated: &str| {
            link_at(&summary("widgets", number, state, rollup, updated), 1)
        };
        let mut unread = read(20, Open, Passing, "");
        unread.summary = None;
        let loading = {
            let mut link = unread.clone();
            link.id.number = 21;
            link
        };
        unread.trouble = Some(PullRequestTrouble::NotInstalled {
            host: "github.com".to_owned(),
        });
        let merges = |number, state, mergeable| {
            let mut pr = summary("widgets", number, state, Passing, "");
            pr.mergeable = Some(mergeable);
            pr.review = Some(PullRequestReview::None);
            link_at(&pr, 1)
        };
        let sets = HashMap::from([
            (
                id("lead"),
                linking(vec![
                    read(1, Open, Pending, ""),
                    read(2, Merged, Failing, ""),
                ]),
            ),
            (
                id("worker"),
                linking(vec![
                    read(3, Draft, Passing, ""),
                    read(4, Draft, Failing, ""),
                    read(5, Open, Passing, ""),
                    read(6, Merged, Passing, "2026-01-01T00:00:00Z"),
                    read(7, Closed, Failing, "2026-01-02T00:00:00Z"),
                    unread,
                ]),
            ),
            (
                id("solo"),
                linking(vec![
                    read(8, Open, Failing, ""),
                    read(9, Open, NoChecks, ""),
                    read(10, Merged, Passing, ""),
                    merges(11, Open, PullRequestMergeable::Clean),
                    merges(12, Open, PullRequestMergeable::Conflicting),
                    merges(13, Draft, PullRequestMergeable::Conflicting),
                    loading,
                ]),
            ),
        ]);
        let numbers =
            |prs: &[TreePr<'_>]| -> Vec<u32> { prs.iter().map(|pr| pr.id.number).collect() };
        let folds = |fold| {
            let prs = tree.pull_requests(|session| sets.get(session));
            let list = PrList::of(prs, &tree, fold);
            // Two tie: in the order of their sessions.
            assert_eq!(numbers(&list.open), [8, 12, 4, 13, 11, 5, 9, 1]);
            assert_eq!(numbers(&list.drafts), [3]);
            assert_eq!(numbers(&list.unread), [20]);
            assert!(list.loading);
            let ended: Vec<_> = list
                .ended
                .iter()
                .map(|ended| (ended.of, numbers(&ended.prs), ended.loading))
                .collect();
            ended
        };
        let stream = |text| EndedOf::Stream(owner_of(&tree, text));
        assert_eq!(
            folds(FoldEnded::ByStream),
            [
                (EndedOf::Own, vec![2], false),
                (stream("orch"), vec![7, 6], false),
                (stream("solo"), vec![10], true),
            ]
        );
        let together = folds(FoldEnded::Together);
        assert_eq!(together.len(), 1);
        assert_eq!(together[0].1[..2], [7, 6], "the last to change first");
    }

    /// A row names its repository only where that tells it from another,
    /// and its owner only where two share a repository's name.
    #[test]
    fn a_name_is_as_short_as_is_clear() {
        let id = |owner: &str, name: &str| PullRequestId::new("github.com", owner, name, 1);
        let cases = [
            (vec![id("acme", "a"), id("Acme", "A")], Naming::Number),
            (vec![id("acme", "a"), id("acme", "b")], Naming::Repository),
            (vec![id("acme", "a"), id("other", "a")], Naming::Full),
        ];
        for (ids, want) in cases {
            let prs: Vec<TreePr<'_>> = ids
                .iter()
                .map(|id| TreePr {
                    owner: 0,
                    id,
                    summary: None,
                    link: None,
                    in_folder: false,
                    standing: Standing::of(None, None),
                })
                .collect();
            assert_eq!(Naming::of(&prs), want, "{ids:?}");
        }
    }
}
