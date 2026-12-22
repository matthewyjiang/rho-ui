//! The custom themes folder on this machine: `themes` beside the settings
//! file. rho-ui reads it at start and watches it, so a file saved there
//! shows at once; adding a theme writes a new file into it.

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use futures::{channel::mpsc, StreamExt as _};
use gpui_kit::{App, AsyncApp, BorrowAppContext as _, Global, Task};
use notify::{event::ModifyKind, EventKind, RecursiveMode, Watcher as _};
use rho_ui_core::platform::{self, AppDir};

#[cfg(unix)]
use super::{custom::Problem, too_long};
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

/// A theme file as a look at the folder finds it: its name, length and when
/// it changed.
#[cfg(unix)]
pub(crate) type Stamp = (std::ffi::OsString, u64, Option<std::time::SystemTime>);

/// The `.json` files in `folder` as they are now, in order: they differ once
/// one is added, saved or removed.
#[cfg(unix)]
pub(crate) fn stamps(folder: &Path) -> Vec<Stamp> {
    let mut stamps: Vec<Stamp> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| {
            let file = std::fs::metadata(&path).ok();
            Some((
                path.file_name()?.to_owned(),
                file.as_ref().map_or(0, std::fs::Metadata::len),
                file.and_then(|file| file.modified().ok()),
            ))
        })
        .collect();
    stamps.sort();
    stamps
}

/// The folder being watched, while it is: what the Appearance page opens
/// and adds themes to. The browser has a [`super::ServerFolder`].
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
    let watching = Watch::start(&folder, cx);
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
struct Watch {
    watcher: notify::RecommendedWatcher,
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
    fn start(folder: &Path, cx: &mut App) -> Option<Task<()>> {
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
        let mut watch = Self { watcher, dir };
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
            cx.update(reload);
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
        if let Err(error) = self.watcher.watch(&self.dir, RecursiveMode::NonRecursive) {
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

/// Adds a page's theme file, `text`, to `folder`, unless a file there has
/// that text: the page may not have heard that it was added.
///
/// # Errors
///
/// Says why, in words for people, if `text` is too long, doesn't read beside
/// the themes there, or can't be written.
#[cfg(unix)]
pub(crate) fn add_checked(folder: &Path, text: &str) -> Result<(), String> {
    // As the end of the page's sentence.
    let said = |problem: Problem| problem.to_string().trim_end_matches('.').to_owned();
    if let Some(problem) = too_long(text) {
        return Err(said(problem));
    }
    let files = read(folder);
    let bare = text.strip_prefix('\u{feff}').unwrap_or(text);
    if files.iter().any(|file| file.text.as_deref() == Ok(bare)) {
        return Ok(());
    }
    let mut themes = Themes::bundled();
    themes.load_custom(files);
    let parsed = themes.check(Ok(text)).map_err(said)?;
    let first = parsed.themes.first().ok_or_else(|| said(Problem::Empty))?;
    std::fs::create_dir_all(folder)
        .and_then(|()| write_new(folder, &first.name, text))
        .map(drop)
        .map_err(|error| error.to_string())
}

/// Writes `text` to a new file in `folder` named after `name`, whole or not
/// at all, and never over another or through a link by that name. Returns
/// its path.
fn write_new(folder: &Path, name: &str, text: &str) -> io::Result<PathBuf> {
    // Not a `.json` file until it is whole, so nothing reads it.
    let mut builder = tempfile::Builder::new();
    builder.prefix(".theme-").suffix(".tmp");
    // What any new file gets, less the umask: a temporary one is private.
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    let mut file = builder.tempfile_in(folder)?;
    io::Write::write_all(&mut file, text.as_bytes())?;
    file.as_file().sync_all()?;
    let stem = slug(name);
    for n in 1.. {
        let path = match n {
            1 => folder.join(format!("{stem}.json")),
            n => folder.join(format!("{stem}-{n}.json")),
        };
        match file.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(taken) if taken.error.kind() == io::ErrorKind::AlreadyExists => file = taken.file,
            Err(failed) => return Err(failed.error),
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

    /// The server alone decides where a page's theme goes: a file of its own
    /// in the folder, whatever its name says, never over or through what is
    /// there. One that doesn't read, or is too long, leaves nothing.
    #[cfg(unix)]
    #[test]
    fn a_page_s_theme_becomes_a_new_file_or_nothing() {
        use super::add_checked;
        use rho_ui_core::server::wire::MAX_THEME_BYTES;

        let dir = tempfile::tempdir().expect("a config folder");
        // Made by the first theme.
        let folder = dir.path().join("themes");
        let theme = |name: &str| format!(r#"{{"themes": [{{"name": "{name}"}}]}}"#);
        let names = || {
            let entries = std::fs::read_dir(&folder).expect("the folder");
            let name = |entry: std::io::Result<std::fs::DirEntry>| {
                entry.expect("an entry").file_name().into_string()
            };
            let mut names: Vec<String> =
                entries.map(name).map(|name| name.expect("UTF-8")).collect();
            names.sort();
            names
        };

        assert_eq!(add_checked(&folder, &theme("../../Up/x.json")), Ok(()));
        assert_eq!(
            add_checked(&folder, &theme("../../Up/x.json")),
            Ok(()),
            "again"
        );
        assert_eq!(names(), ["up-x-json.json"]);

        // One's file name is taken, the next one's by a link out of there.
        let outside = dir.path().join("settings");
        std::os::unix::fs::symlink(&outside, folder.join("ink.json")).expect("a link");
        assert_eq!(add_checked(&folder, &theme("Up x JSON")), Ok(()));
        assert_eq!(add_checked(&folder, &theme("Ink")), Ok(()));
        assert!(!outside.exists(), "nothing is written through the link");
        let all = [
            "ink-2.json",
            "ink.json",
            "up-x-json-2.json",
            "up-x-json.json",
        ];
        assert_eq!(names(), all);

        let long = format!("{}{}", theme("Long"), " ".repeat(MAX_THEME_BYTES));
        let chain: Vec<String> = (0..2000)
            .map(|n| format!(r#"{{"name": "{n}", "extends": "{}"}}"#, n + 1))
            .chain([r#"{"name": "2000"}"#.to_owned()])
            .collect();
        let chain = format!(r#"{{"themes": [{}]}}"#, chain.join(","));
        assert!(chain.len() < MAX_THEME_BYTES, "{} bytes", chain.len());
        let taken = format!("{} ", theme("Ink"));
        for refused in ["{", &taken, &theme("rho Dark"), &long, &chain] {
            let added = add_checked(&folder, refused);
            assert!(added.is_err(), "{refused:.60}");
        }
        assert_eq!(names(), all, "and no part of a file is left");
    }
}
