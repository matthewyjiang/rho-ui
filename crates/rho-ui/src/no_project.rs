//! Sessions in no project, and the folders rho-ui makes for them. A lead
//! ([`Kind::Lead`]) works in a folder of its own in the rho home's
//! `leads`, and a session started in no project in one in its `scratch`
//! ([`Root`]); each is named from its first message ([`slug`]). A draft
//! works in the root itself until its first message goes. A session's
//! open makes no folder, so rho-ui makes them, through the machine's
//! daemon, in the rho home it names. A folder whose session didn't start
//! goes again while it is empty ([`FolderMaker::unmake`]). Folders stay
//! once used: nothing cleans them up.
//!
//! Neither a lead's folder nor a scratch folder is a project
//! ([`in_no_project`]): the sidebar, the title bar and Settings name none
//! for them, and a new session never starts in one.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use rho_ui_core::{Host, Kind};

use crate::{
    folders::{self, NoHost, PathStyle, ReadError},
    workspaces::Workspace,
};

/// Whether a session of `kind` whose own directory is `own` is in no
/// project: a lead, which works in the projects it was given, or a session
/// in its machine's scratch root ([`Workspace::is_scratch`]). Its own
/// directory is named as no project, and a new session doesn't start there.
pub(crate) fn in_no_project(kind: Kind, own: &Workspace) -> bool {
    kind == Kind::Lead || own.is_scratch()
}

/// The longest a folder name runs, in characters, before [`slug`] cuts it
/// at a word: about six words, which a terminal's listing and the sidebar
/// show whole. A choice for reading, not a limit of any file system.
const SLUG_CHARS: usize = 40;

/// Which of the rho home's folders for sessions in no project
/// [`FolderMaker`] makes folders in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Root {
    /// `leads`, which holds a folder for each lead and, in itself, the
    /// lead agent's settings for a lead's draft.
    Leads,
    /// `scratch`, which holds a folder for each session started in no
    /// project.
    Scratch,
}

impl Root {
    /// Its folder in `rho_home`, on a machine whose paths follow `style`.
    fn path(self, rho_home: &Path, style: PathStyle) -> PathBuf {
        let dir = match self {
            Root::Leads => "leads",
            Root::Scratch => "scratch",
        };
        style.join(rho_home, OsStr::new(dir))
    }

    /// A folder's name when its first message has no ASCII letter or digit.
    fn no_slug(self) -> &'static str {
        match self {
            Root::Leads => "lead",
            Root::Scratch => "session",
        }
    }
}

/// Which folder [`FolderMaker::make`] makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Folder {
    /// The root, made if missing, where a draft works.
    Root,
    /// A session's own folder in the root, named this, or with `-2`, `-3`,
    /// ... after it when that is taken.
    Named(String),
    /// The folder of a session that is gone on from, with what it holds.
    /// It is not made, nor ever removed.
    Existing(PathBuf),
}

impl Folder {
    /// The folder in `root` of a session whose first message is `text`.
    pub(crate) fn named_from(root: Root, text: &str) -> Self {
        Self::Named(slug(text, root.no_slug()))
    }
}

/// A folder name from a session's first message, `text`: its runs of
/// ASCII letters and digits, lowercased, joined by `-`, as many whole as
/// fit in [`SLUG_CHARS`]. A first run longer than that is cut; with none,
/// it is `none`.
fn slug(text: &str, none: &str) -> String {
    let mut slug = String::new();
    let words = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty());
    for word in words {
        if slug.is_empty() && word.len() > SLUG_CHARS {
            // ASCII, so a byte is a character.
            slug = word[..SLUG_CHARS].to_ascii_lowercase();
            break;
        }
        let joined = if slug.is_empty() { 0 } else { slug.len() + 1 };
        if joined + word.len() > SLUG_CHARS {
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(&word.to_ascii_lowercase());
    }
    if slug.is_empty() {
        none.to_owned()
    } else {
        slug
    }
}

/// One of a machine's roots for sessions in no project, and how rho-ui
/// makes and removes folders in it.
pub(crate) struct FolderMaker {
    root: Root,
    host: Result<Host, NoHost>,
    /// The rules the machine's paths follow.
    style: PathStyle,
}

impl FolderMaker {
    /// The `root` in the rho home of the machine `host` works on, whose
    /// paths follow `style`.
    pub(crate) fn new(root: Root, host: Result<Host, NoHost>, style: PathStyle) -> Self {
        Self { root, host, style }
    }

    /// The machine's host calls, and the root's path there, which may not
    /// be made yet.
    async fn root(&self) -> Result<(&Host, PathBuf), ReadError> {
        let host = self.host.as_ref().map_err(Clone::clone)?;
        let info = host.info().await?;
        let root = self
            .root
            .path(Path::new(info.rho_home.as_str()), self.style);
        Ok((host, root))
    }

    /// Makes `folder`, with the root if missing, unless it is an existing
    /// one, and returns its resolved
    /// path. A taken name gets `-2`, `-3`, … after it: each is tried by
    /// making it, so a name another client takes meanwhile is passed over.
    ///
    /// # Errors
    ///
    /// Says why, in the daemon's words, if the machine can't be reached or
    /// the folder can't be made.
    pub(crate) async fn make(&self, folder: &Folder) -> Result<PathBuf, ReadError> {
        let name = match folder {
            Folder::Root => None,
            Folder::Named(name) => Some(name.as_str()),
            Folder::Existing(folder) => return Ok(folder.clone()),
        };
        let (host, root) = self.root().await?;
        Ok(host.make_folder(&root, name).await?)
    }

    /// The root's resolved path, if it is there; `None` if it isn't.
    /// Unlike [`Self::make`], it makes nothing.
    ///
    /// # Errors
    ///
    /// Says why, in the daemon's words, if the machine can't be reached.
    pub(crate) async fn find_root(&self) -> Result<Option<PathBuf>, ReadError> {
        let (host, root) = self.root().await?;
        let found = folders::real(host, &root).await?;
        Ok(found.map(|found| found.real))
    }

    /// Removes `dir`, a session's folder [`Self::make`] made, if it is
    /// still empty, as when its session didn't start, so a retry takes its
    /// name again. Best effort: a folder that holds anything stays, and a
    /// failure goes unsaid, as when the connection the start began on has
    /// since dropped.
    pub(crate) async fn unmake(&self, dir: &Path) {
        if let Ok(host) = &self.host {
            let _ = host.remove_empty_folder(dir).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A remote machine's roots join its rho home with `/`, whatever this
    /// machine joins paths with.
    #[test]
    fn a_remote_root_is_a_posix_path() {
        let rho_home = Path::new("/home/me/.rho");
        // As text: Windows compares paths by their parts, `\` and `/` alike.
        assert_eq!(
            Root::Leads.path(rho_home, PathStyle::Posix).to_str(),
            Some("/home/me/.rho/leads")
        );
        assert_eq!(
            Root::Scratch.path(rho_home, PathStyle::Posix).to_str(),
            Some("/home/me/.rho/scratch")
        );
    }

    #[test]
    fn a_first_message_names_its_folder() {
        let table = [
            (Root::Leads, "Fix the parser!", "fix-the-parser"),
            (Root::Scratch, "  --Ship v2.0 -- now?? ", "ship-v2-0-now"),
            (Root::Leads, "Café crème", "caf-cr-me"),
            // Cut at the last word that fits in 40.
            (
                Root::Scratch,
                "Add SSH remote daemon support for many machines",
                "add-ssh-remote-daemon-support-for-many",
            ),
            // A first word longer than 40 is cut in it.
            (
                Root::Leads,
                "Pneumonoultramicroscopicsilicovolcanoconiosis research",
                "pneumonoultramicroscopicsilicovolcanocon",
            ),
            (Root::Leads, "日本語のテキスト", "lead"),
            (Root::Leads, "", "lead"),
            (Root::Scratch, "", "session"),
        ];
        for (root, text, expected) in table {
            assert_eq!(
                Folder::named_from(root, text),
                Folder::Named(expected.to_owned()),
                "{root:?} {text:?}"
            );
        }
    }
}
