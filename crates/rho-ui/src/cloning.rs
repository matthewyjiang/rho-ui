//! Cloning a project's repository onto a machine, into that machine's clone
//! folder (see [`crate::machines::Machine::clone_folder`]). The project
//! list offers it for a project another machine holds, and for a git URL
//! typed in its search. [`clone`] has the machine's daemon clone it
//! (`rho/git/clone`), and [`rho_ui_core::folders::find_projects`] lists the folders already in
//! the clone folder, which are projects without being added (see
//! [`crate::projects::Projects`]).

use std::path::PathBuf;

use rho_ui_core::{
    folders::{clone_root, PathStyle},
    Host,
};

use crate::{folders::NoHost, repo};

/// A repository to clone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    /// What `git clone` takes.
    pub(crate) url: String,
    /// `owner/name`, as the project list names it; see [`repo::url_name`].
    pub(crate) name: String,
}

impl Source {
    /// The repository at `url`, an origin remote's URL. `None` if it names
    /// none.
    pub(crate) fn new(url: &str) -> Option<Self> {
        Some(Self {
            name: repo::url_name(url)?,
            url: url.to_owned(),
        })
    }

    /// The repository `text`, typed in the project search, names, if it is
    /// a git URL: `https://`, `http://`, `ssh://`, `git://` or `file://`,
    /// or ssh's `user@host:path`. A bare `host:path` is left to be a
    /// search, as it may be one.
    pub(crate) fn typed(text: &str) -> Option<Self> {
        let text = text.trim();
        let schemed = ["https://", "http://", "ssh://", "git://", "file://"]
            .iter()
            .any(|scheme| text.starts_with(scheme));
        let scp = text.split_once(':').is_some_and(|(host, path)| {
            host.contains('@') && !host.contains('/') && !path.is_empty()
        });
        if (!schemed && !scp) || text.contains(char::is_whitespace) {
            return None;
        }
        if schemed {
            let link = url::Url::parse(text).ok()?;
            if (link.path().trim_matches('/').is_empty()
                && !matches!(link.scheme(), "http" | "https"))
                || (link.scheme() != "file" && !link.has_host())
            {
                return None;
            }
        }
        Self::new(text)
    }

    /// Project search and Add a project also accept GitHub shorthand.
    pub(crate) fn project(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(link) = Self::typed(text) {
            return Some(link);
        }
        let path = text
            .strip_prefix("github.com/")
            .unwrap_or(text)
            .trim_end_matches('/');
        let (owner, name) = path.split_once('/')?;
        let valid =
            |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !valid(owner)
            || matches!(name, "" | "." | "..")
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return None;
        }
        Self::new(&format!("https://github.com/{path}"))
    }

    pub(crate) fn same_repo(&self, other: &Self) -> bool {
        self.url == other.url || repository(&self.url) == repository(&other.url)
    }

    pub(crate) fn host(&self) -> Option<String> {
        if let Ok(url) = url::Url::parse(&self.url) {
            return url.host_str().map(str::to_owned);
        }
        let (host, _) = self.url.split_once(':')?;
        host.rsplit_once('@').map(|(_, host)| host.to_owned())
    }

    /// The repository's name without its owner: its folder's name once
    /// cloned.
    pub(crate) fn folder(&self) -> &str {
        repo::without_owner(&self.name)
    }
}

/// What tells the repository at `url` from others, whichever way it is
/// reached. Only GitHub folds the path's case. A nonstandard SSH port
/// matters, as another server may answer there.
pub(crate) fn repository(url: &str) -> String {
    let at = url
        .strip_prefix("ssh://")
        .and_then(|at| at.split('/').next()?.rsplit('@').next());
    let port = at.and_then(|at| at.rsplit_once(':')).map(|(_, port)| port);
    // An IPv6 address has colons too.
    let port = port
        .filter(|port| *port != "22" && port.bytes().all(|byte| byte.is_ascii_digit()))
        .unwrap_or_default();
    match repo::web_url(url) {
        Some(page) => page.split_once("://").map_or_default(|(_, at)| {
            let (host, path) = at.split_once('/').unwrap_or((at, ""));
            let host = host.to_ascii_lowercase();
            if host == "github.com" {
                format!("{host}/{}:{port}", path.to_ascii_lowercase())
            } else {
                format!("{host}/{path}:{port}")
            }
        }),
        None => url
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .to_owned(),
    }
}

/// Clones `source` through `host` into `folder`, the clone folder
/// setting, on a machine whose paths follow `style`, as [`find_projects`]
/// finds that folder. Returns the clone's path.
///
/// # Errors
///
/// Says why, in git's or ssh's words, if the machine can't be asked or the
/// clone failed.
pub(crate) async fn clone(
    host: Result<Host, NoHost>,
    source: Source,
    folder: String,
    style: PathStyle,
) -> Result<PathBuf, String> {
    let host = host.map_err(|why| why.to_string())?;
    let folder = clone_root(&host, &folder, style)
        .await
        .map_err(|why| why.to_string())?;
    host.clone_repo(&source.url, &folder.path, source.folder())
        .await
        .map_err(|why| why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_git_urls_are_typed_repositories() {
        let typed = |text| Source::typed(text).map(|source| source.name);
        assert_eq!(
            typed("git@github.com:matthewyjiang/rho.git").as_deref(),
            Some("matthewyjiang/rho")
        );
        assert_eq!(
            typed("https://github.com/matthewyjiang/rho-ui").as_deref(),
            Some("matthewyjiang/rho-ui")
        );
        assert_eq!(typed("ssh://git@host/a/b.git").as_deref(), Some("a/b"));
        for repo in ["owner/repo", "github.com/owner/repo"] {
            assert_eq!(
                Source::project(repo).unwrap().url,
                "https://github.com/owner/repo"
            );
        }
        for search in [
            "rho",
            "owner/repo",
            "~/code/rho",
            "/srv/rho",
            "host:path",
            "git@host:",
            "a b@c:d",
        ] {
            assert_eq!(typed(search), None, "{search:?} is a search");
        }
    }
}
