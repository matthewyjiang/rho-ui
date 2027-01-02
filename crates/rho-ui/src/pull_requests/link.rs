//! What a web address says of a pull request: which one it is of, and the
//! part of it the address leads to.

use gpui_kit::SharedString;
use rho_ui_core::text_links::PrPart;
use rho_ui_core::PullRequestId;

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
