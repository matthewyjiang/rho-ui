//! What reloading or closing the page would lose for good.

use gpui_kit::App;

use super::RhoApp;

impl RhoApp {
    /// Whether files are attached to a message that hasn't gone: a page
    /// can't keep them over a reload.
    pub(crate) fn reload_loses_files(&self, cx: &App) -> bool {
        let drafts = self.drafts.iter();
        drafts
            .map(|open| open.view.read(cx).holds_files(cx))
            .chain((self.sessions.iter()).map(|open| open.view.read(cx).holds_files(cx)))
            .any(|holds| holds)
    }
}
