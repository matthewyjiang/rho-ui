//! The project a folder is in, as its machine's daemon read it
//! ([`FolderProject`]), and how folders and repositories are named.

use std::path::{Path, PathBuf};

use super::PathStyle;
use crate::GitFolder;

/// The project a folder is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderProject {
    /// `owner/name` from the origin remote, else the folder's name.
    pub name: String,
    /// Its folder: a repository's main checkout, so a linked worktree or a
    /// subfolder is in the same project as the checkout itself. Outside a
    /// repository, the folder.
    pub root: PathBuf,
}

impl FolderProject {
    /// `folder` as a project of its own, as until its daemon read it.
    pub fn own(folder: &Path) -> Self {
        Self {
            name: folder_name(folder),
            root: folder.to_path_buf(),
        }
    }

    /// The project of `folder`, as its daemon `read` it: named after the
    /// origin remote's repository, else its project's folder, so a linked
    /// worktree isn't named after its own.
    pub fn of(folder: &Path, read: &GitFolder) -> Self {
        let Some(repo) = &read.repo else {
            return Self::own(folder);
        };
        let root = Self::own(Path::new(read.project.as_str()));
        match repo.origin_url.as_deref().and_then(url_name) {
            Some(name) => Self { name, ..root },
            None => root,
        }
    }
}

/// `name`, an `owner/name` repository name, without its owner: the name of
/// the folder a clone of it makes. A root, as `/`, keeps its name.
pub fn without_owner(name: &str) -> &str {
    let mut parts = name.rsplit('/');
    parts.find(|part| !part.is_empty()).unwrap_or(name)
}

/// The last part of `path`, or all of it when it has none, as `/`. An
/// absolute path of any machine is split by its own rules.
pub fn folder_name(path: &Path) -> String {
    PathStyle::of(path).name(path)
}

/// The last two path segments of a remote URL, without `.git`:
/// `git@github.com:owner/name.git` and `https://host/owner/name` both give
/// `owner/name`. An HTTP server serving one repository at its root
/// names it by the host alone, without a port or credentials.
pub fn url_name(url: &str) -> Option<String> {
    let path = match url.split_once("://") {
        Some(("http" | "https", rest)) if !rest.trim_end_matches('/').contains('/') => {
            return url::Url::parse(url).ok()?.host_str().map(str::to_owned);
        }
        Some((_, rest)) => rest.split_once('/')?.1,
        None => url,
    };
    let path = path.trim_end_matches('/').trim_end_matches(".git");
    let mut segments = path
        .rsplit(['/', ':'])
        .filter(|segment| !segment.is_empty());
    let name = segments.next()?;
    Some(match segments.next() {
        Some(owner) if !owner.contains('@') && !owner.contains('.') => format!("{owner}/{name}"),
        _ => name.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_urls_give_owner_and_name() {
        for url in [
            "https://repo.example",
            "https://user:token@repo.example:8443/",
        ] {
            assert_eq!(url_name(url).as_deref(), Some("repo.example"), "{url}");
        }
        for url in [
            "https://git.example:8443/thing.git",
            "ssh://git@build:22/thing",
        ] {
            assert_eq!(url_name(url).as_deref(), Some("thing"), "{url}");
        }
        assert_eq!(
            url_name("git@github.com:matthewyjiang/rho.git").as_deref(),
            Some("matthewyjiang/rho")
        );
        assert_eq!(
            url_name("https://github.com/matthewyjiang/rho").as_deref(),
            Some("matthewyjiang/rho")
        );
        assert_eq!(
            url_name("/srv/git/project.git").as_deref(),
            Some("git/project")
        );
    }

    #[test]
    fn a_name_without_its_owner_is_never_empty() {
        for (name, short) in [("me/rho", "rho"), ("rho", "rho"), ("/", "/")] {
            assert_eq!(without_owner(name), short);
        }
    }

    /// A folder of a Windows machine is named by its own rules, also where
    /// this app splits paths at `/` alone.
    #[test]
    fn a_folder_is_named_by_its_machines_rules() {
        for (path, name) in [
            (r"C:\Users\m\atlas", "atlas"),
            (r"\\server\share\atlas", "atlas"),
            ("/home/m/atlas", "atlas"),
            ("/", "/"),
        ] {
            assert_eq!(folder_name(Path::new(path)), name);
        }
        #[cfg(unix)]
        assert_eq!(folder_name(Path::new(r"/srv/a\b")), r"a\b");
    }
}
