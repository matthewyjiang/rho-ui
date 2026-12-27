//! What waits for the user on the session's surfaces, and going to it.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
};

use gpui_kit::{App, Context, Window};
use rho_ui_core::{Entry, ToolStatus};

use super::SessionView;
use crate::surface_view::PartId;
use crate::transcript::{draws_surface, surface_entry, Goal, Way};

/// Where the user is among what waits for them.
#[derive(Default)]
pub(super) struct NeedsYou {
    /// What they last went to and what followed it, in case an update
    /// removes that question together with earlier ones.
    last: Option<(PartId, HashSet<PartId>)>,
    /// The entry that drew each surface when last asked, which moves only as
    /// older history comes in, or a call shows the surface again.
    entries: RefCell<HashMap<String, usize>>,
    /// Whether some of it was on screen when last asked.
    seen: Cell<bool>,
    /// Whether the keyboard goes along to the one the transcript goes to.
    takes_keyboard: Cell<bool>,
}

/// What waits for the user while none of it is on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Needs {
    pub(crate) above: usize,
    pub(crate) below: usize,
    /// Where the next one is.
    pub(crate) next: Way,
}

/// How the user went to what waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum By {
    /// With the button, pressed by pointer or finger, or with the shortcut:
    /// the keyboard stays where it is.
    Pointer,
    /// With the button from the keyboard, which then goes along.
    Button,
}

impl SessionView {
    /// What waits for the user, in the conversation's order, each with the
    /// entry that draws its surface.
    fn all_waiting(&self, cx: &App) -> Vec<(PartId, usize)> {
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        let running = if self.session.state().is_busy() {
            self.transcript.running(entries)
        } else {
            &[]
        };
        let call_waits = |call: &str| {
            running.iter().any(|entry| {
                matches!(entry, Entry::Tool(tool) if tool.id() == call
                    && matches!(tool.status(), ToolStatus::Pending | ToolStatus::Running))
            })
        };
        let mut known = self.needs_you.entries.borrow_mut();
        let mut surfaces: Vec<_> = (self.surfaces.waiting(call_waits, cx).into_iter())
            .filter_map(|(surface, parts)| {
                let was = known.get(surface).copied().filter(|&at| {
                    (entries.get(at))
                        .is_some_and(|entry| draws_surface(surface, entry, &self.surfaces))
                });
                let at = was.or_else(|| surface_entry(surface, entries, &self.surfaces))?;
                if was.is_none() {
                    known.insert(surface.to_owned(), at);
                }
                Some((at, parts))
            })
            .collect();
        surfaces.sort_unstable_by_key(|&(at, _)| at);
        (surfaces.into_iter())
            .flat_map(|(at, parts)| parts.into_iter().map(move |part| (part, at)))
            .collect()
    }

    /// Which of `waiting` comes after the one the user last went to.
    fn next_waiting(&self, waiting: &[(PartId, usize)]) -> usize {
        let Some((last, following)) = &self.needs_you.last else {
            return 0;
        };
        if let Some(at) = waiting.iter().position(|(part, _)| part == last) {
            return (at + 1) % waiting.len();
        }
        waiting
            .iter()
            .position(|(part, _)| following.contains(part))
            .unwrap_or(0)
    }

    /// What waits for the user, if none of it is on screen as last drawn.
    pub(crate) fn needs_you(&self, window: &Window, cx: &App) -> Option<Needs> {
        let waiting = self.all_waiting(cx);
        let ways: Option<Vec<Way>> = (waiting.iter())
            .map(|(part, entry)| (self.transcript).way_to(part, *entry, &self.surfaces, window, cx))
            .collect();
        let goes_to = self.transcript.goes_to_part();
        let Some(ways) = ways.filter(|ways| !ways.is_empty()) else {
            self.needs_you.seen.set(true);
            return None;
        };
        // On the way from one on screen to the next, none is for a moment.
        if goes_to.is_some() && self.needs_you.seen.get() {
            return None;
        }
        self.needs_you.seen.set(false);
        let next = goes_to
            .and_then(|goal| waiting.iter().position(|(part, _)| *part == goal))
            .unwrap_or_else(|| self.next_waiting(&waiting));
        let above = ways.iter().filter(|&&way| way == Way::Up).count();
        Some(Needs {
            above,
            below: ways.len() - above,
            next: ways[next],
        })
    }

    /// Goes to the next of what waits for the user, from the top of the
    /// conversation, and opens it.
    pub(crate) fn go_to_waiting(
        &mut self,
        by: By,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let waiting = self.all_waiting(cx);
        let next = self.next_waiting(&waiting);
        let mut remaining = waiting.into_iter();
        let Some((part, _)) = remaining.nth(next) else {
            return;
        };
        self.dismiss_quote(cx);
        self.close_messages(window, cx);
        let in_dialog = self.surfaces.reveal(&part, window, cx);
        let takes_keyboard = by == By::Button && !in_dialog;
        self.needs_you.takes_keyboard.set(takes_keyboard);
        self.needs_you.last = Some((part.clone(), remaining.map(|(id, _)| id).collect()));
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        (self.transcript).go_to(Goal::Part(part), entries, &self.surfaces, cx);
        cx.notify();
    }

    /// The transcript is at `part` from this frame on. Its title can hold the
    /// keyboard only once it is drawn.
    pub(super) fn focus_landed(&self, part: PartId, window: &Window, cx: &mut Context<'_, Self>) {
        if self.needs_you.takes_keyboard.take() {
            let view = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = view.update(cx, |this, cx| this.surfaces.focus(&part, window, cx));
            });
        }
    }
}
