//! A context menu that stays where it opened, with the items it opened
//! with, until the user picks one or closes it.
//!
//! Kit's own is drawn by the element it opened on, and only while that is
//! under the point it opened at. In a list that changes by itself the row
//! moves away, and the menu goes on holding the keyboard unseen. Here the
//! view that has the list draws the menu: it keeps a [`HeldMenu`], renders
//! it as a child, and has each row open it ([`HeldMenuExt::held_menu`]).

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{
    menu::{ContextMenu, ContextMenuExt as _, PopupMenu},
    ElementExt as _,
};
use gpui_kit::{
    anchored, deferred, div, px, AnchoredPositionMode, App, Context, DismissEvent, Entity,
    FocusHandle, Focusable as _, InteractiveElement, IntoElement, ParentElement, Pixels, Point,
    Render, Styled, Subscription, Window,
};

use crate::menus;

struct Open {
    menu: Entity<PopupMenu>,
    at: Point<Pixels>,
    /// What had the keyboard before, which gets it back.
    before: Option<FocusHandle>,
    _closes: [Subscription; 3],
}

/// A view's context menu, one at a time.
#[derive(Default)]
pub(crate) struct HeldMenu {
    open: Option<Open>,
}

impl HeldMenu {
    /// Shows the menu `build` makes at `at`, in place of the last one, or
    /// none if it makes an empty one. The keyboard goes to the menu, and
    /// back where it was once the menu closes.
    pub(crate) fn show(
        &mut self,
        at: Point<Pixels>,
        build: impl FnOnce(PopupMenu, &mut Window, &mut Context<'_, PopupMenu>) -> PopupMenu,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.close(window, cx);
        let before = window.focused(cx);
        let menu = PopupMenu::build(window, cx, |menu, window, cx| {
            // Kit gives it the keyboard as the menu closes, before the app
            // hears what was picked.
            let menu = match before.clone() {
                Some(before) => menu.action_context(before),
                None => menu,
            };
            build(menus::fit(menu, window), window, cx)
        });
        if menu.read(cx).is_empty() {
            return;
        }
        let dismissed = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.close(window, cx);
        });
        let keyboard = menu.focus_handle(cx);
        // After the frame, which draws none for a change made during it.
        let left = cx.on_focus_out(&keyboard, window, |_, _, window, cx| {
            cx.defer_in(window, Self::close_if_left);
        });
        // The focus moving while the window is inactive tells of nothing.
        let back = cx.observe_window_activation(window, Self::close_if_left);
        window.focus(&keyboard, cx);
        self.open = Some(Open {
            menu,
            at,
            before,
            _closes: [dismissed, left, back],
        });
        cx.notify();
    }

    /// Closes the menu if the keyboard went elsewhere, as when a shortcut
    /// shows another session: this one's view, no longer drawn, would show
    /// the menu again with it. The window losing the focus leaves the
    /// menu's own be.
    fn close_if_left(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let left = self.open.as_ref().is_some_and(|open| {
            window.focused(cx).is_some() && !open.menu.focus_handle(cx).contains_focused(window, cx)
        });
        if left {
            self.close(window, cx);
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Whether the open menu took the keyboard from `focus`, which gets it
    /// back.
    pub(crate) fn returns_to(&self, focus: &FocusHandle) -> bool {
        (self.open.as_ref()).is_some_and(|open| open.before.as_ref() == Some(focus))
    }

    /// Closes the menu, if one is open.
    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(open) = self.open.take() else {
            return;
        };
        // Not from where a click that shut the menu, or what was picked,
        // put the keyboard, as Kit's own menus leave it.
        let kept =
            open.menu.focus_handle(cx).contains_focused(window, cx) || window.focused(cx).is_none();
        if let Some(before) = open.before.filter(|_| kept) {
            window.focus(&before, cx);
        }
        cx.notify();
    }
}

impl Render for HeldMenu {
    fn render(&mut self, window: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        let Some(open) = &self.open else {
            return div().into_any_element();
        };
        // Drawn as Kit draws its own (gpui-component 1.1.0
        // `menu/context_menu.rs`): over everything else in its window or
        // dialog, with nothing scrolling behind it.
        #[expect(
            clippy::disallowed_methods,
            reason = "kept off the window's edge as Kit's context menu is, in pixels"
        )]
        let margin = px(8.);
        let size = window.viewport_size();
        let menu = anchored()
            .position_mode(AnchoredPositionMode::Window)
            .position(open.at)
            .snap_to_window_with_margin(margin)
            .child(open.menu.clone());
        let behind = div()
            .w(size.width)
            .h(size.height)
            .on_scroll(|_, _, cx| cx.stop_propagation());
        deferred(anchored().child(behind.child(menu)))
            .with_priority(gpui_kit::base::layer_priority(
                gpui_kit::base::POPUP_PRIORITY,
            ))
            .into_any_element()
    }
}

/// The bottom left of a row as last drawn, where its menu opens from the
/// keyboard.
#[derive(Clone, Default)]
pub(crate) struct Foot(Rc<Cell<Point<Pixels>>>);

impl Foot {
    /// Has `row` be the one this is the foot of.
    pub(crate) fn of<E: ParentElement>(&self, row: E) -> E {
        let foot = Rc::clone(&self.0);
        row.on_prepaint(move |bounds, _, _| foot.set(bounds.bottom_left()))
    }

    /// Shows the menu `build` makes in `held`, for the row pressed, or for
    /// this one if a key asked. For the builder Kit calls to open a menu of
    /// its own, which then makes an empty one: Kit draws nothing for that,
    /// and leaves the keyboard alone.
    pub(crate) fn open(
        &self,
        held: &Entity<HeldMenu>,
        build: impl FnOnce(PopupMenu, &mut Window, &mut Context<'_, PopupMenu>) -> PopupMenu,
        window: &mut Window,
        cx: &mut App,
    ) {
        let at = if window.last_input_was_keyboard() {
            self.0.get()
        } else {
            window.mouse_position()
        };
        held.update(cx, |held, cx| held.show(at, build, window, cx));
    }
}

pub(crate) trait HeldMenuExt: InteractiveElement + ParentElement + Styled + Sized {
    /// As Kit's `context_menu`, by a right click, a long press or the
    /// keyboard, but shown in `held`.
    fn held_menu(
        self,
        held: &Entity<HeldMenu>,
        build: impl Fn(PopupMenu, &mut Window, &mut Context<'_, PopupMenu>) -> PopupMenu + 'static,
    ) -> ContextMenu<Self> {
        let (held, foot) = (held.clone(), Foot::default());
        foot.of(self).context_menu(move |none, window, cx| {
            foot.open(&held, &build, window, cx);
            none
        })
    }
}

impl<E: InteractiveElement + ParentElement + Styled> HeldMenuExt for E {}
