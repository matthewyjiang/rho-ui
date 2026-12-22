//! The session a surface belongs to, for what only its view can say or do.

use std::path::Path;

use gpui_kit::component::menu::PopupMenu;
use gpui_kit::{App, Context, Entity, WeakEntity};

use super::RightPanel;
use crate::{machines::SessionKey, session_view::SessionView};

/// The session a surface's tab belongs to. One view can take another's
/// place for a session, so a surface asks here each time rather than
/// holding the view.
#[derive(Clone)]
pub(super) struct Owner {
    panel: WeakEntity<RightPanel>,
    session: SessionKey,
}

impl Owner {
    pub(super) fn new(panel: WeakEntity<RightPanel>, session: SessionKey) -> Self {
        Self { panel, session }
    }

    /// The session's view, while it is open.
    pub(super) fn view(&self, cx: &App) -> Option<Entity<SessionView>> {
        let panel = self.panel.upgrade()?;
        panel.read(cx).sets.get(&self.session)?.view.upgrade()
    }

    /// `menu` with what a link to the file at `path` in `folder` offers
    /// in the session's transcript.
    pub(super) fn file_menu(
        &self,
        folder: &Path,
        path: &str,
        menu: PopupMenu,
        cx: &mut Context<'_, PopupMenu>,
    ) -> PopupMenu {
        match self.view(cx) {
            Some(view) => view.update(cx, |view, cx| view.file_menu(folder, path, menu, cx)),
            None => menu,
        }
    }
}
