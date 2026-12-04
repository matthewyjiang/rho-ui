//! Tool output the daemon left out of a session's events, to fetch when it
//! shows (R6, `rho/session/tool_output`): a finished call's big text,
//! image or diff comes as a [`Deferred`] item in its place, which
//! [`crate::Daemon::tool_output`] fetches and [`Session::fill_output`] puts
//! back.

use std::collections::HashMap;

use rho_protocol::{DeferredKind, ToolOutputRef};

use super::{Entry, Session, ToolContent};
use crate::tool_diff;

/// What a [`Deferred`] item was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputKind {
    /// Output text, such as a command's.
    Text,
    /// An image the tool produced.
    Image,
    /// A file change.
    Diff,
}

/// Names a [`Deferred`] item, to fetch it by. Equal refs name the same
/// item, in this session's events or any replay of them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OutputRef(pub(crate) ToolOutputRef);

/// A big item of a finished tool call the daemon left out: what it was,
/// its size, and the ref to fetch it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deferred {
    kind: OutputKind,
    bytes: u64,
    item: OutputRef,
}

impl Deferred {
    pub(crate) fn from_wire(item: rho_protocol::DeferredItem) -> Self {
        let kind = match item.kind {
            DeferredKind::Image => OutputKind::Image,
            DeferredKind::Diff => OutputKind::Diff,
            // A kind a newer rho sends shows as output.
            _ => OutputKind::Text,
        };
        Self {
            kind,
            bytes: item.bytes,
            item: OutputRef(item.item),
        }
    }

    /// What the item was.
    pub fn kind(&self) -> OutputKind {
        self.kind
    }

    /// Its size as the daemon would have sent it, in bytes.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The ref to fetch it by ([`crate::Daemon::tool_output`]).
    pub fn item(&self) -> &OutputRef {
        &self.item
    }

    /// Whether the item fits in one answer, and so can be fetched at all:
    /// rho fails the call for one that doesn't, whose size shows it
    /// beforehand. rho counts each item as `{"item":<ref>,"content":<item>}`
    /// and a comma, against its `ANSWER_LIMIT`: one message
    /// ([`rho_protocol::MAX_LINE_BYTES`]) less 4 KiB for the envelope.
    /// rho-protocol doesn't export that limit yet.
    pub fn fits_an_answer(&self) -> bool {
        const ANSWER_LIMIT: usize = rho_protocol::MAX_LINE_BYTES - 4 * 1024;
        // `{"item":`, `,"content":`, `}` and the comma.
        const WRAPPER: usize = 8 + 11 + 1 + 1;
        let item = serde_json::to_vec(&self.item.0).map_or(usize::MAX, |json| json.len());
        let room = ANSWER_LIMIT.saturating_sub(WRAPPER.saturating_add(item));
        u64::try_from(room).is_ok_and(|room| self.bytes <= room)
    }
}

/// A [`Deferred`] item as [`crate::Daemon::tool_output`] fetched it, for
/// [`Session::fill_output`].
#[derive(Clone, Debug)]
pub struct FetchedOutput(pub(crate) rho_protocol::ToolContent);

/// The items fetched so far, by ref, as the daemon sent them: refs name
/// the same item in every replay, so an item fetched once fills its place
/// again after a reattach, and in a page of older history.
pub(super) type Fetched = HashMap<OutputRef, rho_protocol::ToolContent>;

impl Session {
    /// The entries whose calls show `item` deferred.
    pub fn showing(&self, item: &OutputRef) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| match entry {
                Entry::Tool(tool) => tool.content.iter().any(
                    |content| matches!(content, ToolContent::Deferred(deferred) if deferred.item == *item),
                ),
                _ => false,
            })
            .map(|(ix, _)| ix)
            .collect()
    }

    /// Puts the item fetched for `item` in place of every [`Deferred`]
    /// item that names it, and keeps it for the events that bring the call
    /// again. Returns the entries it changed.
    pub fn fill_output(&mut self, item: &OutputRef, output: FetchedOutput) -> Vec<usize> {
        self.fetched.insert(item.clone(), output.0);
        let showing = self.showing(item);
        for &ix in &showing {
            let sent = match &mut self.entries[ix] {
                Entry::Tool(tool) => tool.unfetched.take(),
                _ => None,
            };
            if let Some(sent) = sent {
                self.set_content(ix, sent);
            }
        }
        showing
    }

    /// Sets call `at`'s content to `sent`, the daemon's, with the items
    /// fetched before in place of their deferred ones. The whole call is
    /// read at once, so a move's diffs pair up as when sent whole.
    pub(super) fn set_content(&mut self, at: usize, mut sent: Vec<rho_protocol::ToolContent>) {
        let mut waiting = false;
        for content in &mut sent {
            if let rho_protocol::ToolContent::Deferred(deferred) = content {
                match self.fetched.get(&OutputRef(deferred.item.clone())) {
                    Some(fetched) => *content = fetched.clone(),
                    None => waiting = true,
                }
            }
        }
        let Some(Entry::Tool(tool)) = self.entries.get_mut(at) else {
            return;
        };
        tool.unfetched = waiting.then(|| sent.clone());
        tool.content = tool_diff::tool_contents(sent, self.workspace.as_deref());
    }
}

#[cfg(test)]
mod tests {
    use rho_protocol::{DeferredItem, DeferredKind, ToolOutputRef};

    use super::Deferred;

    /// An item fits an answer up to the byte rho's daemon allows it, the
    /// ref and what wraps it counted: past that, rho refuses the call.
    #[test]
    fn an_item_fits_an_answer_as_rho_counts_it() {
        let item = |bytes| {
            let item = ToolOutputRef::new(format!("t1.{}", "0".repeat(32)));
            Deferred::from_wire(DeferredItem::new(DeferredKind::Image, bytes, item))
        };
        // rho's ANSWER_LIMIT, less `{"item":"t1.<32>","content":}` and a comma.
        let largest = 16 * 1024 * 1024 - 4 * 1024 - 58;
        assert!(item(largest).fits_an_answer());
        assert!(!item(largest + 1).fits_an_answer());
    }
}
