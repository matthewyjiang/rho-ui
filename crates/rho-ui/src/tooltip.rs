//! Tooltips on what a right click opens a menu over.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    div, AnyView, App, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Window,
};

/// `build`'s tooltip for an element's `.tooltip`, unseen while a menu is
/// open. GPUI hides the tooltip that shows when the pointer is pressed, but
/// one still waiting to show would come up over the menu the press opened.
/// Kit's own controls, such as its buttons, hold theirs back themselves.
pub(crate) fn unless_menu(
    build: impl Fn() -> Tooltip + 'static,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let tooltip = build().build(window, cx);
        cx.new(|_| UnlessMenu(tooltip)).into()
    }
}

/// Decides at each frame, as the tooltip may be made just before the menu's
/// first.
struct UnlessMenu(AnyView);

impl Render for UnlessMenu {
    fn render(&mut self, window: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        // An open menu has the keyboard, in this key context of Kit's.
        let mut contexts = window.context_stack().into_iter();
        if contexts.any(|context| context.contains("PopupMenu")) {
            return div().into_any_element();
        }
        // An ID for tests to find it by.
        div()
            .id("tooltip")
            .test_support()
            .child(self.0.clone())
            .into_any_element()
    }
}
