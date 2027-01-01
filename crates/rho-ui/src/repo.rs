//! What a session's workspace is: project name and branch, as its
//! machine's daemon reads them (`rho/git/repos`; see
//! [`crate::workspaces`]).

use std::path::{Path, PathBuf};

use rho_ui_core::{GitFolder, GitHead};

/// A workspace's project, as the sidebar shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Repo {
    /// `owner/name` from the origin remote, else the folder name.
    pub(crate) name: String,
    /// The origin remote's URL, which clones it on another machine.
    pub(crate) origin: Option<String>,
    /// What is checked out. `None` outside a git repository.
    pub(crate) head: Option<Head>,
    /// The project the workspace belongs to: the repository's main checkout,
    /// so a linked worktree or a subfolder names the same project as the
    /// checkout itself. Outside a git repository, the folder.
    pub(crate) root: PathBuf,
    /// Why its machine's daemon couldn't look at the folder, as one that
    /// isn't absolute there. `None` too for a folder that is gone, and with
    /// a rho from before 3.28, which refuses every folder's read for one.
    pub(crate) unread: Option<String>,
}

/// What a checkout has checked out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Head {
    Branch(String),
    /// No branch: a commit, by its short hash.
    Detached(String),
}

impl Head {
    /// What a checkout's `HEAD` names, as the daemon read it: a branch by
    /// its name, a commit by its short hash. `None` for a kind this
    /// rho-ui doesn't know.
    pub(crate) fn from_git(head: &GitHead) -> Option<Self> {
        match head {
            GitHead::Branch { reference } => Some(Self::branch(reference)),
            GitHead::Detached { commit } => Self::detached(commit),
            _ => None,
        }
    }

    /// The branch `reference` names, as `refs/heads/main`.
    fn branch(reference: &str) -> Self {
        let name = reference.strip_prefix("refs/heads/").unwrap_or(reference);
        Self::Branch(name.to_owned())
    }

    /// `commit`, by its short hash; `None` if it is too short to be one.
    fn detached(commit: &str) -> Option<Self> {
        commit.get(..7).map(|hash| Self::Detached(hash.to_owned()))
    }

    /// The branch, or the short hash, as the sidebar shows it.
    pub(crate) fn name(&self) -> &str {
        match self {
            Head::Branch(name) | Head::Detached(name) => name,
        }
    }
}

impl Repo {
    /// Whether it was read as a git repository, or a folder in one.
    pub(crate) fn is_repository(&self) -> bool {
        self.head.is_some() || self.origin.is_some()
    }

    /// The project of `dir`, as its machine's daemon read it: named
    /// after the origin remote's repository, else its project's folder,
    /// so a linked worktree isn't named after its own.
    pub(crate) fn from_git(dir: &Path, read: &GitFolder) -> Self {
        let Some(repo) = &read.repo else {
            return Self {
                unread: read.error.clone(),
                ..folder(dir)
            };
        };
        let root = PathBuf::from(read.project.as_str());
        Self {
            name: repo
                .origin_url
                .as_deref()
                .and_then(url_name)
                .unwrap_or_else(|| folder_name(&root)),
            origin: repo.origin_url.clone(),
            head: repo.head.as_ref().and_then(Head::from_git),
            root,
            unread: None,
        }
    }

    /// Two letters for the project badge: the first letters of the first
    /// two words of the repository name ("rho-ui" is "RU"), or the first and
    /// last letter of a one-word name ("rho" is "RO").
    pub(crate) fn initials(&self) -> String {
        let mut words = self
            .short_name()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty());
        let first = words.next().unwrap_or("?");
        let mut letters = first.chars();
        let initials: String = match words.next() {
            Some(second) => letters
                .next()
                .into_iter()
                .chain(second.chars().next())
                .collect(),
            None => letters.next().into_iter().chain(letters.last()).collect(),
        };
        initials.to_uppercase()
    }

    /// The repository name without its owner: what the badge and the title
    /// bar show.
    pub(crate) fn short_name(&self) -> &str {
        without_owner(&self.name)
    }
}

/// `name`, an `owner/name` repository name, without its owner: the name of
/// the folder a clone of it makes.
pub(crate) fn without_owner(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// What to show for `cwd` before its machine's daemon has read it: the folder name.
pub(crate) fn folder(cwd: &Path) -> Repo {
    Repo {
        name: folder_name(cwd),
        origin: None,
        head: None,
        root: cwd.to_path_buf(),
        unread: None,
    }
}

/// The last part of `path`, or all of it when it has none, as `/`.
pub(crate) fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The last two path segments of a remote URL, without `.git`:
/// `git@github.com:owner/name.git` and `https://host/owner/name` both give
/// `owner/name`. An HTTP server serving one repository at its root
/// names it by the host alone, without a port or credentials.
pub(crate) fn url_name(url: &str) -> Option<String> {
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

/// The web page of the repository at remote `url`, as the title bar's card
/// links it: `git@host:owner/name.git`, `ssh://git@host:22/owner/name` and
/// `https://user:token@host/owner/name.git` all give
/// `https://host/owner/name`. Any credentials in the URL are dropped, as is
/// an ssh port, which the web server doesn't share. `None` for a remote
/// with no host, such as a local path or a `file://` URL.
pub(crate) fn web_url(url: &str) -> Option<String> {
    let Some((scheme, rest)) = url.split_once("://") else {
        // scp-like `[user@]host:path`, as git reads it: a `/` before the
        // `:` makes it a path, as does one letter, a Windows drive.
        let (authority, path) = url.split_once(':')?;
        return if authority.contains(['/', '\\']) || authority.len() == 1 {
            None
        } else {
            web_page("https", without_user(authority), path)
        };
    };
    let (authority, path) = rest.split_once('/')?;
    let host = without_user(authority);
    match scheme {
        "http" | "https" => web_page(scheme, host, path),
        "ssh" | "git" | "git+ssh" | "ssh+git" => {
            web_page("https", host.split(':').next().unwrap_or(host), path)
        }
        _ => None,
    }
}

/// `authority` without its `user[:password]@`.
fn without_user(authority: &str) -> &str {
    authority.rsplit('@').next().unwrap_or(authority)
}

/// `scheme://host/path`, without a trailing `/` or `.git` on the path.
fn web_page(scheme: &str, host: &str, path: &str) -> Option<String> {
    let path = path
        .trim_matches('/')
        .trim_end_matches(".git")
        .trim_end_matches('/');
    (!host.is_empty() && !path.is_empty()).then(|| format!("{scheme}://{host}/{path}"))
}

/// For tests: a checkout `project` with a linked worktree `wt` beside it,
/// under `dir`, made of bare `.git` files. Returns both folders; the
/// worktree has a `src` subfolder and the checkout a `docs` one.
#[cfg(test)]
pub(crate) fn fake_worktree(dir: &Path) -> (PathBuf, PathBuf) {
    let main = dir.join("project");
    let tree = dir.join("wt");
    let git = main.join(".git");
    std::fs::create_dir_all(git.join("worktrees/wt")).unwrap();
    std::fs::create_dir_all(tree.join("src")).unwrap();
    std::fs::create_dir_all(main.join("docs")).unwrap();
    std::fs::write(git.join("config"), "[core]\n").unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(git.join("worktrees/wt/HEAD"), "ref: refs/heads/feature\n").unwrap();
    std::fs::write(git.join("worktrees/wt/commondir"), "../..\n").unwrap();
    std::fs::write(
        tree.join(".git"),
        format!("gitdir: {}\n", git.join("worktrees/wt").display()),
    )
    .unwrap();
    (main, tree)
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{GitRepo, HostPath};

    use super::*;

    fn repo(name: &str) -> Repo {
        Repo {
            name: name.to_owned(),
            origin: None,
            head: None,
            root: PathBuf::from("/"),
            unread: None,
        }
    }

    #[test]
    fn initials_follow_t3_style() {
        assert_eq!(repo("rho-ui").initials(), "RU");
        assert_eq!(repo("matthewyjiang/rho").initials(), "RO");
        assert_eq!(repo("dux-shell").initials(), "DS");
        assert_eq!(repo("x").initials(), "X");
    }

    #[test]
    fn remote_urls_give_a_web_page_without_credentials() {
        let page = Some("https://github.com/me/thing");
        for url in [
            "git@github.com:me/thing.git",
            "github.com:me/thing",
            "ssh://git@github.com:22/me/thing.git",
            "git://github.com/me/thing",
            "https://me:ghp_secret@github.com/me/thing.git/",
        ] {
            assert_eq!(web_url(url).as_deref(), page, "{url}");
        }
        assert_eq!(
            web_url("http://git.lab:8080/group/sub/thing").as_deref(),
            Some("http://git.lab:8080/group/sub/thing")
        );
        for local in [
            "/srv/git/thing.git",
            "../thing",
            "file:///srv/git/thing.git",
            r"C:\code\thing",
            "https://github.com",
        ] {
            assert_eq!(web_url(local), None, "{local}");
        }
    }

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

    /// The daemon's read names a repository after its origin, else its
    /// project's folder, which a linked worktree shares; a detached head
    /// shows a short hash, and a folder outside a repository its own name.
    #[test]
    fn a_read_names_the_project_and_its_head() {
        let read = |origin: Option<&str>, head| {
            let repo = GitRepo::new(Some(head), origin.map(str::to_owned));
            GitFolder::new(Some(repo), HostPath::new("/code/project"), None)
        };
        let branch = GitHead::Branch {
            reference: "refs/heads/feat/x".to_owned(),
        };
        let worktree = Path::new("/code/project-feature");
        assert_eq!(
            Repo::from_git(worktree, &read(None, branch)),
            Repo {
                name: "project".into(),
                origin: None,
                head: Some(Head::Branch("feat/x".into())),
                root: PathBuf::from("/code/project"),
                unread: None,
            }
        );
        let detached = GitHead::Detached {
            commit: "0123456789abcdef".to_owned(),
        };
        let origin = "git@github.com:me/thing.git";
        let named = Repo::from_git(worktree, &read(Some(origin), detached));
        assert_eq!(
            (named.name.as_str(), named.head),
            ("me/thing", Some(Head::Detached("0123456".into())))
        );
        let outside = GitFolder::new(None, HostPath::new("/srv/notes"), None);
        assert_eq!(
            Repo::from_git(Path::new("/srv/notes"), &outside),
            folder(Path::new("/srv/notes"))
        );
    }
}
