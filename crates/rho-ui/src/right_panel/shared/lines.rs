//! How the keyboard walks the lines of the Shared tab.

use chrono::NaiveDate;
use rho_ui_core::shared::{lines::Line, SharedKey};

/// What of a line the keyboard goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RowId {
    Item(SharedKey),
    More(NaiveDate),
}

/// What of `line` the keyboard goes to.
pub(super) fn rows(line: &Line) -> Vec<RowId> {
    match line {
        Line::Day(..) | Line::Older => Vec::new(),
        Line::Tiles(_, items) => {
            let keys = items.iter().map(|item| item.key.clone());
            keys.map(RowId::Item).collect()
        }
        Line::Row(_, item) => vec![RowId::Item(item.key.clone())],
        Line::More(day, _) => vec![RowId::More(*day)],
    }
}

/// A way the arrows go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// Where the arrow `way` goes from `at`: up and down by lines, keeping its
/// place among pictures side by side, left and right between those.
pub(super) fn step(lines: &[Line], at: &RowId, way: Way) -> Option<RowId> {
    let rows: Vec<Vec<RowId>> = lines.iter().map(self::rows).collect();
    let (line, column) = rows.iter().enumerate().find_map(|(line, rows)| {
        let column = rows.iter().position(|row| row == at)?;
        Some((line, column))
    })?;
    let in_line = |rows: &Vec<RowId>| rows.get(column).or(rows.last()).cloned();
    match way {
        Way::Up => rows[..line].iter().rev().find_map(in_line),
        Way::Down => rows[line + 1..].iter().find_map(in_line),
        Way::Left => column.checked_sub(1).map(|at| rows[line][at].clone()),
        Way::Right => rows[line].get(column + 1).cloned(),
    }
}

#[cfg(test)]
#[path = "lines_tests.rs"]
mod tests;
