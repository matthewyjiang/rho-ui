//! How a UI says things, for any UI over rho-ui-core: a transcript's work
//! step in one line and what it shows open, and a duration in words, as
//! how long a turn took or something has run. Each is plain text or a
//! decision; the UI picks the widgets.

use std::{path::Path, time::Duration};

use crate::{
    Deferred, OutputKind, Step, ToolBody, ToolCall, ToolCard, ToolContent, ToolFact, ToolKind,
};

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
/// card's body or notes, its [`shown_texts`], its [`full_title`], its
/// [`shown_deferred`] items, or its [`shown_patches`].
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
        None => shown_texts(tool).next().is_some(),
    };
    shown
        || full_title(tool).is_some()
        || shown_deferred(tool).next().is_some()
        || shown_patches(tool).next().is_some()
}

/// The files `tool` changed, each with its change as a patch in git format,
/// in order: from its content, or, where that has no diff, not even a
/// deferred one, from its card. A replayed call's content has none.
pub fn shown_patches(tool: &ToolCall) -> impl Iterator<Item = (&Path, &str)> {
    let whole = tool.content().iter().any(|content| match content {
        ToolContent::Diff { .. } => true,
        ToolContent::Deferred(deferred) => deferred.kind() == OutputKind::Diff,
        ToolContent::Text(_) | ToolContent::Image(_) => false,
    });
    let from_card = match tool.card().map(ToolCard::body) {
        Some(ToolBody::Diff(files)) if !whole => files.as_slice(),
        _ => &[],
    };
    tool.content()
        .iter()
        .filter_map(|content| match content {
            ToolContent::Diff { path, patch } => Some((path.as_path(), patch.as_str())),
            ToolContent::Text(_) | ToolContent::Image(_) | ToolContent::Deferred(_) => None,
        })
        .chain(
            from_card
                .iter()
                .map(|file| (file.path.as_path(), file.patch.as_str())),
        )
}

/// The text outputs of `tool` its open step shows, in order: a call
/// without a card shows its text content, as the model read it, with a
/// line in place of an image this app can't show, and a deferred text
/// joins them once fetched ([`shown_deferred`]). A call with a card shows
/// the card's body instead, so this gives none for one.
pub fn shown_texts(tool: &ToolCall) -> impl Iterator<Item = &str> {
    let content = if tool.card().is_some() {
        &[][..]
    } else {
        tool.content()
    };
    content.iter().filter_map(|content| match content {
        ToolContent::Text(text) => Some(text.as_str()),
        ToolContent::Diff { .. } | ToolContent::Image(_) | ToolContent::Deferred(_) => None,
    })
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

/// How long something took, as T3 Code writes it: "850ms", "4.2s", "38s",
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

/// How long something ran or has run, in whole seconds, so it ticks once
/// a second while it runs: "0s", "38s", "1m 20s". It reads as [`took`]
/// from 10 s on.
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
    use serde_json::json;

    use super::*;
    use crate::{Entry, Session, SessionId, SessionUpdate};

    /// A finished call whose content is `content`, with `display`.
    fn call(content: &serde_json::Value, display: Option<&serde_json::Value>) -> ToolCall {
        let mut session = Session::following(SessionId::from("s"));
        let event = json!({"type": "tool_call", "id": "t", "title": "x", "kind": "other",
            "status": "completed", "content": content, "display": display});
        session.apply(SessionUpdate {
            seq: rho_protocol::Seq(0),
            event: serde_json::from_value(event).expect("a valid event"),
            at: None,
            notification: None,
            after_entry: None,
            about: None,
            origin: None,
        });
        match session.entries() {
            [Entry::Tool(tool)] => (**tool).clone(),
            other => panic!("one call: {other:?}"),
        }
    }

    /// A call without a card shows its texts, in order, and nothing else of
    /// its content; a call with a card shows the card, not its raw text.
    #[test]
    fn only_a_call_without_a_card_shows_its_texts() {
        let content = json!([{"type": "text", "text": "first"},
            {"type": "diff", "path": "/w/a", "old_text": "a", "new_text": "b"},
            {"type": "text", "text": "second"}]);
        let card = json!({"card": {"status": "ok", "family": "default",
            "header": {"kind": "status_first", "identity": "ran", "detail": "ok"}}});
        let bare = call(&content, None);
        assert_eq!(shown_texts(&bare).collect::<Vec<_>>(), ["first", "second"]);
        let carded = call(&content, Some(&card));
        assert!(carded.card().is_some(), "the daemon sent a card");
        assert_eq!(shown_texts(&carded).next(), None);
    }

    /// A call shows its changes once: from the whole texts, or their
    /// deferred item, when its content has them, else from its card. A
    /// proposed change, as while the call waits for approval, isn't one.
    #[test]
    fn a_call_shows_its_changes_once() {
        let receipt = json!({"type": "text", "text": "edited a"});
        let diff = json!({"type": "diff", "path": "/w/a", "old_text": "x\n", "new_text": "y\n"});
        let deferred = json!({"type": "deferred", "kind": "diff", "bytes": 20000, "item": "t1.0"});
        let card = |status| {
            json!({"card": {"status": status, "family": "file_diff",
                "header": {"kind": "call", "verb": "write", "primary": "a"},
                "body": {"kind": "diff", "lines": [
                    {"kind": "removed", "line": 1, "text": "x"},
                    {"kind": "added", "line": 1, "text": "y"}]}}})
        };
        let cases = [
            ("replayed", json!([receipt]), "ok", vec!["a"]),
            ("live", json!([receipt, diff]), "ok", vec!["/w/a"]),
            ("deferred", json!([receipt, deferred]), "ok", vec![]),
            ("waiting", json!([]), "running", vec![]),
        ];
        for (name, content, status, want) in cases {
            let tool = call(&content, Some(&card(status)));
            assert!(tool.card().is_some(), "{name}: the daemon sent a card");
            let shown: Vec<&Path> = shown_patches(&tool).map(|(path, _)| path).collect();
            let want: Vec<&Path> = want.into_iter().map(Path::new).collect();
            assert_eq!(shown, want, "{name}");
        }
    }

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
