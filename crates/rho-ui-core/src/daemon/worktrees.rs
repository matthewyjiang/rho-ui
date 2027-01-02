//! Cleaning up the git worktrees the daemon added for sessions, as
//! `rho worktrees prune` does: each one that is clean, merged and unused
//! goes, keeping its branch, and the daemon says why each other one stays.
//! It also lists every folder in its worktree directory with what deleting
//! it loses, and deletes those a person picked.

use rho_protocol::{
    methods, WorktreeDeleteParams, WorktreeDeleteResult, WorktreeFolder, WorktreeListParams,
    WorktreePruneParams, WorktreeReport, WorktreeToDelete,
};

use super::{Daemon, DaemonError};

/// Whether a list of worktree folders says how large each is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderSizes {
    /// Leaves [`WorktreeFolder::bytes`] out, so the list comes at once.
    Omitted,
    /// Reads every file in each folder, which takes a while.
    Measured,
}

impl Daemon {
    /// Every folder in the daemon's worktree directory, by name, with what
    /// deleting it loses or why it can't be deleted.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request, or the connection is gone.
    pub async fn worktree_folders(
        &self,
        sizes: FolderSizes,
    ) -> Result<Vec<WorktreeFolder>, DaemonError> {
        let params = WorktreeListParams::new(sizes == FolderSizes::Measured);
        let response = self
            .client
            .request::<methods::WorktreeList>(&params)
            .await?;
        Ok(response.folders)
    }

    /// Deletes `worktrees` with everything in them, uncommitted work
    /// included, and keeps their branches. The daemon deletes each only
    /// while it is as its `seen` says the person saw it, and reports what
    /// it did with each, in order.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request as a whole, or the
    /// connection is gone, when some may be deleted. One it kept is no
    /// error: its result says why.
    pub async fn delete_worktrees(
        &self,
        worktrees: Vec<WorktreeToDelete>,
    ) -> Result<Vec<WorktreeDeleteResult>, DaemonError> {
        let response = self
            .client
            .request::<methods::WorktreeDelete>(&WorktreeDeleteParams::new(worktrees))
            .await?;
        Ok(response.results)
    }

    /// Removes each session worktree that is clean, merged and unused, keeping
    /// its branch. Reports every one that was on disk: those reported
    /// merged ([`WorktreeVerdict::removes`](rho_protocol::WorktreeVerdict::removes))
    /// are gone.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request, or the connection is gone.
    /// Git failing on one worktree is no error: its report says so.
    pub async fn prune_worktrees(&self) -> Result<Vec<WorktreeReport>, DaemonError> {
        let params = WorktreePruneParams {
            dry_run: false,
            measure: false,
        };
        let response = self
            .client
            .request::<methods::WorktreePrune>(&params)
            .await?;
        Ok(response.worktrees)
    }
}
