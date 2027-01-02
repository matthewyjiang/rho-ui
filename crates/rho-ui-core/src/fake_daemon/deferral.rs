//! Deferred tool output, as rho defers it for each subscriber that asks
//! (R6): a finished call's `text`, `image` or `diff` item whose JSON takes
//! at least the asked `min_bytes` goes as a `deferred` item in its place,
//! named by a ref made from the item itself, and `rho/session/tool_output`
//! reads it back by that ref.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::PathBuf;

use base64::Engine as _;
use image::{codecs::jpeg::JpegEncoder, Rgb, RgbImage};
use rho_protocol::{
    display::{DiffRow, DiffRowKind, ToolBody, ToolFact, ToolFamily, ToolHeader},
    DeferredItem, DeferredKind, DetachReason, Published, Publisher, SessionEvent, StreamEvent,
    ToolCallId, ToolContent, ToolKind, ToolOutputDeferral, ToolOutputRef, ToolStatus,
};

use super::{card, text, user_message, FakeDaemon, FakeSession};

/// How the fake answers `rho/session/tool_output`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolOutputs {
    /// Each item asked for that the session's events carried.
    Served,
    /// `InternalError`, as when the link drops: asking again may work.
    Failing,
    /// `ToolOutputGone` for every item, as after a rewind dropped them.
    Gone,
}

/// A client that follows a session, and the output it asked to defer.
#[derive(Debug)]
pub(super) struct Follower {
    publisher: Publisher,
    deferral: Option<ToolOutputDeferral>,
}

impl Follower {
    pub(super) fn new(publisher: Publisher, deferral: Option<ToolOutputDeferral>) -> Self {
        Self {
            publisher,
            deferral,
        }
    }

    /// Sends `sent` as this client asked for it.
    pub(super) fn try_publish(&self, sent: StreamEvent) -> Result<(), Published> {
        self.publisher
            .try_publish(thinned(sent, self.deferral.as_ref()))
    }

    pub(super) fn is_gone(&self) -> bool {
        self.publisher.is_gone()
    }

    pub(super) fn close(self, reason: DetachReason) {
        self.publisher.close(reason);
    }
}

/// `sent` with the items `deferral` leaves out of a finished call in
/// their place: deferred, by the ref [`output_ref`] makes.
pub(super) fn thinned(mut sent: StreamEvent, deferral: Option<&ToolOutputDeferral>) -> StreamEvent {
    let Some(deferral) = deferral else {
        return sent;
    };
    if let SessionEvent::ToolCall(update) = &mut sent.event {
        let finished = matches!(
            update.status,
            Some(ToolStatus::Completed | ToolStatus::Failed)
        );
        if let Some(content) = update.content.as_mut().filter(|_| finished) {
            for item in content {
                if let Some(deferred) = deferred(item, deferral.min_bytes) {
                    *item = ToolContent::Deferred(deferred);
                }
            }
        }
    }
    sent
}

/// The kind of deferred item `item` would be, if rho defers its kind.
fn deferrable(item: &ToolContent) -> Option<DeferredKind> {
    match item {
        ToolContent::Text { .. } => Some(DeferredKind::Text),
        ToolContent::Image { .. } => Some(DeferredKind::Image),
        ToolContent::Diff { .. } => Some(DeferredKind::Diff),
        _ => None,
    }
}

/// `item` deferred, if it is a kind rho defers and its JSON takes at least
/// `min_bytes`.
fn deferred(item: &ToolContent, min_bytes: u64) -> Option<DeferredItem> {
    let kind = deferrable(item)?;
    let bytes = u64::try_from(serde_json::to_vec(item).ok()?.len()).ok()?;
    (bytes >= min_bytes).then(|| DeferredItem::new(kind, bytes, output_ref(item)))
}

/// The ref of `item`, made from the item itself as rho's is, so the same
/// item has the same ref in every replay.
fn output_ref(item: &ToolContent) -> ToolOutputRef {
    let json = serde_json::to_string(item).unwrap_or_default();
    let half = |seed: u8| {
        let mut hasher = DefaultHasher::new();
        seed.hash(&mut hasher);
        json.hash(&mut hasher);
        hasher.finish()
    };
    ToolOutputRef::new(format!("t1.{:016x}{:016x}", half(0), half(1)))
}

/// The item of `events` that `item` names, as `rho/session/tool_output`
/// reads it.
pub(super) fn find<'a>(
    events: impl IntoIterator<Item = &'a StreamEvent>,
    item: &ToolOutputRef,
) -> Option<ToolContent> {
    events
        .into_iter()
        .filter_map(|sent| match &sent.event {
            SessionEvent::ToolCall(update) => update.content.as_ref(),
            _ => None,
        })
        .flatten()
        .find(|content| deferrable(content).is_some() && output_ref(content) == *item)
        .cloned()
}

impl FakeDaemon {
    /// How `rho/session/tool_output` answers from now on.
    pub fn tool_outputs(&self, outputs: ToolOutputs) {
        self.service.lock().on_demand.outputs = outputs;
    }

    /// How many `rho/session/tool_output` requests came.
    pub fn output_reads(&self) -> usize {
        self.service.lock().on_demand.output_reads
    }
}

/// A turn whose read and edit each carry an item rho defers at 16 KiB:
/// a photo of `plot.jpg`, and the diff of a long file. The edit's receipt,
/// the file as the model read it, is deferred too, though its card shows
/// instead. "old" ends with it
/// for [`super::OldOutputs::Big`].
pub(super) fn big_outputs(session: &mut FakeSession) {
    session.publish(user_message("u-big", "Plot the walk and tidy walk.rs"));
    let _ = session.save();
    let photo = photo();
    let read = card(
        ToolStatus::Completed,
        ToolFamily::FileCommand,
        ToolHeader::call("read_file", Some("plot.jpg".to_owned())),
    );
    session.tool(
        &ToolCallId::new("t-big-read"),
        ("read_file(plot.jpg)", ToolKind::Read),
        ToolStatus::Completed,
        vec![
            text(&format!("image/jpeg image ({} bytes)", photo.len())),
            ToolContent::Image {
                mime_type: "image/jpeg".to_owned(),
                data: base64::engine::general_purpose::STANDARD.encode(photo),
            },
        ],
        read,
    );
    let _ = session.save();
    let old = (0..400)
        .map(|n| format!("    let node_{n} = tree.child({n}).expect(\"node {n}\");"))
        .collect::<Vec<_>>()
        .join("\n");
    let new = old.replacen("expect(\"node 7\")", "unwrap_or_default()", 1);
    let edited = card(
        ToolStatus::Completed,
        ToolFamily::FileDiff,
        ToolHeader::call("str_replace", Some("src/walk.rs".to_owned())),
    )
    .with_facts(vec![ToolFact::DiffStat {
        added: 1,
        removed: 1,
        path: None,
    }])
    .with_body(ToolBody::Diff(vec![
        DiffRow::new(
            DiffRowKind::Removed,
            Some(8),
            "    let node_7 = tree.child(7).expect(\"node 7\");",
        ),
        DiffRow::new(
            DiffRowKind::Added,
            Some(8),
            "    let node_7 = tree.child(7).unwrap_or_default();",
        ),
    ]));
    session.tool(
        &ToolCallId::new("t-big-edit"),
        ("str_replace(src/walk.rs)", ToolKind::Edit),
        ToolStatus::Completed,
        vec![
            text(&format!(
                "edited src/walk.rs; replaced 1 occurrence(s)\n\nsrc/walk.rs\n{}",
                numbered(&new)
            )),
            ToolContent::Diff {
                path: PathBuf::from("/w/b/src/walk.rs"),
                old_text: Some(old),
                new_text: new,
                deleted: false,
                moved_from: None,
            },
        ],
        edited,
    );
    let _ = session.save();
    session.say(
        "r-big",
        "Plotted, and `walk.rs` no longer panics on node 7.",
    );
    let _ = session.save();
}

/// A turn whose read carries an 18 MB image, past what one answer to
/// `rho/session/tool_output` holds. "old" ends with it for
/// [`super::OldOutputs::Huge`].
pub(super) fn huge_output(session: &mut FakeSession) {
    session.publish(user_message("u-huge", "Look at the scan"));
    let _ = session.save();
    let read = card(
        ToolStatus::Completed,
        ToolFamily::FileCommand,
        ToolHeader::call("read_file", Some("scan.png".to_owned())),
    );
    session.tool(
        &ToolCallId::new("t-huge-read"),
        ("read_file(scan.png)", ToolKind::Read),
        ToolStatus::Completed,
        // Never fetched, so never decoded.
        vec![ToolContent::Image {
            mime_type: "image/png".to_owned(),
            data: "A".repeat(18_000_000),
        }],
        read,
    );
    let _ = session.save();
    session.say("r-huge", "The scan is too big to say much about.");
    let _ = session.save();
}

/// `text` with each line numbered, as `read_file` shows a file.
fn numbered(text: &str) -> String {
    text.lines()
        .enumerate()
        .map(|(n, line)| format!("{}:{line}", n + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A 240×160 JPEG of a gradient under grain, which keeps it over 16 KiB.
fn photo() -> Vec<u8> {
    let mut seed: u32 = 0x9e37_79b9;
    let drawn = RgbImage::from_fn(240, 160, |x, y| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let grain = seed.to_le_bytes()[0] / 4;
        let shade = |v: u32| {
            u8::try_from(v.min(191))
                .unwrap_or(191)
                .saturating_add(grain)
        };
        Rgb([shade(x * 191 / 240), shade(96), shade(y * 191 / 160)])
    });
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&drawn)
        .expect("an RGB image encodes");
    jpeg
}
