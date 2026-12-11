//! A canvas: its world, the view it shows the world in, and the pure sums
//! behind fitting the world in the view and zooming about a point; and how
//! much an item shows at the zoom it is drawn at.
//!
//! Lengths are rems at the window's own rem size, so a view keeps its
//! place as the UI scale changes. The world is drawn at `zoom` times that
//! size (the render module's `Zoomed`), its top-left corner at `pan` from the
//! view's.

use gpui_kit::{point, px, rems, size, Pixels, Point, Rems, Size};

/// The least a canvas zooms: 35%, below the 37% that ten machines ask of
/// a fit in the smallest window's Machines page (720 by 480 pixels), so
/// they show whole, clear of the controls. There a compact Machines card
/// (168 pixels) leaves its name 45 pixels, which hold ten characters at
/// the least text size ([`super::ItemState::legible`]).
pub(crate) const LEAST_ZOOM: f32 = 0.35;

/// The most a canvas zooms: 200%, where a compact Machines card (168
/// pixels at 100%) is 336 pixels, half the smallest window's width: closer
/// shows no more.
pub const MOST_ZOOM: f32 = 2.;

/// The room along a canvas's foot that a fit keeps clear for its zoom
/// controls, 40 pixels: the controls are 30 tall (a small Kit button, 24,
/// and the bar's padding and border) and stand 8 above the foot.
const CONTROLS_ROOM: Rems = rems(2.5);

/// The least a reveal pans: a pixel at the default text size, less than
/// which is rounding, not an item out of sight.
const NUDGE: Rems = rems(1. / 16.);

/// How much one step of the zoom buttons or keys zooms: ×1.25 in, ×0.8 out,
/// so the least zoom to 100% is five steps and 100% to the most three.
const STEP: f32 = 1.25;

/// One zoom of the buttons or keys.
#[derive(Debug, Clone, Copy)]
pub(super) enum Step {
    In,
    Out,
    /// To 100%.
    Actual,
}

impl Step {
    /// The zoom this step goes to from `zoom`.
    fn from(self, zoom: f32) -> f32 {
        match self {
            Self::In => zoom * STEP,
            Self::Out => zoom / STEP,
            Self::Actual => 1.,
        }
    }
}

/// How far a wheel's scroll goes for the zoom to grow by e (×2.72): 200
/// pixels, so 45 pixels of scroll zoom by ×1.25, as a button does.
#[expect(
    clippy::disallowed_methods,
    reason = "a wheel scrolls by physical pixels, whatever the text size"
)]
pub(super) const WHEEL_PER_E: Pixels = px(200.);

/// Below this zoom a canvas's items show [`Detail::Brief`]: 75%, where a
/// card's 12-pixel status line is 9 pixels.
pub(crate) const BRIEF_BELOW: f32 = 0.75;

/// The least share of its size text on a canvas is drawn at, however far
/// out it zooms: 60%, so a 14-pixel name is never under 8.4 pixels.
pub(super) const LEAST_TEXT: f32 = 0.6;

/// How much an item shows at the zoom it is drawn at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Detail {
    /// Everything.
    #[default]
    Full,
    /// Zoomed out below [`BRIEF_BELOW`]: what names the item, and what
    /// warns of trouble with it; the owner may show the rest on hover.
    Brief,
}

/// A canvas's world, and the view it is shown in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Canvas {
    /// Where the world's top-left corner is, in rems from a fixed point:
    /// a view is placed from that point, so the world's edges can move,
    /// as when a node goes past them, without what shows moving.
    pub origin: Point<f32>,
    /// The world the nodes are laid out in, which [`super::Layout`] spots
    /// are fractions of.
    pub world: Size<Rems>,
    /// The graph's own size, which its owner gives it.
    pub view: Size<Rems>,
}

impl Canvas {
    /// What a view `view` big leaves the world above the zoom controls: a
    /// world this big shows whole at 100%.
    pub fn room(view: Size<Rems>) -> Size<Rems> {
        size(view.width, rems((view.height - CONTROLS_ROOM).0.max(0.)))
    }

    /// The middle of the room above the controls, in rems from the view's
    /// top-left corner, which the zoom buttons and keys zoom about.
    pub(super) fn middle(self) -> Point<f32> {
        let room = Self::room(self.view);
        point(room.width.0 / 2., room.height.0 / 2.)
    }
}

/// How a canvas's view is placed: fitting its world until a person pans
/// or zooms, then where they put it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) enum Placing {
    /// The view fits the world, at whatever sizes they are drawn.
    #[default]
    Fitted,
    /// The view a person panned or zoomed to.
    Placed(View),
}

impl Placing {
    /// The view this placing shows `canvas` in.
    pub(super) fn view(self, canvas: Canvas) -> View {
        match self {
            Self::Fitted => View::fit(canvas),
            Self::Placed(view) => view,
        }
    }
}

/// What part of a canvas's world shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Where the world's (0, 0) is from the view's top-left corner, in
    /// rems.
    pan: Point<f32>,
    zoom: f32,
}

impl View {
    /// How big the world is drawn: 1 at 100%.
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Where a point of the world, `at` rems from the point the world's
    /// [`Canvas::origin`] is from, is in the view, in rems from the view's
    /// top-left corner.
    pub fn shown(&self, at: Point<f32>) -> Point<f32> {
        point(self.pan.x + at.x * self.zoom, self.pan.y + at.y * self.zoom)
    }

    /// The view that fits `canvas`'s world in its room above the controls,
    /// at most at 100% and at least at [`LEAST_ZOOM`], centred there.
    pub(super) fn fit(canvas: Canvas) -> Self {
        let (world, room) = (canvas.world, Canvas::room(canvas.view));
        let across = room.width.0 / world.width.0.max(f32::EPSILON);
        let down = room.height.0 / world.height.0.max(f32::EPSILON);
        let zoom = across.min(down).clamp(LEAST_ZOOM, 1.);
        let origin = canvas.origin;
        Self {
            pan: point(
                (room.width.0 - world.width.0 * zoom) / 2. - origin.x * zoom,
                (room.height.0 - world.height.0 * zoom) / 2. - origin.y * zoom,
            ),
            zoom,
        }
    }

    /// This view at `zoom`, within [`LEAST_ZOOM`] and [`MOST_ZOOM`],
    /// keeping the world's point under `about`, rems from the view's
    /// top-left corner, where it was.
    #[must_use]
    pub(super) fn zoomed_to(self, zoom: f32, about: Point<f32>) -> Self {
        let zoom = zoom.clamp(LEAST_ZOOM, MOST_ZOOM);
        let scale = zoom / self.zoom;
        Self {
            pan: point(
                about.x - (about.x - self.pan.x) * scale,
                about.y - (about.y - self.pan.y) * scale,
            ),
            zoom,
        }
    }

    /// This view zoomed a `step` about `about`, as [`View::zoomed_to`].
    #[must_use]
    pub(super) fn stepped(self, step: Step, about: Point<f32>) -> Self {
        self.zoomed_to(step.from(self.zoom), about)
    }

    /// This view zoomed by `factor` about `about`, as [`View::zoomed_to`].
    #[must_use]
    pub(super) fn zoomed(self, factor: f32, about: Point<f32>) -> Self {
        self.zoomed_to(self.zoom * factor, about)
    }

    /// This view moved just far enough to show a box `half` rems from its
    /// middle to each edge, around the world's point `center`, whole in
    /// `canvas`'s room above the controls; where the box is bigger than
    /// the room, from its top-left corner.
    #[must_use]
    pub(super) fn revealing(self, center: Point<f32>, half: Size<Rems>, canvas: Canvas) -> Self {
        let at = self.shown(center);
        let room = Canvas::room(canvas.view);
        let half = point(half.width.0 * self.zoom, half.height.0 * self.zoom);
        // How far the box sticks out past an edge of the room: the view
        // moves the other way by as much, unless by less than a pixel.
        let past = |at: f32, half: f32, room: f32| {
            let by = if at - half < 0. {
                half - at
            } else if at + half > room {
                (room - at - half).max(half - at)
            } else {
                0.
            };
            if by.abs() < NUDGE.0 {
                0.
            } else {
                by
            }
        };
        self.panned(point(
            past(at.x, half.x, room.width.0),
            past(at.y, half.y, room.height.0),
        ))
    }

    /// This view moved by `by` rems.
    #[must_use]
    pub(super) fn panned(self, by: Point<f32>) -> Self {
        Self {
            pan: point(self.pan.x + by.x, self.pan.y + by.y),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(world: (f32, f32), view: (f32, f32)) -> Canvas {
        Canvas {
            origin: point(0., 0.),
            world: size(rems(world.0), rems(world.1)),
            view: size(rems(view.0), rems(view.1)),
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    /// A world smaller than the view shows at 100%, centred in the room
    /// above the controls; a bigger one shrinks to fit, but never below
    /// the least zoom; wherever its corner is.
    #[test]
    fn a_fit_shows_the_world_at_most_at_100_percent() {
        let view = (40., 30.);
        let small = View::fit(canvas((20., 10.), view));
        assert!(close(small.zoom(), 1.));
        let room = 30. - CONTROLS_ROOM.0;
        assert!(close(small.pan.x, 10.) && close(small.pan.y, (room - 10.) / 2.));

        let wide = View::fit(canvas((80., 10.), view));
        assert!(close(wide.zoom(), 0.5), "{wide:?}");
        assert!(close(wide.shown(point(80., 0.)).x, 40.), "fills across");

        let huge = View::fit(canvas((400., 400.), view));
        assert!(close(huge.zoom(), LEAST_ZOOM), "{huge:?}");

        // A world whose corner isn't at (0, 0) shows just as one that is.
        let moved = Canvas {
            origin: point(-12., 7.),
            ..canvas((80., 10.), view)
        };
        let corner = View::fit(moved).shown(moved.origin);
        assert!(close(corner.x, wide.pan.x) && close(corner.y, wide.pan.y));
    }

    /// Zooming keeps the world's point under the pointer where it is, and
    /// stops at the limits.
    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let view = View::fit(canvas((20., 10.), (40., 30.)));
        let about = point(17., 9.);
        let world = point(
            (about.x - view.pan.x) / view.zoom(),
            (about.y - view.pan.y) / view.zoom(),
        );
        let zoomed = view.zoomed(STEP, about);
        let shown = zoomed.shown(world);
        assert!(
            close(shown.x, about.x) && close(shown.y, about.y),
            "{shown:?}"
        );

        let most = (0..20).fold(view, |view, _| view.zoomed(STEP, about));
        assert!(close(most.zoom(), MOST_ZOOM));
        let least = (0..20).fold(view, |view, _| view.zoomed(1. / STEP, about));
        assert!(close(least.zoom(), LEAST_ZOOM));
    }

    /// Revealing a box moves the view no further than shows it whole in
    /// the room above the controls, and not at all for a box in sight; one
    /// bigger than the room shows from its top-left corner.
    #[test]
    fn revealing_moves_just_far_enough() {
        let on = canvas((100., 100.), (40., 30.));
        let view = View::fit(on).zoomed_to(1., point(0., 0.));
        let half = size(rems(2.), rems(1.));
        let room = Canvas::room(on.view);

        let shown = view
            .revealing(point(90., 50.), half, on)
            .shown(point(90., 50.));
        assert!(close(shown.x + 2., room.width.0), "{shown:?}");
        let inside = view.revealing(shown_world(view, point(10., 10.)), half, on);
        assert_eq!(inside, view);

        let big = size(rems(30.), rems(30.));
        let corner = view
            .revealing(point(50., 50.), big, on)
            .shown(point(20., 20.));
        assert!(close(corner.x, 0.) && close(corner.y, 0.), "{corner:?}");
    }

    /// The world's point `view` shows at `at`.
    fn shown_world(view: View, at: Point<f32>) -> Point<f32> {
        point(
            (at.x - view.pan.x) / view.zoom(),
            (at.y - view.pan.y) / view.zoom(),
        )
    }
}
