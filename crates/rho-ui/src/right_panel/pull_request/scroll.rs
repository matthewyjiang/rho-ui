//! The Pull request page's scroll: Kit's scrollbar over it, a button back
//! to its top while it is scrolled down, as the transcript offers one to
//! its latest row, and Home and End while it has the keyboard.
//!
//! It is Kit's `overflow_y_scrollbar` (`Scrollable`) taken apart, as that
//! keeps its scroll handle to itself, and the button and the keys need it.

use std::time::Duration;

use gpui_kit::base::{
    motion::{transition, Transition},
    ObservedElement, ScrollBounce,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    scroll::ScrollableElement as _,
    ActiveTheme as _, Disableable as _, IconName, StyledExt as _,
};
use gpui_kit::{
    actions, div, AnyElement, App, Div, ElementId, EntityId, FocusHandle, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Pixels, Point, Rems, ScrollHandle, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window,
};

use crate::design::floating_button;

actions!(
    pull_request,
    [
        /// Scroll the pull request to its top.
        ScrollToTop,
        /// Scroll the pull request to its end.
        ScrollToEnd
    ]
);

/// The key context of the page.
const CONTEXT: &str = "PullRequest";

/// How long the button back to the top takes to show or go: Kit's Jump
/// to latest's (`message_scroller.rs`, `JUMP_BUTTON_TRANSITION`).
const FADE: Duration = Duration::from_millis(200);

/// How far below the page's top edge the button sits once in: Kit's Jump
/// to latest sits as far above the transcript's bottom. It slides in from
/// half as far.
const INSET: Rems = Rems(1.);

/// Binds Home and End, and Ctrl+Home and Ctrl+End except on macOS, to the
/// page's top and end. A field on the page, such as the comment box,
/// keeps them: its context is deeper, and Kit's text fields bind the same
/// keys, the Ctrl ones except on macOS too (`input/base/state.rs`).
pub(crate) fn bind_pull_request_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("home", ScrollToTop, context),
        KeyBinding::new("end", ScrollToEnd, context),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-home", ScrollToTop, context),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-end", ScrollToEnd, context),
    ]);
}

/// The page's scroll and keyboard, for the surface `view`, which each
/// move redraws.
pub(super) struct PageScroll {
    view: EntityId,
    scroll: ScrollHandle,
    /// The page's, which a click on it takes.
    focus: FocusHandle,
}

impl PageScroll {
    pub(super) fn new(view: EntityId, cx: &mut App) -> Self {
        Self {
            view,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
        }
    }

    /// Whether the page itself has the keyboard, not a field on it.
    pub(super) fn has_keyboard(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// The button back to the top, while the page is scrolled down: Kit's
    /// Jump to latest, turned over. It fades and slides in and out as that
    /// one does. Built apart from [`Self::page`], while the caller's
    /// context is still its to change, as the fade needs.
    pub(super) fn back_to_top(&self, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let scrolled = self.scroll.offset().y < Pixels::ZERO;
        let shown = transition(
            (ElementId::View(self.view), "pull-request-to-top"),
            if scrolled { 1. } else { 0. },
            Transition::new(FADE),
            window,
            cx,
        );
        if shown <= 0. {
            return None;
        }
        let theme = cx.theme();
        let (scroll, view) = (self.scroll.clone(), self.view);
        let button = Button::new("pull-request-to-top")
            .secondary()
            .icon(IconName::ArrowUp)
            .accessibility_label("Back to top")
            .tooltip("Back to top")
            .rounded(theme.radius_full())
            .border_1()
            .border_color(theme.border)
            .text_color(theme.foreground)
            .refine_style(&floating_button(cx))
            .on_click(move |_, _, cx| to_top(&scroll, view, cx))
            .disabled(!scrolled);
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(INSET * (0.5 + shown * 0.5))
                .flex()
                .justify_center()
                .opacity(shown)
                .child(button)
                .into_any_element(),
        )
    }

    /// `page` scrolling under Kit's scrollbar, with `back_to_top` over its
    /// top edge, and Home and End while it has the keyboard. The scrollbar
    /// and the button ride on a wrapper: on the page, they would scroll
    /// away with it.
    pub(super) fn page(
        &self,
        page: ObservedElement<Stateful<Div>>,
        back_to_top: Option<AnyElement>,
    ) -> impl IntoElement {
        let (top, end) = (self.scroll.clone(), self.scroll.clone());
        let view = self.view;
        let page = page
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(move |_: &ScrollToTop, _, cx| to_top(&top, view, cx))
            .on_action(move |_: &ScrollToEnd, _, cx| {
                end.scroll_to_bottom();
                cx.notify(view);
            })
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                // The bounce scrolls the page past its own handler, which
                // would redraw the surface for the button: so this does.
                ScrollBounce::new(
                    (ElementId::View(view), "pull-request-bounce"),
                    &self.scroll,
                    page,
                )
                .on_scroll(move |_, cx| cx.notify(view)),
            )
            .vertical_scrollbar(&self.scroll)
            .children(back_to_top)
    }
}

/// Scrolls the page to its top, and redraws `view` for it.
fn to_top(scroll: &ScrollHandle, view: EntityId, cx: &mut App) {
    scroll.set_offset(Point::default());
    cx.notify(view);
}
