//! What a web address says of a pull request: which page it is of, and the
//! part of it the address leads to.

use rho_ui_core::PullRequestId;

/// A pull request to show, and what of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PrLink {
    pub(crate) id: PullRequestId,
    /// `None` shows it where the user left it.
    pub(crate) part: Option<PrPart>,
}

impl From<PullRequestId> for PrLink {
    fn from(id: PullRequestId) -> Self {
        Self { id, part: None }
    }
}

/// A part of a pull request that has an address of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PrPart {
    Checks,
    /// A comment, a review or one of a thread, by its address's fragment.
    Post(String),
}

impl PrPart {
    /// The address of the pull request's own page in `url`, and the part of
    /// it that `url` leads to. A page the panel has no place for, as that of
    /// its files, stays an address of its own.
    pub(crate) fn split(url: &str) -> (&str, Option<Self>) {
        let (address, fragment) = url.split_once('#').unwrap_or((url, ""));
        let page = address.split('?').next().unwrap_or(address);
        let page = page.trim_end_matches('/');
        match page.strip_suffix("/checks") {
            Some(page) => (page, Some(Self::Checks)),
            None if fragment.is_empty() => (page, None),
            None => (page, Some(Self::Post(fragment.to_owned()))),
        }
    }
}
