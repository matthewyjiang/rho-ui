//! Agent cards and the wake that delivers their results.

use rho_ui_core::{CallLink, ChildCall, Entry, Row, RunEnd, Wake};

use super::{index, TimelineRow, ToolState};

pub(super) fn child(entry: u32, child: &ChildCall) -> TimelineRow {
    let status = match child.result().map(|result| result.end) {
        Some(RunEnd::Done) => Some(ToolState::Done),
        Some(RunEnd::Failed) => Some(ToolState::Failed),
        Some(RunEnd::Stopped) => Some(ToolState::Cancelled),
        None if matches!(child.link(), CallLink::Subagent { .. }) => Some(ToolState::Running),
        None => None,
    };
    TimelineRow::Child {
        entry,
        label: child.label().to_owned(),
        status,
        result: child.result().and_then(|result| result.text.clone()),
    }
}

pub(super) fn wake(entry: u32, wake: &Wake, entries: &[Entry], above: &[Row]) -> TimelineRow {
    let labels: Vec<_> = wake
        .children(entries)
        .map(|child| child.label().to_owned())
        .collect();
    TimelineRow::Wake {
        entry,
        returned: index(labels.len()),
        explained: labels.is_empty() && super::explained(above, entries),
        labels,
    }
}
