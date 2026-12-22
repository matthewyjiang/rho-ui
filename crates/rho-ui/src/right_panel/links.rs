//! Links in a tab's own text, as a file's or a brief's, which open where
//! those in its session's messages do.

use gpui_kit::{App, ClickEvent, SharedString, WeakEntity, Window};

use super::RightPanel;
use crate::{link_menu, machines::SessionKey};

/// Opens the links in a tab of `session`.
#[derive(Clone)]
pub(super) struct TabLinks {
    panel: WeakEntity<RightPanel>,
    session: SessionKey,
}

impl TabLinks {
    pub(super) fn new(panel: WeakEntity<RightPanel>, session: SessionKey) -> Self {
        Self { panel, session }
    }

    /// Does with `url` what `event`, a click on it, does in a message of
    /// the session, whose view may have been made again since the tab.
    pub(super) fn open(
        &self,
        url: &SharedString,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut App,
    ) {
        let panel = self.panel.upgrade();
        let set = panel
            .as_ref()
            .and_then(|panel| panel.read(cx).sets.get(&self.session));
        let Some(view) = set.and_then(|set| set.view.upgrade()) else {
            return;
        };
        let links = view.read(cx).links().clone();
        link_menu::on_url_click(&links)(url, event, window, cx);
    }
}
