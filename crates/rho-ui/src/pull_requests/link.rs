//! What a web address says of a pull request: which one it is of, and the
//! part of it the address leads to.

use gpui_kit::SharedString;
use rho_ui_core::PullRequestId;

use crate::web_link;

/// A pull request to show, and what of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PrLink {
    pub(crate) id: PullRequestId,
    /// `None` shows it where the user left it.
    pub(crate) part: Option<PrPart>,
    /// Its own page, from the address of one the panel doesn't list.
    pub(crate) page: Option<SharedString>,
}

impl From<PullRequestId> for PrLink {
    fn from(id: PullRequestId) -> Self {
        Self {
            id,
            part: None,
            page: None,
        }
    }
}

/// The pull request whose own page is at `page`, as [`PrPart::split`] gives
/// it: `/pull/N` on GitHub, `/pulls/N` on Gitea and `/-/merge_requests/N` on
/// GitLab, whose groups nest. Whether a forge serves its host is not said.
pub(super) fn id_at(page: &str) -> Option<PullRequestId> {
    let (_, rest) = web_link::web_url(page)?.split_once("://")?;
    let (host, path) = rest.split_once('/')?;
    let (path, number) = path.rsplit_once('/')?;
    let (repo, is_nested) = match path.strip_suffix("/-/merge_requests") {
        Some(repo) => (repo, true),
        None => (
            path.strip_suffix("/pull").or(path.strip_suffix("/pulls"))?,
            false,
        ),
    };
    let (owner, name) = repo.rsplit_once('/')?;
    let number = number.parse().ok().filter(|number| *number > 0)?;
    let is_named = !name.is_empty() && !owner.split('/').any(str::is_empty);
    (is_named && (is_nested || !owner.contains('/')))
        .then(|| PullRequestId::new(host.to_ascii_lowercase(), owner, name, number))
}

/// A part of a pull request that has an address of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PrPart {
    Checks,
    /// The files it changes.
    Changes,
    /// Its artifacts, or one of them.
    Artifacts,
    /// A comment, a review or one of a thread, by its address's fragment.
    Post(String),
}

impl PrPart {
    /// The address of the pull request's own page in `url`, and the part of
    /// it that `url` leads to. A page the panel has no place for, as that of
    /// one commit's files or of a line in them, stays an address of its own.
    pub(crate) fn split(url: &str) -> (&str, Option<Self>) {
        let (address, fragment) = url.split_once('#').unwrap_or((url, ""));
        let page = address.split('?').next().unwrap_or(address);
        let page = page.trim_end_matches('/');
        let changes = || {
            let page = (page.strip_suffix("/files")).or_else(|| page.strip_suffix("/changes"));
            page.filter(|_| fragment.is_empty())
        };
        let artifacts = || {
            page.strip_suffix("/artifacts").or_else(|| {
                let (page, number) = page.rsplit_once('/')?;
                number.parse::<u64>().ok()?;
                page.strip_suffix("/artifacts")
            })
        };
        if let Some(page) = page.strip_suffix("/checks") {
            (page, Some(Self::Checks))
        } else if let Some(page) = artifacts() {
            (page, Some(Self::Artifacts))
        } else if let Some(page) = changes() {
            (page, Some(Self::Changes))
        } else if fragment.is_empty() {
            (page, None)
        } else {
            (page, Some(Self::Post(fragment.to_owned())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{id_at, PrPart};

    /// Each forge's own address of a pull request names it; other pages, and
    /// what only looks like one, don't.
    #[test]
    fn a_pull_requests_own_page_names_it() {
        let cases = [
            ("https://github.com/o/rho/pull/12", Some("o/rho#12")),
            ("HTTPS://GitHub.com/o/rho/pull/12", Some("o/rho#12")),
            ("https://git.example/o/rho/pulls/3", Some("o/rho#3")),
            (
                "https://gitlab.com/a/b/c/-/merge_requests/7",
                Some("a/b/c#7"),
            ),
            ("https://github.com/o/rho/pull/12/commits", None),
            ("https://github.com/o/rho/pull/12/artifacts/1", None),
            ("https://github.com/o/rho/issues/12", None),
            ("https://github.com/o/rho/pull/0", None),
            ("https://github.com/o/rho/pull/new", None),
            ("https://github.com/x/o/rho/pull/12", None),
            ("https://github.com/rho/pull/12", None),
            ("https://github.com//rho/pull/12", None),
            ("file:///o/rho/pull/12", None),
        ];
        for (page, id) in cases {
            let found = id_at(page);
            assert_eq!(found.map(|id| id.to_string()).as_deref(), id, "{page}");
        }
    }

    /// The page of a pull request's artifacts, or of one, is a part of it;
    /// what only looks like one stays an address of its own.
    #[test]
    fn an_artifacts_page_is_a_part_of_its_pull_request() {
        let pr = "https://github.com/o/rho/pull/12";
        for part in [
            "/artifacts",
            "/artifacts/",
            "/artifacts/3",
            "/artifacts/3?w=1",
        ] {
            let url = format!("{pr}{part}");
            assert_eq!(PrPart::split(&url), (pr, Some(PrPart::Artifacts)));
        }
        for part in ["/artifacts/new", "/artifacts/3/raw", "/commits/3"] {
            let url = format!("{pr}{part}");
            assert_eq!(PrPart::split(&url), (url.as_str(), None));
        }
    }
}
