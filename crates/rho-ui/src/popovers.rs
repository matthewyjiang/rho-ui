//! Popovers that fit a phone's page. GPUI Kit keeps a menu within its window,
//! but not a popover (its 1.2.0), so one runs off a phone held on its side,
//! its last items out of reach.

use gpui_kit::component::{popover::Popover, scroll::ScrollableElement as _, v_flex};
use gpui_kit::{IntoElement, ParentElement as _, Styled as _, Window};

use crate::{
    design::space,
    window_fit::{popup_room, Room},
};

/// `popover`, no larger than a phone's page has room for. Its content gives
/// way to that: a list in it that scrolls and may shrink, or all of it, in
/// [`scrolled`].
pub(crate) fn fit_popover(popover: Popover, window: &Window) -> Popover {
    match Room::of(window) {
        Room::Page => {
            let room = popup_room(window);
            popover.max_w(room.width).max_h(room.height)
        }
        Room::Sides => popover,
    }
}

/// The `content` of a popover that [`fit_popover`] keeps in the window, all
/// of which scrolls.
pub(crate) fn scrolled(content: impl IntoElement) -> impl IntoElement {
    // Room for a control's focus ring, which scrolling clips. The margin is on
    // a box of its own: Kit's scroll area leaves its content's inside it.
    v_flex().min_h_0().m(-space::PART).child(
        v_flex()
            .min_h_0()
            .p(space::PART)
            .overflow_y_scrollbar()
            .child(content),
    )
}
