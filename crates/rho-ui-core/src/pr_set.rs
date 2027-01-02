//! Telling pull requests apart, and walking a session's.

use crate::{
    BranchLookup, BranchPullRequest, HostPath, LinkedPullRequest, PullRequestId,
    PullRequestSummary, SessionPullRequests,
};

/// Which pull request an id names, however its case is spelled, as a map's
/// key: a branch's lookup and a link, or two sessions, may spell one two
/// ways.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PrKey(PullRequestId);

impl PrKey {
    /// The key of the pull request `id` names.
    pub fn of(id: &PullRequestId) -> Self {
        let mut id = id.clone();
        id.host.make_ascii_lowercase();
        id.owner.make_ascii_lowercase();
        id.name.make_ascii_lowercase();
        Self(id)
    }

    /// Its number.
    pub fn number(&self) -> u32 {
        self.0.number
    }
}

/// Whether `a` and `b` name one pull request.
pub fn same_pr(a: &PullRequestId, b: &PullRequestId) -> bool {
    a.number == b.number
        && a.host.eq_ignore_ascii_case(&b.host)
        && a.owner.eq_ignore_ascii_case(&b.owner)
        && a.name.eq_ignore_ascii_case(&b.name)
}

/// What gives a session a pull request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrFrom<'a> {
    /// The branch it has checked out.
    Branch,
    /// A link.
    Link,
    /// The branch of the repository at this folder, one of those the
    /// session's folder holds. It only shows there: it isn't the session's.
    Repo(&'a HostPath),
}

/// A pull request of a session.
#[derive(Clone, Copy, Debug)]
pub struct SetPr<'a> {
    /// Which it is.
    pub id: &'a PullRequestId,
    /// The last read of it; `None` before the first.
    pub summary: Option<&'a PullRequestSummary>,
    /// The session's link to it; `None` for one only a branch finds.
    pub link: Option<&'a LinkedPullRequest>,
    /// What gives it to the session.
    pub from: PrFrom<'a>,
}

/// The pull request the lookup of `branch` found, if it found one.
pub fn found_pr(branch: &BranchPullRequest) -> Option<&PullRequestSummary> {
    match &branch.lookup {
        BranchLookup::Found { pull_request } => Some(pull_request),
        _ => None,
    }
}

/// The read pull requests of `set` that can mark its session, the one that
/// does first: its branch's, then those linked, the last linked first.
pub fn marking_prs(set: &SessionPullRequests) -> impl Iterator<Item = &PullRequestSummary> {
    let branch = set.branch_pull_request();
    let links = set.linked.iter().rev();
    let linked = links
        .filter_map(|link| link.summary.as_ref())
        .filter(move |pr| branch.is_none_or(|own| !same_pr(&own.id, &pr.id)));
    branch.into_iter().chain(linked)
}

/// Each pull request of `set` once: its branch's, then those linked, in the
/// order linked, unread ones too. Then each that a repository in its folder
/// has, which may be one of those before it, or another clone's.
pub fn set_prs(set: &SessionPullRequests) -> impl Iterator<Item = SetPr<'_>> {
    let branch = set.branch_pull_request();
    let linked = set
        .linked
        .iter()
        .filter(move |link| branch.is_none_or(|pr| !same_pr(&pr.id, &link.id)))
        .map(|link| SetPr {
            id: &link.id,
            summary: link.summary.as_ref(),
            link: Some(link),
            from: PrFrom::Link,
        });
    let repos = set.repos.iter().filter_map(|repo| {
        let pr = found_pr(&repo.branch)?;
        Some(SetPr {
            id: &pr.id,
            summary: Some(pr),
            link: None,
            from: PrFrom::Repo(&repo.folder),
        })
    });
    let branch = branch.map(|pr| SetPr {
        id: &pr.id,
        summary: Some(pr),
        link: set.linked.iter().find(|link| same_pr(&pr.id, &link.id)),
        from: PrFrom::Branch,
    });
    branch.into_iter().chain(linked).chain(repos)
}

/// The branches the daemon looks up for `set`: the session's own, and those
/// of the repositories its folder holds.
pub fn branches(set: &SessionPullRequests) -> impl Iterator<Item = &BranchPullRequest> {
    let repos = set.repos.iter().map(|repo| &repo.branch);
    set.branch.iter().chain(repos)
}

/// Whether the daemon is still looking up `branch`, with no trouble to say
/// why it can't.
pub fn is_looking(branch: &BranchPullRequest) -> bool {
    matches!(branch.lookup, BranchLookup::Looking) && branch.trouble.is_none()
}

/// Whether the daemon is still looking up something of `set`, with no
/// trouble to say why it can't: it will have an answer in seconds.
pub fn still_looking(set: &SessionPullRequests) -> bool {
    let branch = branches(set).any(is_looking);
    let linked = set
        .linked
        .iter()
        .any(|linked| linked.summary.is_none() && linked.trouble.is_none());
    branch || linked
}
