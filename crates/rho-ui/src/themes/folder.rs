//! The custom themes folder on this machine: `themes` beside the settings
//! file. rho-ui reads it at start and watches it, so a file saved there
//! shows at once; adding a theme writes a new file into it.

#[cfg(unix)]
pub(crate) mod served;

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use futures::{channel::mpsc, StreamExt as _};
use gpui_kit::{App, AsyncApp, BorrowAppContext as _, Global, Task};
use notify::{event::ModifyKind, EventKind, RecursiveMode, Watcher as _};
use rho_ui_core::platform::{self, AppDir};

use super::{CustomText, Themes};
use crate::settings::Settings;

/// How long a change waits for the rest of its burst before the folder is
/// read again. A save is a burst: measured with inotify, Vim's (write a
/// backup, rename, write, set the mode) spans 1.9 ms and Neovim's 4.4 ms,
/// so this leaves 20 times that, and is still too short for a person to
/// see.
pub(crate) const SETTLE: Duration = Duration::from_millis(100);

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
/// and adds themes to. The browser has a [`super::ServerThemes`].
pub(crate) struct Folder {
    pub(crate) path: PathBuf,
    /// Watches the folder until dropped; `None` where its parent can't be
    /// watched. [`Watch::rearm`] remakes the folder's own watch.
    _watching: Option<Task<()>>,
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
    let watching = Watch::start(&folder, RecursiveMode::NonRecursive, reload, cx);
    cx.set_global(Folder {
        path: folder,
        _watching: watching,
    });
    load(cx);
}

/// What a burst of events changed, the folder itself outranking its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Change {
    /// Files in the folder.
    Files,
    /// The folder itself: made, removed or moved, or events were lost.
    Folder,
}

/// A watch on the folder's files, and on its parent for the folder itself.
/// A watch ends with the folder it's on (inotify, `ReadDirectoryChangesW`),
/// or follows it when it's moved away, so when the parent says the folder
/// itself changed, [`Watch::rearm`] watches whatever folder is there now.
/// Where the folder is a symlink, its target removed and made again is
/// watched again only on macOS: elsewhere that happens outside the parent.
pub(crate) struct Watch {
    watcher: notify::RecommendedWatcher,
    /// Whether the folders in the folder are watched too.
    mode: RecursiveMode,
    /// Reads the folder again.
    reload: fn(&mut App),
    /// The folder, under its parent's canonical path: the path `FSEvents`
    /// names the parent's entries by.
    dir: PathBuf,
}

impl Watch {
    /// Watches `folder` and its parent, and reads the folder again once
    /// each burst of changes settles ([`SETTLE`]), until the task it
    /// returns is dropped. `None`, and stderr says why, where the parent
    /// can't be watched.
    #[expect(
        clippy::print_stderr,
        reason = "rho-ui has no log; stderr reaches the terminal or the journal"
    )]
    pub(crate) fn start(
        folder: &Path,
        mode: RecursiveMode,
        reload: fn(&mut App),
        cx: &mut App,
    ) -> Option<Task<()>> {
        let (sender, events) = mpsc::unbounded::<Change>();
        let (Some(parent), Some(name)) = (folder.parent(), folder.file_name()) else {
            eprintln!("rho-ui: {} has no parent to watch", folder.display());
            return None;
        };
        let parent = platform::canonicalize(parent).unwrap_or_else(|_| parent.to_owned());
        let dir = parent.join(name);
        let ours = dir.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Some(change) = event.ok().and_then(|event| change(&event, &ours)) {
                let _ = sender.unbounded_send(change);
            }
        })
        .and_then(|mut watcher| {
            watcher.watch(&parent, RecursiveMode::NonRecursive)?;
            Ok(watcher)
        });
        let watcher = watcher
            .inspect_err(|error| eprintln!("rho-ui: couldn't watch {}: {error}", parent.display()))
            .ok()?;
        let mut watch = Self {
            watcher,
            mode,
            reload,
            dir,
        };
        watch.rearm();
        Some(cx.spawn(async move |cx: &mut AsyncApp| watch.follow(events, cx).await))
    }

    async fn follow(mut self, mut events: mpsc::UnboundedReceiver<Change>, cx: &mut AsyncApp) {
        while let Some(mut change) = events.next().await {
            cx.background_executor().timer(SETTLE).await;
            while let Ok(more) = events.try_recv() {
                change = change.max(more);
            }
            // Watch the new folder before reading it, so a file put in it
            // between the two is read, or seen.
            if change == Change::Folder {
                self.rearm();
            }
            cx.update(self.reload);
        }
    }

    /// Drops the watch on the folder, gone or moved away, and watches the
    /// one there now, if there is one. The first watch, too: nothing to
    /// drop then.
    #[expect(
        clippy::print_stderr,
        reason = "rho-ui has no log; stderr reaches the terminal or the journal"
    )]
    fn rearm(&mut self) {
        // Mostly not watched any more: the watch went with the folder. Where
        // it's still there, watching again would add a second watch
        // (`FSEvents`, `ReadDirectoryChangesW`), or keep one on the folder
        // moved away (inotify).
        let _ = self.watcher.unwatch(&self.dir);
        if !self.dir.is_dir() {
            return;
        }
        if let Err(error) = self.watcher.watch(&self.dir, self.mode) {
            eprintln!("rho-ui: couldn't watch {}: {error}", self.dir.display());
        }
    }
}

/// What `event` changed for the folder `dir`, if anything: not reads, the
/// folder's own reads among them, which would read it again without end,
/// nor its parent's other entries, such as the settings.
///
/// Each watch reports one folder's entries only, so a path that is neither
/// the parent nor an entry of it is in the folder: under `dir`, or under
/// where it leads when it's a symlink, as `FSEvents` names it. The folder's
/// own name matches in any case, as the file system does on macOS and
/// Windows; on Linux, a `Themes` beside it costs only a rearm and a reread. Windows
/// says the folder itself is modified when a file in it is: that counts as
/// its files.
fn change(event: &notify::Event, dir: &Path) -> Option<Change> {
    if event.need_rescan() {
        return Some(Change::Folder);
    }
    let itself = match event.kind {
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)) => {
            Change::Folder
        }
        EventKind::Modify(_) => Change::Files,
        _ => return None,
    };
    let (parent, name) = (dir.parent()?, dir.file_name()?);
    let of = |path: &PathBuf| {
        if path == parent {
            None
        } else if path.parent() != Some(parent) {
            Some(Change::Files)
        } else {
            let named = path
                .file_name()
                .is_some_and(|it| it.eq_ignore_ascii_case(name));
            named.then_some(itself)
        }
    };
    event.paths.iter().filter_map(of).max()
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
    let path = write_new(&folder, name, text)?;
    reload(cx);
    Ok(path)
}

/// Writes `text` to a new file in `folder` named after `name`, never over
/// another or through a link by that name, and leaves none if it can't write
/// it all. Returns its path.
fn write_new(folder: &Path, name: &str, text: &str) -> io::Result<PathBuf> {
    let stem = slug(name);
    for n in 1.. {
        let path = match n {
            1 => folder.join(format!("{stem}.json")),
            n => folder.join(format!("{stem}-{n}.json")),
        };
        let mut file = match std::fs::File::create_new(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        let written = io::Write::write_all(&mut file, text.as_bytes());
        drop(file);
        if let Err(error) = written {
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        return Ok(path);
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

#[cfg(test)]
mod tests {
    use notify::event::{
        AccessKind, CreateKind, DataChange, Flag, ModifyKind, RemoveKind, RenameMode,
    };
    use notify::{Event, EventKind};

    use super::{change, Change, Path};

    /// Each backend's events, as they reach the watch on `/config/themes`.
    #[test]
    fn events_are_sorted_into_the_folder_its_files_or_neither() {
        let event = |kind, paths: &[&str]| {
            paths
                .iter()
                .fold(Event::new(kind), |event, path| event.add_path(path.into()))
        };
        let data = EventKind::Modify(ModifyKind::Data(DataChange::Any));
        let rename = EventKind::Modify(ModifyKind::Name(RenameMode::Both));
        let cases = [
            (
                "the settings saved",
                event(data, &["/config/settings"]),
                None,
            ),
            ("the parent itself", event(data, &["/config"]), None),
            (
                "a theme read",
                event(
                    EventKind::Access(AccessKind::Read),
                    &["/config/themes/a.json"],
                ),
                None,
            ),
            (
                "a theme saved",
                event(
                    EventKind::Create(CreateKind::File),
                    &["/config/themes/a.json"],
                ),
                Some(Change::Files),
            ),
            (
                "a theme saved in a symlinked folder, by FSEvents",
                event(data, &["/dotfiles/themes/a.json"]),
                Some(Change::Files),
            ),
            (
                "the folder's time, by Windows",
                event(data, &["/config/themes"]),
                Some(Change::Files),
            ),
            (
                "the folder made",
                event(EventKind::Create(CreateKind::Folder), &["/config/themes"]),
                Some(Change::Folder),
            ),
            (
                "the folder made in other case",
                event(EventKind::Create(CreateKind::Folder), &["/config/Themes"]),
                Some(Change::Folder),
            ),
            (
                "the folder removed",
                event(EventKind::Remove(RemoveKind::Folder), &["/config/themes"]),
                Some(Change::Folder),
            ),
            (
                "another folder renamed over it",
                event(rename, &["/config/new", "/config/themes"]),
                Some(Change::Folder),
            ),
            (
                "events lost",
                Event::new(EventKind::Other).set_flag(Flag::Rescan),
                Some(Change::Folder),
            ),
        ];
        for (what, event, expected) in cases {
            assert_eq!(
                change(&event, Path::new("/config/themes")),
                expected,
                "{what}"
            );
        }
    }
}
