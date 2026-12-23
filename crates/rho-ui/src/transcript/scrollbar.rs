//! The transcript's scrollbar. Kit's scroller has one, whose thumb says how
//! far down a pixel is among the rows laid out so far: as a drag brought
//! more rows in, or older history loaded, the same thumb meant another row,
//! and what was read jumped by the difference. This one moves what is read
//! by the share of the way the thumb went, from where it is.

use std::cmp::Ordering;

use gpui_kit::base::ScrollbarHandle;
use gpui_kit::{point, App, Bounds, ListOffset, Pixels, Point, Size};

use super::scroll::Scroll;

/// What the scrollbar asked for since the last frame, as it can't scroll
/// the list itself.
#[derive(Clone, Copy, Default)]
pub(super) struct Bar {
    drag: Option<Drag>,
    /// How far down the thumb was put, to scroll there.
    asked: Option<Pixels>,
}

/// A drag of the thumb.
#[derive(Clone, Copy)]
struct Drag {
    /// How far down the thumb is, and is as it was last scrolled to.
    at: Pixels,
    /// How far down it could go as the drag began: the thumb keeps its size
    /// and stays under the pointer while the drag lasts.
    most: Pixels,
    /// Whether the thumb was let go. What it asked for last still counts.
    ended: bool,
}

impl Drag {
    /// Where a list `now` down, of the `most` it can be, goes as the thumb
    /// goes to `asked`: by the same share of the way to that end.
    fn to(self, asked: Pixels, now: Pixels, most: Pixels) -> Pixels {
        match asked.cmp(&self.at) {
            Ordering::Less => now * (asked / self.at),
            Ordering::Equal => now,
            Ordering::Greater => now + (most - now) * ((asked - self.at) / (self.most - self.at)),
        }
    }
}

impl Scroll {
    /// How far down the list can scroll.
    fn most(&self) -> Pixels {
        (self.heights.borrow().total() - self.view().size.height).max(Pixels::ZERO)
    }

    /// The list was laid out: its scrollbar's thumb goes where that put it.
    pub(super) fn laid_out(&self, cx: &App) {
        self.put.set(None);
        self.at.set(self.scrolled(cx));
        self.rests(cx);
    }

    /// How far down the list is scrolled.
    fn scrolled(&self, cx: &App) -> Pixels {
        let top = self.top(cx);
        (self.heights.borrow().before(top.item_ix) + top.offset_in_item).min(self.most())
    }

    /// Scrolls where the scrollbar asked since the last frame.
    pub(super) fn follow_bar(&self, cx: &mut App) {
        let Bar { drag, asked } = self.bar.get();
        self.bar.set(Bar {
            drag: drag.filter(|drag| !drag.ended).map(|drag| Drag {
                at: asked.unwrap_or(drag.at),
                ..drag
            }),
            asked: None,
        });
        let Some(asked) = asked else {
            return;
        };
        let (now, most) = (self.scrolled(cx), self.most());
        let (to, ends) = match drag {
            // A press on the track goes there.
            None => (asked.min(most), asked >= most),
            Some(drag) => (drag.to(asked, now, most), asked >= drag.most),
        };
        let distance = to - now;
        if distance == Pixels::ZERO {
            return;
        }
        if ends {
            self.to_end(cx);
        } else if distance.abs() < self.view().size.height {
            self.by(distance, cx);
        } else {
            // Nothing in view stays: there is no need to lay out all between.
            let (item_ix, offset_in_item) = self.heights.borrow().at(to);
            self.to(
                ListOffset {
                    item_ix,
                    offset_in_item,
                },
                cx,
            );
        }
    }
}

impl ScrollbarHandle for Scroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.view()
    }

    fn offset(&self) -> Point<Pixels> {
        let bar = self.bar.get();
        let at = bar.asked.or(bar.drag.map(|drag| drag.at));
        point(Pixels::ZERO, -at.unwrap_or(self.at.get()))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let mut bar = self.bar.get();
        let most = bar.drag.map_or_else(|| self.most(), |drag| drag.most);
        bar.asked = Some((-offset.y).clamp(Pixels::ZERO, most));
        self.bar.set(bar);
    }

    fn content_size(&self) -> Size<Pixels> {
        let most = self
            .bar
            .get()
            .drag
            .map_or_else(|| self.most(), |drag| drag.most);
        let mut size = self.view().size;
        size.height += most;
        size
    }

    fn start_drag(&self) {
        let mut bar = self.bar.get();
        bar.drag = Some(Drag {
            at: self.at.get(),
            most: self.most(),
            ended: false,
        });
        self.bar.set(bar);
    }

    fn end_drag(&self) {
        let mut bar = self.bar.get();
        bar.drag = bar.drag.map(|drag| Drag {
            ended: true,
            ..drag
        });
        self.bar.set(bar);
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "a scrollbar tells its places in pixels"
)]
mod tests {
    use gpui_kit::px;

    use super::*;

    /// The thumb and the list reach either end together, however far apart
    /// they were as older history loaded during the drag, and the list never
    /// goes against the thumb.
    #[test]
    fn a_drag_goes_by_the_share_of_the_way_to_its_end() {
        let drag = Drag {
            at: px(200.),
            most: px(1000.),
            ended: false,
        };
        for (asked, to) in [
            (0., 0.),
            (100., 1500.),
            (200., 3000.),
            (600., 4000.),
            (1000., 5000.),
        ] {
            assert_eq!(drag.to(px(asked), px(3000.), px(5000.)), px(to), "{asked}");
        }
    }
}
