//! rho-ui's motion: how the sidebar and the right panel open and shut,
//! timed by GPUI Kit's `MotionTokens` (the theme's), so they move alike.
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

use gpui_kit::base::motion::{MotionStatus, Transition, TransitionState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    div, AnyView, App, Div, ParentElement as _, Rems, StyleRefinement, Styled as _, Window,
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
