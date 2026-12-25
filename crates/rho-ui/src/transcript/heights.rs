//! How tall the transcript's items are, those above the view too, which Kit's
//! scroller doesn't tell.

use std::ops::Range;

use gpui_kit::{ListOffset, Pixels};

use super::scroll::Spot;
use crate::parts::Edit;

/// How tall the list's items are, as last laid out.
#[derive(Default)]
pub(super) struct Heights {
    items: Vec<Option<Height>>,
}

#[derive(Clone, Copy)]
struct Height {
    height: Pixels,
    /// Whether the item may have changed since it was that tall.
    stale: bool,
}

impl Heights {
    /// Notes that `item` is `height` tall.
    pub(super) fn note(&mut self, item: usize, height: Pixels) {
        if let Some(noted) = self.items.get_mut(item) {
            *noted = Some(Height {
                height,
                stale: false,
            });
        }
    }

    /// How many items there are.
    pub(super) fn len(&self) -> usize {
        self.items.len()
    }

    pub(super) fn splice(&mut self, edit: &Edit) {
        self.items
            .splice(edit.old.clone(), std::iter::repeat_n(None, edit.count));
    }

    /// `items` may have changed. They count as they were until laid out.
    pub(super) fn remeasure(&mut self, items: Range<usize>) {
        for noted in self.items.get_mut(items).into_iter().flatten().flatten() {
            noted.stale = true;
        }
    }

    /// How tall `item` is, if it was laid out as it is now.
    pub(super) fn of(&self, item: usize) -> Option<Pixels> {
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

    /// Whether every item was laid out, as it is now or as it was.
    pub(super) fn all_known(&self) -> bool {
        self.items.iter().all(Option::is_some)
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
