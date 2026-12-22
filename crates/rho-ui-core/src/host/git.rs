//! A machine's git repositories, through its daemon (`rho/git/*`): what
//! each of some folders is, a repository's uncommitted changes, and
//! cloning one. git runs there with the machine's login environment and
//! never prompts.

use std::path::{Path, PathBuf};

use rho_protocol::{methods, GitCloneParams, GitDiff, GitDiffParams, GitFolder, GitReposParams};

use super::{host_path, Host, HostError, Streamed};

/// A repository's uncommitted changes, as [`Host::diff`] reads them: the
/// changes to tracked files against `HEAD`, then each untracked file as a
/// new one, as one unified patch of whole files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Patch {
    /// The top folder of the repository, which the patch's paths are from.
    pub top: PathBuf,
    /// The patch, as git wrote it.
    pub bytes: Vec<u8>,
    /// It stopped at the limit asked, with more files left.
    pub truncated: bool,
}

impl Host {
    /// What each of `folders` is, in their order: the repository it is
    /// in, its project, and the first of `icon_candidates` that is a file
    /// in that project. A folder the daemon can't look at, as one that isn't
    /// absolute on its machine, says why in [`GitFolder::error`].
    ///
    /// # Errors
    ///
    /// Fails if a folder isn't UTF-8, the daemon refuses the call, as a rho
    /// before 3.28 does for one folder that isn't absolute, or the
    /// connection is gone.
    pub async fn repos(
        &self,
        folders: &[PathBuf],
        icon_candidates: Vec<String>,
    ) -> Result<Vec<GitFolder>, HostError> {
        let folders = folders
            .iter()
            .map(|folder| host_path(folder))
            .collect::<Result<_, _>>()?;
        let params = GitReposParams::new(folders, icon_candidates);
        let read = self.client.request::<methods::GitRepos>(&params).await?;
        Ok(read.folders)
    }

    /// The uncommitted changes of the repository `folder` is in, up to
    /// `limit` bytes of whole files' patches; `None` outside a repository.
    ///
    /// # Errors
    ///
    /// Fails if `folder` isn't UTF-8, git fails partway, or the
    /// connection is gone.
    pub async fn diff(&self, folder: &Path, limit: u64) -> Result<Option<Patch>, HostError> {
        let params = GitDiffParams::new(host_path(folder)?, limit);
        let diffed = self
            .opening::<methods::GitDiffMethod>(params, |diffed| match diffed {
                GitDiff::Patch { stream, .. } => Some(stream.clone()),
                _ => None,
            })
            .await?;
        match diffed {
            GitDiff::NotRepo => Ok(None),
            GitDiff::Patch { top, stream } => {
                let Streamed { bytes, truncated } = self.read_stream(stream).await?;
                Ok(Some(Patch {
                    top: PathBuf::from(top.as_str()),
                    bytes,
                    truncated,
                }))
            }
            _ => Err(HostError::Unknown),
        }
    }

    /// Clones `url` into `folder`, made if missing, as `name`, and returns
    /// the clone's path. A folder already holding a clone of `url` is
    /// taken as it is. It takes as long as git does; dropping the future
    /// stops the clone, which leaves nothing behind.
    ///
    /// # Errors
    ///
    /// Fails in git's words if the clone fails, or if `name` is taken by
    /// something else, and if the connection is gone.
    pub async fn clone_repo(
        &self,
        url: &str,
        folder: &Path,
        name: &str,
    ) -> Result<PathBuf, HostError> {
        let params = GitCloneParams::new(url, host_path(folder)?, name);
        let clone = self
            .opening::<methods::GitClone>(params, |clone| clone.progress.clone())
            .await?;
        if let Some(progress) = clone.progress {
            // What git says as it goes, which ends once the clone is whole.
            self.read_stream(progress).await?;
        }
        Ok(PathBuf::from(clone.path.as_str()))
    }
}
