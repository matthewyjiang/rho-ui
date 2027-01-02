//! The menus of links, in a message and in the right panel's lists, and what
//! the session can do with a link.

use rho_ui_core::{text_links::FileUrl, PullRequestSummary};

use super::*;

impl SessionView {
    /// What the session can do with a link: whether its files and
    /// `localhost` are another machine's, and whether its Browser panel
    /// opens pages, and is the person's to open them in.
    pub(super) fn link_here(&self, cx: &App) -> link_menu::Here {
        let agent_browses = self.browser().is_some_and(|browser| {
            browser.driver == BrowserDriver::Agent && browser.state == BrowserState::Running
        });
        let runs = if keys::in_page(cx) {
            Runs::BehindPage
        } else if self.transcript.links().read(cx).machine().is_local() {
            Runs::Here
        } else {
            Runs::Remote
        };
        link_menu::Here {
            runs,
            browser: self.daemon.info().has_browser(),
            agent_browses,
        }
    }

    /// The pull requests, and the session with those under it, whose own its
    /// panel shows. It walks the list: for a click or a menu, not a draw.
    pub(super) fn panel_pull_requests<'a>(
        &self,
        cx: &'a App,
    ) -> Option<(&'a PullRequests, PrTree)> {
        let (prs, _) = self.prs.as_ref()?;
        let (sidebar, _) = self.session_list.as_ref()?;
        let tree = sidebar.read(cx).list().pr_tree(&self.key());
        Some((prs.read(cx), tree))
    }

    /// The pull request at `url`, if the panel shows it.
    pub(super) fn pull_request_at(&self, url: &str, cx: &App) -> Option<PrLink> {
        let (prs, tree) = self.panel_pull_requests(cx)?;
        prs.at_url(&tree, url, cx)
    }

    /// As [`Self::link_here`], for a menu, which offers nothing that waits for
    /// the session to be joined.
    fn menu_here(&self, cx: &App) -> link_menu::Here {
        let mut here = self.link_here(cx);
        here.browser &= !self.awaiting_join();
        here
    }

    /// Shows `link`'s menu at `at`, the pointer.
    pub(super) fn show_link_menu(
        &self,
        link: &MenuLink,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let entries = link_menu::entries(link, self.menu_here(cx));
        let on_pick = Self::link_handler(cx);
        self.link_menu.update(cx, |menu, cx| {
            menu.show(
                at,
                |menu, _, _| link_menu::fill(menu, entries, &on_pick),
                window,
                cx,
            );
        });
    }

    fn link_handler(cx: &Context<'_, Self>) -> link_menu::PickHandler {
        let view = cx.weak_entity();
        Rc::new(move |pick, window, cx| {
            let _ = view.update(cx, |this, cx| this.pick(pick, window, cx));
        })
    }

    /// The actions for a file in the right panel.
    pub(crate) fn file_menu(
        &self,
        source: link_menu::FileMenu,
        folder: &Path,
        path: &str,
        menu: PopupMenu,
        cx: &Context<'_, Self>,
    ) -> PopupMenu {
        let file = self.transcript.links().read(cx).file_in(folder, path);
        let entries = link_menu::file_entries(&file, self.link_here(cx).runs, source);
        link_menu::fill(menu, entries, &Self::link_handler(cx))
    }

    /// `menu` with what a link to `address`, a web page or a file, offers in
    /// a message.
    pub(crate) fn address_menu(
        &self,
        address: &str,
        menu: PopupMenu,
        cx: &Context<'_, Self>,
    ) -> PopupMenu {
        let link = if text_links::web_url(address).is_some() {
            MenuLink::Url {
                url: address.to_owned(),
                pull_request: self.pull_request_at(address, cx),
            }
        } else if let Some(file) = FileUrl::parse(address) {
            MenuLink::File(self.transcript.links().read(cx).file_at(&file))
        } else {
            return menu;
        };
        let entries = link_menu::entries(&link, self.menu_here(cx));
        link_menu::fill(menu, entries, &Self::link_handler(cx))
    }

    /// Plays the video at `path`, from its folder, over the window.
    pub(crate) fn show_video(&self, path: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.transcript.show_video(path, window, cx);
    }

    /// The pull requests its panel shows, as last read.
    pub(crate) fn known_pull_requests(&self, cx: &App) -> Vec<PullRequestSummary> {
        let Some((prs, tree)) = self.panel_pull_requests(cx) else {
            return Vec::new();
        };
        let found = prs.of_tree(&tree).into_iter();
        found.filter_map(|pr| pr.summary.cloned()).collect()
    }
}
