//! How the page and its dialog say what deleting worktree folders loses.
//! Commits on a branch are never said to be lost, nor a detached worktree's
//! kept.

use std::path::Path;

use gpui_kit::SharedString;
use rho_ui_core::WorktreeRefusal;

use crate::{
    confirm::{ListedLoss, ListedLosses},
    time,
    words::{counted, listed, size},
    worktrees::{Deletable, Files, Kept, Loss, WhyKept},
};

/// What a delete can't avoid taking, or give back.
const NOTE: &str = "Files git ignores, such as build output and .env files, are deleted too. \
    Reopening a session makes its worktree again from its branch, without what was lost.";

/// Why the dialog asks.
#[derive(Clone, Copy)]
pub(super) enum Asking {
    /// The user picked these.
    Picked,
    /// They changed after the user confirmed them, so they are still there;
    /// `deleted` others are gone, and `kept` stay for another reason.
    Changed { deleted: usize, kept: usize },
}

/// A folder to ask about, under its title on the page.
pub(super) struct Asked {
    pub(super) title: SharedString,
    pub(super) folder: Deletable,
}

/// The question whether to delete `asked`, which it puts in the order it
/// lists them: what loses most first.
pub(super) fn question(asked: &mut [Asked], asking: Asking, now: i64) -> ListedLosses {
    asked.sort_by_key(|one| std::cmp::Reverse(one.folder.loss.weight()));
    let leftovers = asked
        .iter()
        .filter(|one| matches!(one.folder.loss, Loss::Leftover { .. }))
        .count();
    let one = if leftovers == 0 { "worktree" } else { "folder" };
    let all = counted(u64::try_from(asked.len()).unwrap_or(u64::MAX), one);
    let single = asked.len() == 1;
    let (title, consequence) = match asking {
        Asking::Picked => (
            if single {
                format!("Delete this {one}?")
            } else {
                format!("Delete {all}?")
            },
            in_all(asked, leftovers),
        ),
        Asking::Changed { deleted, kept } => (
            format!("{all} changed since you looked"),
            others(asked.len(), deleted, kept),
        ),
    };
    let confirm = if single {
        format!("Delete {one}")
    } else {
        format!("Delete {all}")
    };
    ListedLosses {
        title: title.into(),
        consequence: consequence.into(),
        items: asked.iter().map(|one| item(one, now)).collect(),
        note: (leftovers < asked.len()).then(|| NOTE.into()),
        confirm: confirm.into(),
    }
}

/// What deleting `asked`, `leftovers` of them no worktrees, loses and frees
/// in all.
fn in_all(asked: &[Asked], leftovers: usize) -> String {
    let (mut files, mut commits, mut left) = (Files::default(), 0, 0);
    for one in asked {
        match &one.folder.loss {
            Loss::Branch { files: its, .. } => files = files.and(*its),
            Loss::Detached {
                files: its, lost, ..
            } => {
                files = files.and(*its);
                commits += lost;
            }
            Loss::Leftover { files } => left += files,
        }
    }
    let lost = pieces(&[
        (files.changed, "changed file"),
        (files.untracked, "untracked file"),
        (left, "leftover file"),
        (commits, "commit"),
    ]);
    let lost = if !lost.is_empty() {
        format!("Lost for good: {}.", listed(&lost))
    } else if leftovers < asked.len() {
        "Nothing uncommitted.".to_owned()
    } else if leftovers == 1 {
        "It is empty.".to_owned()
    } else {
        "They are empty.".to_owned()
    };
    // Only once every size is known: a part would read as the whole.
    let bytes: Option<u64> = asked.iter().map(|one| one.folder.folder.bytes).sum();
    match bytes {
        Some(bytes @ 1..) => format!("{lost} Frees {}.", size(bytes)),
        _ => lost,
    }
}

/// What became of the others confirmed with `changed` folders.
fn others(changed: usize, deleted: usize, kept: usize) -> String {
    let these = if changed == 1 { "This one" } else { "These" };
    let were = if changed == 1 { "was" } else { "were" };
    match (deleted, kept) {
        (0, _) => format!("{these} {were} not deleted."),
        (1, 0) => format!("The other one is deleted. {these} {were} not."),
        (_, 0) => format!("The other {deleted} are deleted. {these} {were} not."),
        (1, _) => format!("1 other is deleted. {these} {were} not."),
        _ => format!("{deleted} others are deleted. {these} {were} not."),
    }
}

fn item(asked: &Asked, now: i64) -> ListedLoss {
    let folder = &asked.folder.folder;
    let used = folder.used_at.map(|at| used_ago(at, now));
    let facts: Vec<String> = used.into_iter().chain(folder.bytes.map(size)).collect();
    let loses = loses(&asked.folder.loss);
    let keeps = keeps(&asked.folder.loss);
    let keeps = match (&loses, &asked.folder.loss) {
        (Some(_), _) => keeps,
        (None, Loss::Leftover { .. }) => format!("Empty. {keeps}"),
        (None, _) => format!("Nothing uncommitted. {keeps}"),
    };
    ListedLoss {
        title: asked.title.clone(),
        facts: facts.join(" · ").into(),
        loses: loses.map(Into::into),
        keeps: keeps.into(),
    }
}

/// What of `loss` is lost for good, if anything is.
fn loses(loss: &Loss) -> Option<String> {
    let gone = match loss {
        Loss::Branch { files, .. } | Loss::Detached { files, lost: 0, .. } => files_of(*files)?,
        Loss::Detached { files, lost, .. } => {
            let mut things = pieces(&[
                (files.changed, "changed file"),
                (files.untracked, "untracked file"),
            ]);
            let are = if *lost == 1 { "is" } else { "are" };
            let commits = counted(*lost, "commit");
            things.push(format!("{commits} that {are} on no branch").into());
            listed(&things)
        }
        Loss::Leftover { files: 0 } => return None,
        Loss::Leftover { files } => counted(*files, "file"),
    };
    Some(format!("Loses {gone}"))
}

/// What of `loss` stays.
fn keeps(loss: &Loss) -> String {
    match loss {
        Loss::Branch {
            name, commits: 0, ..
        } => format!("Keeps branch {name}"),
        Loss::Branch { name, commits, .. } => format!(
            "Keeps branch {name}, with {} found nowhere else",
            counted(*commits, "commit")
        ),
        Loss::Detached {
            commit, lost: 0, ..
        } => format!("Detached at {}", short(commit)),
        Loss::Detached { lost: 1, .. } => "Detached, so there is no branch to keep it".to_owned(),
        Loss::Detached { .. } => "Detached, so there is no branch to keep them".to_owned(),
        Loss::Leftover { .. } => NO_WORKTREE.to_owned(),
    }
}

/// What a leftover folder is.
pub(super) const NO_WORKTREE: &str = "No longer a git worktree";

/// The line under a row saying what `loss` is, if there is anything to say.
pub(super) fn row_line(loss: &Loss) -> Option<String> {
    let (files, commits) = match loss {
        Loss::Branch { files, commits, .. } => (files_of(*files), (*commits, "only on its branch")),
        Loss::Detached { files, lost, .. } => (files_of(*files), (*lost, "on no branch")),
        Loss::Leftover { files } => {
            let files = (*files > 0).then(|| counted(*files, "file"));
            (files, (0, ""))
        }
    };
    let commits = match commits {
        (0, _) => None,
        (count, place) => Some(format!("{} {place}", counted(count, "commit"))),
    };
    let parts: Vec<String> = files.into_iter().chain(commits).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// `files` in a few words: "3 changed and 2 untracked files".
fn files_of(files: Files) -> Option<String> {
    match (files.changed, files.untracked) {
        (0, 0) => None,
        (changed, 0) => Some(counted(changed, "changed file")),
        (0, untracked) => Some(counted(untracked, "untracked file")),
        (changed, untracked) => Some(format!(
            "{changed} changed and {}",
            counted(untracked, "untracked file")
        )),
    }
}

/// Each of `counts` there are any of, counted.
fn pieces(counts: &[(u64, &str)]) -> Vec<SharedString> {
    counts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, one)| counted(*count, one).into())
        .collect()
}

/// Why a folder the user confirmed deleting is still there, or part of it.
pub(super) fn kept(kept: &Kept) -> String {
    let why = match &kept.why {
        // It may say that the folder is deleted but for some of its files.
        WhyKept::Failed(error) => return format!("Problem deleting {}: {error}", kept.title),
        WhyKept::Unanswered => return format!("Connection lost while deleting {}", kept.title),
        WhyKept::NotConnected => "Rho wasn't connected".to_owned(),
        WhyKept::Moved => "the machine's settings changed".to_owned(),
        WhyKept::Busy => "Rho was still removing others".to_owned(),
        WhyKept::Changed => "it changed since you looked".to_owned(),
        WhyKept::Refused(why) => match why {
            WorktreeRefusal::InUse => "a session is using it".to_owned(),
            WorktreeRefusal::Occupied => "a process is using it".to_owned(),
            WorktreeRefusal::Locked => "git has it locked".to_owned(),
            WorktreeRefusal::HoldsRepository { path } if path == Path::new(".") => {
                "it is a git repository of its own".to_owned()
            }
            WorktreeRefusal::HoldsRepository { path } => {
                format!("it holds another git repository, {}", path.display())
            }
            WorktreeRefusal::NotOurs => "it isn't a folder Rho made".to_owned(),
            WorktreeRefusal::Unreadable { error } => error.clone(),
            _ => "Rho kept it".to_owned(),
        },
    };
    format!("Couldn't delete {}: {why}", kept.title)
}

/// How long before `now` `at` was, both Unix times.
pub(super) fn used_ago(at: u64, now: i64) -> String {
    time::ago(now - i64::try_from(at).unwrap_or(i64::MAX))
}

/// `commit` as short as git shows one in a big repository.
pub(super) fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A branch keeps its commits and a detached worktree loses them, in the
    /// row and in the dialog, whatever files go with them.
    #[test]
    fn commits_are_lost_only_without_a_branch() {
        let files = |changed, untracked| Files { changed, untracked };
        let branch = |files, commits| Loss::Branch {
            name: "rho/a".to_owned(),
            files,
            commits,
        };
        let detached = |files, lost| Loss::Detached {
            commit: "7e02c4b91d55aa".to_owned(),
            files,
            lost,
        };
        for (loss, row, loses_, keeps_) in [
            (
                branch(files(3, 2), 4),
                Some("3 changed and 2 untracked files · 4 commits only on its branch"),
                Some("Loses 3 changed and 2 untracked files"),
                "Keeps branch rho/a, with 4 commits found nowhere else",
            ),
            (
                branch(files(0, 0), 1),
                Some("1 commit only on its branch"),
                None,
                "Keeps branch rho/a, with 1 commit found nowhere else",
            ),
            (branch(files(0, 0), 0), None, None, "Keeps branch rho/a"),
            (
                detached(files(1, 0), 2),
                Some("1 changed file · 2 commits on no branch"),
                Some("Loses 1 changed file and 2 commits that are on no branch"),
                "Detached, so there is no branch to keep them",
            ),
            (
                detached(files(1, 1), 1),
                Some("1 changed and 1 untracked file · 1 commit on no branch"),
                Some("Loses 1 changed file, 1 untracked file and 1 commit that is on no branch"),
                "Detached, so there is no branch to keep it",
            ),
            (
                detached(files(0, 5), 0),
                Some("5 untracked files"),
                Some("Loses 5 untracked files"),
                "Detached at 7e02c4b91d55",
            ),
        ] {
            assert_eq!(row_line(&loss).as_deref(), row, "{loss:?}");
            assert_eq!(loses(&loss).as_deref(), loses_, "{loss:?}");
            assert_eq!(keeps(&loss), keeps_, "{loss:?}");
        }
    }
}
