//! Arrow keys between a graph's items: the nearest item in the arrow's
//! direction, as the eye sees the canvas.

use gpui_kit::{Pixels, Point};

/// Where an arrow key moves focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    /// A unit step this way, with y growing down as on screen.
    fn step(self) -> (f32, f32) {
        match self {
            Self::Left => (-1., 0.),
            Self::Right => (1., 0.),
            Self::Up => (0., -1.),
            Self::Down => (0., 1.),
        }
    }
}

/// How much more a step to the side counts than a step ahead: an item off
/// to the side loses to one further ahead, so Right keeps to its row.
const SIDEWAYS: f32 = 2.;

/// How far ahead, in pixels, an item must be to count as that way: half a
/// pixel, so an item level with the focused one, give or take rounding, is
/// not.
const AHEAD: f32 = 0.5;

/// The item of `items` nearest `from` in `direction`: of those ahead, the one
/// with the least distance ahead plus [`SIDEWAYS`] times the distance to the
/// side, the first of `items` on a tie. `None` when nothing lies that way.
pub(super) fn nearest<K>(
    from: Point<Pixels>,
    direction: Direction,
    items: impl IntoIterator<Item = (K, Point<Pixels>)>,
) -> Option<K> {
    let (dx, dy) = direction.step();
    items
        .into_iter()
        .filter_map(|(item, at)| {
            let (x, y) = (f32::from(at.x - from.x), f32::from(at.y - from.y));
            let ahead = x * dx + y * dy;
            let aside = (x * dy - y * dx).abs();
            (ahead > AHEAD).then_some((item, ahead + SIDEWAYS * aside))
        })
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(item, _)| item)
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "tests place items in pixels, as the window does"
)]
mod tests {
    use gpui_kit::{point, px};

    use super::*;

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    /// A ring: the middle node and four around it, the east one a little
    /// low, plus a far one straight below.
    fn ring() -> Vec<(&'static str, Point<Pixels>)> {
        vec![
            ("middle", at(0., 0.)),
            ("east", at(200., 30.)),
            ("west", at(-200., 0.)),
            ("north", at(0., -150.)),
            ("south", at(0., 150.)),
            ("far-south", at(10., 400.)),
        ]
    }

    #[test]
    fn arrows_move_to_the_nearest_item_that_way() {
        let from = at(0., 0.);
        let to = |direction| nearest(from, direction, ring());
        assert_eq!(to(Direction::Right), Some("east"));
        assert_eq!(to(Direction::Left), Some("west"));
        assert_eq!(to(Direction::Up), Some("north"));
        assert_eq!(to(Direction::Down), Some("south"));
    }

    /// Down from the east node finds south, below and to the side, before
    /// nothing: an arrow reaches every item off the straight line.
    #[test]
    fn an_arrow_reaches_items_off_its_line_and_stops_at_the_edge() {
        assert_eq!(
            nearest(at(200., 30.), Direction::Down, ring()),
            Some("south")
        );
        assert_eq!(nearest(at(10., 400.), Direction::Down, ring()), None);
    }
}
