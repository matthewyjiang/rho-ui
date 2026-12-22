//! What closing the page would lose for good.

use gpui_kit::App;

use super::{RhoApp, Standing};

impl RhoApp {
    /// Whether files are attached to a message that hasn't gone. A page
    /// keeps small ones over a reload, but none once it closes, and a
    /// browser doesn't say which it is about to do.
    pub(crate) fn closing_loses_files(&self, cx: &App) -> bool {
        let drafts = (self.drafts.iter())
            .filter(|open| open.standing != Standing::Discarded)
            .filter_map(|open| open.view.read(cx).unsent(cx))
            .map(|(_, message)| message);
        let sessions = (self.sessions.iter()).filter_map(|open| open.view.read(cx).unsent(cx));
        drafts
            .chain(sessions)
            .any(|message| !message.attachments.is_empty())
            || (self.sessions.iter()).any(|open| open.view.read(cx).opens_with_files())
    }
}
