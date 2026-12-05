//! rho-ui's motion: how the sidebar and the right panel open and shut, how
//! a message enters and how streamed text fades in, all timed by GPUI Kit's
//! `MotionTokens` (the theme's), so they move alike.
//!
//! Reduced motion follows the OS: Kit reads its setting at start and
//! follows it, and the motion here settles on its first frame while it asks
//! for less. Nothing waits for a move to end: the keyboard and the pane's
//! state change at once, and a pane's content takes clicks wherever it
//! shows.

use std::cell::Cell;
use std::fmt;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::motion::{Easing, MotionStatus, Transition, TransitionState};
use gpui_kit::component::{text::TextViewMotion, ActiveTheme as _};
use gpui_kit::{
    div, Animation, AnimationElement, AnimationExt as _, AnyView, App, Div, ElementId, IntoElement,
    ParentElement as _, Rems, StyleRefinement, Styled, Window,
};

/// Where a pane that opens and shuts is headed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Toward {
    Open,
    Shut,
}

/// How a pane's last change of [`Toward`] plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Pace {
    /// The user opened or shut it: it moves there.
    #[default]
    Moves,
    /// The window made room for it or took it away: it is there at once,
    /// as the window's own resize already moves everything.
    Jumps,
}

/// Where a pane that opens and shuts is headed, and how it goes there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Heading {
    pub(crate) toward: Toward,
    pub(crate) pace: Pace,
}

/// How far a pane that opens and shuts is open, which moves over the
/// theme's normal duration on its move curve. Its owner keeps it with the
/// pane's state; whoever lays the pane out samples it once a frame, and the
/// pane reads that sample ([`Self::last`]), as clones share it. A drag of
/// the pane's edge changes its width, not this, so it never lags the
/// pointer.
#[derive(Clone, Default)]
pub(crate) struct Openness {
    state: TransitionState<f32>,
    last: Rc<Cell<Option<Shown>>>,
}

impl Openness {
    /// How far open the pane is this frame, as `heading` says. Asks for the
    /// next frame while it moves. Its first sample is at rest.
    pub(crate) fn sample(&self, heading: Heading, window: &mut Window, cx: &mut App) -> Shown {
        let tokens = cx.theme().motion_tokens();
        let duration = match heading.pace {
            Pace::Moves => tokens.duration_normal,
            Pace::Jumps => Duration::ZERO,
        };
        let policy = Transition::new(duration).easing(tokens.easing_move.clone());
        let target = match heading.toward {
            Toward::Open => 1.,
            Toward::Shut => 0.,
        };
        let sampled = self.state.sample(target, policy, window, cx);
        let moving = matches!(
            sampled.status,
            MotionStatus::Delayed | MotionStatus::Running
        );
        let shown = Shown {
            open: if moving { sampled.value } else { target },
            toward: heading.toward,
        };
        self.last.set(Some(shown));
        shown
    }

    /// This frame's sample, once the pane was laid out.
    pub(crate) fn last(&self) -> Option<Shown> {
        self.last.get()
    }
}

impl fmt::Debug for Openness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Openness")
    }
}

/// How far open a pane is drawn this frame ([`Openness::sample`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shown {
    /// From `0.`, shut, to `1.`, open: exactly one of those at rest.
    open: f32,
    toward: Toward,
}

impl Shown {
    /// Whether the pane is drawn: while it opens, is open, or still shuts.
    pub(crate) fn is_drawn(self) -> bool {
        self.toward == Toward::Open || self.open > 0.
    }

    /// How wide its column is, from `rest` wide shut to `open` wide open.
    pub(crate) fn width(self, rest: Rems, open: Rems) -> Rems {
        rest + (open - rest) * self.open
    }
}

/// The column of a pane that opens and shuts, `shown` open, from `rest`
/// wide shut to `open` wide open. While the pane is drawn, it is laid out
/// `open` wide at the column's start and clipped by it, so its content
/// doesn't reflow as it moves; shut, it is laid out `rest` wide. Its cached
/// view draws anew each frame it moves, as its bounds and clip change, and
/// so on the frame it comes to rest, when it reads [`Openness::last`].
pub(crate) fn column(pane: AnyView, rest: Rems, open: Rems, shown: Shown) -> Div {
    let laid_out = if shown.is_drawn() { open } else { rest };
    div()
        .w(shown.width(rest, open))
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .child(pane.cached(StyleRefinement::default().w(laid_out).h_full()))
}

/// Plays the entrance of something that just came on `element`, keyed by
/// `id`, from the frame it is first drawn: it fades in as it rises the
/// theme's short distance into place, over the theme's normal duration on
/// its enter curve. Under it, `element` is laid out where it rests, so it
/// moves nothing around it. A shadow it casts shows once it is in place:
/// GPUI fades each layer apart, so a fading surface would show its own
/// shadow through it as a dark slab (Kit's `dropdown_popup` says the same,
/// and ramps its shadow late with a helper of its own).
///
/// GPUI's own animation: Kit's `Presence` and transitions need the window,
/// which a transcript row's builder doesn't get.
pub(crate) fn enter<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    element: E,
    cx: &App,
) -> AnimationElement<E> {
    let tokens = cx.theme().motion_tokens();
    let easing = tokens.easing_enter.clone();
    let rise = tokens.distance_short;
    element.with_animation(
        id,
        Animation::new(tokens.duration_normal).with_easing(move |t| easing.sample(t).clamp(0., 1.)),
        move |element, shown| {
            let element = element.relative().top(rise * (1. - shown)).opacity(shown);
            if shown < 1. {
                element.shadow_none()
            } else {
                element
            }
        },
    )
}

/// Whether something that came `ago` still plays its entrance: drawn again
/// after that, as when scrolled back to, it is drawn at rest. Its entrance
/// starts on the frame that first draws it, a frame or a few after it came,
/// so it may play on for a second duration ([`ENTRANCE_SLACK`]).
pub(crate) fn still_entering(ago: Duration, cx: &App) -> bool {
    ago < cx.theme().motion_tokens().duration_normal * ENTRANCE_SLACK
}

/// How many entrances long something that came may still play its own: a
/// first draw up to one whole entrance late (180 ms, 11 frames at 60 Hz)
/// still ends in place, rather than jumping there.
const ENTRANCE_SLACK: u32 = 2;

/// How streamed text fades in: what an update adds reaches full color over
/// the theme's normal duration, word after word, as Kit's own stream fade
/// does over a slower 280 ms. The words are in place at once; only their
/// color comes up.
pub(crate) fn stream_fade(cx: &App) -> TextViewMotion {
    TextViewMotion::default()
        .with_stream_fade(cx.theme().motion_tokens().duration_normal)
        // Kit's own stagger and curve (`gpui-component`'s `text/compat.rs`).
        .with_stream_fade_stagger(Duration::from_millis(10))
        .with_stream_fade_easing(Easing::EaseOut)
}
