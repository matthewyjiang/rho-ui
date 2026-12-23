//! Going to a turn: from a click on the rail, its keys, or the commands
//! for the turn before and after, which work with no rail too.
//!
//! The transcript glides to a prompt that is loaded. One that isn't is
//! sought: the view stays still while pages of older history come in
//! ([`crate::session_view`] asks for them), and glides there once it is.

use std::{rc::Rc, time::Duration};

use web_time::Instant;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Pixels, Rems, SharedString, Window};
use rho_ui_core::{Entry, SessionTree};

use super::super::Transcript;

/// How long the transcript glides to a turn.
const GLIDE: Duration = Duration::from_millis(380);
/// How far below the view's top a turn's prompt lands.
const LANDING: Rems = Rems(1.);

/// Where the transcript goes, or went last.
pub(super) struct Jump {
    /// The turn's prompt.
    pub(super) id: SharedString,
    pub(super) stage: Stage,
}

#[derive(Clone, Copy)]
pub(super) enum Stage {
    /// Pages come in since then, until its prompt is loaded.
    Sought(Instant),
    /// It glides there, or will from the next frame.
    Landing(Option<Glide>),
    /// It is there: the turn is the current one until the user scrolls, as
    /// near the end the view can't scroll far enough for it. Holds how far
    /// down the view its prompt was drawn, once it was.
    Landed(Option<Pixels>),
}

/// A scroll to a turn under way.
#[derive(Clone, Copy)]
pub(super) struct Glide {
    /// How far below its landing the prompt was as it began.
    from: Pixels,
    began: Instant,
}

/// A turn beside the one on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Beside {
    Previous,
    Next,
}

impl Transcript {
    /// Goes to the turn of prompt `id`, once it is loaded.
    pub(crate) fn go_to_turn(&self, id: SharedString, entries: &[Entry], cx: &App) {
        self.let_scroll();
        let stage = if self.prompt_item(&id, entries).is_some() {
            Stage::Landing(None)
        } else {
            Stage::Sought(cx.background_executor().now())
        };
        *self.rail.jump.borrow_mut() = Some(Jump { id, stage });
    }

    /// The prompt pages are to come in for, if one is still sought.
    pub(crate) fn sought_turn(&self) -> Option<SharedString> {
        let jump = self.rail.jump.borrow();
        let jump = jump.as_ref()?;
        matches!(jump.stage, Stage::Sought(_)).then(|| jump.id.clone())
    }

    /// Goes to the prompt sought, if the pages brought it in.
    pub(crate) fn land_sought(&self, entries: &[Entry]) {
        let sought = self.sought_turn();
        if let Some(id) = sought.filter(|id| self.prompt_item(id, entries).is_some()) {
            let stage = Stage::Landing(None);
            *self.rail.jump.borrow_mut() = Some(Jump { id, stage });
        }
    }

    /// Forgets the jump, over or not, as the user goes elsewhere.
    pub(crate) fn forget_jump(&self) {
        self.rail.jump.take();
    }

    /// [`Self::forget_jump`], for a handler that scrolls by itself.
    pub(crate) fn jump_forgetter(&self) -> impl Fn() + 'static {
        let jump = Rc::clone(&self.rail.jump);
        move || drop(jump.take())
    }

    /// Stays here instead of going on to a turn; whether it was.
    pub(crate) fn call_off_jump(&self) -> bool {
        let mut jump = self.rail.jump.borrow_mut();
        let under_way = jump
            .as_ref()
            .is_some_and(|jump| !matches!(jump.stage, Stage::Landed(_)));
        if under_way {
            *jump = None;
        }
        under_way
    }

    /// The jump's next step, before the list is laid out.
    pub(crate) fn step_jump(&self, entries: &[Entry], window: &Window, cx: &mut App) {
        let mut slot = self.rail.jump.borrow_mut();
        let Some(jump) = slot.as_mut() else {
            return;
        };
        let glide = match jump.stage {
            Stage::Sought(_) => return,
            Stage::Landing(glide) => glide,
            Stage::Landed(at) => {
                let is = self
                    .prompt_item(&jump.id, entries)
                    .and_then(|item| self.scroll.drawn_at(item));
                match (at, is) {
                    (None, Some(is)) => jump.stage = Stage::Landed(Some(is)),
                    (Some(at), Some(is)) if (is - at).abs() < super::still(window) => {}
                    _ => *slot = None,
                }
                return;
            }
        };
        let Some(item) = self.prompt_item(&jump.id, entries) else {
            *slot = None;
            return;
        };
        let landing = LANDING.to_pixels(window.rem_size());
        let now = cx.background_executor().now();
        let glide = glide.unwrap_or_else(|| Glide {
            from: self.short_of(item, landing),
            began: now,
        });
        let through = if cx.reduce_motion() {
            1.
        } else {
            now.duration_since(glide.began).as_secs_f32() / GLIDE.as_secs_f32()
        };
        let easing = &cx.theme().motion_tokens().easing_move;
        let left = glide.from * (1. - easing.sample(through.min(1.)));
        jump.stage = if through < 1. {
            window.request_animation_frame();
            Stage::Landing(Some(glide))
        } else {
            Stage::Landed(None)
        };
        self.scroll.put(item, landing + left, cx);
    }

    /// How far below its landing a glide to `item` starts: from where it is
    /// on screen, or half a view short of it.
    fn short_of(&self, item: usize, landing: Pixels) -> Pixels {
        if let Some(at) = self.scroll.drawn_at(item) {
            return at - landing;
        }
        let half = self.scroll.view().size.height / 2.;
        let above = (self.scroll.drawn().keys().next()).is_some_and(|&first| item < first);
        if above {
            -half
        } else {
            half
        }
    }

    /// The turn before the one on screen, or after it, by where the prompts
    /// are; from one a jump went to, those beside it.
    pub(crate) fn turn_beside(
        &self,
        beside: Beside,
        tree: Option<&Rc<SessionTree>>,
        entries: &[Entry],
        window: &Window,
    ) -> Option<SharedString> {
        let turns = self.rail.known.turns(tree, &self.timeline, entries);
        let at = {
            let jump = self.rail.jump.borrow();
            jump.as_ref().and_then(|jump| turns.index_of(&jump.id))
        };
        let near = super::still(window);
        let landing = LANDING.to_pixels(window.rem_size());
        let topmost = self.scroll.drawn().keys().next().copied();
        // Where a loaded prompt is from the line one lands on.
        let from_line = |turn: usize| {
            let item = self.item_of_row(turns.all[turn].loaded?.row);
            Some(match self.scroll.drawn_at(item) {
                Some(at) => at - landing,
                None if topmost.is_some_and(|topmost| item < topmost) => -landing,
                None => landing,
            })
        };
        let mut all = 0..turns.all.len();
        let turn = match (at, beside) {
            (Some(at), Beside::Previous) => at.checked_sub(1),
            (Some(at), Beside::Next) => Some(at + 1),
            // Those not loaded are before the ones that are.
            (None, Beside::Previous) => {
                all.rfind(|&turn| from_line(turn).is_none_or(|from| from < -near))
            }
            (None, Beside::Next) => {
                all.find(|&turn| from_line(turn).is_some_and(|from| from > near))
            }
        };
        Some(turns.all.get(turn?)?.id.clone())
    }

    /// The scroller's item that shows the prompt of message `id`.
    fn prompt_item(&self, id: &str, entries: &[Entry]) -> Option<usize> {
        let entry = entries
            .iter()
            .rposition(|entry| matches!(entry, Entry::User(message) if message.id() == id))?;
        Some(self.item_of_row(self.timeline.row_of(entry)?))
    }

    fn item_of_row(&self, row: usize) -> usize {
        self.items.borrow().of(row..row + 1).start
    }
}
