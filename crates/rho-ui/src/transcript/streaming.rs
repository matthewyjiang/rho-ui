//! Only the active message can be held. The session owns all the text, including
//! the suffix the transcript hasn't shown yet.

use gpui_kit::App;
use rho_ui_core::Entry;

use super::Transcript;
use crate::settings::{Settings, Streaming};

pub(crate) fn text(entry: &Entry) -> Option<&str> {
    match entry {
        Entry::Agent(message) | Entry::Thought(message) => Some(message.text()),
        _ => None,
    }
}

fn plain_notice(entry: &Entry) -> bool {
    matches!(entry, Entry::Notice(notice) if !notice.is_card())
}

pub(crate) struct Release {
    pub(super) entry: usize,
    mode: Streaming,
    end: usize,
    blank: bool,
}

impl Release {
    pub(crate) fn shown<'a>(hold: Option<&Self>, ix: usize, text: &'a str) -> &'a str {
        match hold {
            Some(release) if release.entry == ix => &text[..release.end],
            _ => text,
        }
    }

    // A newline starts a possibly blank line. A second ends one only
    // if nothing but horizontal whitespace or CR came between them.
    fn append(&mut self, start: usize, delta: &str) {
        if self.mode == Streaming::Paragraph {
            for (offset, byte) in delta.bytes().enumerate() {
                match byte {
                    b'\n' => {
                        if self.blank {
                            self.end = start + offset + 1;
                        }
                        self.blank = true;
                    }
                    b' ' | b'\t' | b'\r' => {}
                    _ => self.blank = false,
                }
            }
        }
    }
}

impl Transcript {
    pub(crate) fn streaming_changed(&mut self, entries: &[Entry], cx: &mut App) {
        if self
            .release
            .as_ref()
            .is_some_and(|hold| hold.mode != cx.global::<Settings>().streaming())
        {
            self.flush(entries, cx);
        }
    }

    pub(crate) fn flush(&mut self, entries: &[Entry], cx: &mut App) {
        if let Some(hold) = self.release.take() {
            self.changed(entries, hold.entry, cx);
        }
    }

    /// A notice can follow an unfinished message. Use its known index on
    /// the hot path, and look past notices on resuming buffered display.
    pub(crate) fn before_chunk(&self, entries: &[Entry]) -> Option<(usize, usize)> {
        let ix = match &self.release {
            Some(hold) => hold.entry,
            None => entries.iter().rposition(|entry| !plain_notice(entry))?,
        };
        Some((ix, text(entries.get(ix)?)?.len()))
    }

    pub(crate) fn received(
        &mut self,
        entries: &[Entry],
        changed: Option<usize>,
        before: Option<(usize, usize)>,
        mode: Streaming,
        cx: &mut App,
    ) {
        if self.markdown.len() > entries.len() {
            // A discarded attempt is gone, not ready to show.
            self.release = None;
        } else if mode == Streaming::Live
            || self.release.as_ref().is_some_and(|hold| {
                changed.is_some_and(|ix| {
                    // Only a new call hands off the message. An earlier
                    // tool can still report progress or finish in place.
                    ix != hold.entry
                        && (text(&entries[ix]).is_some()
                            || (ix >= self.markdown.len() && !plain_notice(&entries[ix])))
                })
            })
        {
            self.flush(entries, cx);
        }
        let Some(ix) = changed else { return };
        if mode != Streaming::Live {
            if let Some(message) = text(&entries[ix]) {
                let start = before
                    .filter(|(prior, _)| *prior == ix)
                    .map_or(0, |(_, len)| len);
                let hold = self.release.get_or_insert(Release {
                    entry: ix,
                    mode,
                    end: start,
                    blank: false,
                });
                let prior = hold.end;
                hold.append(start, &message[start..]);
                if prior == hold.end {
                    return;
                }
            }
        }
        self.changed(entries, ix, cx);
    }
}
