//! Links in a tab's own text, as a file's or a brief's, which open where
//! those in its session's messages do, and the menus of the files it
//! lists, which are those links' menus.

use std::path::Path;

use gpui_kit::component::menu::PopupMenu;
use gpui_kit::{App, ClickEvent, Context, Entity, SharedString, WeakEntity, Window};

use super::RightPanel;
use crate::{link_menu, machines::SessionKey, session_view::SessionView};

/// A tab's way to the view of its `session`: opens links and files' menus
/// as a message there does.
#[derive(Clone)]
pub(super) struct TabLinks {
    panel: WeakEntity<RightPanel>,
    session: SessionKey,
}

impl TabLinks {
    pub(super) fn new(panel: WeakEntity<RightPanel>, session: SessionKey) -> Self {
        Self { panel, session }
    }

    /// The session's view, while it is open; it may have been made again
    /// since the tab, so ask each time.
    pub(super) fn view(&self, cx: &App) -> Option<Entity<SessionView>> {
        let panel = self.panel.upgrade()?;
        panel.read(cx).sets.get(&self.session)?.view.upgrade()
    }

    /// `menu` with what a link to the file at `path` in `folder` offers
    /// in a message of the session.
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

    /// Does with `url` what `event`, a click on it, does in a message of
    /// the session.
    pub(super) fn open(
        &self,
        url: &SharedString,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(view) = self.view(cx) else {
            return;
        };
        let links = view.read(cx).links().clone();
        link_menu::on_url_click(&links)(url, event, window, cx);
    }
}
