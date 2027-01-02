//! Windowed resets and `rho/session/history`, as rho bounds and pages a
//! session's saved conversation: by whole saved entries, newest first,
//! each event counted by its JSON with its notification.

use std::ops::Range;

use rho_protocol::methods::{HistoryEvent, ReplayWindow, SessionHistoryResponse};
use rho_protocol::{
    ContentBlock, EntryId, ErrorCode, RpcError, SessionEvent, StreamEvent, ToolCallId, ToolStatus,
};

/// Whether the fake answers `rho/session/history`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryPages {
    /// Each page as asked.
    Served,
    /// `InternalError`, as when the daemon can't read the session's file.
    Refused,
}

/// The saved entries of a reset's conversation, oldest first: the events
/// each covers, and its name. Each entry's name is the stamp on the event
/// after it, or `unmarked`, the newest save, when none follows. What
/// comes after the newest entry is the turn since the last save.
fn saved_entries(
    conversation: &[StreamEvent],
    unmarked: Option<&EntryId>,
) -> Vec<(Range<usize>, EntryId)> {
    let stamped = conversation
        .iter()
        .enumerate()
        .filter(|(_, sent)| sent.after_entry.is_some())
        .map(|(ix, _)| ix);
    let ends: Vec<usize> = match unmarked {
        Some(_) => stamped.chain([conversation.len()]).collect(),
        None => stamped.collect(),
    };
    let mut start = 0;
    ends.into_iter()
        .map(|end| {
            let name = conversation
                .get(end)
                .and_then(|sent| sent.after_entry.clone())
                .or_else(|| unmarked.cloned())
                .expect("an entry ends at a stamp or at the newest save");
            let range = start..end;
            start = end;
            (range, name)
        })
        .collect()
}

/// How many bytes rho counts `sent` as.
fn size(sent: &StreamEvent) -> u64 {
    let event = serde_json::to_vec(&sent.event).map_or(0, |json| json.len());
    let notification = sent
        .notification
        .as_ref()
        .and_then(|notification| serde_json::to_vec(notification).ok())
        .map_or(0, |json| json.len());
    u64::try_from(event + notification).unwrap_or(u64::MAX)
}

/// The first of `entries` that the newest of them fit in `max_bytes`
/// from, and at least the newest.
fn fitting(
    conversation: &[StreamEvent],
    entries: &[(Range<usize>, EntryId)],
    max_bytes: u64,
) -> usize {
    let mut used = 0;
    let mut first = entries.len();
    for (ix, (range, _)) in entries.iter().enumerate().rev() {
        let bytes: u64 = conversation[range.clone()].iter().map(size).sum();
        if first < entries.len() && used + bytes > max_bytes {
            break;
        }
        used += bytes;
        first = ix;
    }
    first
}

/// Whether `sent` is of `call`.
pub(super) fn is_call(sent: &StreamEvent, call: &ToolCallId) -> bool {
    matches!(&sent.event, SessionEvent::ToolCall(update) if update.id == *call)
}

/// The one of `entries` that holds `call`.
fn holding(
    conversation: &[StreamEvent],
    entries: &[(Range<usize>, EntryId)],
    call: &ToolCallId,
) -> usize {
    entries
        .iter()
        .position(|(range, _)| {
            conversation[range.clone()]
                .iter()
                .any(|sent| is_call(sent, call))
        })
        .expect("the call it opens at is saved")
}

/// Where a replay of the saved `conversation` starts, for an attach the
/// stream can't tail.
pub(super) enum SavedStart {
    /// At this event, the one that carries the entry the attach resumes
    /// after: past the conversation when no saved event follows it.
    After(EntryId, usize),
    /// At this event, the first of the window, with the newest entry the
    /// window left out, which that event carries; the whole conversation
    /// without a window, or when it fits.
    Reset {
        at: usize,
        left_out: Option<EntryId>,
    },
}

/// Where an attach after `after_entry`, if any, with `window`, if any,
/// replays the saved `conversation` from. A window starts at the call given
/// with it, if one is, rather than where its bytes put it.
pub(super) fn saved_start(
    conversation: &[StreamEvent],
    unmarked: Option<&EntryId>,
    after_entry: Option<&EntryId>,
    window: Option<(&ReplayWindow, Option<&ToolCallId>)>,
) -> SavedStart {
    let resumed = after_entry.and_then(|entry| {
        conversation
            .iter()
            .position(|sent| sent.after_entry.as_ref() == Some(entry))
            .or_else(|| (unmarked == Some(entry)).then_some(conversation.len()))
            .map(|at| SavedStart::After(entry.clone(), at))
    });
    resumed.unwrap_or_else(|| {
        let entries = saved_entries(conversation, unmarked);
        let first = match window {
            Some((_, Some(call))) => holding(conversation, &entries, call),
            Some((window, None)) => fitting(conversation, &entries, window.max_bytes),
            None => 0,
        };
        match first.checked_sub(1) {
            Some(before) => SavedStart::Reset {
                at: entries[first].0.start,
                left_out: Some(entries[before].1.clone()),
            },
            None => SavedStart::Reset {
                at: 0,
                left_out: None,
            },
        }
    })
}

/// The page of `conversation` through entry `through` that fits in
/// `max_bytes`, at least that entry.
///
/// # Errors
///
/// `ConversationMoved` when no saved entry is `through`.
pub(super) fn page(
    conversation: &[StreamEvent],
    unmarked: Option<&EntryId>,
    through: &EntryId,
    max_bytes: u64,
) -> Result<SessionHistoryResponse, RpcError> {
    let entries = saved_entries(conversation, unmarked);
    let Some(last) = entries.iter().position(|(_, name)| name == through) else {
        return Err(RpcError::new(
            ErrorCode::ConversationMoved,
            format!("the conversation holds no entry {through}"),
        ));
    };
    let entries = &entries[..=last];
    let first = fitting(conversation, entries, max_bytes);
    let events = entries[first..].iter().flat_map(|(range, name)| {
        conversation[range.clone()].iter().map(|sent| {
            let mut event = HistoryEvent::from(sent.clone());
            event.entry = Some(name.clone());
            event
        })
    });
    let events = events.collect();
    let earlier = first.checked_sub(1).map(|before| entries[before].1.clone());
    Ok(SessionHistoryResponse::new(events, earlier))
}

/// `page` with what was said alone, as rho answers
/// [`HistoryFilter::Messages`](rho_protocol::methods::HistoryFilter).
pub(super) fn messages(mut page: SessionHistoryResponse) -> SessionHistoryResponse {
    page.events.retain_mut(|sent| {
        sent.after_entry = None;
        match &mut sent.event {
            SessionEvent::UserMessage { content, .. } => {
                for block in content {
                    if let ContentBlock::Image { mime_type, .. } = block {
                        let mime_type = std::mem::take(mime_type);
                        *block = ContentBlock::DeferredImage { mime_type };
                    }
                }
                true
            }
            SessionEvent::AgentMessageChunk { .. } => true,
            SessionEvent::ToolCall(call) => {
                call.title.as_deref() == Some("message_channel")
                    && call.status == Some(ToolStatus::Completed)
            }
            _ => false,
        }
    });
    page
}
