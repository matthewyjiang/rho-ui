//! What a click on something in the transcript opens; the session view
//! carries it out ([`crate::session_view::SessionView::open_link`]).

use std::rc::Rc;

use gpui_kit::{App, SharedString, Window};
use rho_ui_core::{DaemonId, PullRequestId, SessionId};

/// What clicking a line, a card or a step opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// A pull request, in the session's Pull request surface, or at `url`
    /// once neither the session nor one under it links it.
    PullRequest { id: PullRequestId, url: String },
    /// Another session, such as one this one started.
    Session(SessionId),
    /// What was said with another session, from the entry it was opened at.
    Messages(SessionId, usize),
    /// What the news of this entry says, by which of its items it is, and
    /// what this session answered.
    News(usize, usize),
    /// What the bot posted in a channel, from the first entry of its line.
    Posts(usize),
    /// A session on a linked machine.
    SessionOn(DaemonId, SessionId),
    /// A tab of the session's browser, to show in the panel.
    BrowserTab(String),
    /// A subagent's session, with the line that names it, its title until
    /// the session says.
    Subagent {
        session: SessionId,
        title: SharedString,
    },
}

/// Opens a [`Link`]; the session view carries it out.
pub(crate) type OpenHandler = Rc<dyn Fn(&Link, &mut Window, &mut App)>;
