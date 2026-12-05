//! Opening a remote machine's file in this machine's app: a copy, read
//! whole through that machine's daemon (`rho/fs/read`) into rho-ui's cache
//! ([`desktop::cache`]), with the file's own name so the system picks the
//! app it would for the file, and read-only, so the app says an edit can't
//! be saved rather than keeping it where it never reaches the machine. A
//! copy taking more than [`QUIET`] says how far along it is, with Cancel.
//!
//! The same file opened again replaces its copy, unless its copy is still
//! on its way; copies of other files stay in the cache. Only the user can
//! read them.

use std::{
    collections::HashSet,
    fmt,
    io::Write as _,
    path::{Path, PathBuf},
    time::Duration,
};

use futures::{channel::mpsc, StreamExt as _};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    notification::Notification,
    progress::Progress,
    v_flex, ActiveTheme as _, WindowExt as _,
};
use gpui_kit::{
    div, App, AppContext as _, Context, ElementId, Entity, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, WeakEntity, Window,
};
use rho_ui_core::{Host, HostError};

use crate::desktop::{self, Handed};
use crate::path_links::PathLinks;

/// How long a copy goes before it shows how far along it is: a shorter one
/// opens before the notice could be read. The user's call (2026-12-04).
const QUIET: Duration = Duration::from_secs(1);

/// The copies on their way, by [`Copying::key`].
#[derive(Default)]
struct Copies(HashSet<SharedString>);

impl Global for Copies {}

/// A copy on its way, as its notice shows it.
pub(crate) struct Copying {
    name: SharedString,
    /// The copy's own folder, which keys its notice and [`Copies`].
    key: SharedString,
    read: u64,
    size: u64,
    /// Shows the notice once the copy has taken [`QUIET`].
    notice: Option<Task<()>>,
    /// The copy itself; dropped, it stops, closing the read on the machine.
    task: Option<Task<()>>,
}

impl Render for Copying {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "a percentage needs no more than f32 holds"
        )]
        let percent = if self.size == 0 {
            0.
        } else {
            self.read as f32 * 100. / self.size as f32
        };
        v_flex()
            .id("copying")
            .test_support()
            .gap_2()
            .text_sm()
            .child(
                div()
                    .text_color(cx.theme().foreground)
                    .child(format!("Copying {}", self.name)),
            )
            .child(
                Progress::new(ElementId::from(self.key.clone()))
                    .value(percent)
                    .accessibility_label(format!("Copying {}", self.name)),
            )
    }
}

/// Copies the file at `path` on the machine of the session whose files
/// `links` finds, absolute as that machine spells it, and opens the copy;
/// a failure says why in a notice. A file whose copy is on its way already
/// waits for that one.
pub(crate) fn open_copy(
    links: &Entity<PathLinks>,
    path: String,
    window: &mut Window,
    cx: &mut App,
) {
    let (host, machine) = {
        let links = links.read(cx);
        (links.host(cx), links.machine().clone())
    };
    let name: SharedString = path
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("file")
        .to_owned()
        .into();
    let host = match host {
        Ok(host) => host,
        Err(why) => return fail(&name, why, window, cx),
    };
    let Some(cache) = desktop::cache(cx) else {
        return fail(&name, "rho-ui has no cache folder.", window, cx);
    };
    let folder = copy_folder(&cache, machine.as_str(), &path);
    let key: SharedString = folder.display().to_string().into();
    if !cx.default_global::<Copies>().0.insert(key.clone()) {
        return;
    }
    let target = folder.join(name.as_ref());
    let (progress, mut told) = mpsc::unbounded::<(u64, u64)>();
    let copy = cx.background_spawn({
        let target = target.clone();
        async move { copy_to(&host, &path, &target, progress).await }
    });
    let copying = cx.new(|_| Copying {
        name: name.clone(),
        key: key.clone(),
        read: 0,
        size: 0,
        notice: None,
        task: None,
    });
    let weak = copying.downgrade();
    let notice = window.spawn(cx, {
        let weak = weak.clone();
        async move |cx| {
            cx.background_executor().timer(QUIET).await;
            let _ = cx.update(|window, cx| show_notice(&weak, window, cx));
        }
    });
    // The copy keeps its own state until it ends, or Cancel drops it.
    let kept = copying.clone();
    let task = window.spawn(cx, async move |cx| {
        let _kept = kept;
        // The progress ends with the copy, which drops its sender.
        while let Some((read, size)) = told.next().await {
            let _ = weak.update(cx, |copying, cx| {
                copying.read = read;
                copying.size = size;
                cx.notify();
            });
        }
        let copied = copy.await;
        let _ = cx.update(|window, cx| {
            end_copy(&key, window, cx);
            match copied {
                Ok(Copied::File) => desktop::hand(Handed::File(target), cx),
                Ok(Copied::Gone) => window.push_notification(
                    Notification::error(format!("{name} no longer exists.")),
                    cx,
                ),
                Err(why) => fail(&name, why, window, cx),
            }
        });
    });
    copying.update(cx, |copying, _| {
        copying.notice = Some(notice);
        copying.task = Some(task);
    });
}

/// Says why `name` couldn't be copied.
fn fail(name: &str, why: impl fmt::Display, window: &mut Window, cx: &mut App) {
    let notice = Notification::error(why.to_string()).title(format!("Couldn't copy {name}"));
    window.push_notification(notice, cx);
}

/// Forgets the copy keyed `key`, and its notice.
fn end_copy(key: &SharedString, window: &mut Window, cx: &mut App) {
    cx.default_global::<Copies>().0.remove(key);
    window.remove_notification1::<Copying>(key.clone(), cx);
}

/// Shows `copying`'s notice, while it goes on.
fn show_notice(copying: &WeakEntity<Copying>, window: &mut Window, cx: &mut App) {
    let Some(copying) = copying.upgrade() else {
        return;
    };
    let key = copying.read(cx).key.clone();
    let view = copying.clone();
    let cancel = copying.downgrade();
    let notice = Notification::new()
        .id1::<Copying>(key)
        .autohide(false)
        .content(move |_, _, _| view.clone().into_any_element())
        .action(move |_, _, _| {
            let cancel = cancel.clone();
            Button::new("cancel-copy")
                .label("Cancel")
                .ghost()
                .on_click(move |_, window, cx| {
                    let Some(copying) = cancel.upgrade() else {
                        return;
                    };
                    let key = copying.update(cx, |copying, _| {
                        copying.notice = None;
                        copying.task = None;
                        copying.key.clone()
                    });
                    end_copy(&key, window, cx);
                })
        });
    window.push_notification(notice, cx);
}

/// What [`copy_to`] found.
enum Copied {
    File,
    Gone,
}

/// Why a copy failed.
#[derive(Debug)]
enum CopyError {
    /// Reading the file on its machine.
    Host(HostError),
    /// Writing the copy here.
    Io(std::io::Error),
}

impl fmt::Display for CopyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Host(why) => why.fmt(f),
            Self::Io(why) => why.fmt(f),
        }
    }
}

impl From<HostError> for CopyError {
    fn from(why: HostError) -> Self {
        Self::Host(why)
    }
}

impl From<std::io::Error> for CopyError {
    fn from(why: std::io::Error) -> Self {
        Self::Io(why)
    }
}

/// Reads `path` on `host`'s machine whole into `target`, read-only,
/// telling `progress` how much of how much it has; a copy cut short is
/// removed.
async fn copy_to(
    host: &Host,
    path: &str,
    target: &Path,
    progress: mpsc::UnboundedSender<(u64, u64)>,
) -> Result<Copied, CopyError> {
    let Some(mut file) = host.read_whole(path).await? else {
        return Ok(Copied::Gone);
    };
    let folder = target.parent().unwrap_or(target);
    private_folder(folder)?;
    let mut partial = Partial {
        path: folder.join(format!(
            "{}.part",
            target.file_name().unwrap_or_default().to_string_lossy()
        )),
        keep: false,
    };
    {
        let mut out = private_file(&partial.path)?;
        let size = file.size();
        let mut read = 0;
        while let Some(piece) = file.next().await? {
            out.write_all(&piece)?;
            read += u64::try_from(piece.len()).unwrap_or(u64::MAX);
            let _ = progress.unbounded_send((read, size.max(read)));
        }
        out.sync_all()?;
        let mut permissions = out.metadata()?.permissions();
        permissions.set_readonly(true);
        out.set_permissions(permissions)?;
    }
    replace(&partial.path, target)?;
    partial.keep = true;
    Ok(Copied::File)
}

/// A copy being written, removed unless it is kept.
struct Partial {
    path: PathBuf,
    keep: bool,
}

impl Drop for Partial {
    fn drop(&mut self) {
        if !self.keep {
            let _ = make_writable(&self.path);
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Makes `folder` and any folder above it missing, only the user's on Unix.
fn private_folder(folder: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

/// Creates the file at `path` to write, or empties it: only the user's on
/// Unix, as the file it copies may be on its machine.
fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Puts `from` where `to`, an earlier copy, may be.
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        make_writable(to)?;
        std::fs::remove_file(to)?;
    }
    std::fs::rename(from, to)
}

/// Lets a read-only copy go: Windows won't remove a read-only file; Unix
/// asks only its folder.
#[cfg(windows)]
#[expect(
    clippy::permissions_set_readonly_false,
    reason = "the file is removed next, so no one writes to it"
)]
fn make_writable(path: &Path) -> std::io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_readonly(false);
    std::fs::set_permissions(path, permissions)
}

#[cfg(not(windows))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "Windows' has something to say; this one does nothing"
)]
fn make_writable(_: &Path) -> std::io::Result<()> {
    Ok(())
}

/// The folder in `cache` that the copy of `path` on `machine` goes in:
/// one for each file, so files of one name don't meet, and the same each
/// run, so a file opened again replaces its copy. FNV-1a, which std's
/// hasher doesn't promise to stay.
fn copy_folder(cache: &Path, machine: &str, path: &str) -> PathBuf {
    let bytes = machine.bytes().chain([0]).chain(path.bytes());
    let hash = bytes.fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    cache.join("opened").join(format!("{hash:016x}"))
}
