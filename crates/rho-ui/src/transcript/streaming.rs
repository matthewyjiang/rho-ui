//! Only the live tail can be held. The session owns all the text, including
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

    /// `before` is the old tail's length in entries and in message bytes.
    pub(crate) fn received(
        &mut self,
        entries: &[Entry],
        changed: Option<usize>,
        before: (usize, usize),
        mode: Streaming,
        cx: &mut App,
    ) {
        let (count, bytes) = before;
        if count > entries.len() {
            // A discarded attempt is gone, not ready to show.
            self.release = None;
        } else if mode == Streaming::Live || count != entries.len() {
            self.flush(entries, cx);
        }
        let Some(ix) = changed else { return };
        if mode != Streaming::Live && ix + 1 == entries.len() {
            if let Some(message) = text(&entries[ix]) {
                let start = if count == entries.len() { bytes } else { 0 };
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
