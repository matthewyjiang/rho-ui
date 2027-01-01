//! rho-ui's motion: how the sidebar and the right panel open and shut, how
//! a message enters, how streamed text fades in and how a joined group's
//! selection moves, all timed by GPUI Kit's
//! `MotionTokens` (the theme's), so they move alike.
//!
//! Reduced motion follows the OS: Kit reads its setting at start and
//! follows it, as `web/reduce_motion.rs` does in a page, and the motion
//! here settles on its first frame while it asks for less. Nothing waits
//! for a move to end: the keyboard and the pane's state change at once, and
//! a pane's content takes clicks wherever it shows.

use std::cell::Cell;
use std::fmt;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::motion::{
    transition_with_status, Easing, MotionStatus, Transition, TransitionState,
};
use gpui_kit::component::{
    bubble::{Bubble, BubbleContent, BubbleVariant},
    text::TextViewMotion,
    ActiveTheme as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, relative, Animation, AnimationElement, AnimationExt as _, AnyElement, AnyView, App,
    Bounds, Div, Element, ElementId, GlobalElementId, Hsla, InspectorElementId, IntoElement,
    LayoutId, ParentElement as _, Pixels, Point, Rems, StyleRefinement, Styled, Window,
};

/// Where a pane that opens and shuts is headed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Toward {
    Open,
    Shut,
}

impl Toward {
    /// How far open a pane is once there.
    fn end(self) -> f32 {
        match self {
            Self::Open => 1.,
            Self::Shut => 0.,
        }
    }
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
/// pane reads that sample ([`Self::shown`]), as clones share it. A drag of
/// the pane's edge changes its width, not this, so it never lags the
/// pointer.
#[derive(Clone, Default)]
pub(crate) struct Openness {
    /// How wide, on the move curve.
    width: TransitionState<f32>,
    /// How far through the move, evenly in time: what the pane's parts
    /// fade by ([`Shown::contents`], [`Shown::stand_in`]). The move curve
    /// covers three quarters of the width in its first 67 ms, so fades
    /// that followed the width would be over before the pane got there.
    /// It rests when the width does, as a reversal can give the two
    /// different durations, and the pane redraws only while its width
    /// moves.
    time: TransitionState<f32>,
    last: Rc<Cell<Option<Shown>>>,
}

impl Openness {
    /// How far open the pane is this frame, as `heading` says, from `rest`
    /// wide shut to `open` wide open. Asks for the next frame while it
    /// moves. Its first sample is at rest.
    pub(crate) fn sample(
        &self,
        heading: Heading,
        widths: (Rems, Rems),
        window: &mut Window,
        cx: &mut App,
    ) -> Shown {
        let tokens = cx.theme().motion_tokens().clone();
        let duration = match heading.pace {
            Pace::Moves => tokens.duration_normal,
            Pace::Jumps => Duration::ZERO,
        };
        let target = heading.toward.end();
        let mut sample = |state: &TransitionState<f32>, policy| {
            let sampled = state.sample(target, policy, window, cx);
            let moving = matches!(
                sampled.status,
                MotionStatus::Delayed | MotionStatus::Running
            );
            moving.then_some(sampled.value)
        };
        let open = sample(
            &self.width,
            Transition::new(duration).easing(tokens.easing_move),
        );
        let through = sample(&self.time, Transition::new(duration).ease(|t| t));
        let (rest, wide) = widths;
        let shown = match open {
            Some(open) => Shown {
                open,
                through: through.unwrap_or(target),
                drawn: rest + (wide - rest) * open,
                toward: heading.toward,
                moving: true,
            },
            None => Shown::at_rest(heading.toward, widths),
        };
        self.last.set(Some(shown));
        shown
    }

    /// This frame's sample, once the pane was laid out; before its first,
    /// at rest `toward`, its width unknown and, at rest, unread. For a view
    /// as it draws: while the pane moves, the view draws anew each frame, up
    /// to the one it comes to rest, as GPUI doesn't see it read the sample
    /// and would keep it as it was.
    pub(crate) fn shown(&self, toward: Toward, window: &Window) -> Shown {
        let at_rest = || Shown::at_rest(toward, (Rems(0.), Rems(0.)));
        let shown = self.last.get().unwrap_or_else(at_rest);
        if shown.is_moving() {
            window.request_animation_frame();
        }
        shown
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
    /// The same, evenly in time ([`Openness::time`]).
    through: f32,
    /// How wide its column is.
    drawn: Rems,
    toward: Toward,
    /// Whether its width is on its way open or shut.
    moving: bool,
}

/// Where in a move, evenly in time from shut (`0.`) to open (`1.`), what
/// stands in for a shut pane is gone. Shutting, the sidebar's rail fades in
/// over the last 72 ms of 180, from when the pane is down to 7% of its
/// width; opening, it fades out over the first 72 ms, as the pane gets 80%
/// open. Any sooner and it would sit over the wide pane; much later and it
/// would be all but a pop. Below a half, so halfway only the pane shows.
const STAND_IN_GONE: f32 = 0.4;

/// Where in a move, as [`STAND_IN_GONE`], an open pane's contents are gone,
/// and whole. Shutting, they hold until 54 ms, as the pane slides down to a
/// third of its width, and fade out by 162 ms, when 0.4% of it is left:
/// none of them are left to vanish at the end. Opening, they fade in from
/// 18 ms, as the pane is 16% open, until 126 ms, at 96%, so it is never a
/// blank slab. They cross the rail from 18 to 72 ms of either.
const CONTENTS: (f32, f32) = (0.1, 0.7);

impl Shown {
    /// At rest `toward`, `rest` wide shut and `open` wide open.
    fn at_rest(toward: Toward, (rest, open): (Rems, Rems)) -> Self {
        Self {
            open: toward.end(),
            through: toward.end(),
            drawn: match toward {
                Toward::Open => open,
                Toward::Shut => rest,
            },
            toward,
            moving: false,
        }
    }

    /// Whether the pane is drawn: while it opens, is open, or still shuts.
    pub(crate) fn is_drawn(self) -> bool {
        self.toward == Toward::Open || self.open > 0.
    }

    /// Whether it is on its way open or shut.
    pub(crate) fn is_moving(self) -> bool {
        self.moving
    }

    /// The opacity of the open pane's contents while it moves, `None` at
    /// rest, when they are whole.
    pub(crate) fn fade(self) -> Option<f32> {
        self.moving.then(|| self.contents())
    }

    /// How strongly the open pane's contents show, from `0.` to `1.`: they
    /// fade as it shuts, and come in as it opens ([`CONTENTS`]).
    pub(crate) fn contents(self) -> f32 {
        let (gone, whole) = CONTENTS;
        ((self.through - gone) / (whole - gone)).clamp(0., 1.)
    }

    /// How strongly what stands in for the shut pane shows, from `0.` to
    /// `1.`: the sidebar's rail, the title bar's toggle for the right panel
    /// ([`STAND_IN_GONE`]).
    pub(crate) fn stand_in(self) -> f32 {
        1. - (self.through / STAND_IN_GONE).clamp(0., 1.)
    }

    /// How wide its column is.
    pub(crate) fn drawn(self) -> Rems {
        self.drawn
    }

    /// How much, from `0.` to `1.`, of `room`, which what stands in for the
    /// shut pane takes beside it, to keep: at least all that the pane's
    /// column has given up, so what is beside both slides with the column's
    /// edge and never past where it rests; and as much as the stand-in
    /// shows ([`Self::stand_in`]), so it fades rather than is cut away
    /// when the column, opening, takes its room in a frame.
    pub(crate) fn room_kept(self, room: Rems) -> f32 {
        let given_up = if self.moving {
            (1. - self.drawn.0 / room.0).clamp(0., 1.)
        } else {
            0.
        };
        given_up.max(self.stand_in())
    }
}

/// Which edge of its column a pane keeps: the one at the window's edge, so
/// what is there stays put, under the pointer that toggled it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Anchor {
    /// The column's start: the sidebar, at the window's left.
    Start,
    /// The column's end: the right panel, at the window's right.
    End,
}

/// The column of a pane that opens and shuts, `shown` open, from `rest`
/// wide shut to `open` wide open. While the pane is drawn, it is laid out
/// `open` wide against the column's `anchor` edge and clipped by it, so its
/// content doesn't reflow as it moves; shut, it is laid out `rest` wide.
/// While it moves, the column draws the pane's border, in `edge`, on its
/// other side, where the pane's own is clipped away. Its view, which reads
/// [`Openness::shown`], is cached the same way moving and at rest: a change
/// of its place in the element tree as its clip changes can panic GPUI Fast
/// ("invalid `SlotMap` key used").
pub(crate) fn column(
    pane: AnyView,
    (rest, open): (Rems, Rems),
    shown: Shown,
    anchor: Anchor,
    edge: Hsla,
) -> Div {
    let laid_out = if shown.is_drawn() { open } else { rest };
    let pane = pane.cached(StyleRefinement::default().w(laid_out).h_full());
    let line = div().absolute().inset_0().border_color(edge);
    div()
        .relative()
        .w(shown.drawn())
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .map(|column| match anchor {
            Anchor::Start => column.child(pane),
            Anchor::End => column.child(div().absolute().top_0().right_0().h_full().child(pane)),
        })
        .when(shown.is_moving(), |column| {
            column.child(match anchor {
                Anchor::Start => line.border_r_1(),
                Anchor::End => line.border_l_1(),
            })
        })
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

/// A live change, timed from the event rather than the lifetime of a list
/// element. The same clock follows a prompt from the queue into history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Arrival(web_time::Instant);

impl Arrival {
    pub(crate) fn now(cx: &App) -> Option<Self> {
        (!cx.reduce_motion()).then(|| Self(cx.background_executor().now()))
    }

    /// Fade a companion of the message without changing its layout or
    /// letting a remount restart the delay.
    pub(crate) fn reveal_after(self, delay: Duration, window: &Window, cx: &App) -> f32 {
        let age = cx
            .background_executor()
            .now()
            .saturating_duration_since(self.0);
        let duration = cx.theme().motion_tokens().duration_normal;
        if cx.reduce_motion() || age >= delay + duration {
            return 1.;
        }
        window.request_animation_frame();
        let t = age.saturating_sub(delay).as_secs_f32() / duration.as_secs_f32();
        t * t * (3. - 2. * t)
    }

    pub(crate) fn transition(active: Option<Self>, cx: &App) -> Transition {
        let progress = active.and_then(|at| at.sample(cx));
        let t = cx.theme().motion_tokens();
        let left = progress.map_or(0., |p| 1. - p.through);
        Transition::new((t.duration_normal * 2).mul_f32(left)).easing(t.easing_move.clone())
    }

    pub(crate) fn sample(self, cx: &App) -> Option<Progress> {
        let age = cx
            .background_executor()
            .now()
            .saturating_duration_since(self.0);
        let tokens = cx.theme().motion_tokens();
        let duration = tokens.duration_normal * 2;
        (!cx.reduce_motion() && age < duration).then(|| {
            let through = age.as_secs_f32() / duration.as_secs_f32();
            Progress {
                through,
                remaining: 1. - tokens.easing_move.sample(through).clamp(0., 1.),
            }
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Departure {
    pub(crate) at: Arrival,
    /// None for a live message sent from another client.
    pub(crate) origin: Option<Point<Pixels>>,
}

pub(crate) fn bubble(
    bubble: Bubble,
    variant: BubbleVariant,
    departure: Option<Departure>,
    cx: &App,
) -> AnyElement {
    let bubble = bubble.with_variant(variant);
    let Some((progress, origin)) =
        departure.and_then(|sent| Some((sent.at.sample(cx)?, sent.origin)))
    else {
        return bubble.into_any_element();
    };
    match origin {
        Some(from) => progress.sent(bubble, variant, from, cx),
        None => progress.plain(bubble, cx).into_any_element(),
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Progress {
    through: f32,
    remaining: f32,
}

impl Progress {
    pub(crate) fn bubble_size(self, from: f32, to: f32) -> f32 {
        to + (from - to) * self.remaining
    }

    pub(crate) fn plain<E: Styled>(self, element: E, cx: &App) -> E {
        let rise = cx.theme().motion_tokens().distance_short;
        element
            .relative()
            .top(rise * self.remaining)
            .opacity(self.bubble_size(0., 1.))
    }

    pub(crate) fn position(self, from: Pixels, to: Pixels) -> Pixels {
        to + (from - to) * self.remaining
    }

    pub(crate) fn opacity(self) -> f32 {
        let t = (self.through * 2.).min(1.);
        t * t * (3. - 2. * t)
    }

    pub(crate) fn placeholder(self) -> f32 {
        // Let the text clear the field before its hint comes back.
        (self.through * 2. - 100. / 180.).clamp(0., 1.)
    }

    pub(crate) fn row(
        self,
        child: AnyElement,
        top: Option<Pixels>,
        carry: Rc<Cell<Option<Pixels>>>,
    ) -> AnyElement {
        place(child, move |bounds, w, _| {
            let dy = top
                .map(|from| (from - bounds.top()) * self.remaining)
                .or_else(|| carry.get())
                .unwrap_or_else(|| {
                    (w.content_mask().bounds.bottom() - bounds.top()) * self.remaining
                });
            carry.set(Some(dy));
            (point(Pixels::ZERO, dy), None)
        })
    }

    pub(crate) fn reply(
        self,
        bubble: Bubble,
        body: impl IntoElement,
        from: Point<Pixels>,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        // Kit’s BubbleContent sizes its border and text together. Grow a
        // separate outline so the text keeps its final line breaks.
        let tokens = theme.motion_tokens();
        let open = (self.through * 3.).min(1.);
        let shown = relative(tokens.easing_move.sample(open).clamp(0., 1.));
        let fade = ((self.through - 1. / 3.) * 2.).clamp(0., 1.);
        let outline = div()
            .absolute()
            .left_0()
            .top_0()
            .w(shown)
            .h(shown)
            .min_w(crate::bot_face::BESIDE)
            .min_h(crate::bot_face::BESIDE)
            .rounded(theme.radius_2xl())
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .opacity(open);
        // Preserve Kit’s border inset around the text, not the moving
        // outline: it should meet the resting border on its last frame.
        let content = BubbleContent::new().bg(theme.transparent).border_0();
        let text = div().border_1().border_color(theme.transparent).child(body);
        let bubble = bubble
            .content(content)
            .child(outline)
            .child(text.opacity(tokens.easing_move.sample(fade).clamp(0., 1.)));
        self.overlay(bubble, move |_| from)
    }

    fn overlay(
        self,
        bubble: Bubble,
        start: impl FnOnce(&Window) -> Point<Pixels> + 'static,
    ) -> AnyElement {
        Travel {
            child: Some(bubble.into_any_element()),
            overlay: true,
            offset: Some(move |bounds: Rect, w: &mut Window, _: &mut App| {
                ((start(w) - bounds.origin).map(|n| n * self.remaining), None)
            }),
        }
        .into_any_element()
    }

    fn sent(
        self,
        bubble: Bubble,
        variant: BubbleVariant,
        from: Point<Pixels>,
        cx: &App,
    ) -> AnyElement {
        let opacity = (self.through * 2.).min(1.);
        let surface = BubbleContent::new();
        let surface = if variant == BubbleVariant::Outline {
            surface
                .bg(cx.theme().background.opacity(opacity))
                .border_color(cx.theme().border.opacity(opacity))
        } else {
            surface.bg(cx.theme().muted.opacity(opacity))
        };
        let bubble = bubble.content(surface);
        self.overlay(bubble, move |w| {
            // BubbleContent's px_3, py_2 and border_1.
            #[expect(
                clippy::disallowed_methods,
                reason = "Kit's border_1 is one physical pixel"
            )]
            let border = gpui_kit::px(1.);
            from - point(w.rem_size() * 0.75 + border, w.rem_size() * 0.5 + border)
        })
    }
}

type Rect = Bounds<Pixels>;
type Offset = (Point<Pixels>, Option<gpui_kit::ContentMask<Pixels>>);

pub(crate) fn place(
    child: AnyElement,
    offset: impl FnOnce(Rect, &mut Window, &mut App) -> Offset + 'static,
) -> AnyElement {
    Travel {
        child: Some(child),
        offset: Some(offset),
        overlay: false,
    }
    .into_any_element()
}

/// Kit has no prepaint-only offset that can cross a scroller's clip.
/// Keep the final layout ID and defer only the bubbles that cross it.
struct Travel<F> {
    child: Option<AnyElement>,
    offset: Option<F>,
    overlay: bool,
}

impl<F: FnOnce(Rect, &mut Window, &mut App) -> Offset + 'static> Element for Travel<F> {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui_kit::ContentMask<Pixels>>;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let child = self.child.as_mut().expect("not yet deferred");
        (child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (delta, mask) = self.offset.take().expect("one prepaint")(bounds, window, cx);
        if self.overlay {
            window.request_animation_frame();
            if let Some(child) = self.child.take() {
                window.defer_draw(child, window.element_offset() + delta, 0, None);
            }
        } else if let Some(child) = &mut self.child {
            window.with_content_mask(mask, |w| {
                w.with_element_offset(delta, |w| child.prepaint(w, cx))
            });
        }
        mask
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        mask: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = &mut self.child {
            window.with_content_mask(*mask, |w| child.paint(w, cx));
        }
    }
}

/// How far an item of a joined group, keyed by `id`, is drawn selected
/// this frame, from `0.` to `1.`, on its way to `target`, one of those:
/// as the selection moves, the item it leaves fades out while the one it
/// lands on fades in, over the theme's normal duration on its move curve.
/// `None` at rest, where the group draws the item itself.
pub(crate) fn selection(
    id: impl Into<ElementId>,
    target: f32,
    window: &mut Window,
    cx: &mut App,
) -> Option<f32> {
    let tokens = cx.theme().motion_tokens().clone();
    let sampled = transition_with_status(
        (id, "selection"),
        target,
        Transition::new(tokens.duration_normal).easing(tokens.easing_move),
        window,
        cx,
    );
    matches!(
        sampled.status,
        MotionStatus::Delayed | MotionStatus::Running
    )
    .then_some(sampled.value)
}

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
