//! How a UI says things, for any UI over rho-ui-core: a transcript's work
//! step in one line and what it shows open, and a duration in words, as
//! how long a turn took or something has run. Each is plain text or a
//! decision; the UI picks the widgets.

use std::time::Duration;

use crate::{Deferred, OutputKind, Step, ToolBody, ToolCall, ToolContent, ToolFact, ToolKind};

/// A step in one line; a thought shows its first line.
#[must_use]
pub fn step_label(step: Step<'_>) -> String {
    match step {
        Step::Thought(thought) => {
            let line = crate::thought_line(thought.text());
            if line.is_empty() {
                "Thinking".to_owned()
            } else {
                line
            }
        }
        Step::Tool(tool) if tool.label().trim().is_empty() => "Tool call".to_owned(),
        // A UI that truncates cuts a line too wide, not a line break, so a
        // label over several lines (a heredoc) is cut here, marked the same
        // way.
        Step::Tool(tool) => match tool.label().trim().split_once('\n') {
            Some((first, _)) => format!("{}…", first.trim_end()),
            None => tool.label().trim().to_owned(),
        },
    }
}

/// A tool's whole label, for its details, when its line may cut it short:
/// a command, which is often wider than the line, or any label over one line.
#[must_use]
pub fn full_title(tool: &ToolCall) -> Option<&str> {
    let title = tool.label().trim();
    (!title.is_empty() && (tool.kind() == ToolKind::Execute || title.contains('\n')))
        .then_some(title)
}

/// Whether `tool`'s step, opened, would show anything beyond images: its
/// card's body or notes, its text, its [`full_title`], its
/// [`shown_deferred`] items, or a diff.
#[must_use]
pub fn has_details(tool: &ToolCall) -> bool {
    let shown = match tool.card() {
        Some(card) => {
            *card.body() != ToolBody::None
                || card
                    .facts()
                    .iter()
                    .any(|fact| matches!(fact, ToolFact::Note(_) | ToolFact::Error(_)))
        }
        None => tool
            .content()
            .iter()
            .any(|content| matches!(content, ToolContent::Text(_))),
    };
    shown
        || full_title(tool).is_some()
        || shown_deferred(tool).next().is_some()
        || tool
            .content()
            .iter()
            .any(|content| matches!(content, ToolContent::Diff { .. }))
}

/// The deferred items of `tool` its open step shows, to fetch as it opens:
/// a call with a card shows the card's text rather than its content's, so
/// its text isn't fetched.
pub fn shown_deferred(tool: &ToolCall) -> impl Iterator<Item = &Deferred> {
    let carded = tool.card().is_some();
    tool.content()
        .iter()
        .filter_map(move |content| match content {
            ToolContent::Deferred(deferred) if !(carded && deferred.kind() == OutputKind::Text) => {
                Some(deferred)
            }
            _ => None,
        })
}

/// How long a turn took, as T3 Code writes it: "850ms", "4.2s", "38s",
/// "1m 20s", "2h 5m".
#[must_use]
pub fn took(duration: Duration) -> String {
    let millis = duration.as_millis();
    if millis < 1_000 {
        return format!("{}ms", millis.max(1));
    }
    if millis < 10_000 {
        // Tenths of a second, rounded half up: 4_250 ms is "4.3s".
        let tenths = (millis + 50) / 100;
        return format!("{}.{}s", tenths / 10, tenths % 10);
    }
    // Round before choosing units, so 59.5 s never reads "60s".
    hms((millis + 500) / 1_000)
}

/// How long something running has run, in whole seconds so it ticks once
/// a second: "0s", "38s", "1m 20s". It reads as [`took`] from 10 s on.
#[must_use]
pub fn running(duration: Duration) -> String {
    hms(u128::from(duration.as_secs()))
}

/// "38s", "1m 20s", "2h 5m": units with nothing in them are left out.
fn hms(seconds: u128) -> String {
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let parts = [
        (seconds / 3_600, "h"),
        (seconds % 3_600 / 60, "m"),
        (seconds % 60, "s"),
    ];
    parts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, unit)| format!("{count}{unit}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_lengths_read_like_t3_code() {
        let ms = Duration::from_millis;
        assert_eq!(took(ms(0)), "1ms");
        assert_eq!(took(ms(4_250)), "4.3s");
        assert_eq!(took(ms(59_400)), "59s");
        assert_eq!(took(ms(59_600)), "1m");
        assert_eq!(took(ms(80_000)), "1m 20s");
        assert_eq!(took(ms(7_500_000)), "2h 5m");
    }

    #[test]
    fn a_running_turn_ticks_in_whole_seconds() {
        let ms = Duration::from_millis;
        assert_eq!(running(ms(400)), "0s");
        assert_eq!(running(ms(4_900)), "4s");
        assert_eq!(running(ms(80_999)), "1m 20s");
    }
}
