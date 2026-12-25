//! The desktop app follows the linked machines in its settings file, which
//! another app of the same user may change: it may have ended the key this
//! one uses, or have it now reach the machine elsewhere. A page's server
//! tells it the same.

use std::{path::Path, time::Duration};

use futures::{channel::mpsc, StreamExt as _};
use gpui_kit::{App, AsyncApp};
use notify::{RecursiveMode, Watcher as _};
use rho_ui_core::server::wire::SettingsFile;

use super::{read, Saved, Settings};
use crate::themes::folder::SETTLE;

/// How long a blank file is let be before it counts: an editor may empty it
/// just before it writes it.
const BLANK: Duration = Duration::from_secs(1);

/// Shows the linked machines as other apps change them in the settings file,
/// for as long as the app runs. The other settings wait for its next start.
#[expect(
    clippy::print_stderr,
    reason = "rho-ui has no log; stderr reaches the terminal or the journal"
)]
pub(crate) fn follow(cx: &mut App) {
    let Saved::File(path) = &cx.global::<Settings>().saved else {
        return;
    };
    let path = path.clone();
    let (sender, mut changes) = mpsc::unbounded();
    let watcher = match watch(&path, sender.clone()) {
        Ok(watcher) => watcher,
        Err(error) => return eprintln!("rho-ui: couldn't watch {}: {error}", path.display()),
    };
    // It may have changed between the start's read and the watch.
    let _ = sender.unbounded_send(());
    cx.spawn(async move |cx| {
        let _watcher = watcher;
        take(&path, &mut changes, cx).await;
    })
    .detach();
}

/// Shows the linked machines that the file at `path` lists after each burst
/// of `changes`, until those end.
pub(crate) async fn take(
    path: &Path,
    changes: &mut mpsc::UnboundedReceiver<()>,
    cx: &mut AsyncApp,
) {
    while changes.next().await.is_some() {
        cx.background_executor().timer(SETTLE).await;
        while changes.try_recv().is_ok() {}
        if text(path).is_some_and(|text| text.trim().is_empty()) {
            cx.background_executor().timer(BLANK).await;
        }
        cx.update(|cx| {
            // What this app couldn't save, the file doesn't say.
            if cx.global::<Settings>().unsaved.is_none() {
                if let Some(text) = text(path) {
                    Settings::take_linked(&text, cx);
                }
            }
        });
    }
}

/// Tells `changes` of each change to the file at `path`, until dropped. It
/// watches the folder, as each write puts another file in its place.
fn watch(
    path: &Path,
    changes: mpsc::UnboundedSender<()>,
) -> notify::Result<notify::RecommendedWatcher> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(notify::Error::path_not_found());
    };
    std::fs::create_dir_all(folder).map_err(notify::Error::io)?;
    let name = name.to_owned();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let is_news = event.is_ok_and(|event| {
            let named = |path: &std::path::PathBuf| path.file_name() == Some(&name);
            // Not a read, which is what this does itself.
            event.need_rescan() || (!event.kind.is_access() && event.paths.iter().any(named))
        });
        if is_news {
            let _ = changes.unbounded_send(());
        }
    })?;
    watcher.watch(folder, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

/// What the file at `path` says, if there is one that can be read. An app
/// that removes the last machine leaves a blank one.
fn text(path: &Path) -> Option<String> {
    match read(path) {
        SettingsFile::Text { text } => Some(text),
        SettingsFile::Missing | SettingsFile::Unreadable { .. } => None,
    }
}
