//! The rows above the view, laid out before the user scrolls to them.
//!
//! Kit's scroller lays out rows only 400 px past the view (its
//! `LIST_OVERDRAW`), less than a flick covers while a page of older history
//! or a picture is on its way: the scroll stopped at the top of what was
//! loaded, and a picture grew under the reader. So [`Transcript::ahead`]
//! lays out what is [`SCREENS`] above it, about a screen of it a frame. That
//! starts the reads of its pictures, and tells how far the top of what is
//! loaded is, for the next page to be asked for.

use std::{ops::Range, rc::Rc};

use gpui_kit::{
    canvas, div, size, AnyElement, App, AvailableSpace, IntoElement, ListOffset,
    ParentElement as _, Pixels, Styled as _, Window,
};

use super::{scroll::Spot, Transcript};
use crate::parts::Edit;

/// How many of the view's heights above it are laid out, and loaded. The
/// fastest flick measured moved 160 px a frame, and a page over ssh took 12
/// frames: 1,920 px, in a view 650 px tall.
const SCREENS: f32 = 4.;

/// The most rows laid out in a frame, as those of a folded turn take no
/// height. A step's line is 24 px, so a view 650 px tall holds 27.
const ROWS: usize = 64;

/// How tall the list's items are at one width, as last laid out.
#[derive(Default)]
pub(super) struct Heights {
    width: Pixels,
    items: Vec<Option<Height>>,
}

#[derive(Clone, Copy)]
struct Height {
    height: Pixels,
    /// Whether the item may have changed since it was that tall.
    stale: bool,
}

impl Heights {
    /// Notes that `item` is `height` tall in a view `width` wide. At
    /// another width every item is another height.
    pub(super) fn note(&mut self, item: usize, height: Pixels, width: Pixels) {
        if self.width != width {
            self.width = width;
            self.remeasure(0..self.items.len());
        }
        if let Some(noted) = self.items.get_mut(item) {
            *noted = Some(Height {
                height,
                stale: false,
            });
        }
    }

    pub(super) fn splice(&mut self, edit: &Edit) {
        self.items
            .splice(edit.old.clone(), std::iter::repeat_n(None, edit.count));
    }

    /// `items` may have changed. They count as they were until laid out.
    pub(super) fn remeasure(&mut self, items: Range<usize>) {
        for noted in self.items[items].iter_mut().flatten() {
            noted.stale = true;
        }
    }

    /// How tall `item` is, if it was laid out as it is now.
    fn of(&self, item: usize) -> Option<Pixels> {
        let noted = (*self.items.get(item)?)?;
        (!noted.stale).then_some(noted.height)
    }

    /// How tall `items` are together, those not laid out yet as tall as the
    /// others are on average.
    pub(super) fn of_all(&self, items: Range<usize>) -> Pixels {
        let known = |items: &[Option<Height>]| {
            items
                .iter()
                .flatten()
                .fold((0_u16, Pixels::ZERO), |(count, sum), noted| {
                    (count.saturating_add(1), sum + noted.height)
                })
        };
        let end = items.end.min(self.items.len());
        let items = &self.items[items.start.min(end)..end];
        let (count, sum) = known(items);
        let unknown = u16::try_from(items.len())
            .unwrap_or(u16::MAX)
            .saturating_sub(count);
        if unknown == 0 {
            return sum;
        }
        let (all, total) = known(&self.items);
        sum + total * (f32::from(unknown) / f32::from(all.max(1)))
    }

    /// The item at the view's top with one at `spot`, and how far into it
    /// that is. It passes no item below that one that wasn't laid out.
    pub(super) fn top(&self, spot: Spot) -> ListOffset {
        let Spot { mut item, mut down } = spot;
        while down > Pixels::ZERO && item > 0 {
            item -= 1;
            down -= self.of_all(item..item + 1);
        }
        while let Some(height) = self.of(item).filter(|height| *height <= -down) {
            if item + 1 >= self.items.len() || down >= Pixels::ZERO {
                break;
            }
            item += 1;
            down += height;
        }
        ListOffset {
            item_ix: item,
            offset_in_item: (-down).max(Pixels::ZERO),
        }
    }

    /// How tall the items before `item` are together.
    pub(super) fn before(&self, item: usize) -> Pixels {
        self.of_all(0..item)
    }

    /// How tall all the items are together.
    pub(super) fn total(&self) -> Pixels {
        self.before(self.items.len())
    }

    /// The item `y` below the first one's top, and how far into it that is.
    pub(super) fn at(&self, y: Pixels) -> (usize, Pixels) {
        // As few steps as the items double in number.
        let (mut low, mut high) = (0, self.items.len());
        while high - low > 1 {
            let middle = low.midpoint(high);
            if self.before(middle) <= y {
                low = middle;
            } else {
                high = middle;
            }
        }
        (low, y - self.before(low))
    }
}

/// Builds one of the scroller's items.
pub(super) type BuildItem = Rc<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>;

impl Transcript {
    /// What lays out the items above the view, over the scroller and as wide
    /// as it, and after it, so it knows where the scroller is. `build`
    /// builds an item as the scroller shows it, and `near_top` is called
    /// while the top of what is loaded is less than [`SCREENS`] away.
    pub(super) fn ahead(
        &self,
        build: BuildItem,
        near_top: impl FnOnce(&mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let scroll = self.scroll.clone();
        canvas(
            move |_, window, cx| {
                scroll.laid_out(cx);
                // While a panel slides, each frame lays out all anew: only
                // as much as the next one may scroll to.
                let settled = scroll.keeps_width();
                let screens = if settled {
                    SCREENS
                } else {
                    window.request_animation_frame();
                    1.
                };
                let top = scroll.top(cx);
                let view = scroll.view().size;
                let mut above = top.offset_in_item;
                let (mut laid_out, mut rows) = (Pixels::ZERO, 0);
                for item in (0..top.item_ix).rev() {
                    if above >= view.height * screens {
                        return;
                    }
                    let known = scroll.heights.borrow().of(item);
                    above += match known {
                        Some(height) => height,
                        None if laid_out >= view.height || rows == ROWS => {
                            window.request_animation_frame();
                            return;
                        }
                        None => {
                            let space = size(
                                AvailableSpace::Definite(view.width),
                                AvailableSpace::MinContent,
                            );
                            let height = div()
                                .w_full()
                                // As the scroller's list pads its rows.
                                .px_4()
                                .child(build(item, window, cx))
                                .into_any_element()
                                .layout_as_root(space, window, cx)
                                .height;
                            scroll.heights.borrow_mut().note(item, height, view.width);
                            laid_out += height;
                            rows += 1;
                            height
                        }
                    };
                }
                // At the end of the session nobody nears the top; what the
                // scroller draws of the older-history row still asks.
                if settled && scroll.is_scrolled_up(cx) {
                    near_top(window, cx);
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
    }
}
