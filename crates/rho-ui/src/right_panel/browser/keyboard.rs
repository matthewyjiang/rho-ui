//! A phone's on-screen keyboard over the page the person drives.
//!
//! Such a keyboard sends no keys for what it types, but edits a text box:
//! GPUI's web platform has a hidden one, filled from what the page's input
//! handler says its text is, and reports each edit as a range to replace.
//! The page keeps its fields to itself, so the box holds what the keyboard
//! typed into the page since the caret last moved ([`Typed`]), and an edit
//! of that goes to the page as Backspaces and the text to type again.
//!
//! The keyboard shows only once the person asks for it, with the toolbar's
//! button: nothing says whether a tap on the page landed on a field.

use std::{mem, ops::Range};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    Placement, Selectable as _, Sizable as _,
};
use gpui_kit::{Context, Keystroke, UTF16Selection, Window};
use rho_ui_core::{BrowserInput, BrowserKeyAction};
use unicode_segmentation::UnicodeSegmentation as _;

use super::{chrome::Pointing, drive::key, BrowserSurface};

/// What the text box holds before what was typed, for a keyboard to delete
/// where it typed nothing: it sends nothing for a Backspace in an empty box.
/// Line breaks, as a keyboard would take a letter for the start of the next
/// word, and all alike, so that the box is still right with one less: GPUI's
/// web platform then leaves it alone, where filling it again may stop a
/// Backspace held down.
const BEFORE: &str = "\n";

/// How many of [`BEFORE`] there are: all that GPUI's web platform takes on
/// one side of the caret.
const LEAD: usize = 512;

/// The most of what was typed that is kept, in bytes: a few lines, where a
/// keyboard corrects the last words. Past it, the older half goes.
const KEPT: usize = 512;

/// What the on-screen keyboard typed into the page, up to the page's caret:
/// nothing of it once the caret may have moved. It may be a password, so it
/// has no `Debug`, and goes with the page's focus.
#[derive(Default)]
pub(super) struct Typed {
    text: String,
    /// The box's selection, in UTF-16 units: before the end of `text` where
    /// a keyboard moved its own caret, which the page's doesn't follow.
    /// `None` at the end.
    selected: Option<Range<usize>>,
}

/// An edit of the text before the page's caret.
/// `Debug` for tests alone, as it may be of a password.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
struct Edit {
    backspaces: usize,
    text: String,
}

impl Edit {
    /// Makes `old`, which ends at the caret, `new`.
    fn from_to(old: &str, new: &str) -> Self {
        let mut kept = 0;
        for part in deleted_together(old) {
            if !new[kept..].starts_with(part) {
                break;
            }
            kept += part.len();
        }
        Self {
            backspaces: backspaces(&old[kept..]),
            text: new[kept..].to_owned(),
        }
    }
}

/// Whether `range` of the box has some of what is before all that was typed.
fn takes_before(range: &Range<usize>) -> bool {
    range.start < LEAD.min(range.end)
}

impl Typed {
    fn len(&self) -> usize {
        LEAD + self.text.encode_utf16().count()
    }

    /// The box's selection.
    fn selection(&self) -> Range<usize> {
        self.selected
            .clone()
            .unwrap_or_else(|| self.len()..self.len())
    }

    fn select(&mut self, range: Range<usize>) {
        let end = self.len();
        self.selected = (range != (end..end)).then(|| range.start.min(end)..range.end.min(end));
    }

    /// The box's text in `range`, cut to what it holds.
    fn slice(&self, range: Range<usize>) -> (String, Range<usize>) {
        let all: Vec<u16> = BEFORE
            .repeat(LEAD)
            .encode_utf16()
            .chain(self.text.encode_utf16())
            .collect();
        let end = range.end.min(all.len());
        let start = range.start.min(end);
        (String::from_utf16_lossy(&all[start..end]), start..end)
    }

    /// Where the box's UTF-16 offset `at` is in `text`: its start, for one
    /// before it.
    fn byte_at(&self, at: usize) -> usize {
        let mut left = at.saturating_sub(LEAD);
        for (ix, c) in self.text.char_indices() {
            if left < c.len_utf16() {
                return ix;
            }
            left -= c.len_utf16();
        }
        self.text.len()
    }

    /// Replaces the box's `range` with `text`, and says what has the page do
    /// the same. What is deleted before what was typed is one Backspace, as
    /// nothing says how much of the page's it was.
    fn replace(&mut self, range: &Range<usize>, text: &str) -> Edit {
        let (start, end) = (self.byte_at(range.start), self.byte_at(range.end));
        let new = [&self.text[..start], text, &self.text[end..]].concat();
        let caret = LEAD + new[..start + text.len()].encode_utf16().count();
        let old = mem::replace(&mut self.text, new);
        let edit = if takes_before(range) {
            // It is before all that was typed.
            Edit {
                backspaces: backspaces(&old) + 1,
                text: self.text.clone(),
            }
        } else {
            Edit::from_to(&old, &self.text)
        };
        self.select(caret..caret);
        self.shorten();
        edit
    }

    fn shorten(&mut self) {
        if self.text.len() <= KEPT {
            return;
        }
        let mut from = self.text.len() - KEPT / 2;
        while !self.text.is_char_boundary(from) {
            from += 1;
        }
        let gone = self.text[..from].encode_utf16().count();
        self.text.drain(..from);
        if let Some(selected) = &mut self.selected {
            let moved = |at: usize| at.saturating_sub(gone).max(LEAD);
            *selected = moved(selected.start)..moved(selected.end);
        }
    }
}

/// `text` in the parts that a Backspace in Chrome deletes whole, as seen in
/// chrome-headless-shell 158: an emoji with all it is joined to, and else a
/// code point with its variation selector. An accent typed as a character
/// of its own, a vowel sign and a Hangul letter not yet in its syllable each
/// take one of their own.
fn deleted_together(text: &str) -> impl Iterator<Item = &str> {
    text.graphemes(true).flat_map(|cluster| {
        // An emoji, a flag or a keycap.
        if !cluster.starts_with(char::is_alphabetic) {
            return vec![cluster];
        }
        let mut parts = Vec::new();
        let mut from = 0;
        for (ix, c) in cluster.char_indices().skip(1) {
            if !matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}') {
                parts.push(&cluster[from..ix]);
                from = ix;
            }
        }
        parts.push(&cluster[from..]);
        parts
    })
}

/// How many Backspaces delete `text` in the page.
fn backspaces(text: &str) -> usize {
    deleted_together(text).count()
}

/// Has GPUI's web platform fill its text box again where that isn't right
/// any more, as it does for the key with no name that Android's keyboards
/// send: a keyboard could correct a word there that is forgotten, and a
/// Backspace for it would delete something else in the page.
#[cfg(target_family = "wasm")]
fn refill_box() {
    use wasm_bindgen::{closure::Closure, JsCast as _};
    let Some(window) = web_sys::window() else {
        return;
    };
    let text_box = window
        .document()
        .and_then(|document| document.active_element());
    // Later, as GPUI hears of no key amid an update.
    let press = Closure::once_into_js(move || {
        let nameless = web_sys::KeyboardEventInit::new();
        nameless.set_key("Unidentified");
        let key =
            web_sys::KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &nameless).ok();
        if let Some((text_box, key)) = text_box.zip(key) {
            let _ = text_box.dispatch_event(&key);
        }
    });
    let _ = window.set_timeout_with_callback(press.unchecked_ref());
}

#[cfg(not(target_family = "wasm"))]
const fn refill_box() {}

/// Whether the keyboard is still on screen, as far as the browser says.
/// GPUI's web platform finds at the next touch that the person put it away
/// with the phone's own button, and has the text box ask for none.
#[cfg(target_family = "wasm")]
fn is_up() -> bool {
    web_sys::window()
        .and_then(|window| window.document()?.active_element())
        .and_then(|focused| focused.get_attribute("inputmode"))
        .is_none_or(|mode| mode != "none")
}

#[cfg(not(target_family = "wasm"))]
fn is_up() -> bool {
    true
}

/// Ends what the keyboard is composing, or it would go on with it wherever
/// the caret is next.
#[cfg(target_family = "wasm")]
fn end_composing() {
    use wasm_bindgen::JsCast as _;
    let focused = web_sys::window()
        .and_then(|window| window.document()?.active_element())
        .and_then(|focused| focused.dyn_into::<web_sys::HtmlElement>().ok());
    if let Some(text_box) = focused {
        let _ = text_box.blur();
        let there = web_sys::FocusOptions::new();
        there.set_prevent_scroll(true);
        let _ = text_box.focus_with_options(&there);
    }
}

#[cfg(not(target_family = "wasm"))]
const fn end_composing() {}

impl BrowserSurface {
    /// Shows the keyboard for the page, or puts it away.
    pub(super) fn toggle_keyboard(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.commit_composed(cx);
        if self.driving.keyboard.take().is_none() || !is_up() {
            self.driving.keyboard = Some(Typed::default());
            // A word half composed in the address is no text for the page. Not
            // only while `is_up`, which a word from a hardware or floating
            // keyboard isn't.
            end_composing();
            window.focus(&self.driving.focus, cx);
            // Within the tap: an iPhone shows it for nothing later.
            window.request_virtual_keyboard();
        }
        cx.notify();
    }

    /// Has a tap on the page leave the keyboard away that the person put
    /// away with the phone's own button.
    pub(super) fn settle_keyboard(&mut self, cx: &mut Context<'_, Self>) {
        if !is_up() {
            self.drop_keyboard(cx);
        }
    }

    /// Puts the keyboard away once the page has the focus no more: another
    /// field may want it.
    pub(super) fn keyboard_follows_focus(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        if !self.driving.focus.is_focused(window) {
            self.drop_keyboard(cx);
        }
    }

    /// Puts the keyboard away as the page leaves the screen, with the word it
    /// was composing typed: left for later, it could go to another field.
    pub(super) fn drop_keyboard(&mut self, cx: &mut Context<'_, Self>) {
        self.commit_composed(cx);
        self.driving.keyboard = None;
    }

    /// Forgets what the keyboard typed, as the page's caret may be
    /// elsewhere now.
    pub(super) fn forget_typed(&mut self) {
        if let Some(typed) = &mut self.driving.keyboard {
            if !typed.text.is_empty() {
                refill_box();
            }
            *typed = Typed::default();
        }
    }

    /// Types what the keyboard is composing into the page, before the page's
    /// caret moves: the rest of it would go to another field.
    pub(super) fn commit_composed(&mut self, cx: &mut Context<'_, Self>) {
        if self.driving.keyboard.is_none() {
            return;
        }
        if let Some(composed) = self.driving.marked.take() {
            self.keyboard_types(None, &composed, cx);
            end_composing();
        }
    }

    /// Drops what the keyboard is composing, as the field it was for may be
    /// gone.
    pub(super) fn drop_composed(&mut self) {
        if self.driving.keyboard.is_some() && self.driving.marked.take().is_some() {
            end_composing();
        }
    }

    /// The toolbar's button that shows the keyboard.
    pub(super) fn keyboard_button(&self, cx: &Context<'_, Self>) -> Button {
        let shown = self.driving.keyboard.is_some();
        let label = if shown {
            "Hide keyboard"
        } else {
            "Show keyboard"
        };
        Button::new("browser-keyboard")
            .ghost()
            .with_size(Pointing::Finger.tool())
            .icon(Lucide::Keyboard)
            .selected(shown)
            .accessibility_label(label)
            .tooltip(label)
            .tooltip_placement(Placement::Bottom)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_keyboard(window, cx)))
    }

    /// The box's text in `range`, and where that is.
    pub(super) fn keyboard_text(&self, range: Range<usize>) -> Option<(String, Range<usize>)> {
        Some(self.driving.keyboard.as_ref()?.slice(range))
    }

    pub(super) fn keyboard_selection(&self) -> Option<UTF16Selection> {
        let typed = self.driving.keyboard.as_ref()?;
        Some(UTF16Selection {
            range: typed.selection(),
            reversed: false,
        })
    }

    /// Notes that the keyboard moved the box's selection, as a swipe on its
    /// Backspace does before it deletes.
    pub(super) fn keyboard_selects(&mut self, range: Range<usize>) {
        if let Some(typed) = &mut self.driving.keyboard {
            typed.select(range);
        }
    }

    /// Has the page make the keyboard's edit, `text` typed over `range` of
    /// the box, else over its selection. Whether the keyboard is up.
    pub(super) fn keyboard_types(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        // Out of the way of `send`, which forgets it.
        let Some(mut typed) = self.driving.keyboard.take() else {
            return false;
        };
        let goes = self.driving(cx) && self.is_live(cx);
        if goes {
            let range = range.unwrap_or_else(|| typed.selection());
            if takes_before(&range) {
                // It may have deleted it all, as for a word.
                refill_box();
            }
            let edit = typed.replace(&range, text);
            let backspace = Keystroke {
                key: "backspace".into(),
                ..Keystroke::default()
            };
            for _ in 0..edit.backspaces {
                self.send(key(BrowserKeyAction::Down, &backspace, None), cx);
                self.send(key(BrowserKeyAction::Up, &backspace, None), cx);
            }
            if !edit.text.is_empty() {
                self.send(BrowserInput::Text { text: edit.text }, cx);
            }
        }
        // What didn't go isn't in the page.
        self.driving.keyboard = Some(if goes { typed } else { Typed::default() });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Typed {
        Typed {
            text: text.to_owned(),
            ..Typed::default()
        }
    }

    /// The page as the edits leave it, by Chrome's own Backspace.
    fn page_after(page: &str, edit: &Edit) -> String {
        let mut parts: Vec<&str> = deleted_together(page).collect();
        parts.truncate(parts.len().saturating_sub(edit.backspaces));
        parts.push(&edit.text);
        parts.concat()
    }

    /// How often Backspace emptied a text area in chrome-headless-shell 158.
    #[test]
    fn a_backspace_deletes_what_chromes_does() {
        for (text, times) in [
            ("hello", 5),
            ("\u{e9}", 1),
            ("e\u{301}\u{323}", 3),
            ("👍🏽", 1),
            ("👨‍👩‍👧", 1),
            ("🇯🇵🇫🇷", 2),
            ("1️⃣", 1),
            ("❤️‍🔥", 1),
            ("한국어", 3),
            ("\u{1112}\u{1161}\u{11ab}", 3),
            ("日本語", 3),
            ("か\u{3099}", 2),
            ("葛\u{e0100}", 1),
            ("क्षि", 4),
        ] {
            assert_eq!(backspaces(text), times, "{text:?}");
        }
    }

    /// Whatever a keyboard edits of what it typed, the page ends up with the
    /// same text, and with no more deleted than the edit needs.
    #[test]
    fn an_edit_leaves_the_page_the_same_text() {
        // What was typed, the range from its start, the new text, what that
        // leaves, and the Backspaces.
        for (text, range, new, left, times) in [
            ("hello", 4..5, "", "hell", 1),
            ("teh", 0..3, "the", "the", 2),
            ("teh cat", 0..3, "the", "the cat", 6),
            ("abc", 1..2, "", "ac", 2),
            ("a👍🏽", 1..5, "", "a", 1),
            // A part of an emoji: all of it goes, and the rest comes again.
            ("a👍🏽", 3..5, "", "a👍", 1),
            ("한국어", 2..3, "말", "한국말", 1),
            ("ab", 2..2, "c", "abc", 0),
        ] {
            let mut typed = typed(text);
            let edit = typed.replace(&(LEAD + range.start..LEAD + range.end), new);
            let case = format!("{text:?} {range:?} {new:?}");
            assert_eq!(typed.text, left, "{case}");
            assert_eq!(page_after(text, &edit), left, "{case}");
            assert_eq!(edit.backspaces, times, "{case}");
        }
    }

    /// What the keyboard didn't type is deleted a Backspace at a time,
    /// however much of it the keyboard takes for a word, and the box stays
    /// right as the keyboard edited it.
    #[test]
    fn the_pages_own_text_goes_one_backspace_at_a_time() {
        for (text, range, new, times, types) in [
            ("", LEAD - 1..LEAD, "", 1, ""),
            ("", LEAD - 2..LEAD, "", 1, ""),
            ("ab", LEAD - 2..LEAD + 2, "", 3, ""),
            // The keyboard's caret is before "ab", the page's after it.
            ("ab", LEAD - 1..LEAD, "", 3, "ab"),
            ("", LEAD - 3..LEAD, "the", 1, "the"),
        ] {
            let mut typed = typed(text);
            let (mut edited, _) = typed.slice(0..usize::MAX);
            edited.replace_range(range.clone(), new);
            let edit = typed.replace(&range, new);
            let (filled, _) = typed.slice(0..usize::MAX);
            assert!(filled.ends_with(&edited), "{text:?} {range:?}");
            let expected = Edit {
                backspaces: times,
                text: types.to_owned(),
            };
            assert_eq!(edit, expected, "{text:?} {range:?} {new:?}");
        }
    }
}
