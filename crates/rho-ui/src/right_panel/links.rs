//! Links in a tab's own text, as a file's or a brief's, which open where
//! those in its session's messages do, and the menus of the files it
//! lists, which are those links' menus.

use rho_ui_core::text_links;
use std::path::Path;

use gpui_kit::component::menu::PopupMenu;
use gpui_kit::{App, ClickEvent, Context, Entity, SharedString, WeakEntity, Window};

use super::{RightPanel, Surface, TabKey};
use crate::{
    composer::{ComposerState, Quotes as _},
    link_menu::{self, Press},
    machines::SessionKey,
    path_links::{LinksEvent, PathLinks},
    session_view::SessionView,
};

/// A tab's way to the view of its `session`: opens links and files' menus
/// as a message there does.
#[derive(Clone, Debug, PartialEq)]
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

    /// Whether `surface` is the tab that shows, of the session on screen.
    pub(super) fn is_showing(&self, surface: Surface, cx: &App) -> bool {
        self.panel.upgrade().is_some_and(|panel| {
            let panel = panel.read(cx);
            panel.on_screen() == Some(&self.session)
                && panel.set().and_then(|set| set.active) == Some(TabKey::of(surface))
        })
    }

    /// The message what is selected in the tab can go in, if one can be
    /// written.
    pub(super) fn composer(&self, cx: &App) -> Option<Entity<ComposerState>> {
        self.view(cx)?.read(cx).composer(cx)
    }

    /// The path to the file at `path` in `folder` as the session's agent has
    /// it: from the session's folder, or absolute outside it.
    pub(super) fn path_in(&self, folder: &Path, path: &str, cx: &App) -> Option<String> {
        let file = self.links(cx)?.read(cx).file_in(folder, path);
        Some(file.located.target().path.clone())
    }

    /// The menu for a file listed in Changes or in the Files tree.
    pub(super) fn file_menu(
        &self,
        source: link_menu::FileMenu,
        folder: &Path,
        path: &str,
        menu: PopupMenu,
        cx: &mut Context<'_, PopupMenu>,
    ) -> PopupMenu {
        match self.view(cx) {
            Some(view) => view.update(cx, |view, cx| {
                view.file_menu(source, folder, path, menu, cx)
            }),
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
        if let Some(links) = self.links(cx) {
            link_menu::on_url_click(&links)(url, event, window, cx);
        }
    }

    /// Does so with `url`, a link in a file in `folder`, which relative
    /// links start from.
    pub(super) fn open_from(
        &self,
        folder: &str,
        url: &SharedString,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut App,
    ) {
        if text_links::web_url(url).is_some() {
            return self.open(url, event, window, cx);
        }
        let at = match Press::of(event) {
            Some(Press::Open) => None,
            Some(Press::Menu(at)) => Some(at),
            None => return,
        };
        if let Some(links) = self.links(cx) {
            links.update(cx, |links, cx| links.follow(Some(folder), url, at, cx));
        }
    }

    /// Does so with `url` in text that anyone may have written, which opens
    /// web pages alone, and no file.
    pub(super) fn open_untrusted(
        &self,
        url: &SharedString,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut App,
    ) {
        if text_links::web_url(url).is_some() {
            return self.open(url, event, window, cx);
        }
        let Some(Press::Menu(at)) = Press::of(event) else {
            return;
        };
        if let Some(links) = self.links(cx) {
            let menu = LinksEvent::NoFile {
                url: url.to_string(),
                at: Some(at),
                why: None,
            };
            links.update(cx, |_, cx| cx.emit(menu));
        }
    }

    /// The links of the session's view.
    fn links(&self, cx: &App) -> Option<Entity<PathLinks>> {
        Some(self.view(cx)?.read(cx).links().clone())
    }
}
