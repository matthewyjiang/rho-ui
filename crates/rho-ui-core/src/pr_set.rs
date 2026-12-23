//! Telling pull requests apart, and walking a session's.

use crate::{LinkedPullRequest, PullRequestId, PullRequestSummary, SessionPullRequests};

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

/// A pull request of a session.
#[derive(Clone, Copy, Debug)]
pub struct SetPr<'a> {
    /// Which it is.
    pub id: &'a PullRequestId,
    /// The last read of it; `None` before the first.
    pub summary: Option<&'a PullRequestSummary>,
    /// The session's link to it; `None` for one only its branch finds.
    pub link: Option<&'a LinkedPullRequest>,
    /// Whether it is the one its branch finds.
    pub of_branch: bool,
}

/// Each pull request of `set` once: its branch's, then those linked, in the
/// order linked, unread ones too.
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
            of_branch: false,
        });
    let branch = branch.map(|pr| SetPr {
        id: &pr.id,
        summary: Some(pr),
        link: set.linked.iter().find(|link| same_pr(&pr.id, &link.id)),
        of_branch: true,
    });
    branch.into_iter().chain(linked)
}
