//! What a Pull request surface shows, derived once from what
//! [`PullRequests`] holds ([`PullRequests::reading`]): the surface only
//! draws it.

use gpui_kit::SharedString;
use rho_ui_core::{
    found_pr, same_pr, BranchLookup, BranchPullRequest, DaemonInfo, LinkedPullRequest,
    PullRequestId, PullRequestSummary, PullRequestTrouble,
};

use super::{is_looking, not_connected, on, unserved, PullRequests, Serving, Shown, Which};
use crate::{
    forge,
    machines::{MachineId, SessionKey},
    time,
};

/// What the daemon last said of the PR a surface shows.
pub(crate) enum Seen<'a> {
    /// The session's machine isn't connected, as the sentence says.
    Disconnected(SharedString),
    /// Its daemon is from before pull requests, as the sentence says.
    Unserved(SharedString),
    /// Not answered yet, or still looking.
    Looking,
    /// There is no PR to show, and why, as a person reads it.
    Nothing(SharedString),
    Pr(&'a PullRequestSummary),
}

impl Seen<'_> {
    /// Whether the daemon can be asked about it: its machine is connected,
    /// and the daemon isn't from before pull requests.
    pub(crate) fn asks(&self) -> bool {
        match self {
            Seen::Disconnected(_) | Seen::Unserved(_) => false,
            Seen::Looking | Seen::Nothing(_) | Seen::Pr(_) => true,
        }
    }
}

/// What a surface shows; why it may be out of date, as a person reads it;
/// and the session's link to the PR it shows, if it links it.
pub(crate) struct Reading<'a> {
    pub(crate) seen: Seen<'a>,
    pub(crate) trouble: Option<SharedString>,
    pub(crate) link: Option<&'a LinkedPullRequest>,
}

impl PullRequests {
    /// What the surface that shows `shown` shows. Why it may be out of
    /// date is, first of: what the daemon says of the PR or the branch's
    /// lookup, why it refused to show it, why its machine's daemon last
    /// failed to answer.
    pub(crate) fn reading(&self, shown: &Shown) -> Reading<'_> {
        let machine = &shown.session.machine;
        let only = |seen| Reading {
            seen,
            trouble: None,
            link: None,
        };
        let Some(entry) = self.machines.get(machine) else {
            return only(Seen::Disconnected(not_connected(machine)));
        };
        if entry.serving == Serving::Unserved {
            return only(Seen::Unserved(unserved(machine)));
        }
        let refused = self
            .show_refused
            .get(shown)
            .or(entry.failed.as_ref())
            .cloned();
        let looking = Reading {
            seen: Seen::Looking,
            trouble: refused.clone(),
            link: None,
        };
        let set = entry.sessions.get(&shown.session.id);
        let (seen, trouble, link) = match (&shown.which, set) {
            (Which::Unlinked(id), _) => {
                let detail = entry.details.get(id);
                let seen = detail.map_or(Seen::Looking, |detail| Seen::Pr(&detail.summary));
                (seen, None, None)
            }
            (_, None) => return looking,
            (Which::Branch, Some(set)) => {
                let Some(branch) = &set.branch else {
                    return looking;
                };
                let seen = match (
                    set.branch_pull_request(),
                    nothing_found(branch, entry.daemon.info()),
                ) {
                    (Some(pr), _) => Seen::Pr(pr),
                    (None, Some(why)) => Seen::Nothing(why),
                    (None, None) => Seen::Looking,
                };
                let link = set
                    .branch_pull_request()
                    .and_then(|pr| set.linked.iter().find(|link| same_pr(&pr.id, &link.id)));
                (seen, branch.trouble.as_ref(), link)
            }
            (Which::Linked(id), Some(set)) => {
                let Some(link) = set.link(id) else {
                    // Not in the set yet, or just unlinked: the surface moves on.
                    return looking;
                };
                match (&link.summary, &link.trouble) {
                    (Some(summary), trouble) => (Seen::Pr(summary), trouble.as_ref(), Some(link)),
                    // The message says it all.
                    (None, Some(PullRequestTrouble::NotFound { .. })) => {
                        (Seen::Nothing(no_pull_request(id)), None, Some(link))
                    }
                    (None, trouble) => (Seen::Looking, trouble.as_ref(), Some(link)),
                }
            }
            (which @ Which::Repo(_), Some(set)) => {
                let Some(branch) = which.branch(set) else {
                    return looking;
                };
                // With none on its branch any more, the surface moves on.
                let seen = found_pr(branch).map_or(Seen::Looking, Seen::Pr);
                (seen, branch.trouble.as_ref(), None)
            }
        };
        Reading {
            seen,
            trouble: trouble
                .map(|trouble| trouble_text(trouble, machine))
                .or(refused),
            link,
        }
    }

    /// What the list of `session`'s pull requests says where it has no rows,
    /// and over them: of its branch, and of those of the repositories its
    /// folder holds. Of these the first in trouble speaks for all: what
    /// keeps one from being read, as a missing sign-in, mostly keeps the
    /// others too.
    pub(crate) fn listing(&self, session: &SessionKey) -> Reading<'_> {
        let own = self.reading(&Shown {
            session: session.clone(),
            which: Which::Branch,
        });
        let repos = self.of(session).map_or(&[][..], |set| &set.repos);
        let trouble = repos.iter().find_map(|repo| repo.branch.trouble.as_ref());
        let seen = if repos.iter().any(|repo| is_looking(&repo.branch)) {
            Seen::Looking
        } else {
            own.seen
        };
        Reading {
            seen,
            trouble: trouble
                .map(|trouble| trouble_text(trouble, &session.machine))
                .or(own.trouble),
            link: own.link,
        }
    }
}

/// Why `link`'s summary may be out of date, or absent, as a person reads
/// it.
pub(crate) fn link_trouble(link: &LinkedPullRequest, machine: &MachineId) -> Option<SharedString> {
    let trouble = link.trouble.as_ref()?;
    Some(match (trouble, &link.summary) {
        (PullRequestTrouble::NotFound { .. }, None) => no_pull_request(&link.id),
        _ => trouble_text(trouble, machine),
    })
}

/// What people call the site at `host`.
pub(crate) fn site_name(host: &str) -> &str {
    if host.eq_ignore_ascii_case("github.com") {
        "GitHub"
    } else {
        host
    }
}

/// What is said of a link to no PR.
fn no_pull_request(id: &PullRequestId) -> SharedString {
    let PullRequestId {
        owner,
        name,
        number,
        ..
    } = id;
    format!("There's no pull request #{number} in {owner}/{name}.").into()
}

/// Why the lookup of a session's branch found no PR, as a person reads
/// it; `None` while it looks, or once it found one. Only a `daemon`
/// that chooses forges looks up branches on other hosts than github.com.
fn nothing_found(branch: &BranchPullRequest, daemon: &DaemonInfo) -> Option<SharedString> {
    let name = branch.branch.as_deref();
    let text = match &branch.lookup {
        BranchLookup::Looking | BranchLookup::Found { .. } => return None,
        BranchLookup::NotGit => "This session's folder isn't in a git repository.".to_owned(),
        BranchLookup::Detached { commit } => {
            format!("This session's checkout is on no branch, at {commit}.")
        }
        BranchLookup::NoForge if daemon.chooses_forges() => {
            "This repository has no origin remote on github.com or another host in Settings → Git → \
             Source control."
                .to_owned()
        }
        BranchLookup::NoForge => "This repository has no origin remote on github.com.".to_owned(),
        BranchLookup::DefaultBranch => match name {
            Some(name) => format!("This session works on {name}, the default branch."),
            None => "This session works on the default branch.".to_owned(),
        },
        BranchLookup::None => match name {
            Some(name) => format!("No pull request for {name}."),
            None => "No pull request for this branch.".to_owned(),
        },
        BranchLookup::OnlyForks { count } => {
            let from = name.map_or_else(
                || "this branch".to_owned(),
                |name| format!("a branch named {name}"),
            );
            format!("No non-fork pull request found among the {count} newest for {from}.")
        }
        // A lookup a newer rho sends.
        _ => "Rho UI doesn't know what Rho found. Update Rho UI.".to_owned(),
    };
    Some(text.into())
}

/// Why what shows of a PR on `machine` may be out of date, as a person
/// reads it. The daemon reads through that machine's forges, so the fix is
/// there.
fn trouble_text(trouble: &PullRequestTrouble, machine: &MachineId) -> SharedString {
    let on = on(machine);
    match trouble {
        PullRequestTrouble::NotInstalled => format!(
            "gh isn't installed where Rho runs on {on}: install it on Rho's PATH there, or \
                 correct its path if Settings → Git → Source control sets one."
        )
        .into(),
        PullRequestTrouble::SignedOut { host } => {
            let login = forge::login_command(host);
            format!("gh on {on} isn't signed in to {host}: run `{login}` there.").into()
        }
        PullRequestTrouble::NoForge { host } => {
            let login = forge::login_command(host);
            format!(
                "Nothing on {on} serves {host}. If it is GitHub Enterprise, run `{login}` there. \
                 Otherwise, or to use a GH_ENTERPRISE_TOKEN, add it in Settings → Git → Source control."
            )
            .into()
        }
        PullRequestTrouble::Paused {
            host,
            remaining,
            resets_at,
            ..
        } => {
            // An upper bound, which stays true as the minutes pass unredrawn.
            // GitHub's limit resets hourly; hours are for a forge that doesn't.
            let minutes = (resets_at - time::now_unix())
                .max(0)
                .unsigned_abs()
                .div_ceil(60);
            let wait = if minutes <= 60 {
                format!("{minutes} min")
            } else {
                format!("{} h", minutes.div_ceil(60))
            };
            let site = site_name(host);
            format!("{site} API rate limit low ({remaining} left); resets in {wait}.").into()
        }
        PullRequestTrouble::NotFound { message } | PullRequestTrouble::Failed { message } => {
            message.clone().into()
        }
        // A trouble a newer rho sends.
        _ => "Rho reported a problem Rho UI doesn't know. Update Rho UI.".into(),
    }
}
