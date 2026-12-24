//! A machine's folders, as the project search and the folder chooser read
//! them: what a path typed in the search names ([`look`]: the project of
//! the folder typed, if it is there, and the folders the path can go on
//! to), a folder's subfolders with their git checkouts ([`list`]), and the
//! project a chosen folder belongs to ([`resolve`]). A path follows its
//! machine's rules ([`PathStyle`]): native here, as reported by the daemon
//! across a link. Every
//! machine's folders are read through its daemon's host calls, one call
//! per lookup; a machine whose rho is from before them (3.11) can't be
//! read ([`NoHost`]), and [`ReadError`] says why a read failed. Also the
//! file read that the Files surface, the Brief and pictures share
//! ([`read_file`]).

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::{BackgroundExecutor, SharedString};
use rho_ui_core::{platform, FsListing, FsResolved, Host, HostError, HostFile};

use typed_path::{TypedComponent, TypedPath, UnixComponent, WindowsComponent, WindowsPath};

use crate::repo;

/// How long a remote lookup waits for the next key before it runs. Kit
/// drops a search's task when the next one starts, so a burst of keys asks
/// once, not once a key: each ask crosses the link and holds up what else
/// the connection carries for a round trip. 150 ms is longer than the gap between
/// keys at 80 words a minute (about 400 keys a minute, 150 ms apart) and
/// short enough to read as instant.
pub(crate) const REMOTE_PAUSE: Duration = Duration::from_millis(150);

/// The rules a machine's paths follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathStyle {
    /// This machine's, as `std::path` has them: on Windows, `\` or `/`
    /// between names, and absolute from a drive's root.
    Native,
    Posix,
    Windows,
}

impl PathStyle {
    pub(crate) fn remote(paths: rho_ui_core::HostPathStyle) -> Self {
        match paths {
            rho_ui_core::HostPathStyle::Windows => Self::Windows,
            _ => Self::Posix,
        }
    }

    fn is_separator(self, c: char) -> bool {
        match self {
            Self::Native => std::path::is_separator(c),
            Self::Posix => c == '/',
            Self::Windows => matches!(c, '/' | '\\'),
        }
    }

    fn is_absolute(self, text: &str) -> bool {
        match self {
            Self::Native => Path::new(text).is_absolute(),
            Self::Posix => text.starts_with('/'),
            Self::Windows => WindowsPath::new(text).is_absolute(),
        }
    }

    /// `name`, which may hold separators, in `folder`.
    pub(crate) fn join(self, folder: &Path, name: &OsStr) -> PathBuf {
        match self {
            Self::Native => folder.join(name),
            Self::Windows | Self::Posix => {
                let mut path = folder.as_os_str().to_owned();
                let sep = if self == Self::Windows { "\\" } else { "/" };
                if !path.as_encoded_bytes().ends_with(sep.as_bytes()) {
                    path.push(sep);
                }
                path.push(name);
                path.into()
            }
        }
    }

    /// Remove redundant separators and dots, preserving `..` for the daemon
    /// to resolve through symlinks.
    fn tidy(self, path: &Path) -> PathBuf {
        let bytes = path.as_os_str().as_encoded_bytes();
        let (path, sep) = match self {
            Self::Native => return path.components().collect(),
            Self::Windows => (TypedPath::windows(bytes), b'\\'),
            Self::Posix => (TypedPath::unix(bytes), b'/'),
        };
        let mut tidy = Vec::with_capacity(bytes.len());
        for part in path.components() {
            if matches!(
                part,
                TypedComponent::Windows(WindowsComponent::RootDir)
                    | TypedComponent::Unix(UnixComponent::RootDir)
            ) {
                tidy.push(sep);
            } else {
                if !tidy.is_empty() && tidy.last() != Some(&sep) {
                    tidy.push(sep);
                }
                tidy.extend(part.as_bytes());
            }
        }
        platform::path_from_bytes(&tidy)
    }

    /// The folder `path` is in, and its last name; `None` at a root, or
    /// after a last `..`, which names a folder but not by its name (as
    /// `std::path`'s `file_name` has it), so the path is browsed itself.
    fn split(self, path: &Path) -> Option<(PathBuf, OsString)> {
        let bytes = path.as_os_str().as_encoded_bytes();
        let path = match self {
            Self::Native => {
                return Some((path.parent()?.to_path_buf(), path.file_name()?.to_owned()))
            }
            Self::Windows => TypedPath::windows(bytes),
            Self::Posix => TypedPath::unix(bytes),
        };
        Some((
            platform::path_from_bytes(path.parent()?.as_bytes()),
            platform::path_from_bytes(path.file_name()?).into_os_string(),
        ))
    }

    /// Whether `path` is `root` or one of its descendants.
    pub(crate) fn under(self, path: &Path, root: &Path) -> bool {
        let bytes = path.as_os_str().as_encoded_bytes();
        let prefix = root.as_os_str().as_encoded_bytes();
        match self {
            Self::Native => path.starts_with(root),
            Self::Posix => TypedPath::unix(bytes).starts_with(prefix),
            Self::Windows => TypedPath::windows(bytes).starts_with(prefix),
        }
    }

    /// The folder `path` is in; `None` at a root.
    pub(crate) fn parent(self, path: &Path) -> Option<PathBuf> {
        self.split(path).map(|(parent, _)| parent)
    }

    /// `text` split after its last separator, where a path bar takes what
    /// comes before as folders to go to and what follows as a name still
    /// being typed; `None` without a separator.
    pub(crate) fn split_typed(self, text: &str) -> Option<(&str, &str)> {
        let at = text.rfind(|c: char| self.is_separator(c))?;
        // A separator is one byte in either style.
        Some(text.split_at(at + 1))
    }

    /// The folder `text` names from `from`: itself when absolute, under
    /// `home` after `~` and a separator, else under `from`. `.` and `..`
    /// go by name, not through symlinks, as a file chooser's path bar takes
    /// them, and `..` stops at the root. `None` for `~` with no home.
    pub(crate) fn resolve(self, from: &Path, home: Option<&Path>, text: &str) -> Option<PathBuf> {
        let under_home = text
            .strip_prefix('~')
            .filter(|rest| rest.is_empty() || rest.starts_with(|c: char| self.is_separator(c)));
        let (base, tail) = match under_home {
            Some(rest) => (home?, rest.trim_start_matches(|c| self.is_separator(c))),
            None => (from, text),
        };
        let bytes = base.as_os_str().as_encoded_bytes();
        let base = match self {
            Self::Native => return Some(platform::lexical_path(&base.join(tail))),
            Self::Windows => TypedPath::windows(bytes),
            Self::Posix => TypedPath::unix(bytes),
        };
        Some(platform::path_from_bytes(
            base.join(tail).normalize().as_bytes(),
        ))
    }

    /// The folders from the top of `path` down to it, each with the name a
    /// path bar shows: `home` as `~`, with nothing above it, and a root as
    /// itself.
    pub(crate) fn crumbs(self, path: &Path, home: Option<&Path>) -> Vec<(String, PathBuf)> {
        let mut crumbs = Vec::new();
        let mut at = path.to_path_buf();
        loop {
            if home == Some(at.as_path()) {
                crumbs.push(("~".to_owned(), at));
                break;
            }
            let Some((parent, name)) = self.split(&at) else {
                crumbs.push((at.display().to_string(), at));
                break;
            };
            crumbs.push((name.to_string_lossy().into_owned(), at));
            at = parent;
        }
        crumbs.reverse();
        crumbs
    }
}

/// Whether a folder named `name` matches `prefix` as a path being typed
/// does: its name starts with it, ignoring case. A hidden folder only when
/// the prefix starts with `.`.
pub(crate) fn matches_prefix(name: &OsStr, prefix: &str) -> bool {
    (!is_hidden(name) || prefix.starts_with('.'))
        && name
            .to_string_lossy()
            .to_lowercase()
            .starts_with(&prefix.to_lowercase())
}

/// Whether a folder named `name` is the one a path typed as `typed` names,
/// ignoring case as [`matches_prefix`] does.
pub(crate) fn matches_name(name: &OsStr, typed: &str) -> bool {
    name.to_string_lossy().to_lowercase() == typed.to_lowercase()
}

/// Whether a folder named `name` is hidden: its name starts with a dot.
pub(crate) fn is_hidden(name: &OsStr) -> bool {
    name.as_encoded_bytes().starts_with(b".")
}

/// A typed path, split where the user is typing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Typed {
    /// The folder the path names.
    pub(crate) path: PathBuf,
    /// The folder whose subfolders it can go on to: the path itself after
    /// a trailing separator, else its parent.
    pub(crate) browse: PathBuf,
    /// What follows the last separator, which those subfolders' names
    /// start with.
    pub(crate) prefix: String,
    /// The rules of the machine it is on.
    style: PathStyle,
}

impl Typed {
    /// The path `text` names on a machine whose paths follow `style`, if
    /// it is one: absolute, `~`, or under `~` and a separator (`~/`, and
    /// on Windows `~\` too), with `home` as the machine's home
    /// directory. Whether it exists is for [`look`] to find out.
    pub(crate) fn parse(text: &str, home: Option<&Path>, style: PathStyle) -> Option<Self> {
        let under_home = text
            .strip_prefix('~')
            .and_then(|rest| rest.strip_prefix(|c: char| style.is_separator(c)));
        let path = if text == "~" {
            home?.to_path_buf()
        } else if let Some(rest) = under_home {
            style.join(home?, OsStr::new(rest))
        } else if style.is_absolute(text) {
            PathBuf::from(text)
        } else {
            return None;
        };
        let path = style.tidy(&path);
        let at_folder = text == "~" || text.ends_with(|c: char| style.is_separator(c));
        let split = if at_folder { None } else { style.split(&path) };
        match split {
            Some((browse, name)) => Some(Self {
                path,
                browse,
                prefix: name.to_string_lossy().into_owned(),
                style,
            }),
            None => Some(Self {
                browse: path.clone(),
                path,
                prefix: String::new(),
                style,
            }),
        }
    }

    /// Whether the path can go on to `folder`: it is in the browse folder,
    /// and its name starts with the prefix, ignoring case. A hidden folder
    /// only when the prefix starts with `.`.
    pub(crate) fn leads_to(&self, folder: &Path) -> bool {
        self.style
            .split(folder)
            .is_some_and(|(parent, name)| parent == self.browse && self.matches(&name))
    }

    fn matches(&self, name: &OsStr) -> bool {
        matches_prefix(name, &self.prefix)
    }
}

/// The project of a typed folder that is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    /// Its folder (see [`repo::Repo::root`]), resolved.
    pub(crate) root: PathBuf,
    /// The folder as typed, when that spelling differs, as through a
    /// symlink: the project list may hold either.
    pub(crate) alias: Option<PathBuf>,
}

impl Found {
    /// The project at `root` of a folder typed as `typed`, which resolves
    /// to `real`. Typed at the project's own folder, the alias is its
    /// spelling as typed; typed below it, git gives no other.
    fn new(root: PathBuf, real: &Path, typed: &Path) -> Self {
        let alias =
            (real == root.as_path() && typed != root.as_path()).then(|| typed.to_path_buf());
        Self { root, alias }
    }

    /// Each spelling of its folder.
    pub(crate) fn spellings(&self) -> impl Iterator<Item = &Path> {
        std::iter::once(self.root.as_path()).chain(self.alias.as_deref())
    }
}

/// What a [`Typed`] path names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Lookup {
    /// The project of the folder typed, if it is there.
    pub(crate) found: Option<Found>,
    /// The subfolders the path can go on to (see [`Typed::leads_to`]),
    /// sorted by name.
    pub(crate) next: Vec<PathBuf>,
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

/// What a folder holds, as [`list`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Listing {
    /// The folder with its symlinks resolved, if that could be read.
    /// Projects are kept resolved, so this tells a subfolder that is one
    /// already.
    pub(crate) real: Option<PathBuf>,
    /// Its subfolders, sorted by name ignoring case.
    pub(crate) subfolders: Vec<Subfolder>,
}

/// A subfolder in a [`Listing`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Subfolder {
    pub(crate) name: OsString,
    /// Whether it is a git checkout's root, and what it has checked out.
    pub(crate) git: Option<GitRoot>,
}

/// A git checkout's root: a folder with a `.git` folder, or a `.git` file
/// that points to one, as a linked worktree or a submodule has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GitRoot {
    /// What it has checked out, when its `HEAD` could be read.
    pub(crate) head: Option<repo::Head>,
}

/// Why a folder's subfolders couldn't be listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Unlisted {
    Gone,
    NotFolder,
    Denied,
    /// Another reason, in the daemon's words.
    Other(String),
}

impl std::fmt::Display for Unlisted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Gone => "it isn't there",
            Self::NotFolder => "it isn't a folder",
            Self::Denied => "permission denied",
            Self::Other(why) => why,
        })
    }
}

impl Listing {
    /// What the daemon listed of a folder, its subfolders sorted.
    fn new(listing: FsListing) -> Result<Self, Unlisted> {
        match listing {
            FsListing::Listed {
                real, subfolders, ..
            } => Ok(Self {
                real: real.map(|real| PathBuf::from(real.as_str())),
                subfolders: sorted(subfolders.into_iter().map(|subfolder| Subfolder {
                    name: subfolder.name.into(),
                    git: subfolder.git.map(|checkout| GitRoot {
                        head: checkout.head.as_ref().and_then(repo::Head::from_git),
                    }),
                })),
            }),
            FsListing::Gone => Err(Unlisted::Gone),
            FsListing::NotFolder => Err(Unlisted::NotFolder),
            FsListing::Denied => Err(Unlisted::Denied),
            FsListing::Failed { message, .. } => Err(Unlisted::Other(message)),
            _ => Err(Unlisted::Other(
                "Rho answered in a way Rho UI doesn't know".to_owned(),
            )),
        }
    }
}

/// A folder that is there, as the daemon resolved it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Resolved {
    /// Its path, with symlinks resolved.
    pub(crate) real: PathBuf,
    /// Its project's folder (see [`repo::Repo::root`]), resolved.
    pub(crate) root: PathBuf,
}

impl Resolved {
    /// The folder the daemon resolved, if it is one.
    fn new(resolved: Option<FsResolved>) -> Option<Self> {
        match resolved? {
            FsResolved::Folder { real, project, .. } => Some(Self {
                real: PathBuf::from(real.as_str()),
                root: PathBuf::from(project.as_str()),
            }),
            _ => None,
        }
    }
}

/// Looks `typed` up through `host`.
///
/// # Errors
///
/// Says why if the machine can't be read.
pub(crate) async fn look(
    host: Result<Host, NoHost>,
    typed: Typed,
    executor: BackgroundExecutor,
) -> Result<Lookup, ReadError> {
    let host = host?;
    pause(typed.style, &executor).await;
    let looked = host.look(Some(&typed.path), Some(&typed.browse)).await?;
    Ok(Lookup::new(
        &typed,
        Resolved::new(looked.resolved),
        looked.listing.map(Listing::new),
    ))
}

impl Lookup {
    /// What `typed` names, from what was read of its path and browse
    /// folder. The search lists no subfolders it can't read.
    fn new(
        typed: &Typed,
        folder: Option<Resolved>,
        listed: Option<Result<Listing, Unlisted>>,
    ) -> Self {
        let subfolders = match listed {
            Some(Ok(listing)) => listing.subfolders,
            Some(Err(_)) | None => Vec::new(),
        };
        Self {
            found: folder.map(|folder| Found::new(folder.root, &folder.real, &typed.path)),
            next: subfolders
                .into_iter()
                .filter(|subfolder| typed.matches(&subfolder.name))
                .map(|subfolder| typed.style.join(&typed.browse, &subfolder.name))
                .collect(),
        }
    }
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
    listing(&host, &folder).await
}

/// Lists `folder`'s subfolders through `host` at once, or says why they
/// can't be.
///
/// # Errors
///
/// Says why if the machine can't be read.
pub(crate) async fn listing(
    host: &Host,
    folder: &Path,
) -> Result<Result<Listing, Unlisted>, ReadError> {
    let looked = host.look(None, Some(folder)).await?;
    let listing = looked.listing.ok_or(HostError::Unknown)?;
    Ok(Listing::new(listing))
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
) -> Result<Option<Found>, ReadError> {
    let found = real(&host?, &folder).await?;
    Ok(found.map(|found| Found::new(found.root, &found.real, &folder)))
}

/// `folder` through `host`, resolved, with its project; `None` if it isn't
/// a folder.
///
/// # Errors
///
/// Says why if the machine can't be read.
pub(crate) async fn real(host: &Host, folder: &Path) -> Result<Option<Resolved>, ReadError> {
    let looked = host.look(Some(folder), None).await?;
    Ok(Resolved::new(looked.resolved))
}

/// Waits for another key or move before a remote lookup.
async fn pause(style: PathStyle, executor: &BackgroundExecutor) {
    if style != PathStyle::Native {
        executor.timer(REMOTE_PAUSE).await;
    }
}

/// `subfolders`, sorted by name, ignoring case.
fn sorted(subfolders: impl Iterator<Item = Subfolder>) -> Vec<Subfolder> {
    let mut subfolders: Vec<(String, Subfolder)> = subfolders
        .map(|subfolder| (subfolder.name.to_string_lossy().to_lowercase(), subfolder))
        .collect();
    subfolders.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.name.cmp(&y.name)));
    subfolders
        .into_iter()
        .map(|(_, subfolder)| subfolder)
        .collect()
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{FsGitCheckout, FsSubfolder, GitHead, HostPath};

    use super::*;

    /// A typed path follows its machine's rules and browses its folder
    /// after a separator, else its parent.
    #[test]
    fn a_typed_path_browses_its_folder_after_a_slash_else_its_parent() {
        type Case = (
            &'static str,
            Option<(&'static str, &'static str, &'static str)>,
        );
        let check = |cases: &[Case], home: &str, style| {
            for &(text, want) in cases {
                let got = Typed::parse(text, Some(Path::new(home)), style).map(|typed| {
                    let shown = |path: &Path| path.display().to_string();
                    (shown(&typed.path), shown(&typed.browse), typed.prefix)
                });
                let want = want.map(|(path, browse, prefix)| {
                    (path.to_owned(), browse.to_owned(), prefix.to_owned())
                });
                assert_eq!(got, want, "{text:?} as {style:?}");
            }
        };
        let remote: &[Case] = &[
            ("~/co", Some(("/home/me/co", "/home/me", "co"))),
            ("~/code/", Some(("/home/me/code", "/home/me/code", ""))),
            ("~", Some(("/home/me", "/home/me", ""))),
            ("/srv/x", Some(("/srv/x", "/srv", "x"))),
            ("/srv//x/./", Some(("/srv/x", "/srv/x", ""))),
            // A last `..` browses the folder it names, as `std::path` has it.
            ("/srv/app/..", Some(("/srv/app/..", "/srv/app/..", ""))),
            ("/", Some(("/", "/", ""))),
            ("rho-ui", None),
            (r"C:\code", None),
            (r"~\x", None),
        ];
        check(remote, "/home/me", PathStyle::Posix);
        let (windows_home, windows): (&str, &[Case]) = (
            r"C:\Users\me",
            &[
                (r"C:\code\", Some((r"C:\code", r"C:\code", ""))),
                (
                    r"\\server\share\repo",
                    Some((r"\\server\share\repo", r"\\server\share\", "repo")),
                ),
                (r"\\?\C:\code", Some((r"\\?\C:\code", r"\\?\C:\", "code"))),
                ("C:/code", Some((r"C:\code", r"C:\", "code"))),
                (r"C:\code\..", Some((r"C:\code\..", r"C:\code\..", ""))),
                (r"~\x", Some((r"C:\Users\me\x", r"C:\Users\me", "x"))),
                ("~/x", Some((r"C:\Users\me\x", r"C:\Users\me", "x"))),
                ("/srv/x", None),
                ("rho-ui", None),
            ],
        );
        check(
            windows,
            windows_home,
            PathStyle::remote(rho_ui_core::HostPathStyle::Windows),
        );
        #[cfg(windows)]
        let (home, here) = (windows_home, windows);
        #[cfg(not(windows))]
        let (home, here): (&str, &[Case]) = (
            "/home/me",
            &[
                ("~/co", Some(("/home/me/co", "/home/me", "co"))),
                ("/srv/app/..", Some(("/srv/app/..", "/srv/app/..", ""))),
                ("/", Some(("/", "/", ""))),
                (r"C:\code", None),
                (r"~\x", None),
            ],
        );
        check(here, home, PathStyle::Native);
        assert_eq!(
            Typed::parse("~/code", None, PathStyle::Posix),
            None,
            "no home, no ~"
        );
    }

    /// A path bar takes typed folders from the folder shown, from `~` or
    /// from the root, by name, with `..` stopping at the root; and shows a
    /// folder's crumbs from `~` when under home, else from the root. A
    /// remote machine's POSIX rules hold on any host.
    #[test]
    fn a_path_bar_resolves_typed_folders_by_name() {
        type Case = (&'static str, Option<&'static str>);
        let check = |cases: &[Case], from: &str, home: &str, style: PathStyle| {
            for &(text, want) in cases {
                let got = style.resolve(Path::new(from), Some(Path::new(home)), text);
                assert_eq!(got, want.map(PathBuf::from), "{text:?} as {style:?}");
            }
        };
        let remote: &[Case] = &[
            ("src/", Some("/srv/app/src")),
            ("src//lib/./", Some("/srv/app/src/lib")),
            ("../", Some("/srv")),
            ("../../../../", Some("/")),
            ("/etc/", Some("/etc")),
            ("~/", Some("/home/me")),
            ("~/code/../x/", Some("/home/me/x")),
            (r"C:\x\", Some(r"/srv/app/C:\x\")),
        ];
        check(remote, "/srv/app", "/home/me", PathStyle::Posix);
        assert_eq!(
            PathStyle::Posix.resolve(Path::new("/"), None, "~/"),
            None,
            "no home, no ~"
        );
        #[cfg(not(windows))]
        check(
            &[("../b/", Some("/srv/b")), ("~/", Some("/home/me"))],
            "/srv/app",
            "/home/me",
            PathStyle::Native,
        );
        check(
            &[
                (r"..\b\", Some(r"C:\srv\b")),
                ("D:/x/", Some(r"D:\x")),
                (r"~\", Some(r"C:\Users\me")),
                (r"..\..\..\", Some(r"C:\")),
            ],
            r"C:\srv\app",
            r"C:\Users\me",
            PathStyle::Windows,
        );

        let crumbs = |path: &str, home: &str| -> Vec<String> {
            PathStyle::Posix
                .crumbs(Path::new(path), Some(Path::new(home)))
                .into_iter()
                .map(|(name, _)| name)
                .collect()
        };
        assert_eq!(
            crumbs("/home/me/code/app", "/home/me"),
            ["~", "code", "app"]
        );
        assert_eq!(crumbs("/srv/app", "/home/me"), ["/", "srv", "app"]);
        assert_eq!(crumbs("/", "/home/me"), ["/"]);
        assert_eq!(
            PathStyle::Posix.split_typed("~/code/ap"),
            Some(("~/code/", "ap")),
        );
    }

    /// A typed path finds its folder's project as the daemon resolved it,
    /// with the spelling typed when that differs, and goes on to the
    /// subfolders its prefix starts, sorted, hidden ones only after a dot.
    #[test]
    fn a_lookup_names_the_project_and_the_folders_to_go_on_to() {
        let typed = |text: &str| Typed::parse(text, None, PathStyle::Posix).unwrap();
        let folder = |real: &str, root: &str| {
            Some(Resolved {
                real: PathBuf::from(real),
                root: PathBuf::from(root),
            })
        };
        let listing = |names: &[&str]| {
            let subfolders = names.iter().map(|name| FsSubfolder::new(*name, None));
            Some(Listing::new(FsListing::Listed {
                real: None,
                subfolders: subfolders.collect(),
            }))
        };
        let found = |root: &str, alias: Option<&str>| {
            Some(Found {
                root: PathBuf::from(root),
                alias: alias.map(PathBuf::from),
            })
        };

        let below = Lookup::new(&typed("/w/app/docs"), folder("/w/app/docs", "/w/app"), None);
        assert_eq!(
            below.found,
            found("/w/app", None),
            "a folder below its project"
        );
        let link = Lookup::new(&typed("/w/link"), folder("/w/app", "/w/app"), None);
        assert_eq!(
            link.found,
            found("/w/app", Some("/w/link")),
            "a symlink to the project keeps its spelling"
        );

        let next = Lookup::new(
            &typed("/w/p"),
            None,
            listing(&["Plain", "zz", "plink", ".p", "app"]),
        );
        assert_eq!(next.found, None);
        assert_eq!(
            next.next,
            [PathBuf::from("/w/Plain"), PathBuf::from("/w/plink")],
            "matching names, ignoring case, sorted"
        );
        let hidden = Lookup::new(&typed("/w/.p"), None, listing(&["Plain", ".p", ".pq"]));
        assert_eq!(
            hidden.next,
            [PathBuf::from("/w/.p"), PathBuf::from("/w/.pq")]
        );
    }

    /// A listing keeps each subfolder's checkout, its branch by name and a
    /// detached commit short, and says why a folder can't be listed.
    #[test]
    fn a_listing_names_checkouts_by_branch() {
        let checkout = |head: GitHead| Some(FsGitCheckout::new(Some(head)));
        let listed = Listing::new(FsListing::Listed {
            real: Some(HostPath::new("/w")),
            subfolders: vec![
                FsSubfolder::new(
                    "web",
                    checkout(GitHead::Branch {
                        reference: "refs/heads/dev".to_owned(),
                    }),
                ),
                FsSubfolder::new(
                    "det",
                    checkout(GitHead::Detached {
                        commit: "ab12".repeat(10),
                    }),
                ),
                FsSubfolder::new("Api", Some(FsGitCheckout::new(None))),
            ],
        });
        let subfolder = |name: &str, head: Option<repo::Head>, git: bool| Subfolder {
            name: name.into(),
            git: git.then_some(GitRoot { head }),
        };
        assert_eq!(
            listed,
            Ok(Listing {
                real: Some(PathBuf::from("/w")),
                subfolders: vec![
                    subfolder("Api", None, true),
                    subfolder(
                        "det",
                        Some(repo::Head::Detached("ab12ab1".to_owned())),
                        true
                    ),
                    subfolder("web", Some(repo::Head::Branch("dev".to_owned())), true),
                ],
            })
        );
        assert_eq!(Listing::new(FsListing::Denied), Err(Unlisted::Denied));
    }
}
