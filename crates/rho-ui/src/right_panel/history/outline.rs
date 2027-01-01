//! Newest first within each branch. Reversing the whole outline instead
//! would put a branch above the message it split from.

use crate::words::counted;
use chrono::{DateTime, Local, NaiveDate};
use rho_ui_core::{SessionTree, TreeNodeId, TreePromptSource, TreeRow, TreeRowContent};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Group {
    Branch(TreeNodeId),
    Messages(TreeNodeId),
}

pub(super) enum Line {
    Day(NaiveDate, usize),
    Fold {
        group: Group,
        label: String,
        indent: usize,
    },
    Entry {
        id: TreeNodeId,
        indent: usize,
    },
}

impl Line {
    pub(super) fn indent(&self) -> usize {
        match self {
            Self::Day(_, indent) | Self::Fold { indent, .. } | Self::Entry { indent, .. } => {
                *indent
            }
        }
    }

    pub(super) fn entry(&self) -> Option<&TreeNodeId> {
        match self {
            Self::Entry { id, .. } => Some(id),
            _ => None,
        }
    }
}

pub(super) fn time(row: TreeRow<'_>) -> Option<DateTime<Local>> {
    let millis = i64::try_from(row.wire().saved_at?).ok()?;
    Some(DateTime::from_timestamp_millis(millis)?.with_timezone(&Local))
}

pub(super) fn quiet(row: TreeRow<'_>) -> Option<TreePromptSource> {
    row.prompt()?.source.filter(|source| {
        matches!(
            source,
            TreePromptSource::Agent | TreePromptSource::Automatic
        )
    })
}

#[derive(Default)]
struct Path<'a> {
    entries: Vec<Entry<'a>>,
    roots: Vec<usize>,
}

struct Entry<'a> {
    row: TreeRow<'a>,
    indent: usize,
    forks: Vec<usize>,
}

/// Each path owns its turns and points to its alternatives by index. A
/// compaction leaves its forks on the preceding visible turn.
fn paths(tree: &SessionTree) -> Vec<Path<'_>> {
    let mut paths = vec![Path::default()];
    let mut at = vec![0usize];
    for item in tree.outline() {
        if item.branches {
            at.truncate(item.indent);
            let next = paths.len();
            let parent = &mut paths[*at.last().expect("a branch has a parent")];
            if let Some(entry) = parent.entries.last_mut() {
                entry.forks.push(next);
            } else {
                parent.roots.push(next);
            }
            paths.push(Path::default());
            at.push(next);
        }
        let row = item.row;
        if row.is_turn() || matches!(row.wire().content, TreeRowContent::Handoff { .. }) {
            paths[at[item.indent]].entries.push(Entry {
                row,
                indent: item.indent,
                forks: Vec::new(),
            });
        }
    }
    paths
}

pub(super) fn lines(tree: &SessionTree, expanded: &HashSet<Group>, query: &str) -> Vec<Line> {
    let paths = paths(tree);
    // A search opens every matching path, including its parent forks, but
    // does not change the folds the user will return to.
    let searching = !query.is_empty();
    let mut rendered: Vec<Vec<Line>> = (0..paths.len()).map(|_| Vec::new()).collect();
    for ix in (0..paths.len()).rev() {
        let path = &paths[ix];
        let indent = path.entries.first().map_or(0, |entry| entry.indent);
        let mut result = Vec::new();
        let mut entries = path.entries.iter().rev().peekable();
        while let Some(first) = entries.next() {
            let row = first.row;
            let matches = !searching
                || row
                    .prompt()
                    .is_some_and(|p| p.text.to_lowercase().contains(query));
            let date = time(row).map(|at| at.date_naive());
            if matches {
                let mut group = vec![row];
                if let Some(kind) = quiet(row).filter(|_| !searching && first.forks.is_empty()) {
                    while let Some(next) = entries.next_if(|e| {
                        e.forks.is_empty()
                            && quiet(e.row) == Some(kind)
                            && time(e.row).map(|at| at.date_naive()) == date
                    }) {
                        group.push(next.row);
                    }
                    if group.len() > 1 {
                        let key =
                            Group::Messages(group.last().expect("nonempty group").id().clone());
                        let label = if kind == TreePromptSource::Automatic {
                            counted(group.len(), "automatic message")
                        } else {
                            format!("{} messages from other agents", group.len())
                        };
                        let open = expanded.contains(&key);
                        result.push(Line::Fold {
                            group: key,
                            label,
                            indent,
                        });
                        if !open {
                            continue;
                        }
                    }
                }
                result.extend(group.into_iter().map(|r| Line::Entry {
                    id: r.id().clone(),
                    indent,
                }));
            }
            for &branch in &first.forks {
                result.append(&mut rendered[branch]);
            }
        }
        for &branch in &path.roots {
            result.append(&mut rendered[branch]);
        }
        if ix != 0 && !result.is_empty() {
            if let Some(first) = path.entries.first() {
                let group = Group::Branch(first.row.id().clone());
                if !searching && !expanded.contains(&group) {
                    result.clear();
                }
                let label = format!("Other branch · {}", super::title(first.row));
                result.insert(
                    0,
                    Line::Fold {
                        group,
                        label,
                        indent: indent.saturating_sub(1),
                    },
                );
            }
        }
        rendered[ix] = result;
    }
    with_days(tree, std::mem::take(&mut rendered[0]))
}

/// A day spans adjacent branches too. Only an entry or message group
/// starts one, never the control that opens a branch.
fn with_days(tree: &SessionTree, rows: Vec<Line>) -> Vec<Line> {
    let mut lines = Vec::with_capacity(rows.len());
    let mut day = None;
    for row in rows {
        let id = match &row {
            Line::Entry { id, .. }
            | Line::Fold {
                group: Group::Messages(id),
                ..
            } => Some(id),
            _ => None,
        };
        if let Some(date) = id
            .and_then(|id| tree.row(id))
            .and_then(time)
            .map(|at| at.date_naive())
        {
            if day != Some(date) {
                lines.push(Line::Day(date, row.indent()));
                day = Some(date);
            }
        }
        lines.push(row);
    }
    lines
}
