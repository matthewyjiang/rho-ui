//! The terminal's scrollbar: Kit's [`Scrollbar`] over libghostty's rows,
//! always shown while there are lines above the screen, so it also says when
//! the terminal is scrolled up.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use gpui_kit::{point, Bounds, Pixels, Point, Rems, Size, Window};
use libghostty_vt::{terminal::ScrollViewport, Terminal};

use super::Grid;

/// The terminal's padding at its right, which the scrollbar fills, so it
/// covers no text.
pub(super) const GUTTER: Rems = Rems(0.5);

/// Where the terminal is scrolled to, as Kit's scrollbar reads and sets it.
#[derive(Clone, Default)]
pub(super) struct Scrollback(Rc<Cell<Place>>);

#[derive(Clone, Copy, Default)]
struct Place {
    /// The rows on screen, with the gutter beside them.
    bounds: Bounds<Pixels>,
    /// A row's height.
    line: Pixels,
    /// Rows above the screen when scrolled to the bottom.
    above: usize,
    /// The row at the top of the screen, from the oldest kept.
    top: usize,
    /// Whether the scrollbar chose `top`, and the terminal isn't there yet.
    moved: bool,
}

impl Scrollback {
    /// Scrolls `terminal` to where the scrollbar was dragged, if it was.
    pub(super) fn apply(&self, terminal: &mut Terminal<'_, '_>) {
        let mut place = self.0.get();
        if std::mem::take(&mut place.moved) {
            // The bottom by name, so the screen follows output again even if
            // more came since it was drawn.
            terminal.scroll_viewport(if place.top == place.above {
                ScrollViewport::Bottom
            } else {
                ScrollViewport::Row(place.top)
            });
            self.0.set(place);
        }
    }

    /// Takes where `terminal` is scrolled to, drawn on `grid` with `gutter`
    /// at its right.
    pub(super) fn follow(&self, terminal: &Terminal<'_, '_>, grid: &Grid, gutter: Pixels) {
        let Ok(rows) = terminal.scrollbar() else {
            return;
        };
        let count = |rows: u64| usize::try_from(rows).unwrap_or(usize::MAX);
        let mut bounds = grid.bounds;
        bounds.size.width += gutter;
        self.0.set(Place {
            bounds,
            line: grid.cell.height,
            above: count(rows.total.saturating_sub(rows.len)),
            top: count(rows.offset),
            moved: false,
        });
    }

    /// The scrollbar, inside the gutter.
    pub(super) fn bar(&self, window: &Window) -> Scrollbar {
        in_gutter(Scrollbar::vertical(self).id("terminal-scrollbar"), window)
    }
}

/// `scrollbar`, always shown while there is more to scroll to, and fitted
/// to a padding of [`GUTTER`].
pub(super) fn in_gutter(scrollbar: Scrollbar, window: &Window) -> Scrollbar {
    let rem = window.rem_size();
    scrollbar.mode(ScrollbarMode::Always).styles(|styles| {
        styles
            .track(|track| track.width(rem * GUTTER.0))
            .thumb(|thumb| thumb.width(rem * 0.25).inset(rem * 0.125))
            .thumb_hover(|thumb| thumb.width(rem * 0.375).inset(rem * 0.0625))
            .thumb_active(|thumb| thumb.width(rem * 0.375).inset(rem * 0.0625))
    })
}

/// `rows` of `line` in pixels.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "the terminal keeps 10,000 rows, which f32 counts exactly"
)]
fn height(rows: usize, line: Pixels) -> Pixels {
    line * rows as f32
}

impl ScrollbarHandle for Scrollback {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.get().bounds
    }

    fn offset(&self) -> Point<Pixels> {
        let place = self.0.get();
        point(Pixels::ZERO, -height(place.top, place.line))
    }

    /// Whole rows: the nearest to `offset`. The next frame scrolls there.
    fn set_offset(&self, offset: Point<Pixels>) {
        let mut place = self.0.get();
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a row from 0, held to the rows there are"
        )]
        let top = (-offset.y / place.line).round().max(0.) as usize;
        place.top = top.min(place.above);
        place.moved = true;
        self.0.set(place);
    }

    fn content_size(&self) -> Size<Pixels> {
        let place = self.0.get();
        let mut size = place.bounds.size;
        size.height += height(place.above, place.line);
        size
    }
}
