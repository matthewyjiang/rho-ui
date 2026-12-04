//! A tool call's content as rho-ui shows it: rho's content, with each file
//! change as a patch in git format, which is what diff viewers read.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use rho_protocol::ToolContent as Wire;

use crate::{
    prompt::Image,
    session::{Deferred, ToolContent},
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

/// `change` to the file at `path` as a one-file patch in git format, naming
/// files from the workspace when they are in it.
fn git_patch(path: &Path, change: &Change, workspace: Option<&Path>) -> String {
    let name = |path: &Path| {
        let shown = workspace
            .and_then(|workspace| path.strip_prefix(workspace).ok())
            .unwrap_or(path);
        shown.to_string_lossy().trim_start_matches('/').to_owned()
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
