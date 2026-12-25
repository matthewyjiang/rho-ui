//! A phone's page has no rail beside it ([`crate::window_fit`]), but a
//! button at the left of its top row, where the open sidebar has its own.
//! It opens the sidebar, and wears the rail's icon that asks the most of
//! the user.

use gpui_kit::component::badge::Badge;
use gpui_kit::{div, Context, Div, ParentElement as _, Styled as _, Window};

use super::{
    rail::{toggle_button, Layout, Mark},
    SidebarView,
};

impl SidebarView {
    /// The button that opens the sidebar from a phone's page.
    pub(crate) fn page_button(&self, window: &Window, cx: &Context<'_, Self>) -> Div {
        let marks = self.marks(cx);
        let button = toggle_button(Layout::Rail, window, cx);
        let button = if marks.is_empty() {
            button
        } else {
            let told: Vec<&str> = marks.iter().map(|mark| mark.label.as_ref()).collect();
            button.accessibility_label(format!("Expand sidebar: {}", told.join(", ")))
        };
        let badge = match most_pressing(marks) {
            Some(mark) => Badge::new().icon(mark.icon).color(mark.color),
            // One that counts nothing shows nothing.
            None => Badge::new(),
        };
        // The mark hangs from the corner of the icon's own frame, in the
        // middle of the larger box a finger hits.
        let frame = div().size_8();
        div().relative().child(button).child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(badge.child(frame)),
        )
    }
}

/// The mark that asks the most, the first of several.
fn most_pressing(marks: Vec<Mark>) -> Option<Mark> {
    marks.into_iter().rev().max_by_key(|mark| mark.asks)
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::Theme;

    use super::*;
    use crate::{session_list::Busy, sidebar::rail::busy_marks};

    /// Of what several sessions do, the button wears what the user has to
    /// act on first.
    #[test]
    fn the_button_wears_what_asks_the_most() {
        let theme = Theme::default();
        // [waiting, failed, done, working] -> the mark's.
        let cases = [
            ([0, 0, 0, 0], None),
            ([0, 0, 0, 3], Some("rail-working")),
            ([0, 0, 1, 3], Some("rail-done")),
            ([0, 1, 5, 0], Some("rail-failed")),
            ([1, 2, 1, 1], Some("rail-waiting")),
        ];
        for (counts, worn) in cases {
            let [waiting, failed, done, working] = counts;
            let busy = Busy {
                waiting,
                failed,
                done,
                working,
            };
            let mark = most_pressing(busy_marks(busy, &theme).collect());
            assert_eq!(mark.map(|mark| mark.id), worn, "{counts:?}");
        }
    }
}
