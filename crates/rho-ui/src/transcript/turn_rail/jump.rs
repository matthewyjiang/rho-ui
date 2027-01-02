//! Going to a turn, from a click on the rail, its keys, or the commands
//! for the turn before and after, which work with no rail too; and to what
//! waits for the user on a surface, or any message, as the original of a quote.
//!
//! The transcript glides to a prompt that is loaded. One that isn't is
//! sought: the view stays still while pages of older history come in
//! ([`crate::session_view`] asks for them), and glides there once it is.

use std::{rc::Rc, time::Duration};

use web_time::Instant;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    bubble::{Bubble, BubbleContent, BubbleVariant},
    ActiveTheme as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, relative, App, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Rems, SharedString, Styled as _, Window,
};
use rho_ui_core::{Entry, Location, SessionTree};

use super::super::Transcript;
use crate::{
    design::space,
    surface_view::{PartId, Surfaces},
    wide_tables,
};

/// How long the transcript glides to a turn.
const GLIDE: Duration = Duration::from_millis(380);
/// How far below the view's top a turn's prompt lands.
const LANDING: Rems = Rems(1.);

/// Where the transcript goes, or went last.
pub(super) struct Jump {
    pub(super) goal: Goal,
    pub(super) stage: Stage,
}

/// What a jump goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Goal {
    /// The turn of this prompt.
    Turn(SharedString),
    /// What waits for the user.
    Part(PartId),
    /// A message, such as one a reply quotes.
    Message(Location),
}

impl Jump {
    /// The turn it goes to, if it is one.
    pub(super) fn turn(&self) -> Option<&SharedString> {
        match &self.goal {
            Goal::Turn(id) => Some(id),
            Goal::Part(_) | Goal::Message(_) => None,
        }
    }

    /// Whether the message it went to is marked.
    pub(super) fn marks_message(&self) -> bool {
        matches!(
            (&self.goal, self.stage),
            (Goal::Message(_), Stage::Landed(_))
        )
    }
}

/// Where a loaded goal is.
struct Spot {
    item: usize,
    /// How far below the item's top; `None` until its surface was drawn as it
    /// is now.
    down: Option<Pixels>,
}

#[derive(Clone, Copy)]
pub(super) enum Stage {
    /// Pages come in since then, until its prompt is loaded.
    Sought(Instant),
    /// Measure the quoted message or locate the part on its surface.
    Finding,
    /// It glides there, or will from the next frame.
    Landing(Option<Glide>),
    /// It is there: the turn is the current one until the user scrolls, as
    /// near the end the view can't scroll far enough for it, and a message
    /// is marked as long. Holds how far down the view it was drawn, once it
    /// was.
    Landed(Option<Pixels>),
}

/// A scroll to a turn under way.
#[derive(Clone, Copy)]
pub(super) struct Glide {
    /// How far below its landing the prompt was as it began.
    from: Pixels,
    began: Instant,
}

/// How much of a part has to be in view for it to be on screen: its title's
/// line.
const SEEN: Rems = Rems(1.25);

/// Where something out of view is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    Up,
    Down,
}

impl Goal {
    fn first_stage(&self) -> Stage {
        match self {
            Self::Turn(_) => Stage::Landing(None),
            Self::Part(_) | Self::Message(_) => Stage::Finding,
        }
    }
}

/// The message a jump went to, which is marked until the user scrolls: a
/// bubble by its color, a reply, which has none, by one behind its text.
#[derive(Clone, Copy)]
pub(crate) struct Landed {
    /// Whether code or a table of the reply runs past its prose.
    is_wide: bool,
}

impl Landed {
    /// `bubble`, which is a `variant`, marked if its message is.
    pub(crate) fn bubble(
        landed: Option<Self>,
        bubble: Bubble,
        variant: BubbleVariant,
        cx: &App,
    ) -> Bubble {
        let bubble = bubble.with_variant(variant);
        if landed.is_none() {
            return bubble;
        }
        let own = match variant {
            BubbleVariant::Outline => cx.theme().background,
            _ => cx.theme().muted,
        };
        bubble.content(BubbleContent::new().bg(on(own, cx)))
    }

    /// The color behind part `part` of a reply, whose prose takes `prose` of its
    /// column. It joins that of the part before, and goes on over the gap
    /// `below` to the next, if one follows.
    pub(crate) fn behind(
        self,
        prose: f32,
        (part, below): (usize, Option<Rems>),
        cx: &App,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let radius = theme.radius_lg;
        // Less above and below: a line of text is taller than its letters.
        let (beside, over) = (space::SIBLING, space::PART);
        let first = part == 0;
        let color = div()
            .id("message-highlight")
            .test_support()
            .absolute()
            .left(-beside)
            .right(-beside)
            .top(if first { -over } else { Rems(0.) })
            .bottom(-below.unwrap_or(over))
            .when(first, |it| it.rounded_t(radius))
            .when(below.is_none(), |it| it.rounded_b(radius))
            .bg(on(theme.background, cx));
        div()
            .absolute()
            .inset_0()
            .w(relative(if self.is_wide { 1. } else { prose }))
            .child(color)
    }
}

/// What a list's selected row looks like on `color`.
fn on(color: Hsla, cx: &App) -> Hsla {
    color.blend(cx.theme().list_active)
}

/// The entry that draws `surface`.
pub(crate) fn surface_entry(
    surface: &str,
    entries: &[Entry],
    surfaces: &Surfaces,
) -> Option<usize> {
    entries
        .iter()
        .rposition(|entry| draws_surface(surface, entry, surfaces))
}

/// Whether `entry` draws `surface`.
pub(crate) fn draws_surface(surface: &str, entry: &Entry, surfaces: &Surfaces) -> bool {
    matches!(entry, Entry::Surface(shown) if shown.surface() == surface
        && surfaces.panel(shown).is_some())
}

/// A turn beside the one on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Beside {
    Previous,
    Next,
}

impl Transcript {
    /// Goes to `goal`, once it is loaded.
    pub(crate) fn go_to(&self, goal: Goal, entries: &[Entry], surfaces: &Surfaces, cx: &App) {
        self.let_scroll();
        self.let_go();
        let stage = if self.is_loaded(&goal, entries, surfaces, cx) {
            goal.first_stage()
        } else {
            Stage::Sought(cx.background_executor().now())
        };
        *self.rail.jump.borrow_mut() = Some(Jump { goal, stage });
    }

    /// Whether pages are to come in for what a jump goes to.
    pub(crate) fn seeks(&self) -> bool {
        let jump = self.rail.jump.borrow();
        (jump.as_ref()).is_some_and(|jump| matches!(jump.stage, Stage::Sought(_)))
    }

    /// Goes to what is sought, if the pages brought it in.
    pub(crate) fn land_sought(&self, entries: &[Entry], surfaces: &Surfaces, cx: &App) {
        let mut slot = self.rail.jump.borrow_mut();
        let sought = (slot.as_mut()).filter(|jump| matches!(jump.stage, Stage::Sought(_)));
        if let Some(jump) = sought.filter(|jump| self.is_loaded(&jump.goal, entries, surfaces, cx))
        {
            jump.stage = jump.goal.first_stage();
        }
    }

    /// Whether a jump went to `entry`, and the user hasn't scrolled since.
    pub(crate) fn landed_on(&self, entry: &Entry) -> Option<Landed> {
        let jump = self.rail.jump.borrow();
        let jump = jump.as_ref().filter(|jump| jump.marks_message())?;
        let Goal::Message(at) = &jump.goal else {
            return None;
        };
        entry.is_at(at).then(|| Landed {
            is_wide: matches!(entry, Entry::Agent(reply) if wide_tables::runs_wide(reply.text())),
        })
    }

    /// The part a jump is on its way to.
    pub(crate) fn goes_to_part(&self) -> Option<PartId> {
        match &self.rail.jump.borrow().as_ref()?.goal {
            Goal::Part(part) => Some(part.clone()),
            Goal::Turn(_) | Goal::Message(_) => None,
        }
    }

    /// Forgets the jump, over or not, as the user goes elsewhere.
    pub(crate) fn forget_jump(&self) {
        self.rail.jump.take();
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

    /// The jump's next step, before the list is laid out. Returns the part it
    /// lands on with it.
    pub(crate) fn step_jump(
        &self,
        entries: &[Entry],
        surfaces: &Surfaces,
        window: &Window,
        cx: &mut App,
    ) -> Option<PartId> {
        let mut slot = self.rail.jump.borrow_mut();
        let jump = slot.as_mut()?;
        let glide = match jump.stage {
            Stage::Sought(_) => return None,
            Stage::Finding => None,
            Stage::Landing(glide) => glide,
            Stage::Landed(at) => {
                let is = self
                    .spot(&jump.goal, entries, surfaces, cx)
                    .and_then(|spot| self.scroll.drawn_at(spot.item));
                match (at, is) {
                    (None, Some(is)) => jump.stage = Stage::Landed(Some(is)),
                    (Some(at), Some(is)) if (is - at).abs() < super::still(window) => {}
                    _ => *slot = None,
                }
                return None;
            }
        };
        let Some(Spot { item, down }) = self.spot(&jump.goal, entries, surfaces, cx) else {
            *slot = None;
            return None;
        };
        if down.is_none() && matches!(jump.stage, Stage::Finding) {
            self.scroll.find(item);
            jump.stage = Stage::Landing(None);
            window.request_animation_frame();
            return None;
        }
        let landing = if matches!(jump.goal, Goal::Message(_)) {
            // A newly loaded message may have no height until the list draws it.
            let view = self.scroll.view().size.height;
            let height = self.scroll.heights.borrow().of(item);
            if height.is_none() && matches!(jump.stage, Stage::Finding) {
                self.scroll.put(item, Pixels::ZERO, cx);
                jump.stage = Stage::Landing(None);
                window.request_animation_frame();
                return None;
            }
            (view - height.unwrap_or(view)).max(Pixels::ZERO) / 2.
        } else {
            LANDING.to_pixels(window.rem_size()) - down.unwrap_or_default()
        };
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
        let mut landed = None;
        if through < 1. {
            window.request_animation_frame();
            jump.stage = Stage::Landing(Some(glide));
        } else if let Goal::Part(part) = &jump.goal {
            landed = Some(part.clone());
            *slot = None;
        } else {
            jump.stage = Stage::Landed(None);
        }
        self.scroll.put(item, landing + left, cx);
        landed
    }

    /// How far below its landing a glide to `item` starts: from where it is
    /// on screen, or half a view short of it. A tall surface can be on screen
    /// with the part of it far away.
    fn short_of(&self, item: usize, landing: Pixels) -> Pixels {
        let view = self.scroll.view().size.height;
        let far = self.scroll.drawn_at(item).map(|at| at - landing);
        if let Some(far) = far.filter(|far| landing > Pixels::ZERO || far.abs() <= view) {
            return far;
        }
        let half = view / 2.;
        let above = far.map_or_else(
            || (self.scroll.drawn().keys().next()).is_some_and(|&first| item < first),
            |far| far < Pixels::ZERO,
        );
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
            jump.as_ref().and_then(|jump| turns.index_of(jump.turn()?))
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

    fn is_loaded(&self, goal: &Goal, entries: &[Entry], surfaces: &Surfaces, cx: &App) -> bool {
        self.spot(goal, entries, surfaces, cx).is_some()
    }

    fn spot(&self, goal: &Goal, entries: &[Entry], surfaces: &Surfaces, cx: &App) -> Option<Spot> {
        match goal {
            Goal::Turn(id) => Some(Spot {
                item: self.prompt_item(id, entries)?,
                down: Some(Pixels::ZERO),
            }),
            Goal::Message(at) => {
                let entry = entries.iter().rposition(|entry| entry.is_at(at))?;
                Some(Spot {
                    item: self.item_of_row(self.timeline.row_of(entry)?),
                    down: Some(Pixels::ZERO),
                })
            }
            Goal::Part(part) => {
                let entry = surface_entry(part.surface(), entries, surfaces)?;
                Some(Spot {
                    item: self.item_of_row(self.timeline.row_of(entry)?),
                    down: surfaces.place(part, cx).map(|place| place.down),
                })
            }
        }
    }

    /// Which way `part` is from what is on screen, on the surface that entry
    /// `entry` draws; `None` if it is on screen, or nothing was drawn yet.
    pub(crate) fn way_to(
        &self,
        part: &PartId,
        entry: usize,
        surfaces: &Surfaces,
        window: &Window,
        cx: &App,
    ) -> Option<Way> {
        let item = self.item_of_row(self.timeline.row_of(entry)?);
        let drawn = self.scroll.drawn();
        let (&first, _) = drawn.first_key_value()?;
        let Some(row) = drawn.get(&item) else {
            return Some(if item < first { Way::Up } else { Way::Down });
        };
        let view = self.scroll.view();
        let up = |is_above| if is_above { Way::Up } else { Way::Down };
        let Some(place) = surfaces.place(part, cx) else {
            // In a section that is shut, or a tab that doesn't show.
            return Some(up(row.center().y < view.center().y));
        };
        let seen = place.bounds.intersect(&view).size.height;
        let enough = SEEN
            .to_pixels(window.rem_size())
            .min(place.bounds.size.height);
        (seen < enough).then(|| up(place.bounds.top() < view.top()))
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
