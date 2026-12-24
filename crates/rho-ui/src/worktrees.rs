//! Each connected machine's session worktrees, the git worktrees its daemon
//! added for sessions, for Settings → Worktrees: what a prune would do with
//! each, the prune itself, as `rho worktrees prune` runs it, and, where the
//! daemon deletes them one by one, every folder it keeps and that delete.
//!
//! Nothing pushes changes to the list. The page checks it when Settings
//! opens, when another machine is picked, and on Refresh. A machine runs
//! one pass from here at a time; measuring the folders, which reads every
//! file in them, goes on beside it.

mod deletable;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
};

use gpui_kit::{Context, EventEmitter, SharedString};
use rho_ui_core::{
    Daemon, DaemonError, FolderSizes, ReportedWorktree, WorktreeContents, WorktreeDeleteOutcome,
    WorktreeDeleteResult, WorktreeDeletion, WorktreeFolder, WorktreeRefusal, WorktreeToDelete,
    WorktreeVerdict,
};

use crate::machines::MachineId;
pub(crate) use deletable::{Deletable, Files, Loss};

/// What is known of one machine's session worktrees.
pub(crate) enum Listing {
    /// Not checked since the machine connected.
    Unchecked,
    /// The pass failed, in the daemon's words, as from a rho too old to
    /// prune worktrees.
    Failed(SharedString),
    /// What is on disk, and how many worktrees a prune just removed, if one
    /// did.
    Listed { rows: Rows, pruned: Option<usize> },
}

/// What a daemon says is on disk.
pub(crate) enum Rows {
    /// Each worktree and what a prune would do with it, all that a daemon
    /// that only prunes says.
    Reports(Vec<ReportedWorktree>),
    /// Every folder, from a daemon that deletes them.
    Folders(Vec<WorktreeFolder>),
}

/// A pass over a machine's worktrees.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pass {
    /// Says what a prune would do, removing nothing.
    Check,
    /// Removes each worktree that is clean, merged and unused.
    Prune,
    /// Deletes the folders the user confirmed.
    Delete,
}

/// A folder the user confirmed deleting.
pub(crate) struct Confirmed {
    /// What the user was shown it as.
    pub(crate) title: SharedString,
    /// Its name, and what stands for the loss the user was shown.
    pub(crate) folder: WorktreeToDelete,
}

/// A folder that a delete or a prune left, or part of it.
#[derive(Clone)]
pub(crate) struct Kept {
    /// Its name in the worktree directory.
    name: String,
    pub(crate) title: SharedString,
    pub(crate) why: WhyKept,
    /// Whether the machine was reached another way then, so what it lists
    /// now doesn't tell whether the folder is gone.
    elsewhere: bool,
}

#[derive(Clone)]
pub(crate) enum WhyKept {
    Refused(WorktreeRefusal),
    /// It was no longer as the user saw it ([`ChangedSince`]).
    Changed,
    /// Deleting it failed, in the daemon's words.
    Failed(String),
    /// The machine wasn't connected when the user confirmed, so nothing was
    /// asked of it.
    NotConnected,
    /// Another pass was removing worktrees when the user confirmed, so
    /// nothing was asked of the daemon.
    Busy,
    /// The machine was reached another way by the time the user confirmed,
    /// perhaps at another computer, so nothing was asked of it.
    Moved,
    /// The connection was lost before the daemon answered: it may yet
    /// delete it.
    Unanswered,
}

/// Folders weren't as the user saw them, so the daemon kept them: ask again,
/// with what each holds now.
pub(crate) struct ChangedSince {
    pub(crate) machine: MachineId,
    pub(crate) folders: Vec<Deletable>,
    /// How many of those asked for with them are gone.
    pub(crate) deleted: usize,
    /// How many of those stay for another reason, which the page says.
    pub(crate) kept: usize,
}

/// One connected machine's session worktrees.
struct MachineWorktrees {
    id: MachineId,
    daemon: Daemon,
    listing: Listing,
    /// The pass on its way to the daemon. What is listed stays until it
    /// answers.
    running: Option<Running>,
    sizes: Sizes,
}

/// Where the sizes of a machine's folders stand. Measuring reads every file
/// in them, so only the page being on screen starts it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sizes {
    /// To measure once the page shows.
    Due,
    /// On their way, asked for as this one of [`Worktrees::asks`]; `again`
    /// once the list they were asked for is no longer the latest.
    Measuring { ask: u64, again: bool },
    /// As the daemon last gave them.
    Known,
}

/// What a delete leaves, as far as is known while it runs: all it asked for,
/// [`WhyKept::Unanswered`], then what the daemon answered. The delete writes
/// it, and losing the connection reads it.
type IfLost = Rc<RefCell<Vec<Kept>>>;

struct Running {
    pass: Pass,
    /// Which of [`Worktrees::asks`] this is, so only the latest on a machine
    /// answers for it.
    id: u64,
    /// What to say stays if the connection goes before this pass is over.
    if_lost: IfLost,
}

/// Every connected machine's session worktrees. A machine that isn't
/// connected has none: [`crate::machines::Machines`] says why.
#[derive(Default)]
pub(crate) struct Worktrees {
    machines: Vec<MachineWorktrees>,
    /// Those that deletes and the last prune left on each machine, until the
    /// user refreshes its list, prunes, or deletes them again. They outlast
    /// a connection: a delete's outcome is told even if it was lost.
    kept: Vec<(MachineId, Kept)>,
    /// How often each machine got another address, or left the settings.
    moves: HashMap<MachineId, u64>,
    /// How many passes and measurements have started, which numbers them.
    asks: u64,
}

/// Which of the ways a machine has been reached the user was shown its
/// folders by, counted by its moves. Its ID stays when that changes, but
/// another computer may answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Address(u64);

impl EventEmitter<ChangedSince> for Worktrees {}

impl Worktrees {
    fn entry(&self, machine: &MachineId) -> Option<&MachineWorktrees> {
        self.machines.iter().find(|entry| entry.id == *machine)
    }

    fn entry_mut(&mut self, machine: &MachineId) -> Option<&mut MachineWorktrees> {
        self.machines.iter_mut().find(|entry| entry.id == *machine)
    }

    /// `machine`'s worktrees, while it is connected.
    pub(crate) fn listing(&self, machine: &MachineId) -> Option<&Listing> {
        self.entry(machine).map(|entry| &entry.listing)
    }

    /// The folders `machine`'s daemon keeps, once it listed them.
    pub(crate) fn folders(&self, machine: &MachineId) -> &[WorktreeFolder] {
        match self.listing(machine) {
            Some(Listing::Listed {
                rows: Rows::Folders(folders),
                ..
            }) => folders,
            _ => &[],
        }
    }

    /// The pass under way on `machine`, if any.
    pub(crate) fn running(&self, machine: &MachineId) -> Option<Pass> {
        Some(self.entry(machine)?.running.as_ref()?.pass)
    }

    /// Those that deletes and prunes left on `machine`, and why.
    pub(crate) fn kept<'a>(&'a self, machine: &'a MachineId) -> impl Iterator<Item = &'a Kept> {
        self.kept
            .iter()
            .filter(move |(on, _)| on == machine)
            .map(|(_, kept)| kept)
    }

    fn keep(&mut self, machine: &MachineId, kept: impl IntoIterator<Item = Kept>) {
        let kept = kept.into_iter().map(|kept| (machine.clone(), kept));
        self.kept.extend(kept);
    }

    /// `machine` connected to `daemon`, replacing what an earlier
    /// connection listed. Nothing is checked until the page asks.
    pub(crate) fn connected(
        &mut self,
        machine: &MachineId,
        daemon: Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        self.forget(machine, cx);
        self.machines.push(MachineWorktrees {
            id: machine.clone(),
            daemon,
            listing: Listing::Unchecked,
            running: None,
            sizes: Sizes::Due,
        });
        cx.notify();
    }

    /// `machine`'s connection is gone.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(ix) = self.machines.iter().position(|entry| entry.id == *machine) else {
            return;
        };
        let gone = self.machines.remove(ix);
        if let Some(running) = gone.running {
            self.keep(machine, running.if_lost.take());
        }
        cx.notify();
    }

    /// `machine` is gone from the settings.
    pub(crate) fn removed(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.forget(machine, cx);
        self.forget_kept(machine);
        *self.moves.entry(machine.clone()).or_default() += 1;
    }

    /// `machine` is reached another way, perhaps at another computer: its
    /// folders go, but not why any stayed, or what became of a delete.
    pub(crate) fn moved(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.forget(machine, cx);
        for (on, kept) in &mut self.kept {
            kept.elsewhere |= on == machine;
        }
        *self.moves.entry(machine.clone()).or_default() += 1;
    }

    /// Where `machine` is reached now.
    pub(crate) fn address(&self, machine: &MachineId) -> Address {
        Address(self.moves.get(machine).copied().unwrap_or_default())
    }

    /// Checks `machine`'s worktrees, unless they have been since it
    /// connected or a pass is under way.
    pub(crate) fn ensure_checked(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if self
            .entry(machine)
            .is_some_and(|entry| matches!(entry.listing, Listing::Unchecked))
        {
            self.check(machine, cx);
        }
    }

    /// Checks `machine`'s worktrees, unless a pass is under way there.
    pub(crate) fn check(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.run(machine, Pass::Check, IfLost::default(), cx, check);
    }

    /// [`Self::check`] as the user asks for it, having read why folders were
    /// left.
    pub(crate) fn refresh(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.forget_kept(machine);
        self.check(machine, cx);
    }

    /// Removes `machine`'s merged worktrees, unless a pass is under way
    /// there.
    pub(crate) fn prune(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.forget_kept(machine);
        let merged = merged(self.folders(machine));
        self.run(
            machine,
            Pass::Prune,
            IfLost::default(),
            cx,
            async move |daemon| prune(daemon, merged).await,
        );
    }

    fn forget_kept(&mut self, machine: &MachineId) {
        self.kept.retain(|(on, _)| on != machine);
    }

    /// Deletes `confirmed` on `machine`, as the user was shown them while it
    /// was `shown_at` that address, without waiting for a check under way
    /// there: the user confirmed it, and the list comes again after it.
    /// Those that stay are [`Self::kept`], and of them, those that changed
    /// since the user saw them are [`ChangedSince`]. A delete that can't
    /// start keeps them all.
    pub(crate) fn delete(
        &mut self,
        machine: &MachineId,
        shown_at: Address,
        confirmed: Vec<Confirmed>,
        cx: &mut Context<'_, Self>,
    ) {
        self.kept.retain(|(on, kept)| {
            on != machine || confirmed.iter().all(|one| one.folder.name != kept.name)
        });
        let moved = (self.address(machine) != shown_at).then_some(WhyKept::Moved);
        if let Some(why) = moved.or_else(|| self.blocked(machine, Pass::Delete)) {
            self.keep(machine, all_kept(&confirmed, &why));
            cx.notify();
            return;
        }
        let if_lost = Rc::new(RefCell::new(all_kept(&confirmed, &WhyKept::Unanswered)));
        let told = Rc::clone(&if_lost);
        self.run(machine, Pass::Delete, if_lost, cx, async move |daemon| {
            delete(daemon, confirmed, &told).await
        });
    }

    /// Why `pass` can't start on `machine` now, if it can't: a pass is under
    /// way there, though a delete takes the place of a check.
    fn blocked(&self, machine: &MachineId, pass: Pass) -> Option<WhyKept> {
        let Some(entry) = self.entry(machine) else {
            return Some(WhyKept::NotConnected);
        };
        match entry.running.as_ref().map(|running| running.pass) {
            None => None,
            Some(Pass::Check) if pass == Pass::Delete => None,
            Some(_) => Some(WhyKept::Busy),
        }
    }

    /// Runs `pass`, which `work` does, on `machine`, unless it is
    /// [`Self::blocked`].
    fn run(
        &mut self,
        machine: &MachineId,
        pass: Pass,
        if_lost: IfLost,
        cx: &mut Context<'_, Self>,
        work: impl AsyncFnOnce(Daemon) -> Answer + 'static,
    ) {
        if self.blocked(machine, pass).is_some() {
            return;
        }
        let id = self.asks + 1;
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        entry.running = Some(Running { pass, id, if_lost });
        let daemon = entry.daemon.clone();
        self.asks = id;
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            let answer = work(daemon).await;
            let _ = this.update(cx, |this, cx| this.answered(&machine, id, answer, cx));
        })
        .detach();
        cx.notify();
    }

    /// Shows what pass `id` on `machine` answered, if it is still the one
    /// under way.
    fn answered(
        &mut self,
        machine: &MachineId,
        id: u64,
        answer: Answer,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine).filter(|entry| {
            entry
                .running
                .as_ref()
                .is_some_and(|running| running.id == id)
        }) else {
            return;
        };
        let deletes = entry
            .running
            .take()
            .is_some_and(|running| running.pass == Pass::Delete);
        let before = entry.listing.folders_mut();
        let sizes = sizes(before);
        let names: HashSet<String> = before.iter().map(|folder| folder.name.clone()).collect();
        entry.listing = answer
            .listing
            .unwrap_or_else(|error| Listing::Failed(error.to_string().into()));
        // Sizes stay on screen while the daemon measures again, which a
        // delete, as it leaves the others as they were, takes no part in.
        let folders = entry.listing.folders_mut();
        size_folders(folders, &sizes);
        let unsized_left = folders.iter().any(|folder| folder.bytes.is_none());
        let added = folders.iter().any(|folder| !names.contains(&folder.name));
        entry.sizes = match entry.sizes {
            Sizes::Measuring { ask, again } => Sizes::Measuring {
                ask,
                again: again || !deletes || added,
            },
            Sizes::Known if deletes && !unsized_left => Sizes::Known,
            Sizes::Due | Sizes::Known => Sizes::Due,
        };
        let Deleted {
            gone,
            mut changed,
            kept,
        } = answer.deleted;
        for Deletable { folder, .. } in &mut changed {
            folder.bytes = folder.bytes.or_else(|| sizes.get(&folder.name).copied());
        }
        let listed: Option<HashSet<String>> = match &entry.listing {
            Listing::Listed {
                rows: Rows::Folders(folders),
                ..
            } => Some(folders.iter().map(|folder| folder.name.clone()).collect()),
            _ => None,
        };
        let others_kept = kept.len() - changed.len();
        self.keep(machine, kept);
        if let Some(listed) = listed {
            // One that is gone after all needs no reason, but for a failure,
            // which may say what is left of it.
            self.kept.retain(|(on, kept)| {
                on != machine
                    || kept.elsewhere
                    || matches!(kept.why, WhyKept::Failed(_))
                    || listed.contains(&kept.name)
            });
        }
        if !changed.is_empty() {
            cx.emit(ChangedSince {
                machine: machine.clone(),
                folders: changed,
                deleted: gone,
                kept: others_kept,
            });
        }
        cx.notify();
    }

    /// Whether `machine`'s folders are listed and yet to be measured.
    pub(crate) fn sizes_due(&self, machine: &MachineId) -> bool {
        !self.folders(machine).is_empty()
            && self
                .entry(machine)
                .is_some_and(|entry| entry.sizes == Sizes::Due)
    }

    /// Has `machine`'s daemon measure its folders, if [`Self::sizes_due`].
    /// If that fails, they show without sizes until the next check.
    pub(crate) fn measure(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if !self.sizes_due(machine) {
            return;
        }
        let asked = self.asks + 1;
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        entry.sizes = Sizes::Measuring {
            ask: asked,
            again: false,
        };
        let daemon = entry.daemon.clone();
        self.asks = asked;
        let id = machine.clone();
        cx.spawn(async move |this, cx| {
            let measured = daemon.worktree_folders(FolderSizes::Measured).await;
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.entry_mut(&id) else {
                    return;
                };
                entry.sizes = match entry.sizes {
                    Sizes::Measuring { ask, again } if ask == asked => {
                        if again {
                            Sizes::Due
                        } else {
                            Sizes::Known
                        }
                    }
                    _ => return,
                };
                // Sizes alone: what a delete loses is as the user last saw.
                let measured = measured.unwrap_or_default();
                size_folders(entry.listing.folders_mut(), &sizes(&measured));
                cx.notify();
            });
        })
        .detach();
    }
}

impl Listing {
    fn folders_mut(&mut self) -> &mut [WorktreeFolder] {
        match self {
            Self::Listed {
                rows: Rows::Folders(folders),
                ..
            } => folders,
            _ => &mut [],
        }
    }
}

/// The sizes of those of `folders` with one, by name.
fn sizes(folders: &[WorktreeFolder]) -> HashMap<String, u64> {
    folders
        .iter()
        .filter_map(|folder| Some((folder.name.clone(), folder.bytes?)))
        .collect()
}

/// Gives each of `folders` its size in `sizes`, if it is there.
fn size_folders(folders: &mut [WorktreeFolder], sizes: &HashMap<String, u64>) {
    for folder in folders {
        folder.bytes = sizes.get(&folder.name).copied().or(folder.bytes);
    }
}

/// What a pass came to.
struct Answer {
    /// The worktrees after it.
    listing: Result<Listing, DaemonError>,
    deleted: Deleted,
}

/// What a delete did.
#[derive(Default)]
struct Deleted {
    /// How many are gone, deleted now or before.
    gone: usize,
    /// Those that weren't as the user saw them, as they are now.
    changed: Vec<Deletable>,
    /// Every one that stays, those included.
    kept: Vec<Kept>,
}

async fn check(daemon: Daemon) -> Answer {
    let rows = if daemon.info().deletes_worktrees() {
        folders(&daemon).await.map(Rows::Folders)
    } else {
        daemon.check_worktrees().await.map(Rows::Reports)
    };
    Answer {
        listing: rows.map(|rows| Listing::Listed { rows, pruned: None }),
        deleted: Deleted::default(),
    }
}

/// Those of `folders` that a prune removes: the name of each, by its path.
fn merged(folders: &[WorktreeFolder]) -> HashMap<PathBuf, String> {
    folders
        .iter()
        .filter(|folder| {
            matches!(
                &folder.contents,
                WorktreeContents::Worktree {
                    verdict: WorktreeVerdict::Merged { .. },
                    ..
                }
            )
        })
        .map(|folder| (folder.path.clone(), folder.name.clone()))
        .collect()
}

/// Prunes, where the folders at `tried` were listed as merged before.
async fn prune(daemon: Daemon, mut tried: HashMap<PathBuf, String>) -> Answer {
    let mut deleted = Deleted::default();
    let listing = async {
        // Those reported merged are gone.
        let (removed, kept): (Vec<_>, Vec<_>) = daemon
            .prune_worktrees()
            .await?
            .into_iter()
            .partition(|report| matches!(report.verdict, WorktreeVerdict::Merged { .. }));
        let rows = if daemon.info().deletes_worktrees() {
            let folders = folders(&daemon).await;
            let after = folders.as_deref().unwrap_or_default();
            tried.extend(merged(after));
            deleted.kept = not_removed(kept, &tried, after);
            Rows::Folders(folders?)
        } else {
            Rows::Reports(kept)
        };
        Ok(Listing::Listed {
            rows,
            pruned: Some(removed.len()),
        })
    }
    .await;
    Answer { listing, deleted }
}

/// Those of `kept` that the prune tried to remove and couldn't, unless the
/// list after it, `folders`, says so itself. A prune also reports as failed
/// those it couldn't check, which it doesn't try to remove: they aren't in
/// `tried`.
fn not_removed(
    kept: Vec<ReportedWorktree>,
    tried: &HashMap<PathBuf, String>,
    folders: &[WorktreeFolder],
) -> Vec<Kept> {
    kept.into_iter()
        .filter_map(|report| {
            let name = tried.get(&report.worktree.path)?;
            let folder = folders
                .iter()
                .find(|folder| folder.path == report.worktree.path);
            let listed = match folder.map(|folder| &folder.contents) {
                Some(WorktreeContents::Worktree { verdict, .. }) => Some(verdict),
                _ => None,
            };
            let still_merged = matches!(listed, Some(WorktreeVerdict::Merged { .. }));
            let why = match report.verdict {
                WorktreeVerdict::Failed { error }
                    if !matches!(listed, Some(WorktreeVerdict::Failed { .. })) =>
                {
                    WhyKept::Failed(error)
                }
                // On Windows only the removal finds a process in it.
                WorktreeVerdict::Occupied if still_merged => {
                    WhyKept::Refused(WorktreeRefusal::Occupied)
                }
                WorktreeVerdict::InUse if still_merged => WhyKept::Refused(WorktreeRefusal::InUse),
                WorktreeVerdict::Locked if still_merged => {
                    WhyKept::Refused(WorktreeRefusal::Locked)
                }
                _ => return None,
            };
            Some(Kept {
                name: name.clone(),
                title: report.worktree.branch.into(),
                why,
                elsewhere: false,
            })
        })
        .collect()
}

/// Deletes `confirmed`, telling `told` what stays as soon as the daemon
/// answers: the list after it may take a while, or never come.
async fn delete(daemon: Daemon, confirmed: Vec<Confirmed>, told: &IfLost) -> Answer {
    let asked = confirmed.iter().map(|one| one.folder.clone()).collect();
    let results = daemon.delete_worktrees(asked).await;
    let answered = results.is_ok();
    let mut deleted = match results {
        Ok(results) => deleted(confirmed, results),
        Err(error) => {
            let why = match error {
                DaemonError::Closed => WhyKept::Unanswered,
                error => WhyKept::Failed(error.to_string()),
            };
            Deleted {
                kept: all_kept(&confirmed, &why),
                ..Deleted::default()
            }
        }
    };
    told.borrow_mut().clone_from(&deleted.kept);
    let folders = folders(&daemon).await;
    if let (false, Ok(folders)) = (answered, &folders) {
        // It may have deleted some before it failed as a whole.
        deleted
            .kept
            .retain(|kept| folders.iter().any(|folder| folder.name == kept.name));
    }
    Answer {
        listing: folders.map(|folders| Listing::Listed {
            rows: Rows::Folders(folders),
            pruned: None,
        }),
        deleted,
    }
}

/// All of `confirmed`, kept for the reason `why`.
fn all_kept(confirmed: &[Confirmed], why: &WhyKept) -> Vec<Kept> {
    confirmed
        .iter()
        .map(|one| Kept {
            name: one.folder.name.clone(),
            title: one.title.clone(),
            why: why.clone(),
            elsewhere: matches!(why, WhyKept::Moved),
        })
        .collect()
}

async fn folders(daemon: &Daemon) -> Result<Vec<WorktreeFolder>, DaemonError> {
    daemon.worktree_folders(FolderSizes::Omitted).await
}

/// What `results`, one for each of `confirmed` in order, say of the delete.
fn deleted(confirmed: Vec<Confirmed>, results: Vec<WorktreeDeleteResult>) -> Deleted {
    let mut all = Deleted::default();
    for (asked, result) in confirmed.into_iter().zip(results) {
        let why = match result.outcome {
            WorktreeDeleteOutcome::Deleted | WorktreeDeleteOutcome::Gone => {
                all.gone += 1;
                continue;
            }
            WorktreeDeleteOutcome::Changed { now } => match Deletable::of(&now) {
                Some(now) => {
                    all.changed.push(now);
                    WhyKept::Changed
                }
                None => WhyKept::Refused(match now.deletion {
                    WorktreeDeletion::Refused { why } => why,
                    _ => WorktreeRefusal::Unknown,
                }),
            },
            WorktreeDeleteOutcome::Refused { why } => WhyKept::Refused(why),
            WorktreeDeleteOutcome::Failed { error } => WhyKept::Failed(error),
            _ => WhyKept::Refused(WorktreeRefusal::Unknown),
        };
        all.kept.push(Kept {
            name: asked.folder.name,
            title: asked.title,
            why,
            elsewhere: false,
        });
    }
    all
}
