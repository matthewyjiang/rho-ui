//! A machine's folders, as the folder chooser reads them: subfolders with
//! their git checkouts ([`list`]), and the project a chosen folder belongs
//! to ([`resolve`]), both read as [`rho_ui_core::folders`] does. Every
//! machine's folders are read through its daemon's host calls, one call
//! per lookup; a machine whose rho is from before them (3.11) can't be
//! read ([`NoHost`]), and [`ReadError`] says why a read failed. Also the
//! file read that the Files surface, the Brief and pictures share
//! ([`read_file`]).

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::{BackgroundExecutor, SharedString};
use rho_ui_core::{
    folders::{is_hidden, listing, real, Listing, PathStyle, Resolved, Unlisted},
    Host, HostError, HostFile,
};

/// How long a remote lookup waits for the next key before it runs. Kit
/// drops a search's task when the next one starts, so a burst of keys asks
/// once, not once a key: each ask crosses the link and holds up what else
/// the connection carries for a round trip. 150 ms is longer than the gap between
/// keys at 80 words a minute (about 400 keys a minute, 150 ms apart) and
/// short enough to read as instant.
pub(crate) const REMOTE_PAUSE: Duration = Duration::from_millis(150);

/// Whether a folder named `name` matches `prefix` as a path being typed
/// does: its name starts with it, ignoring case. A hidden folder only when
/// the prefix starts with `.`.
pub(crate) fn matches_prefix(name: &str, prefix: &str) -> bool {
    (!is_hidden(name) || prefix.starts_with('.'))
        && name.to_lowercase().starts_with(&prefix.to_lowercase())
}

/// Whether a folder named `name` is the one a path typed as `typed` names,
/// ignoring case as [`matches_prefix`] does.
pub(crate) fn matches_name(name: &str, typed: &str) -> bool {
    name.to_lowercase() == typed.to_lowercase()
}

/// Why a machine that isn't connected can't be read.
const UNREAD: &str = "The machine isn't connected.";

/// The rho that first reads files, runs `gh` and fetches pictures for
/// rho-ui through its daemon.
pub(crate) const HOST_RHO: &str = "3.11";

/// The rho that first runs a terminal's shell through its daemon.
pub(crate) const SHELL_RHO: &str = "3.12";

/// The rho that first chooses the forge a pull request is on by its host.
pub(crate) const FORGES_RHO: &str = "3.29";

/// The rho that first saves a text file for rho-ui.
pub(crate) const WRITE_RHO: &str = "3.32";

/// Why a machine's files and folders, or its terminals, can't be reached
/// through its daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoHost {
    /// Its daemon isn't connected.
    Unconnected,
    /// Its rho is from before the rho the feature `needs`, [`HOST_RHO`],
    /// [`SHELL_RHO`], [`FORGES_RHO`] or [`WRITE_RHO`]: the machine, by its label, and the version it runs.
    Older {
        machine: SharedString,
        version: SharedString,
        needs: &'static str,
    },
}

impl std::fmt::Display for NoHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unconnected => f.write_str(UNREAD),
            Self::Older {
                machine,
                version,
                needs,
            } => write!(f, "Needs Rho {needs} · {machine} runs {version}"),
        }
    }
}

/// Why a machine's files or folders couldn't be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReadError {
    /// Not through its daemon at all.
    NoHost(NoHost),
    /// Its daemon's host call failed.
    Host(HostError),
}

impl ReadError {
    /// Whether the connection is what failed, not the file.
    pub(crate) fn is_away(&self) -> bool {
        match self {
            Self::NoHost(why) => *why == NoHost::Unconnected,
            Self::Host(why) => why.loses_answer(),
        }
    }
}

impl From<NoHost> for ReadError {
    fn from(why: NoHost) -> Self {
        Self::NoHost(why)
    }
}

impl From<HostError> for ReadError {
    fn from(why: HostError) -> Self {
        Self::Host(why)
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoHost(why) => why.fmt(f),
            Self::Host(why) => why.fmt(f),
        }
    }
}

/// Reads the file at `path`, from `folder` when relative, if it holds at
/// most `limit` bytes, through `host`.
///
/// # Errors
///
/// Says why if the machine can't be read, `folder` isn't a folder, or the
/// file can't be read.
pub(crate) async fn read_file(
    host: Result<Host, NoHost>,
    folder: &Path,
    path: &str,
    limit: usize,
) -> Result<HostFile, ReadError> {
    let limit = u64::try_from(limit).unwrap_or(u64::MAX);
    Ok(host?.read(folder, path, limit).await?)
}

/// Lists `folder`'s subfolders, with git roots and branches, through
/// `host`, or says why they can't be, on a machine whose paths follow
/// `style`. On a remote machine, after [`REMOTE_PAUSE`]: a folder chooser
/// drops the listing it no longer shows, so a burst of moves asks once.
///
/// # Errors
///
/// Says why if the machine can't be read.
pub(crate) async fn list(
    host: Result<Host, NoHost>,
    folder: PathBuf,
    style: PathStyle,
    executor: BackgroundExecutor,
) -> Result<Result<Listing, Unlisted>, ReadError> {
    let host = host?;
    pause(style, &executor).await;
    Ok(listing(&host, &folder).await?)
}

/// The project of `folder` through `host`, as adding it finds it: its
/// repository's main checkout, or the folder, resolved. `None` if it isn't
/// a folder.
///
/// # Errors
///
/// Says why if the machine can't be read.
pub(crate) async fn resolve(
    host: Result<Host, NoHost>,
    folder: PathBuf,
) -> Result<Option<Resolved>, ReadError> {
    Ok(real(&host?, &folder).await?)
}

/// Waits for another key or move before a remote lookup.
async fn pause(style: PathStyle, executor: &BackgroundExecutor) {
    if style != PathStyle::Native {
        executor.timer(REMOTE_PAUSE).await;
    }
}
