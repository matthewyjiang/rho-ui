//! The lines under a graph's items: edges, satellites' tethers and the
//! rubber band of a connect, painted on a canvas. A canvas has no identity,
//! focus or hit testing, so everything a person points at is an element
//! above it.

use gpui_kit::{point, rems, Hsla, PathBuilder, Pixels, Point, Rems, Window};

use super::{Line, Tone};

/// An edge's width at the default text size: 1.5 pixels.
const EDGE: Rems = rems(0.093_75);
/// A selected edge's width, and the rubber band's: 2.5 pixels.
const SELECTED_EDGE: Rems = rems(0.156_25);
/// A tether's width, fainter than any edge so it never reads as one: 1 pixel.
const TETHER: Rems = rems(0.0625);
/// A dashed line's dash and gap: 6 and 4 pixels.
const DASH: [Rems; 2] = [rems(0.375), rems(0.25)];

/// The theme's colours for the lines, read once a frame.
#[derive(Debug, Clone, Copy)]
pub(super) struct Palette {
    pub(super) edge: Hsla,
    pub(super) tether: Hsla,
    pub(super) danger: Hsla,
    pub(super) selected: Hsla,
}

/// How an edge is inked: in its tone, or wider in the ring colour when
/// selected.
#[derive(Debug, Clone, Copy)]
pub(super) enum Ink {
    Tone(Tone),
    Selected,
}

/// Paints an edge from `from` to `to`.
pub(super) fn edge(
    from: Point<Pixels>,
    to: Point<Pixels>,
    line: Line,
    ink: Ink,
    palette: Palette,
    window: &mut Window,
) {
    let rem = window.rem_size();
    let (width, color) = match ink {
        Ink::Selected => (SELECTED_EDGE, palette.selected),
        Ink::Tone(Tone::Muted) => (EDGE, palette.edge),
        Ink::Tone(Tone::Danger) => (EDGE, palette.danger),
    };
    let mut builder = PathBuilder::stroke(width.to_pixels(rem));
    if line == Line::Dashed {
        builder = builder.dash_array(&DASH.map(|length| length.to_pixels(rem)));
    }
    builder.move_to(from);
    builder.line_to(to);
    draw(builder, color, window);
}

/// Paints a satellite's tether to its node.
pub(super) fn tether(
    from: Point<Pixels>,
    to: Point<Pixels>,
    palette: Palette,
    window: &mut Window,
) {
    let mut builder = PathBuilder::stroke(TETHER.to_pixels(window.rem_size()));
    builder.move_to(from);
    builder.line_to(to);
    draw(builder, palette.tether, window);
}

/// Paints a connect's rubber band: a dashed curve that leaves the source's
/// handle sideways and reaches `to` sideways.
pub(super) fn band(from: Point<Pixels>, to: Point<Pixels>, palette: Palette, window: &mut Window) {
    let rem = window.rem_size();
    let mut builder = PathBuilder::stroke(SELECTED_EDGE.to_pixels(rem))
        .dash_array(&DASH.map(|length| length.to_pixels(rem)));
    let reach = (to.x - from.x).abs() / 2.;
    builder.move_to(from);
    builder.cubic_bezier_to(to, point(from.x + reach, from.y), point(to.x - reach, to.y));
    draw(builder, palette.selected, window);
}

fn draw(builder: PathBuilder, color: Hsla, window: &mut Window) {
    // A path too small to tessellate, such as an edge between two nodes at
    // one spot, draws nothing either way.
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}
