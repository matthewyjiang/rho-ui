//! The fake daemon's git calls (`rho/git/*`), run with the real `git` on
//! the test's own folders as rho runs them on its machine, simply: what a
//! folder's repository, project and icon are, and a repository's patch. A
//! clone is made without `git`, and its progress streams empty. A folder's
//! repository is also read in the worktrees the fake adds for sessions and
//! the checkouts a test puts on its machine, neither of which is on disk
//! ([`Known`]).

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use rho_protocol::{
    Caller, GitCloneParams, GitCloneResponse, GitDiff, GitDiffParams, GitFolder, GitFolderRepo,
    GitHead, GitIcon, GitRepo, GitReposParams, GitReposResponse, GitService, HostStreamWriter,
    RpcError, SessionWorktree,
};

use super::{
    hold,
    host::{blocking, checkout, failed, git_dir, git_line, host_path, path, project, stream_out},
    service::Fake,
    Answers,
};

/// `git diff` as rho runs it, for a patch that keeps git's own bytes.
const DIFF: &[&str] = &[
    "-c",
    "core.quotepath=off",
    "diff",
    "--no-color",
    "--no-ext-diff",
];

/// Where one file's patch starts, past the first.
const FILE_START: &[u8] = b"\ndiff --git ";

/// A git checkout on the fake's machine that isn't on the test's disk, as
/// on another machine: `/home/me/code/rho-ui`. `project` is its
/// repository's main checkout: itself, unless it is a linked worktree.
#[derive(Clone, Debug)]
pub(super) struct Checkout {
    pub(super) dir: PathBuf,
    pub(super) project: PathBuf,
    pub(super) head: GitHead,
    pub(super) origin_url: Option<String>,
}

/// What the fake knows of its machine's checkouts besides its disk: the
/// session worktrees it added, which it makes nothing on disk for, and the
/// checkouts a test put there.
#[derive(Clone, Debug, Default)]
pub(super) struct Known {
    pub(super) worktrees: Vec<SessionWorktree>,
    pub(super) checkouts: Vec<Checkout>,
}

impl Known {
    /// What `asked` is, as rho reads it: in a session worktree, its
    /// repository's, on the worktree's branch; in a checkout a test put
    /// there, that one's; else what the disk says.
    fn folder(&self, asked: &Path, candidates: &[String]) -> GitFolder {
        if let Some(worktree) = self
            .worktrees
            .iter()
            .find(|tree| asked.starts_with(&tree.path))
        {
            let mut read = self.folder(&worktree.origin, candidates);
            if let Some(repo) = &read.repo {
                let head = branch(&worktree.branch);
                read.repo = Some(GitRepo::new(Some(head), repo.origin_url.clone()));
            }
            return read;
        }
        if let Some(checkout) = self
            .checkouts
            .iter()
            .find(|out| asked.starts_with(&out.dir))
        {
            let repo = GitRepo::new(Some(checkout.head.clone()), checkout.origin_url.clone());
            return GitFolder::new(Some(repo), host_path(&checkout.project), None);
        }
        folder(asked, candidates)
    }
}

/// `HEAD` on branch `name`.
pub(super) fn branch(name: &str) -> GitHead {
    GitHead::Branch {
        reference: format!("refs/heads/{name}"),
    }
}

/// What `folder` is on the test's disk, with the first of `candidates`
/// that is a file in its project.
fn folder(asked: &Path, candidates: &[String]) -> GitFolder {
    // A folder that isn't there is in no repository, and named as asked.
    let Ok(folder) = crate::platform::canonicalize(asked) else {
        return GitFolder::new(None, host_path(asked), None);
    };
    let folder = folder.as_path();
    // From the `.git` files, as rho reads them.
    let top = folder.ancestors().find(|top| git_dir(top).is_some());
    let repo = top.map(|top| {
        let head = checkout(top).and_then(|checkout| checkout.head);
        let origin = git_line(top, &["config", "--get", "remote.origin.url"]);
        GitRepo::new(head, origin)
    });
    let project = match &repo {
        Some(_) => project(folder),
        None => folder.to_path_buf(),
    };
    let icon = candidates.iter().find_map(|file| {
        let metadata = std::fs::metadata(project.join(file)).ok()?;
        let modified = metadata.modified().ok()?;
        let since = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
        metadata.is_file().then(|| {
            GitIcon::new(
                file.clone(),
                metadata.len(),
                u64::try_from(since.as_nanos()).ok(),
            )
        })
    });
    let mut read = GitFolder::new(repo, host_path(&project), icon);
    if read.repo.is_none() {
        let found = repositories_in(folder, 2);
        let found = found.iter().map(|top| GitFolderRepo::new(host_path(top)));
        read.repos = found.collect();
    }
    read
}

/// The repositories up to `depth` folders below `folder`, without hidden
/// folders and symlinks, in the order the disk has them.
fn repositories_in(folder: &Path, depth: usize) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .flat_map(|entry| match (git_dir(&entry.path()), depth) {
            (Some(_), _) => vec![entry.path()],
            (None, 1) => Vec::new(),
            (None, depth) => repositories_in(&entry.path(), depth - 1),
        })
        .collect()
}

/// What `git` prints for `args` run in `folder`, failing in its words.
pub(super) fn git(folder: &Path, args: &[&str], ok: &[i32]) -> Result<Vec<u8>, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(folder)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.code().is_some_and(|code| ok.contains(&code)) {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

/// The patch of the repository at `top`: its tracked changes against
/// `HEAD`, or every file before the first commit, then each untracked
/// file as a new one.
fn patch(top: &Path) -> Result<Vec<u8>, String> {
    let base = match git_line(top, &["rev-parse", "-q", "--verify", "HEAD"]) {
        Some(_) => "HEAD".to_owned(),
        None => git_line(top, &["hash-object", "-t", "tree", "/dev/null"])
            .ok_or("git can't hash the empty tree")?,
    };
    let mut patch = git(top, &[DIFF, &[base.as_str(), "--"]].concat(), &[0])?;
    let untracked = git(
        top,
        &["ls-files", "-z", "--others", "--exclude-standard"],
        &[0],
    )?;
    for name in untracked
        .split(|&byte| byte == 0)
        .filter(|name| !name.is_empty())
    {
        let name = String::from_utf8_lossy(name);
        // 1 says the files differ, which they do every time here.
        let new = [DIFF, &["--no-index", "--", "/dev/null", &name]].concat();
        patch.extend(git(top, &new, &[0, 1])?);
    }
    Ok(patch)
}

/// The whole files of `patch` within `limit` bytes, and whether any were
/// left out.
pub(super) fn cut(mut patch: Vec<u8>, limit: usize) -> (Vec<u8>, bool) {
    if patch.len() <= limit {
        return (patch, false);
    }
    let end = patch[..(limit + FILE_START.len() - 1).min(patch.len())]
        .windows(FILE_START.len())
        .rposition(|window| window == FILE_START)
        .map_or(0, |at| at + 1);
    patch.truncate(end);
    (patch, true)
}

/// Clones the repository on the test's disk at `url`, a `file://` one, into
/// `folder` as `name`, and returns its path: a repository on the same
/// branch, with no commit or origin. It runs no `git`: a clone starts about
/// half a dozen programs, whose speed on a loaded runner a test's wait for
/// the clone would depend on.
fn clone(url: &str, folder: &Path, name: &str) -> Result<PathBuf, String> {
    let source = url.strip_prefix("file://").map(Path::new);
    let Some(git_dir) = source.and_then(git_dir) else {
        return Err(format!(
            "fatal: '{url}' does not appear to be a git repository"
        ));
    };
    std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let dest = crate::platform::canonicalize(folder)
        .map_err(|error| error.to_string())?
        .join(name);
    let made = dest.join(".git");
    // What git takes for a repository: these two folders and a HEAD. It
    // fails if `name` is taken.
    std::fs::create_dir(&dest)
        .and_then(|()| std::fs::create_dir_all(made.join("objects")))
        .and_then(|()| std::fs::create_dir_all(made.join("refs")))
        .and_then(|()| std::fs::copy(git_dir.join("HEAD"), made.join("HEAD")))
        .map_err(|error| error.to_string())?;
    Ok(dest)
}

impl GitService for Fake {
    async fn repos(&self, _: Caller, params: GitReposParams) -> Result<GitReposResponse, RpcError> {
        let GitReposParams {
            folders,
            icon_candidates,
            ..
        } = params;
        let known = {
            let mut state = self.lock();
            state
                .repo_reads
                .push(folders.iter().map(|it| it.as_str().to_owned()).collect());
            state.known()
        };
        let folders = blocking(move || {
            folders
                .iter()
                .map(|asked| {
                    // The fake stands for a Unix machine on any platform, so
                    // a `/` path is absolute here too.
                    if asked.as_str().starts_with('/') || path(asked).is_absolute() {
                        known.folder(&path(asked), &icon_candidates)
                    } else {
                        let why = format!("{asked} isn't an absolute path");
                        GitFolder::failed(asked.clone(), why)
                    }
                })
                .collect()
        })
        .await;
        Ok(GitReposResponse::new(folders))
    }

    async fn diff(&self, caller: Caller, params: GitDiffParams) -> Result<GitDiff, RpcError> {
        let folder = path(&params.folder);
        let limit = usize::try_from(params.limit).unwrap_or(usize::MAX);
        let diffed = blocking(move || {
            let Some(top) = git_line(&folder, &["rev-parse", "--show-toplevel"]) else {
                return Ok::<_, String>(None);
            };
            let top = PathBuf::from(top);
            Ok(Some((cut(patch(&top)?, limit), top)))
        })
        .await
        .map_err(failed)?;
        let Some(((bytes, truncated), top)) = diffed else {
            return Ok(GitDiff::NotRepo);
        };
        let writer = caller.open_stream()?;
        let stream = writer.id().clone();
        let end = if truncated {
            HostStreamWriter::truncate
        } else {
            HostStreamWriter::finish
        };
        stream_out(writer, bytes, end);
        Ok(GitDiff::Patch {
            top: host_path(&top),
            stream,
        })
    }

    async fn clone_repo(
        &self,
        caller: Caller,
        params: GitCloneParams,
    ) -> Result<GitCloneResponse, RpcError> {
        let GitCloneParams {
            url, folder, name, ..
        } = params;
        let wait = self.lock().answer_holds.of(Answers::Clones).arrive();
        hold::released(wait).await?;
        let folder = path(&folder);
        let dest = blocking(move || clone(&url, &folder, &name))
            .await
            .map_err(failed)?;
        // A clone streams git's progress, as rho's does; the fake's says
        // nothing.
        let writer = caller.open_stream()?;
        let progress = writer.id().clone();
        stream_out(writer, Vec::new(), HostStreamWriter::finish);
        Ok(GitCloneResponse::new(host_path(&dest), Some(progress)))
    }
}
