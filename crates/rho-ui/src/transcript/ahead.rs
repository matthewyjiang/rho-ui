//! The rows above the view, laid out before the user scrolls to them.
//!
//! Kit's scroller lays out rows only 400 px past the view (its
//! `LIST_OVERDRAW`), less than a flick covers while a page of older history
//! or a picture is on its way: the scroll stopped at the top of what was
//! loaded, and a picture grew under the reader. So [`Transcript::ahead`]
//! lays out what is [`SCREENS`] above it, about a screen of it a frame. That
//! starts the reads of its pictures, and tells how far the top of what is
//! loaded is, for the next page to be asked for.

use std::rc::Rc;

use gpui_kit::{canvas, AnyElement, App, IntoElement, Pixels, Styled as _, Window};

use super::Transcript;

/// How many of the view's heights above it are laid out, and loaded. The
/// fastest flick measured moved 160 px a frame, and a page over ssh took 12
/// frames: 1,920 px, in a view 650 px tall.
const SCREENS: f32 = 4.;

/// The most rows laid out in a frame, as those of a folded turn take no
/// height. A step's line is 24 px, so a view 650 px tall holds 27.
const ROWS: usize = 64;

/// Builds one of the scroller's items.
pub(crate) type BuildItem = Rc<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>;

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
        let fetches = self.fetches_outputs();
        canvas(
            move |_, window, cx| {
                scroll.laid_out(cx);
                if !fetches {
                    scroll.settles(cx);
                }
                scroll.draw_found(&build, window, cx);
                // This one laid out more than others, or a panel slides and
                // the next lays out all anew.
                if scroll.is_busy() {
                    window.request_animation_frame();
                    return;
                }
                let top = scroll.top(cx);
                let view = scroll.view().size;
                let mut above = top.offset_in_item;
                let (mut laid_out, mut rows) = (Pixels::ZERO, 0);
                for item in (0..top.item_ix).rev() {
                    if above >= view.height * SCREENS {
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
                            let height = scroll.lay_out(item, &build, window, cx);
                            laid_out += height;
                            rows += 1;
                            height
                        }
                    };
                }
                // At the end of the session nobody nears the top; what the
                // scroller draws of the older-history row still asks.
                if scroll.is_scrolled_up(cx) {
                    near_top(window, cx);
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
    }
}
