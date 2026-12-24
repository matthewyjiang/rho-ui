//! A tool call's file changes as patches in git format, which is what diff
//! viewers read: from the whole texts in rho's content, or, as a replayed
//! call comes without those, from the diff rows of its card.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    path::{Path, PathBuf},
    time::Duration,
};

use rho_protocol::{
    display::{DiffRow, DiffRowKind},
    ToolContent as Wire,
};

use crate::{
    prompt::Image,
    session::{Deferred, ToolContent},
    tool_card::FilePatch,
};

/// How long one tool-card diff may take. It runs on the UI thread, in
/// [`crate::Session::apply`] and again for each diff an attach replays, and
/// Myers' diff can spin on two large texts that differ throughout. Past
/// this, similar stops matching lines and shows what it has not matched as
/// removed and added: a coarser patch, but still a correct one.
/// Measured with similar 2.7.0 in a release build: an ordinary edit (20
/// lines changed in 2,000) takes 0.45 ms and never comes near it, while a
/// 5,000-line rewrite took 228 ms and a 20,000-line one 3.6 s without it,
/// and about 52 ms with it.
const DIFF_DEADLINE: Duration = Duration::from_millis(50);

/// What a call did to one file, from the texts rho sent.
enum Change {
    Created {
        new: String,
    },
    Deleted {
        old: String,
    },
    Modified {
        old: String,
        new: String,
    },
    /// Moved here from `from`, with any edit the move made.
    Moved {
        from: PathBuf,
        old: String,
        new: String,
    },
}

/// A call's `content` as its card shows it, less its surface, which the
/// session places on its own.
///
/// rho reports a move as the source's deletion, the new file, and
/// [`Wire::Moved`] naming both: with both diffs there, the three show as one
/// patch that renames the file, where the new file was. A move without them
/// leaves the diffs as they are. A process the call started
/// ([`Wire::Terminal`]) shows in the background list, not here.
pub(crate) fn tool_contents(content: Vec<Wire>, workspace: Option<&Path>) -> Vec<ToolContent> {
    // Each move's source, to its new path.
    let mut moves: HashMap<PathBuf, PathBuf> = {
        let mut deleted = HashSet::new();
        let mut created = HashSet::new();
        for content in &content {
            if let Wire::Diff {
                path,
                old_text,
                deleted: gone,
                ..
            } = content
            {
                if *gone {
                    deleted.insert(path);
                } else if old_text.is_none() {
                    created.insert(path);
                }
            }
        }
        content
            .iter()
            .filter_map(|content| match content {
                Wire::Moved { from, path } if deleted.contains(from) && created.contains(path) => {
                    Some((from.clone(), path.clone()))
                }
                _ => None,
            })
            .collect()
    };
    // Each move's new path, to its source and the source's text.
    let mut sources: HashMap<PathBuf, (PathBuf, String)> = HashMap::new();
    let mut kept = Vec::new();
    for content in content {
        match content {
            Wire::Diff {
                path,
                old_text,
                new_text,
                deleted: true,
            } => {
                if let Some(to) = moves.remove(&path) {
                    sources.insert(to, (path, old_text.unwrap_or_default()));
                } else {
                    kept.push(Wire::Diff {
                        path,
                        old_text,
                        new_text,
                        deleted: true,
                    });
                }
            }
            content => kept.push(content),
        }
    }
    kept.into_iter()
        .filter_map(|content| match content {
            Wire::Text { text } => Some(ToolContent::Text(text)),
            Wire::Image { mime_type, data } => {
                Some(Image::from_wire(&mime_type, &data).map_or_else(
                    || ToolContent::Text(format!("[{mime_type} image this app can't show]")),
                    ToolContent::Image,
                ))
            }
            Wire::Diff {
                path,
                old_text,
                new_text,
                deleted,
            } => {
                let change = match (sources.remove(&path), old_text) {
                    (Some((from, old)), _) => Change::Moved {
                        from,
                        old,
                        new: new_text,
                    },
                    (None, old) if deleted => Change::Deleted {
                        old: old.unwrap_or_default(),
                    },
                    (None, Some(old)) => Change::Modified { old, new: new_text },
                    (None, None) => Change::Created { new: new_text },
                };
                let patch = git_patch(&path, &change, workspace);
                Some(ToolContent::Diff { path, patch })
            }
            Wire::Deferred(item) => Some(ToolContent::Deferred(Deferred::from_wire(item))),
            // A move, paired above or else shown by its diffs; a process,
            // which the background list shows; and what a newer rho sends.
            _ => None,
        })
        .collect()
}

/// `path` from the workspace, when it is in it.
pub(crate) fn shown_path<'a>(path: &'a Path, workspace: Option<&Path>) -> &'a Path {
    workspace
        .and_then(|workspace| path.strip_prefix(workspace).ok())
        .unwrap_or(path)
}

/// What turns `old` into `new`, two texts of the file at `path`, as a one-file
/// patch in git format.
#[must_use]
pub fn text_patch(path: &str, old: &str, new: &str) -> String {
    let change = Change::Modified {
        old: old.to_owned(),
        new: new.to_owned(),
    };
    git_patch(Path::new(path), &change, None)
}

/// `change` to the file at `path` as a one-file patch in git format, naming
/// files from the workspace when they are in it.
fn git_patch(path: &Path, change: &Change, workspace: Option<&Path>) -> String {
    let name = |path| {
        shown_path(path, workspace)
            .to_string_lossy()
            .trim_start_matches('/')
            .to_owned()
    };
    let (was, old, new) = match change {
        Change::Created { new } => (path, None, Some(new)),
        Change::Deleted { old } => (path, Some(old), None),
        Change::Modified { old, new } => (path, Some(old), Some(new)),
        Change::Moved { from, old, new } => (from.as_path(), Some(old), Some(new)),
    };
    let (was, is) = (name(was), name(path));
    let (before, after) = (format!("a/{was}"), format!("b/{is}"));
    let from = old.map_or("/dev/null", |_| before.as_str());
    let to = new.map_or("/dev/null", |_| after.as_str());
    let diff = similar::TextDiff::configure()
        .timeout(DIFF_DEADLINE)
        .diff_lines(
            old.map_or("", String::as_str),
            new.map_or("", String::as_str),
        );
    let hunks = diff.unified_diff().header(from, to).to_string();
    let rename = match change {
        Change::Moved { .. } => format!("rename from {was}\nrename to {is}\n"),
        _ => String::new(),
    };
    format!("diff --git {before} {after}\n{rename}{hunks}")
}

/// The files in a card's diff `rows`, each as a patch. A row of kind `File`
/// starts a file; rows with none before them change the file `lone` names.
/// Rows that name no file or carry no line numbers are left out.
///
/// rho's rows don't say whether a file is new, gone or moved, so every
/// patch edits the file at its path.
pub(crate) fn card_patches(rows: &[DiffRow], lone: Option<&str>) -> Vec<FilePatch> {
    rows.chunk_by(|_, next| next.kind != DiffRowKind::File)
        .filter_map(|section| {
            let (path, rows) = match section {
                [head, rows @ ..] if head.kind == DiffRowKind::File => (head.text.as_str(), rows),
                rows => (lone?, rows),
            };
            Some(FilePatch {
                path: PathBuf::from(path),
                patch: rows_patch(path, rows)?,
            })
        })
        .collect()
}

/// A run of diff rows with no lines left out between them, and where it
/// starts in the old and the new file.
struct Hunk {
    old: u64,
    new: u64,
    old_len: u64,
    new_len: u64,
    lines: String,
}

/// One file's diff `rows` as a patch; `None` if they hold no line, or one
/// without its number.
///
/// A row counts its line in one of the two files: the old one if removed,
/// else the new one. The lines added and removed before it give the other.
fn rows_patch(file: &str, rows: &[DiffRow]) -> Option<String> {
    let mut hunks: Vec<Hunk> = Vec::new();
    let (mut added, mut removed) = (0_u64, 0_u64);
    let mut gap = true;
    for row in rows {
        let sign = match row.kind {
            DiffRowKind::Context => ' ',
            DiffRowKind::Added => '+',
            DiffRowKind::Removed => '-',
            _ => {
                gap = true;
                continue;
            }
        };
        let line = u64::from(row.line?);
        let (old, new) = if row.kind == DiffRowKind::Removed {
            (line, (line + added).checked_sub(removed)?)
        } else {
            ((line + removed).checked_sub(added)?, line)
        };
        gap |= hunks
            .last()
            .is_some_and(|last| (last.old + last.old_len, last.new + last.new_len) != (old, new));
        if gap {
            hunks.push(Hunk {
                old,
                new,
                old_len: 0,
                new_len: 0,
                lines: String::new(),
            });
            gap = false;
        }
        let hunk = hunks.last_mut()?;
        hunk.lines.push(sign);
        hunk.lines.push_str(&row.text);
        hunk.lines.push('\n');
        if row.kind != DiffRowKind::Added {
            hunk.old_len += 1;
        }
        if row.kind != DiffRowKind::Removed {
            hunk.new_len += 1;
        }
        added += u64::from(row.kind == DiffRowKind::Added);
        removed += u64::from(row.kind == DiffRowKind::Removed);
    }
    if hunks.is_empty() {
        return None;
    }
    let file = file.trim_start_matches('/');
    let mut patch = format!("diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n");
    for hunk in &hunks {
        // A side without lines names the line before it.
        let start = |line: u64, len: u64| {
            if len == 0 {
                line.saturating_sub(1)
            } else {
                line
            }
        };
        // Writing to a `String` can't fail.
        let _ = writeln!(
            patch,
            "@@ -{},{} +{},{} @@",
            start(hunk.old, hunk.old_len),
            hunk.old_len,
            start(hunk.new, hunk.new_len),
            hunk.new_len,
        );
        patch.push_str(&hunk.lines);
    }
    Some(patch)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card's rows give each side's line numbers though they carry only
    /// one, over gaps, in several files, and from a file's first line.
    /// What can't be placed is left out rather than guessed.
    #[test]
    fn card_rows_become_patches() {
        use DiffRowKind::{Added, Context, Meta, Removed, Skip};
        let row = |kind, line, text| DiffRow::new(kind, Some(line), text);
        let skip = || DiffRow::new(Skip, None, "⋯");
        let edit = |file: &str, hunks: &str| {
            format!("diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n{hunks}")
        };
        let two_hunks = [
            row(Context, 4, "a"),
            row(Removed, 5, "b"),
            row(Added, 5, "B"),
            row(Added, 6, "-- c"),
            row(Context, 7, "d"),
            skip(),
            row(Removed, 40, "x"),
            row(Context, 41, "y"),
        ];
        let two_hunks_patch = "@@ -4,3 +4,4 @@\n a\n-b\n+B\n+-- c\n d\n@@ -40,2 +41,1 @@\n-x\n y\n";
        let mut two_files = vec![DiffRow::file_header("a.rs", Some((2, 2)))];
        two_files.extend(two_hunks.clone());
        two_files.push(DiffRow::file_header("new.rs", None));
        two_files.push(row(Added, 1, "fresh"));

        let cases = [
            (
                "two hunks",
                two_hunks.to_vec(),
                Some("a.rs"),
                vec![("a.rs", edit("a.rs", two_hunks_patch))],
            ),
            (
                "two files",
                two_files,
                None,
                vec![
                    ("a.rs", edit("a.rs", two_hunks_patch)),
                    ("new.rs", edit("new.rs", "@@ -0,0 +1,1 @@\n+fresh\n")),
                ],
            ),
            (
                "a gap no row marks, outside the workspace",
                vec![row(Added, 1, "a"), row(Added, 9, "b")],
                Some("/etc/x"),
                vec![(
                    "/etc/x",
                    edit("etc/x", "@@ -0,0 +1,1 @@\n+a\n@@ -7,0 +9,1 @@\n+b\n"),
                )],
            ),
            ("no file named", two_hunks.to_vec(), None, vec![]),
            (
                "no line numbers",
                vec![DiffRow::new(Added, None, "a")],
                Some("a.rs"),
                vec![],
            ),
            (
                "no lines",
                vec![DiffRow::new(Meta, None, "a remark")],
                Some("a.rs"),
                vec![],
            ),
        ];
        for (name, rows, lone, want) in cases {
            let want: Vec<FilePatch> = want
                .into_iter()
                .map(|(file, patch)| FilePatch {
                    path: PathBuf::from(file),
                    patch,
                })
                .collect();
            assert_eq!(card_patches(&rows, lone), want, "{name}");
        }
    }
}
