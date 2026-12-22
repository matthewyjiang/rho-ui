//! The folders of the fake daemon's worktree directory, which
//! `rho/worktree/list` and `rho/worktree/delete` serve, nothing of them on
//! disk. A test puts each folder there as the list shows it
//! ([`FakeDaemon::put_worktree_folder`]), and puts it again to change it.
//! A delete checks each folder as rho does: one that is refused, or no
//! longer as its `seen` says, stays.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use rho_protocol::{
    methods::JobId, ErrorCode, RpcError, SessionId, SessionWorktree, WorktreeContents,
    WorktreeDeleteOutcome, WorktreeDeleteParams, WorktreeDeleteResponse, WorktreeDeleteResult,
    WorktreeDeletion, WorktreeFolder, WorktreeHead, WorktreeListParams, WorktreeListResponse,
    WorktreeLoss, WorktreeRefusal, WorktreeReport, WorktreeService, WorktreeToDelete,
    WorktreeVerdict,
};

use super::{
    hold::{self, Answers},
    service::Fake,
    FakeDaemon,
};

/// Whether the fake daemon lists and deletes worktree folders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorktreeMethods {
    /// It lists every folder and deletes those a client names.
    #[default]
    Served,
    /// As a daemon from before them: it only prunes.
    PruneOnly,
}

/// The daemon's worktree directory.
#[derive(Debug)]
pub(super) struct Directory {
    pub(super) methods: WorktreeMethods,
    folders: BTreeMap<String, WorktreeFolder>,
    /// Why deleting a folder fails, by its name.
    failures: BTreeMap<String, String>,
    /// The folders a process works in, which only removing them finds.
    occupied: BTreeSet<String>,
    /// What each delete asked for, in order.
    deletes: Vec<Vec<WorktreeToDelete>>,
}

impl Directory {
    pub(super) fn new(methods: WorktreeMethods) -> Self {
        Self {
            methods,
            folders: BTreeMap::new(),
            failures: BTreeMap::new(),
            occupied: BTreeSet::new(),
            deletes: Vec::new(),
        }
    }

    fn served(&self) -> Result<(), RpcError> {
        match self.methods {
            WorktreeMethods::Served => Ok(()),
            WorktreeMethods::PruneOnly => Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "this daemon only prunes worktrees",
            )),
        }
    }

    pub(super) fn list(
        &self,
        params: &WorktreeListParams,
    ) -> Result<WorktreeListResponse, RpcError> {
        self.served()?;
        let folders = self.folders.values().cloned().map(|mut folder| {
            folder.bytes = folder.bytes.filter(|_| params.measure);
            folder
        });
        Ok(WorktreeListResponse::new(folders.collect()))
    }

    pub(super) fn delete(
        &mut self,
        params: WorktreeDeleteParams,
    ) -> Result<WorktreeDeleteResponse, RpcError> {
        self.served()?;
        let results = params.worktrees.iter().map(|asked| {
            let outcome = self.delete_one(asked);
            WorktreeDeleteResult::new(asked.name.clone(), outcome)
        });
        let results = results.collect();
        self.deletes.push(params.worktrees);
        Ok(WorktreeDeleteResponse::new(results))
    }

    fn delete_one(&mut self, asked: &WorktreeToDelete) -> WorktreeDeleteOutcome {
        let Some(folder) = self.folders.get(&asked.name) else {
            return WorktreeDeleteOutcome::Gone;
        };
        if let WorktreeDeletion::Refused { why } = &folder.deletion {
            return WorktreeDeleteOutcome::Refused { why: why.clone() };
        }
        let as_seen = matches!(&folder.deletion, WorktreeDeletion::Allowed { seen, .. } if *seen == asked.seen);
        if !as_seen {
            let mut now = folder.clone();
            now.bytes = None;
            return WorktreeDeleteOutcome::Changed { now: Box::new(now) };
        }
        if self.occupied.contains(&asked.name) {
            return WorktreeDeleteOutcome::Refused {
                why: WorktreeRefusal::Occupied,
            };
        }
        if let Some(error) = self.failures.get(&asked.name) {
            return WorktreeDeleteOutcome::Failed {
                error: error.clone(),
            };
        }
        self.folders.remove(&asked.name);
        WorktreeDeleteOutcome::Deleted
    }

    /// What `rho/worktree/prune` reports: the folders that are worktrees,
    /// and, as failed, a session's that no longer is one.
    pub(super) fn reports(&self) -> Vec<WorktreeReport> {
        self.folders
            .values()
            .filter_map(|folder| {
                let (origin, head, verdict, stale) = match &folder.contents {
                    WorktreeContents::Worktree {
                        origin,
                        head,
                        verdict,
                        stale,
                    } => (origin, head, verdict, stale),
                    WorktreeContents::Leftover => return leftover_report(folder),
                    _ => return None,
                };
                let (branch, detached) = match head {
                    WorktreeHead::Branch { name } => (name, false),
                    WorktreeHead::Detached { commit } => (commit, true),
                    _ => return None,
                };
                Some(WorktreeReport {
                    // `rho/job/list` names each session's job so.
                    job: Some(JobId::new(match &folder.session {
                        Some(session) => format!("job-{session}"),
                        None => format!("job-gone-{}", folder.name),
                    })),
                    worktree: SessionWorktree {
                        branch: branch.clone(),
                        path: folder.path.clone(),
                        origin: origin.clone(),
                    },
                    detached,
                    verdict: verdict.clone(),
                    stale: *stale,
                    bytes: None,
                })
            })
            .collect()
    }

    /// Removes the merged worktrees, but those whose delete fails, and
    /// reports every one there was.
    pub(super) fn prune(&mut self) -> Vec<WorktreeReport> {
        let mut reports = self.reports();
        for report in &mut reports {
            let name = name_of(&report.worktree.path);
            if !report.verdict.removes() {
                continue;
            }
            if let Some(error) = self.failures.get(&name) {
                report.verdict = WorktreeVerdict::Failed {
                    error: error.clone(),
                };
            } else if self.occupied.contains(&name) {
                report.verdict = WorktreeVerdict::Occupied;
            } else {
                self.folders.remove(&name);
            }
        }
        reports
    }
}

/// What a prune reports of `folder`, no longer a worktree: that it couldn't
/// check it, if a session has it, and otherwise nothing.
fn leftover_report(folder: &WorktreeFolder) -> Option<WorktreeReport> {
    let session = folder.session.as_ref()?;
    Some(WorktreeReport {
        job: Some(JobId::new(format!("job-{session}"))),
        worktree: SessionWorktree {
            branch: folder.name.clone(),
            path: folder.path.clone(),
            origin: PathBuf::from("/w/a"),
        },
        detached: false,
        verdict: WorktreeVerdict::Failed {
            error: "not a git repository".to_owned(),
        },
        stale: false,
        bytes: None,
    })
}

/// The name of the folder at `path`, spelled with `/` on every system.
fn name_of(path: &Path) -> String {
    let path = path.to_string_lossy();
    path.rsplit('/').next().unwrap_or(&path).to_owned()
}

impl WorktreeService for Fake {
    async fn list(&self, params: WorktreeListParams) -> Result<WorktreeListResponse, RpcError> {
        let (listed, wait) = {
            let mut state = self.lock();
            let listed = state.worktree_dir.list(&params);
            let kind = if params.measure {
                Answers::WorktreeSizes
            } else {
                Answers::WorktreeLists
            };
            (listed, state.answer_holds.of(kind).arrive())
        };
        hold::released(wait).await?;
        listed
    }

    async fn delete(
        &self,
        params: WorktreeDeleteParams,
    ) -> Result<WorktreeDeleteResponse, RpcError> {
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::WorktreeDeletes)
            .arrive();
        hold::released(wait).await?;
        self.lock().worktree_dir.delete(params)
    }
}

impl FakeDaemon {
    /// Puts `folder` in the worktree directory, added for `session` if one
    /// is named, in place of one of its name. A list says its size only when
    /// asked to measure.
    pub fn put_worktree_folder(&self, session: Option<&str>, mut folder: WorktreeFolder) {
        folder.session = session.map(SessionId::new);
        let mut state = self.service.lock();
        state
            .worktree_dir
            .folders
            .insert(folder.name.clone(), folder);
    }

    /// Puts a clean worktree of "/w/a" on `branch` in the worktree directory,
    /// added for `session` (one the daemon lists) or for a job it no longer
    /// lists, which a prune finds to be `verdict`.
    pub fn add_session_worktree(
        &self,
        session: Option<&str>,
        branch: &str,
        verdict: WorktreeVerdict,
    ) {
        let name = branch.replace('/', "-");
        let contents = WorktreeContents::Worktree {
            origin: PathBuf::from("/w/a"),
            head: WorktreeHead::Branch {
                name: branch.to_owned(),
            },
            verdict,
            stale: false,
        };
        let deletion = WorktreeDeletion::Allowed {
            loss: WorktreeLoss::Worktree {
                changed: 0,
                untracked: 0,
                commits: 0,
            },
            seen: format!("{name} as added"),
        };
        // Spelled out, not joined, so it reads the same on Windows.
        let path = PathBuf::from(format!("/rho/worktrees/{name}"));
        self.put_worktree_folder(session, WorktreeFolder::new(name, path, contents, deletion));
    }

    /// Takes the folder `name` away, as another client's delete does.
    pub fn take_worktree_folder(&self, name: &str) {
        self.service.lock().worktree_dir.folders.remove(name);
    }

    /// Has each delete and prune find a process in the folder `name`, which the list
    /// doesn't say, as on Windows, where only a removal finds it.
    pub fn occupy_worktree(&self, name: &str) {
        let mut state = self.service.lock();
        state.worktree_dir.occupied.insert(name.to_owned());
    }

    /// Has each delete and prune of the folder `name` fail with `error`.
    pub fn fail_worktree_delete(&self, name: &str, error: &str) {
        let mut state = self.service.lock();
        let failures = &mut state.worktree_dir.failures;
        failures.insert(name.to_owned(), error.to_owned());
    }

    /// The names of the folders in the worktree directory.
    pub fn worktree_folders(&self) -> Vec<String> {
        let state = self.service.lock();
        state.worktree_dir.folders.keys().cloned().collect()
    }

    /// What each `rho/worktree/delete` asked for, in order.
    pub fn worktree_deletes(&self) -> Vec<Vec<WorktreeToDelete>> {
        self.service.lock().worktree_dir.deletes.clone()
    }
}
