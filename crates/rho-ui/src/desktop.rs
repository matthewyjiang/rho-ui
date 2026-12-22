//! What rho-ui hands the desktop: a web page to its browser, a file to the
//! app that opens it, or a file shown in its file manager. UI tests keep
//! what would have gone ([`Desktop::Kept`]): a test never starts another
//! app.

use std::path::PathBuf;
#[cfg(test)]
use std::{cell::RefCell, rc::Rc};

use gpui_kit::{App, AppContext as _, Global, Window};

use crate::failure;

/// Where [`hand`] sends things: the desktop, except in UI tests, which
/// also keep the copies they open out of the user's cache.
#[derive(Clone, Debug, Default)]
pub(crate) enum Desktop {
    #[default]
    System,
    #[cfg(test)]
    Kept {
        handed: Rc<RefCell<Vec<Handed>>>,
        cache: PathBuf,
    },
}

impl Global for Desktop {}

/// What went to the desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Handed {
    /// A web page, to the system's browser.
    Page(String),
    /// A file on this machine, to the app the system opens it with.
    File(PathBuf),
    /// A file on this machine, selected in the system's file manager.
    Shown(PathBuf),
}

/// Hands `handed` to the desktop, as [`Desktop`] says.
pub(crate) fn hand(handed: Handed, cx: &App) {
    match cx.try_global::<Desktop>().unwrap_or(&Desktop::System) {
        Desktop::System => match handed {
            Handed::Page(url) => cx.open_url(&url),
            Handed::File(path) => cx.open_with_system(&path),
            Handed::Shown(path) => cx.reveal_path(&path),
        },
        #[cfg(test)]
        Desktop::Kept { handed: kept, .. } => kept.borrow_mut().push(handed),
    }
}

/// What [`hand_file`] asks of the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileAct {
    /// Open the file in the app the system opens it with.
    Open,
    /// Show the file in the system's file manager.
    Show,
}

/// Hands the file at `path` on this machine, `/` between names, to the
/// desktop if it is still there, which the desktop wouldn't say; else
/// says it is gone.
pub(crate) fn hand_file(path: &str, act: FileAct, window: &mut Window, cx: &mut App) {
    // Windows' shell takes `\` alone.
    let path = PathBuf::from(if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_owned()
    });
    let there = cx.background_spawn({
        let path = path.clone();
        async move { path.is_file() }
    });
    window
        .spawn(cx, async move |cx| {
            let there = there.await;
            let _ = cx.update(|window, cx| {
                if !there {
                    let name = path
                        .file_name()
                        .map_or_default(|name| name.to_string_lossy());
                    let title = match act {
                        FileAct::Open => format!("Couldn't open {name}"),
                        FileAct::Show => format!("Couldn't show {name}"),
                    };
                    failure::tell(title, "It no longer exists.", window, cx);
                    return;
                }
                let handed = match act {
                    FileAct::Open => Handed::File(path),
                    FileAct::Show => Handed::Shown(path),
                };
                hand(handed, cx);
            });
        })
        .detach();
}

/// rho-ui's cache folder ([`rho_ui_core::platform::AppDir::Cache`]), or a
/// UI test's own.
pub(crate) fn cache(cx: &App) -> Option<PathBuf> {
    match cx.try_global::<Desktop>().unwrap_or(&Desktop::System) {
        Desktop::System => rho_ui_core::platform::app_dir(rho_ui_core::platform::AppDir::Cache),
        #[cfg(test)]
        Desktop::Kept { cache, .. } => Some(cache.clone()),
    }
}

/// Whether this build can hand a file to the desktop: not in a browser
/// tab (`rho-ui serve`), whose page can't reach its machine's apps.
pub(crate) const OPENS_FILES: bool = !cfg!(target_family = "wasm");
