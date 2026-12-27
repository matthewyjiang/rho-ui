//! The fake daemon's pull requests: each session's set and each pull
//! request's detail, as a test scripts them, the four
//! `rho/session/pull_request/*` methods, and what clients asked of them.
//!
//! Every session's origin is `acme/widgets` on github.com, and until a test
//! scripts it, its workspace is in no git repository and links nothing.
//! The fake reads github.com alone: it links and unlinks only pull
//! requests there, as rho refuses another host than github.com or the
//! origin's, though it shows a link on another host a test scripts.
//! [`FakeDaemon::open_pull_request`] gives a session the pull request
//! `acme/widgets#12`, and [`FakeDaemon::edit_pull_requests`] changes a
//! session's set as a read would. Each change tells the session's
//! followers, as rho's `pull_requests` event does.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rho_protocol::{
    BranchLookup, BranchPullRequest, ErrorCode, LinkedPullRequest, ListedSessionPullRequests,
    PullRequestActionKind, PullRequestCheck, PullRequestCheckStatus, PullRequestDetail,
    PullRequestId, PullRequestLinkOrigin, PullRequestMergeMethod, PullRequestMergeable,
    PullRequestPost, PullRequestRead, PullRequestReview, PullRequestRollup, PullRequestState,
    PullRequestSummary, PullRequestTarget, PullRequestThread, PullRequestThreadState,
    PullRequestTrouble, PullRequestVerdict, RepoPullRequest, RpcError, SessionEvent,
    SessionPullRequestLinkParams, SessionPullRequestLinkResponse, SessionPullRequestListParams,
    SessionPullRequestListResponse, SessionPullRequestShowParams, SessionPullRequestShowResponse,
    SessionPullRequestUnlinkParams, SessionPullRequestUnlinkResponse, SessionPullRequests,
    SESSION_PULL_REQUEST_LINK, SESSION_PULL_REQUEST_LIST, SESSION_PULL_REQUEST_SHOW,
    SESSION_PULL_REQUEST_UNLINK,
};

use super::{
    host::{failed, HostMethods},
    FakeDaemon, State, UiSessionId,
};
use crate::{found_pr, set_prs};

/// Whether the fake daemon serves pull requests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PullRequestMethods {
    /// It serves the four `rho/session/pull_request/*` methods.
    #[default]
    Served,
    /// As a daemon from before pull requests: each `list` and `show` is
    /// counted, then all four answer `MethodNotFound`.
    Unserved,
}

/// The description of the pull request [`FakeDaemon::open_pull_request`]
/// opens, with a diagram.
pub const PULL_REQUEST_BODY: &str =
    "Adds **widgets**.\n\n```mermaid\nflowchart LR\n  A --> B\n```\n";

/// The forge every session's origin is on, and the only one the fake links
/// on.
const HOST: &str = "github.com";

/// Every session's origin: where `#12` points.
const ORIGIN: (&str, &str) = ("acme", "widgets");

/// When a link the fake makes was linked, in unix seconds, before it
/// counts its links: 2026-01-02, as session "s1" was saved.
const LINKED_AT: u64 = 1_767_312_000;

/// The fake's pull requests, and what clients asked of them.
#[derive(Debug)]
pub(super) struct FakePullRequests {
    methods: PullRequestMethods,
    /// Each session's set, once a test or a link changed it.
    sets: BTreeMap<String, SessionPullRequests>,
    /// Each pull request's detail, which a `show` answers with.
    details: HashMap<PullRequestId, PullRequestDetail>,
    /// How many `list` requests clients sent, the unserved ones too.
    lists: usize,
    /// How many of them asked for each session.
    listed: HashMap<String, usize>,
    /// The sessions deleted, which a `list` leaves out.
    deleted: BTreeSet<String>,
    /// Each `show` clients sent, the unserved ones too: its session and
    /// how it read.
    shows: Vec<(String, PullRequestRead)>,
    /// The pull request each `show` it answered was of, by its session:
    /// `None` for a branch with none.
    shown: Vec<(String, Option<PullRequestId>)>,
    /// The pull request each `rho/forge/show` named.
    read: Vec<PullRequestId>,
    /// How many links clients made.
    links: u64,
}

impl FakePullRequests {
    pub(super) fn new(methods: PullRequestMethods) -> Self {
        Self {
            methods,
            sets: BTreeMap::new(),
            details: HashMap::new(),
            lists: 0,
            listed: HashMap::new(),
            deleted: BTreeSet::new(),
            shows: Vec::new(),
            shown: Vec::new(),
            read: Vec::new(),
            links: 0,
        }
    }

    /// `MethodNotFound` for `method` while the fake plays an older daemon.
    fn served(&self, method: &str) -> Result<(), RpcError> {
        match self.methods {
            PullRequestMethods::Served => Ok(()),
            PullRequestMethods::Unserved => Err(RpcError::new(
                ErrorCode::MethodNotFound,
                format!("this rho daemon does not serve {method}"),
            )),
        }
    }

    /// `session`'s set: by default, a workspace in no git repository that
    /// links nothing.
    fn set(&self, session: &str) -> SessionPullRequests {
        self.sets.get(session).cloned().unwrap_or_else(|| {
            SessionPullRequests::new(
                Some(BranchPullRequest::new(None, BranchLookup::NotGit, None)),
                Vec::new(),
            )
        })
    }

    /// A new link to `id` by a person, read already when the fake has its
    /// detail, and else found to be no pull request.
    fn link(&mut self, id: PullRequestId) -> LinkedPullRequest {
        self.links += 1;
        let url = format!(
            "https://{}/{}/{}/pull/{}",
            id.host, id.owner, id.name, id.number
        );
        let summary = self.details.get(&id).map(|detail| detail.summary.clone());
        let mut link =
            LinkedPullRequest::new(id, url, PullRequestLinkOrigin::User, LINKED_AT + self.links);
        link.trouble = summary.is_none().then(|| PullRequestTrouble::NotFound {
            message: "Could not resolve to a PullRequest.".to_owned(),
        });
        link.summary = summary;
        link
    }
}

/// The pull request `text` names, as rho reads what a person typed: a
/// pull URL on any host, `owner/name#12` on github.com, or `#12` in the
/// origin's repository.
fn parse(text: &str) -> Option<PullRequestId> {
    let text = text.trim();
    let (host, repo, number) = if let Some(path) = text.strip_prefix("https://") {
        let mut parts = path.split('/');
        match (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) {
            (Some(host), Some(owner), Some(name), Some("pull"), Some(number))
                if parts.next().is_none() && !host.is_empty() =>
            {
                (host, (owner, name), number)
            }
            _ => return None,
        }
    } else if let Some(number) = text.strip_prefix('#') {
        (HOST, ORIGIN, number)
    } else {
        let (repo, number) = text.split_once('#')?;
        (HOST, repo.split_once('/')?, number)
    };
    let (owner, name) = repo;
    let number = number.parse::<u32>().ok().filter(|number| *number > 0)?;
    let named = !owner.is_empty() && !name.is_empty() && !name.contains('/');
    named.then(|| PullRequestId::new(host, owner, name, number))
}

/// The pull request `text` names, if it is on the one host the fake links
/// on, as rho reads what `link` and `unlink` are given; else their
/// refusal.
fn linkable(text: &str) -> Result<PullRequestId, RpcError> {
    let id = parse(text).ok_or_else(|| not_a_pull_request(text))?;
    if id.host != HOST {
        return Err(RpcError::new(
            ErrorCode::InvalidParams,
            format!("rho reads pull requests on {HOST} only, not on {}", id.host),
        ));
    }
    Ok(id)
}

/// The refusal of text that names no pull request.
fn not_a_pull_request(text: &str) -> RpcError {
    RpcError::new(
        ErrorCode::InvalidParams,
        format!("{text} is not a pull request: give its URL, owner/name#12, or #12"),
    )
}

impl State {
    /// Replaces `session`'s set with `set`, telling its followers when it
    /// changed.
    fn replace_pull_requests(&mut self, session: &str, set: SessionPullRequests) {
        if self.pull_requests.set(session) == set {
            return;
        }
        if let Some(fake) = self.sessions.get_mut(session) {
            fake.publish(SessionEvent::PullRequests {
                pull_requests: Box::new(set.clone()),
            });
        }
        self.pull_requests.sets.insert(session.to_owned(), set);
    }

    /// Changes `session`'s set with `edit`, as a read would: the detail of
    /// each pull request whose summary it holds takes that summary.
    fn edit_pull_requests(&mut self, session: &str, edit: impl FnOnce(&mut SessionPullRequests)) {
        assert!(
            self.sessions.contains_key(session),
            "the fake daemon has no session {session}"
        );
        let mut set = self.pull_requests.set(session);
        edit(&mut set);
        for summary in set_prs(&set).filter_map(|pr| pr.summary) {
            if let Some(detail) = self.pull_requests.details.get_mut(&summary.id) {
                detail.summary = summary.clone();
            }
        }
        self.replace_pull_requests(session, set);
    }

    /// The detail of pull request `id`, if a test opened it.
    pub(super) fn pull_request_detail(&self, id: &PullRequestId) -> Option<&PullRequestDetail> {
        self.pull_requests.details.get(id)
    }

    /// `rho/forge/show`: the detail of `id`, if the fake has one.
    pub(super) fn read_pull_request(
        &mut self,
        id: &PullRequestId,
    ) -> Result<PullRequestDetail, RpcError> {
        self.pull_requests.read.push(id.clone());
        let detail = self.pull_request_detail(id).cloned();
        detail.ok_or_else(|| failed("Could not resolve to a PullRequest."))
    }

    /// `rho/session/pull_request/list`: each session asked that the fake
    /// has, in the order asked.
    pub(super) fn list_pull_requests(
        &mut self,
        params: &SessionPullRequestListParams,
    ) -> Result<SessionPullRequestListResponse, RpcError> {
        self.pull_requests.lists += 1;
        for id in &params.sessions {
            let listed = &mut self.pull_requests.listed;
            *listed.entry(id.as_str().to_owned()).or_default() += 1;
        }
        self.pull_requests.served(SESSION_PULL_REQUEST_LIST)?;
        let sessions = params
            .sessions
            .iter()
            .filter(|id| self.sessions.contains_key(id.as_str()))
            .filter(|id| !self.pull_requests.deleted.contains(id.as_str()))
            .map(|id| {
                ListedSessionPullRequests::new(id.clone(), self.pull_requests.set(id.as_str()))
            })
            .collect();
        Ok(SessionPullRequestListResponse::new(sessions))
    }

    /// `rho/session/pull_request/show`: the session's set and its target's
    /// detail, if the fake has one. A linked target is named as `link`
    /// takes it.
    pub(super) fn show_pull_request(
        &mut self,
        params: &SessionPullRequestShowParams,
    ) -> Result<SessionPullRequestShowResponse, RpcError> {
        let session = params.session.as_str();
        self.pull_requests
            .shows
            .push((session.to_owned(), params.read));
        self.pull_requests.served(SESSION_PULL_REQUEST_SHOW)?;
        self.session(&params.session)?;
        if self.pull_requests.deleted.contains(session) {
            let missing = format!("no session {session}");
            return Err(RpcError::new(ErrorCode::SessionNotFound, missing));
        }
        let set = self.pull_requests.set(session);
        let id = match &params.target {
            PullRequestTarget::Branch => {
                set.branch_pull_request().map(|summary| summary.id.clone())
            }
            PullRequestTarget::Linked { pull_request } => {
                let id = parse(pull_request).ok_or_else(|| not_a_pull_request(pull_request))?;
                if set.link(&id).is_none() {
                    return Err(RpcError::new(
                        ErrorCode::InvalidParams,
                        format!("{id} is not linked to the session"),
                    ));
                }
                Some(id)
            }
            PullRequestTarget::Repo { folder } => {
                let repo = set.repos.iter().find(|repo| repo.folder == *folder);
                let repo = repo.ok_or_else(|| {
                    let why = format!("{folder} is not a repository the session follows");
                    RpcError::new(ErrorCode::InvalidParams, why)
                })?;
                found_pr(&repo.branch).map(|summary| summary.id.clone())
            }
            _ => {
                return Err(RpcError::new(
                    ErrorCode::InvalidParams,
                    "the fake daemon shows no such target",
                ))
            }
        };
        self.pull_requests
            .shown
            .push((session.to_owned(), id.clone()));
        let detail = id
            .and_then(|id| self.pull_requests.details.get(&id).cloned())
            .map(|mut detail| {
                // An older rho says nothing of what can be done to it.
                if !matches!(
                    self.host.methods,
                    HostMethods::Served | HostMethods::NoWrite
                ) {
                    detail.actions.clear();
                }
                Box::new(detail)
            });
        Ok(SessionPullRequestShowResponse::new(set, detail))
    }

    /// `rho/session/pull_request/link`: links what the text names, once.
    pub(super) fn link_pull_request(
        &mut self,
        params: &SessionPullRequestLinkParams,
    ) -> Result<SessionPullRequestLinkResponse, RpcError> {
        self.pull_requests.served(SESSION_PULL_REQUEST_LINK)?;
        self.session(&params.session)?;
        let id = linkable(&params.pull_request)?;
        let session = params.session.as_str();
        let mut set = self.pull_requests.set(session);
        if set.link(&id).is_none() {
            set.linked.push(self.pull_requests.link(id.clone()));
        }
        self.replace_pull_requests(session, set.clone());
        Ok(SessionPullRequestLinkResponse::new(id, set))
    }

    /// `rho/session/pull_request/unlink`: unlinks what the text names, if
    /// linked.
    pub(super) fn unlink_pull_request(
        &mut self,
        params: &SessionPullRequestUnlinkParams,
    ) -> Result<SessionPullRequestUnlinkResponse, RpcError> {
        self.pull_requests.served(SESSION_PULL_REQUEST_UNLINK)?;
        self.session(&params.session)?;
        let id = linkable(&params.pull_request)?;
        let session = params.session.as_str();
        let mut set = self.pull_requests.set(session);
        set.linked.retain(|link| link.id != id);
        self.replace_pull_requests(session, set.clone());
        Ok(SessionPullRequestUnlinkResponse::new(set))
    }
}

impl FakeDaemon {
    /// Gives `session`'s branch `feature` the pull request `acme/widgets#12`,
    /// "Add widgets", open, its checks failing, and has its detail: a
    /// failed check and a passed one, [`PULL_REQUEST_BODY`], a comment and
    /// an approval, an open thread and a resolved one, and squash merges
    /// first of two methods. Its people's pictures are at `pictures`, an
    /// address their logins follow. Tells the session's followers.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`: the test has a bug.
    pub fn open_pull_request(&self, session: &UiSessionId, pictures: &str) {
        self.open_detail(session, widgets(pictures));
    }

    /// [`Self::open_pull_request`], with `body` as its Markdown description.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`: the test has a bug.
    pub fn open_pull_request_with_body(&self, session: &UiSessionId, pictures: &str, body: &str) {
        let mut detail = widgets(pictures);
        body.clone_into(&mut detail.body);
        self.open_detail(session, detail);
    }

    /// [`Self::open_pull_request`], with `images` at `pictures` at the
    /// end of its description, and its first comment's icon.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`: the test has a bug.
    pub fn open_pull_request_with_images(&self, session: &UiSessionId, pictures: &str) {
        let mut detail = widgets(pictures);
        detail.body.push_str(&images(pictures));
        let icon = format!("\n\n<img alt=\"Its icon\" src=\"{pictures}/icon-320x320.png\">");
        detail.posts[0].body.push_str(&icon);
        self.open_detail(session, detail);
    }

    /// [`Self::open_pull_request`], with a description many screens long:
    /// [`PULL_REQUEST_BODY`] and 40 headed paragraphs after it.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`: the test has a bug.
    pub fn open_long_pull_request(&self, session: &UiSessionId, pictures: &str) {
        let mut detail = widgets(pictures);
        let parts = (1..=40).map(|part| {
            format!(
                "\n## Part {part}\n\nWhat part {part} of the widgets changes, and why it \
                 changes, at enough length to wrap in a narrow panel.\n"
            )
        });
        detail.body.extend(parts);
        self.open_detail(session, detail);
    }

    /// Gives `session`'s branch the PR `detail` is of, with `detail`.
    fn open_detail(&self, session: &UiSessionId, detail: PullRequestDetail) {
        let summary = detail.summary.clone();
        let mut state = self.service.lock();
        state
            .pull_requests
            .details
            .insert(summary.id.clone(), detail);
        state.edit_pull_requests(session.as_str(), |set| {
            set.branch = Some(BranchPullRequest::new(
                Some("feature".to_owned()),
                BranchLookup::Found {
                    pull_request: Box::new(summary),
                },
                None,
            ));
        });
    }

    /// Has the detail of `acme/widgets#12`, as [`Self::open_pull_request`]
    /// does, which no session links nor has on its branch.
    pub fn publish_pull_request(&self, pictures: &str) {
        let detail = widgets(pictures);
        let mut state = self.service.lock();
        let details = &mut state.pull_requests.details;
        details.insert(detail.summary.id.clone(), detail);
    }

    /// The pull request each `rho/forge/show` clients sent named, oldest
    /// first.
    pub fn pull_requests_read(&self) -> Vec<PullRequestId> {
        self.service.lock().pull_requests.read.clone()
    }

    /// Changes `session`'s pull requests with `edit`, as the daemon's read
    /// of GitHub, or the agent's link, would: a summary it changes is the
    /// detail's too. Tells the session's followers when they changed.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`: the test has a bug.
    pub fn edit_pull_requests(
        &self,
        session: &UiSessionId,
        edit: impl FnOnce(&mut SessionPullRequests),
    ) {
        self.service
            .lock()
            .edit_pull_requests(session.as_str(), edit);
    }

    /// Has `session`'s folder hold `repos`, and has a detail for each pull
    /// request found on their branches, as [`Self::open_pull_request`]'s is
    /// but for its summary. Tells the session's followers.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`: the test has a bug.
    pub fn hold_repositories(&self, session: &UiSessionId, repos: Vec<RepoPullRequest>) {
        let mut state = self.service.lock();
        for summary in repos.iter().filter_map(|repo| found_pr(&repo.branch)) {
            let mut detail = widgets("");
            detail.summary = summary.clone();
            let details = &mut state.pull_requests.details;
            details.insert(summary.id.clone(), detail);
        }
        state.edit_pull_requests(session.as_str(), |set| set.repos = repos);
    }

    /// Edits what the forge says of every pull request opened so far.
    pub fn edit_pull_request_details(&self, edit: impl Fn(&mut PullRequestDetail)) {
        for detail in self.service.lock().pull_requests.details.values_mut() {
            edit(detail);
        }
    }

    /// `session`'s pull requests now.
    pub fn pull_requests(&self, session: &UiSessionId) -> SessionPullRequests {
        self.service.lock().pull_requests.set(session.as_str())
    }

    /// How many `rho/session/pull_request/list` requests clients sent,
    /// those answered `MethodNotFound` too.
    pub fn pull_request_lists(&self) -> usize {
        self.service.lock().pull_requests.lists
    }

    /// How many of those asked for `session`.
    pub fn pull_request_lists_of(&self, session: &UiSessionId) -> usize {
        let state = self.service.lock();
        let listed = &state.pull_requests.listed;
        listed.get(session.as_str()).copied().unwrap_or_default()
    }

    /// Deletes session `id` as rho does once its worktree is gone: only its
    /// job is still listed, and nothing says what it linked.
    pub fn delete_keeping_job(&self, id: &str) {
        self.take_folder(id);
        let mut state = self.service.lock();
        state.pull_requests.deleted.insert(id.to_owned());
    }

    /// How each `rho/session/pull_request/show` for `session` read, oldest
    /// first, those answered `MethodNotFound` too.
    pub fn pull_request_shows(&self, session: &UiSessionId) -> Vec<PullRequestRead> {
        self.service
            .lock()
            .pull_requests
            .shows
            .iter()
            .filter(|(shown, _)| shown == session.as_str())
            .map(|&(_, read)| read)
            .collect()
    }

    /// The pull request each `rho/session/pull_request/show` for `session`
    /// that the fake answered was of, oldest first: `None` for a branch
    /// with none.
    pub fn pull_requests_shown(&self, session: &UiSessionId) -> Vec<Option<PullRequestId>> {
        self.service
            .lock()
            .pull_requests
            .shown
            .iter()
            .filter(|(shown, _)| shown == session.as_str())
            .map(|(_, id)| id.clone())
            .collect()
    }
}

/// The images [`FakeDaemon::open_pull_request_with_images`] adds to
/// `acme/widgets#12`'s description, at `pictures`: a 1200 x 600
/// screenshot in Markdown, a 320 px icon in the `<img>` tag GitHub's site
/// writes for an upload, at half its width, a picture that isn't there,
/// and one on a host rho doesn't fetch from.
fn images(pictures: &str) -> String {
    format!(
        "\n![The widget]({pictures}/widget-1200x600.png)\n\n\
         <img width=\"160\" height=\"160\" alt=\"Its icon\" src=\"{pictures}/icon-320x320.png\" />\n\n\
         ![A missing shot]({pictures}/gone.png)\n\n\
         ![A tracker](https://tracker.example/pixel.png)\n"
    )
}

/// The head commit of `acme/widgets#12`.
pub const WIDGETS_HEAD: &str = "5f0c3e1a9d7b2c4e6f8a0b1c3d5e7f9a2b4c6d8e";

/// The detail of `acme/widgets#12`, with its people's pictures at
/// `pictures`.
fn widgets(pictures: &str) -> PullRequestDetail {
    let (owner, name) = ORIGIN;
    let url = format!("https://{HOST}/{owner}/{name}/pull/12");
    let summary = PullRequestSummary::new(
        PullRequestId::new(HOST, owner, name, 12),
        "Add widgets",
        url.clone(),
        PullRequestState::Open,
        PullRequestRollup::Failing,
        WIDGETS_HEAD,
        "2026-11-15T00:00:00Z",
    );
    let post = |login: &str, at: i64, body: &str, anchor: &str| {
        let mut post = PullRequestPost::new(anchor, login, at, body, format!("{url}#{anchor}"));
        post.avatar_url = Some(format!("{pictures}/{login}.png"));
        post
    };
    let check =
        |name: &str, status| PullRequestCheck::new(name, Some("CI".to_owned()), status, None, None);
    let thread = |id: &str, state, path: &str, line: u32, body: &str| {
        let comment = post("octocat", 1_794_697_200, body, id);
        PullRequestThread::new(id, path, Some(line), state, vec![comment], 0)
    };
    let mut approval = post("monalisa", 1_794_699_000, "Ship it.", "r1");
    approval.verdict = Some(PullRequestVerdict::Approved);

    // Read at 2026-11-15T00:00:00Z, when it was last updated.
    let mut detail = PullRequestDetail::new(summary, 1_794_700_800);
    "octocat".clone_into(&mut detail.author);
    "feature".clone_into(&mut detail.head);
    "main".clone_into(&mut detail.base);
    PULL_REQUEST_BODY.clone_into(&mut detail.body);
    detail.additions = 10;
    detail.deletions = 2;
    detail.changed_files = 3;
    detail.review = PullRequestReview::Approved;
    detail.mergeable = PullRequestMergeable::Clean;
    detail.merge_methods = vec![
        PullRequestMergeMethod::Squash,
        PullRequestMergeMethod::Merge,
    ];
    // Those that need a look first, as rho sends them.
    detail.checks = vec![
        check("macos", PullRequestCheckStatus::Failed),
        check("linux", PullRequestCheckStatus::Passed),
    ];
    detail.checks_total = 2;
    detail.posts = vec![
        post(
            "hubot",
            1_794_693_600,
            "Looks good, one nit on the error path.",
            "c1",
        ),
        approval,
    ];
    detail.threads = vec![
        thread(
            "t1",
            PullRequestThreadState::Open,
            "src/lib.rs",
            7,
            "Should this be `pub(crate)`?",
        ),
        thread(
            "t2",
            PullRequestThreadState::Resolved,
            "src/widgets/render.rs",
            42,
            "Typo.",
        ),
    ];
    detail.viewer = Some("octocat".to_owned());
    detail.actions = vec![
        PullRequestActionKind::Comment,
        PullRequestActionKind::Ready,
        PullRequestActionKind::Draft,
        PullRequestActionKind::Merge,
    ];
    detail
}
