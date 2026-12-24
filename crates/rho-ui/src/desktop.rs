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
    /// Open an MP4 so. A reply names it, and Play follows symbolic links, so
    /// this opens the file they lead to, and only if that is an MP4 too.
    OpenVideo,
    /// Show the file in the system's file manager.
    Show,
}

/// The file `path` leads to, if `act` is for it; else why not.
fn found(path: PathBuf, act: FileAct) -> Result<PathBuf, &'static str> {
    let gone = "It no longer exists.";
    let path = match act {
        FileAct::Open | FileAct::Show => path,
        FileAct::OpenVideo => {
            let path = rho_ui_core::platform::canonicalize(&path).map_err(|_| gone)?;
            if !(path.extension()).is_some_and(|kind| kind.eq_ignore_ascii_case("mp4")) {
                return Err("It leads to a file whose name doesn’t end in .mp4.");
            }
            path
        }
    };
    if path.is_file() {
        Ok(path)
    } else {
        Err(gone)
    }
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
    let name = path
        .file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned());
    let found = cx.background_spawn(async move { found(path, act) });
    window
        .spawn(cx, async move |cx| {
            let found = found.await;
            let (verb, handed): (_, fn(PathBuf) -> Handed) = match act {
                FileAct::Open | FileAct::OpenVideo => ("open", Handed::File),
                FileAct::Show => ("show", Handed::Shown),
            };
            let _ = cx.update(|window, cx| match found {
                Ok(path) => hand(handed(path), cx),
                Err(why) => failure::tell(format!("Couldn't {verb} {name}"), why, window, cx),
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
