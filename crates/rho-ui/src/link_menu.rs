//! The right-click menu on a link in a session's messages and tool calls: a
//! web page, a pull request its panel shows, or a file a path names. Its
//! first item does what a click does, and says where to; the others open it
//! elsewhere, or copy it.
//!
//! What a menu offers is [`entries`], from the link and what the session
//! can do with it ([`Here`]); a click's own choice is [`left_click`]. A
//! [`Pick`] shows the link in the session's right panel, or does something
//! on this machine ([`act`]). The session shows the menu at the pointer
//! ([`crate::held_menu`]): a file link draws itself, but Kit's `TextView`
//! draws a web link and only tells of its right click, so no element can
//! carry a menu. The right panel's files are elements of their own, whose
//! menus take the same entries ([`fill`]).

pub(crate) mod copy;

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    menu::{PopupMenu, PopupMenuItem},
    Icon,
};
use gpui_kit::{
    App, ClickEvent, ClipboardItem, Entity, MouseButton, Pixels, Point, SharedString, Window,
};
use url::{Host, Url};

use crate::{
    desktop::{self, FileAct, Handed},
    download, keys,
    path_links::{LinksEvent, Located, PathLinks},
    pull_requests::PrLink,
    right_panel::PanelRequest,
    web_link,
};

/// What a menu is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MenuLink {
    /// A link in a message, of any scheme, and the pull request it is if
    /// the session's panel shows it.
    Url {
        url: String,
        pull_request: Option<PrLink>,
    },
    /// A file a path link names.
    File(FileLink),
}

/// A tree row already lives in the Files panel a link can open.
#[derive(Clone, Copy)]
pub(crate) enum FileMenu {
    Link,
    Tree,
}

/// A file link, as its menu offers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileLink {
    /// Where the Files panel shows it.
    pub(crate) located: Located,
    /// Its whole path, as the session's machine spells it, `/` between
    /// names.
    pub(crate) absolute: String,
    /// Its path from the session's folder or the added directory that
    /// holds it.
    pub(crate) relative: Option<String>,
}

/// Where a session runs, seen from rho-ui: its files and its `localhost`
/// are that machine's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Runs {
    /// On the machine rho-ui runs on.
    #[default]
    Here,
    /// On another one.
    Remote,
    /// On another one than the computer rho-ui shows on, as a page, which
    /// mustn't open the session's `localhost` there.
    BehindPage,
}

/// What the session can do with a link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Here {
    pub(crate) runs: Runs,
    /// Its Browser panel can open a page.
    pub(crate) browser: bool,
    /// The agent drives its browser, which a page opened there would take
    /// from it.
    pub(crate) agent_browses: bool,
}

/// What a menu item, or a click, does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// Shows the link in the session's right panel.
    Panel(PanelRequest),
    /// Does something with it on this machine ([`act`]).
    Desktop(Act),
    /// Says that this web page is on the session's machine, which only
    /// its Browser panel reaches, and offers that panel if it has one.
    Elsewhere { url: String, panel: bool },
}

/// What a [`Pick`] does on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    /// Opens a web page in the system's browser.
    Browse(String),
    /// Opens a file on this machine in the app the system opens it with.
    OpenFile(String),
    /// Opens a video on this machine likewise, if that is what it is
    /// ([`FileAct::OpenVideo`]).
    OpenVideo(String),
    /// Copies a file of the session's machine here, then opens the copy
    /// ([`copy`]).
    OpenCopy(String),
    /// Saves a file of the session's machine from the page
    /// ([`download`]).
    Download(String),
    /// Shows a file on this machine in the system's file manager.
    ShowFile(String),
    /// Copies text.
    Copy(String),
}

/// A line of a menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Item {
        label: &'static str,
        icon: Lucide,
        pick: Pick,
    },
    Separator,
}

fn item(label: &'static str, icon: Lucide, pick: impl Into<Pick>) -> Entry {
    Entry::Item {
        label,
        icon,
        pick: pick.into(),
    }
}

impl From<PanelRequest> for Pick {
    fn from(request: PanelRequest) -> Self {
        Self::Panel(request)
    }
}

impl From<Act> for Pick {
    fn from(act: Act) -> Self {
        Self::Desktop(act)
    }
}

const OPEN_FILE: &str = "Open in default app";
const OPEN_COPY: &str = "Open a copy in default app";
const DOWNLOAD: &str = "Download";

/// What showing a file in the file manager is called where rho-ui runs.
pub(crate) const SHOW_FILE: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else if cfg!(target_os = "windows") {
    "Show in Explorer"
} else {
    "Show in folder"
};

/// A pull request opens in its panel. A remote session's `localhost`
/// opens in its Browser panel unless the agent drives it, and in a page
/// nowhere else. Other web pages open in the system's browser, and other
/// schemes open nothing.
pub(crate) fn left_click(url: &str, pull_request: Option<&PrLink>, here: Here) -> Option<Pick> {
    let url = web_link::web_url(url)?;
    if let Some(id) = pull_request {
        return Some(Pick::Panel(PanelRequest::PullRequest(id.clone())));
    }
    let url = url.to_owned();
    let there = here.runs != Runs::Here && is_loopback(&url);
    Some(if there && here.browser && !here.agent_browses {
        Pick::Panel(PanelRequest::Page(url))
    } else if there && here.runs == Runs::BehindPage {
        let panel = here.browser;
        Pick::Elsewhere { url, panel }
    } else {
        Pick::Desktop(Act::Browse(url))
    })
}

/// What `link`'s menu offers, in order.
pub(crate) fn entries(link: &MenuLink, here: Here) -> Vec<Entry> {
    match link {
        MenuLink::Url { url, pull_request } => url_entries(url, pull_request.as_ref(), here),
        MenuLink::File(file) => file_entries(file, here.runs, FileMenu::Link),
    }
}

fn url_entries(url: &str, pull_request: Option<&PrLink>, here: Here) -> Vec<Entry> {
    let copy = item("Copy link", Lucide::Copy, Act::Copy(url.to_owned()));
    let Some(first) = left_click(url, pull_request, here) else {
        return vec![copy];
    };
    let browse = (here.runs != Runs::BehindPage || !is_loopback(url)).then(|| {
        item(
            "Open in default browser",
            Lucide::Globe,
            Act::Browse(url.to_owned()),
        )
    });
    let pull_request = pull_request.map(|id| {
        item(
            "Open in Pull request panel",
            Lucide::GitPullRequest,
            PanelRequest::PullRequest(id.clone()),
        )
    });
    let panel = here.browser.then(|| {
        item(
            "Open in Browser panel",
            Lucide::PanelRight,
            PanelRequest::Page(url.to_owned()),
        )
    });
    let mut entries: Vec<Entry> = [pull_request, browse, panel]
        .into_iter()
        .flatten()
        .collect();
    // What a click does goes first.
    if matches!(first, Pick::Panel(PanelRequest::Page(_))) {
        entries.rotate_right(1);
    }
    if !entries.is_empty() {
        entries.push(Entry::Separator);
    }
    entries.push(copy);
    entries
}

pub(crate) fn file_entries(file: &FileLink, runs: Runs, source: FileMenu) -> Vec<Entry> {
    let path = || file.absolute.clone();
    let mut entries = Vec::new();
    if matches!(source, FileMenu::Link) {
        entries.push(item(
            "Open in Files panel",
            Lucide::Folder,
            PanelRequest::File(file.located.clone()),
        ));
    }
    match runs {
        Runs::Here => entries.extend([
            item(OPEN_FILE, Lucide::ExternalLink, Act::OpenFile(path())),
            item(SHOW_FILE, Lucide::FolderOpen, Act::ShowFile(path())),
        ]),
        Runs::Remote => entries.push(item(OPEN_COPY, Lucide::ExternalLink, Act::OpenCopy(path()))),
        Runs::BehindPage => {
            entries.push(item(DOWNLOAD, Lucide::Download, Act::Download(path())));
        }
    }
    entries.extend([
        Entry::Separator,
        item("Copy path", Lucide::Copy, Act::Copy(path())),
    ]);
    if let Some(relative) = &file.relative {
        entries.push(item(
            "Copy relative path",
            Lucide::Copy,
            Act::Copy(relative.clone()),
        ));
    }
    entries
}

/// What a video that can't be played here offers instead, in the words of
/// its file's menu, for `path` among the files `links` finds.
pub(crate) fn open_video(links: &PathLinks, path: &str, cx: &App) -> (&'static str, Lucide, Act) {
    let path = links.absolute(path);
    if keys::in_page(cx) {
        (DOWNLOAD, Lucide::Download, Act::Download(path))
    } else if links.machine().is_local() {
        (OPEN_FILE, Lucide::ExternalLink, Act::OpenVideo(path))
    } else {
        (OPEN_COPY, Lucide::ExternalLink, Act::OpenCopy(path))
    }
}

/// Whether web page `url`, read as a browser reads it, is on the machine
/// that opens it: `localhost` or a name under it, a loopback address, or
/// the unspecified one (`0.0.0.0`, `::`), which servers print for every
/// address of their own machine.
pub(crate) fn is_loopback(url: &str) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    match url.host() {
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.');
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => {
            let ip = ip.to_canonical();
            ip.is_loopback() || ip.is_unspecified()
        }
        None => false,
    }
}

/// The host and port of web page `url`, to name it by.
pub(crate) fn host_of(url: &str) -> String {
    let Ok(parsed) = Url::parse(url) else {
        return url.to_owned();
    };
    let host = parsed.host_str().unwrap_or_default();
    match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

/// What a session does with a pick.
pub(crate) type PickHandler = Rc<dyn Fn(Pick, &mut Window, &mut App)>;

/// Does `act` on this machine, for a session whose files `links` finds.
pub(crate) fn act(act: Act, links: &Entity<PathLinks>, window: &mut Window, cx: &mut App) {
    match act {
        Act::Browse(url) => desktop::hand(Handed::Page(url), cx),
        Act::OpenFile(path) => desktop::hand_file(&path, FileAct::Open, window, cx),
        Act::OpenVideo(path) => desktop::hand_file(&path, FileAct::OpenVideo, window, cx),
        Act::ShowFile(path) => desktop::hand_file(&path, FileAct::Show, window, cx),
        Act::OpenCopy(path) => copy::open_copy(links, path, window, cx),
        Act::Download(path) => {
            let (host, machine) = {
                let links = links.read(cx);
                (links.host(cx), links.machine().clone())
            };
            download::file(host, &machine, path, window, cx);
        }
        Act::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
    }
}

/// A `TextView`'s link handler for a session's messages and tool output:
/// a click on a link, or a right click for its menu, goes to the session
/// through `links` ([`LinksEvent::Url`], [`LinksEvent::UrlMenu`]). With a
/// modifier held, a click takes a web page, a pull request's too, to the
/// system's browser.
pub(crate) fn on_url_click(
    links: &Entity<PathLinks>,
) -> impl Fn(&SharedString, &ClickEvent, &mut Window, &mut App) + Send + Sync + 'static {
    let links = links.clone();
    move |url, event, window, cx| {
        let browse = event.modifiers().modified() && web_link::opens(event);
        if browse && web_link::web_url(url).is_some() && !is_loopback(url) {
            return web_link::open(url, event, window, cx);
        }
        let url = url.to_string();
        let event = match Press::of(event) {
            Some(Press::Open) => LinksEvent::Url(url),
            Some(Press::Menu(at)) => LinksEvent::UrlMenu { url, at },
            None => return,
        };
        links.update(cx, |_, cx| cx.emit(event));
    }
}

/// `menu` with `entries` added, handing what is picked to `on_pick`.
pub(crate) fn fill(menu: PopupMenu, entries: Vec<Entry>, on_pick: &PickHandler) -> PopupMenu {
    entries.into_iter().fold(menu, |menu, entry| match entry {
        Entry::Separator => menu.separator(),
        Entry::Item { label, icon, pick } => {
            let on_pick = Rc::clone(on_pick);
            menu.item(
                PopupMenuItem::new(label)
                    .icon(Icon::new(icon))
                    .on_click(move |_, window, cx| on_pick(pick.clone(), window, cx)),
            )
        }
    })
}

/// What a click on a link asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Press {
    Open,
    /// Its menu, at the pointer.
    Menu(Point<Pixels>),
}

impl Press {
    pub(crate) fn of(event: &ClickEvent) -> Option<Self> {
        match event {
            ClickEvent::Mouse(click) if click.up.button == MouseButton::Right => {
                Some(Self::Menu(click.up.position))
            }
            event => web_link::opens(event).then_some(Self::Open),
        }
    }
}

#[cfg(test)]
mod tests {
    use rho_ui_core::PullRequestId;

    use super::*;

    fn labels(link: &MenuLink, here: Here) -> Vec<&'static str> {
        entries(link, here)
            .into_iter()
            .map(|entry| match entry {
                Entry::Item { label, .. } => label,
                Entry::Separator => "-",
            })
            .collect()
    }

    fn url(url: &str, pull_request: Option<PrLink>) -> MenuLink {
        MenuLink::Url {
            url: url.to_owned(),
            pull_request,
        }
    }

    /// A link's menu starts with what a click does, then where else it
    /// opens, then what it copies: a web page in the system's browser, or
    /// a remote session's `localhost` in its Browser panel unless the agent
    /// drives it, or a linked pull request in its own panel. Any other scheme only
    /// copies. A file opens in the Files panel, then in this machine's app
    /// when it is this machine's, or a copy of it when it isn't; a page,
    /// which has no apps, downloads it.
    #[test]
    fn a_menu_starts_with_what_a_click_does() {
        let docs = url("https://gpui-kit.com/docs", None);
        let dev = url("http://localhost:5173/", None);
        let pull_request = PrLink::from(PullRequestId::new("github.com", "o", "rho", 12));
        let address = "https://github.com/o/rho/pull/12";
        let linked = url(address, Some(pull_request.clone()));
        let local = Here {
            browser: true,
            ..Here::default()
        };
        let remote = Here {
            runs: Runs::Remote,
            browser: true,
            ..Here::default()
        };
        let page = Here {
            runs: Runs::BehindPage,
            ..remote
        };
        let no_panel = Here {
            browser: false,
            ..page
        };
        let agent_browses = Here {
            agent_browses: true,
            ..remote
        };
        let file = MenuLink::File(FileLink {
            located: Located::test("docs/report.pdf"),
            absolute: "/w/docs/report.pdf".to_owned(),
            relative: Some("docs/report.pdf".to_owned()),
        });
        let open = "Open in default browser";
        let panel = "Open in Browser panel";
        let copy = "Copy link";
        let (show, path, relative) = (SHOW_FILE, "Copy path", "Copy relative path");
        let cases: [(&MenuLink, Here, Vec<&str>); 13] = [
            (&docs, local, vec![open, panel, "-", copy]),
            (&docs, Here::default(), vec![open, "-", copy]),
            (&docs, remote, vec![open, panel, "-", copy]),
            (&dev, local, vec![open, panel, "-", copy]),
            (&dev, remote, vec![panel, open, "-", copy]),
            (&dev, agent_browses, vec![open, panel, "-", copy]),
            (&docs, page, vec![open, panel, "-", copy]),
            (&dev, page, vec![panel, "-", copy]),
            (&dev, no_panel, vec![copy]),
            (
                &linked,
                local,
                vec!["Open in Pull request panel", open, panel, "-", copy],
            ),
            (
                &file,
                local,
                vec![
                    "Open in Files panel",
                    "Open in default app",
                    show,
                    "-",
                    path,
                    relative,
                ],
            ),
            (
                &file,
                remote,
                vec![
                    "Open in Files panel",
                    "Open a copy in default app",
                    "-",
                    path,
                    relative,
                ],
            ),
            (
                &file,
                page,
                vec!["Open in Files panel", "Download", "-", path, relative],
            ),
        ];
        for (link, here, want) in cases {
            assert_eq!(labels(link, here), want, "{link:?} {here:?}");
        }
        assert_eq!(
            left_click(address, Some(&pull_request), local),
            Some(Pick::Panel(PanelRequest::PullRequest(pull_request)))
        );
        let address = "http://localhost:5173/";
        let taken = Here {
            agent_browses: true,
            ..page
        };
        for (here, panel) in [(no_panel, false), (taken, true)] {
            let url = address.to_owned();
            assert_eq!(
                left_click(address, None, here),
                Some(Pick::Elsewhere { url, panel }),
            );
        }
        let mail = url("mailto:me@example.com", None);
        assert_eq!(labels(&mail, local), [copy]);
    }

    /// `localhost`, its names, loopback and unspecified addresses are the
    /// machine itself, however written; other hosts aren't, nor is a path,
    /// query or user that names one.
    #[test]
    fn loopback_hosts_are_the_machine_itself() {
        let cases = [
            ("http://localhost:5173/", true),
            ("http://LOCALHOST/", true),
            ("http://app.localhost:3000", true),
            ("http://127.0.0.1:8080/x", true),
            ("http://127.1.2.3", true),
            ("http://[::1]:8000/", true),
            ("http://0.0.0.0:8000", true),
            ("http://me:pw@localhost/", true),
            // As browsers read them.
            ("http://127.1:3000", true),
            ("http:///localhost:3000", true),
            ("http://%6cocalhost", true),
            ("https://example.com/localhost", false),
            ("https://example.com/?h=127.0.0.1", false),
            ("https://localhost.example.com", false),
            ("http://128.0.0.1", false),
            ("http://[::2]/", false),
            ("http://[0:0:0:0:0:0:0:1]/", true),
            ("http://[::]:8000/", true),
            ("http://[::ffff:127.0.0.1]/", true),
            ("http://evil.com\\@localhost/", false),
        ];
        for (url, loopback) in cases {
            assert_eq!(is_loopback(url), loopback, "{url}");
        }
    }
}
