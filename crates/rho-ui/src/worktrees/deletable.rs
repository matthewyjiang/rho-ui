//! What deleting a worktree folder loses, read once from what the daemon
//! says of it, so nothing it says that rho-ui doesn't understand is ever
//! offered for deletion.

use rho_ui_core::{
    WorktreeContents, WorktreeDeletion, WorktreeFolder, WorktreeHead, WorktreeLoss,
    WorktreeToDelete,
};

/// A folder its daemon would delete, with all that loses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Deletable {
    pub(crate) folder: WorktreeFolder,
    pub(crate) loss: Loss,
    seen: String,
}

/// What deleting a folder loses, and what stays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Loss {
    /// The branch stays, with its `commits` found nowhere else.
    Branch {
        name: String,
        files: Files,
        commits: u64,
    },
    /// `lost` commits are on no branch, and go too.
    Detached {
        commit: String,
        files: Files,
        lost: u64,
    },
    /// Every file in a folder that is no longer a worktree.
    Leftover { files: u64 },
}

/// The files of a worktree that no commit has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Files {
    pub(crate) changed: u64,
    pub(crate) untracked: u64,
}

impl Deletable {
    /// `folder`, if its daemon would delete it and says all that loses in
    /// terms this rho-ui knows.
    pub(crate) fn of(folder: &WorktreeFolder) -> Option<Self> {
        let WorktreeDeletion::Allowed { loss, seen } = &folder.deletion else {
            return None;
        };
        let loss = match (&folder.contents, loss) {
            (
                WorktreeContents::Worktree { head, .. },
                &WorktreeLoss::Worktree {
                    changed,
                    untracked,
                    commits,
                },
            ) => {
                let files = Files { changed, untracked };
                match head {
                    WorktreeHead::Branch { name } => Loss::Branch {
                        name: name.clone(),
                        files,
                        commits,
                    },
                    WorktreeHead::Detached { commit } => Loss::Detached {
                        commit: commit.clone(),
                        files,
                        lost: commits,
                    },
                    _ => return None,
                }
            }
            (WorktreeContents::Leftover, &WorktreeLoss::Leftover { files }) => {
                Loss::Leftover { files }
            }
            _ => return None,
        };
        Some(Self {
            folder: folder.clone(),
            loss,
            seen: seen.clone(),
        })
    }

    /// What asks the daemon to delete it as it was read here.
    pub(crate) fn to_delete(&self) -> WorktreeToDelete {
        WorktreeToDelete::new(self.folder.name.clone(), self.seen.clone())
    }
}

impl Loss {
    /// How much is lost for good, to compare by: commits before files, as
    /// each may hold many.
    pub(crate) fn weight(&self) -> (u64, u64) {
        match self {
            Self::Branch { files, .. } => (0, files.changed + files.untracked),
            Self::Detached { files, lost, .. } => (*lost, files.changed + files.untracked),
            Self::Leftover { files } => (0, *files),
        }
    }
}

impl Files {
    /// These and `other` together.
    pub(crate) fn and(self, other: Self) -> Self {
        Self {
            changed: self.changed + other.changed,
            untracked: self.untracked + other.untracked,
        }
    }
}
