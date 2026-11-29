//! The custom themes folder on this machine: `themes` beside the settings
//! file. rho-ui reads it at start and watches it, so a file saved there
//! shows at once; adding a theme writes a new file into it.

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use futures::{channel::mpsc, StreamExt as _};
use gpui_kit::{App, AsyncApp, BorrowAppContext as _, Global};
use notify::{EventKind, RecursiveMode, Watcher as _};
use rho_ui_core::platform::{self, AppDir};

use super::{CustomText, Themes};
use crate::settings::Settings;

/// How long a change waits for the rest of its burst before the folder is
/// read again. A save is a burst: measured with inotify, Vim's (write a
/// backup, rename, write, set the mode) spans 1.9 ms and Neovim's 4.4 ms,
/// so this leaves 20 times that, and is still too short for a person to
/// see.
const SETTLE: Duration = Duration::from_millis(100);

/// The folder, on this machine; `None` without a config folder (no HOME).
pub(crate) fn path() -> Option<PathBuf> {
    platform::app_dir(AppDir::Config).map(|dir| dir.join("themes"))
}

/// The `.json` files in `folder`, each with its text, less a leading byte
/// order mark, or why it couldn't be read. No folder is no files.
pub(crate) fn read(folder: &Path) -> Vec<CustomText> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| {
            let name = path.file_name()?.to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).map_err(|error| error.to_string());
            let text = text.map(|text| {
                text.strip_prefix('\u{feff}')
                    .map(str::to_owned)
                    .unwrap_or(text)
            });
            Some(CustomText { name, text })
        })
        .collect()
}

/// The folder being watched, while it is: what the Appearance page opens
/// and adds themes to. The browser has none.
pub(crate) struct Folder {
    pub(crate) path: PathBuf,
    /// Stops watching when dropped; `None` if the folder can't be watched.
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Global for Folder {}

/// Reads the themes in `folder`, creating it if need be, and watches it:
/// each change reads it all again and shows the chosen themes anew, so an
/// edit to the one showing shows.
#[expect(
    clippy::print_stderr,
    reason = "rho-ui has no log; stderr reaches the terminal or the journal"
)]
pub(crate) fn watch(folder: PathBuf, cx: &mut App) {
    if let Err(error) = std::fs::create_dir_all(&folder) {
        eprintln!("rho-ui: couldn't make {}: {error}", folder.display());
    }
    let watcher = on_change(&folder, cx, reload);
    cx.set_global(Folder {
        path: folder,
        _watcher: watcher,
    });
    load(cx);
}

/// Calls `changed` once each burst of changes in the folder `dir` settles
/// ([`SETTLE`]), as long as the watcher it returns is kept. `None`, and
/// stderr says why, where `dir` can't be watched.
#[expect(
    clippy::print_stderr,
    reason = "rho-ui has no log; stderr reaches the terminal or the journal"
)]
pub(crate) fn on_change(
    dir: &Path,
    cx: &mut App,
    changed: fn(&mut App),
) -> Option<notify::RecommendedWatcher> {
    let (sender, mut events) = mpsc::unbounded::<()>();
    let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        // Not reads, the folder's own reads among them, which would read
        // it again without end.
        let changed = event.is_ok_and(|event| {
            event.need_rescan()
                || matches!(
                    event.kind,
                    EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
                )
        });
        if changed {
            let _ = sender.unbounded_send(());
        }
    })
    .and_then(|mut watcher| {
        watcher.watch(dir, RecursiveMode::NonRecursive)?;
        Ok(watcher)
    });
    let watcher = watcher
        .inspect_err(|error| eprintln!("rho-ui: couldn't watch {}: {error}", dir.display()))
        .ok()?;
    cx.spawn(async move |cx: &mut AsyncApp| {
        while events.next().await.is_some() {
            cx.background_executor().timer(SETTLE).await;
            while events.try_recv().is_ok() {}
            cx.update(changed);
        }
    })
    .detach();
    Some(watcher)
}

/// Reads the watched folder again, and shows the chosen themes anew.
pub(crate) fn reload(cx: &mut App) {
    load(cx);
    cx.global::<Settings>().clone().apply(cx);
}

/// Reads the watched folder's themes.
fn load(cx: &mut App) {
    let Some(folder) = cx.try_global::<Folder>().map(|folder| folder.path.clone()) else {
        return;
    };
    let files = read(&folder);
    cx.update_global(|themes: &mut Themes, _| themes.load_custom(files));
}

/// Writes `text` to a new file in the watched folder named after `name`,
/// and reads the folder again. Returns the file's path.
///
/// # Errors
///
/// When nothing is watched, or the file can't be written.
pub(crate) fn add(name: &str, text: &str, cx: &mut App) -> io::Result<PathBuf> {
    let folder = cx
        .try_global::<Folder>()
        .map(|folder| folder.path.clone())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no themes folder"))?;
    let stem = slug(name);
    for n in 1.. {
        let path = match n {
            1 => folder.join(format!("{stem}.json")),
            n => folder.join(format!("{stem}-{n}.json")),
        };
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path);
        match file {
            Ok(mut file) => {
                io::Write::write_all(&mut file, text.as_bytes())?;
                reload(cx);
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("some number is free")
}

/// `name` as a file name: lowercase letters and digits, words joined by
/// `-`; `theme` if nothing is left.
fn slug(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        "theme".to_owned()
    } else {
        words.join("-")
    }
}
