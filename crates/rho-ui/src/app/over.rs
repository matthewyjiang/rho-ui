//! A narrow window's sidebar and right panel, which lie over the page, one
//! at a time ([`crate::window_fit`]), and the button on the page that opens
//! the sidebar. A side shuts when the user goes somewhere from it, presses
//! its toggle, which is where the page's own was, or beside it, or presses
//! Escape; meanwhile the page under it takes no press, and Tab stays in it.

use gpui_kit::base::{FocusTrapElement as _, TestSupportExt as _};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, Div, InteractiveElement, IntoElement as _, KeyDownEvent,
    ParentElement as _, Rems, StatefulInteractiveElement as _, Styled as _, Window,
};

use super::{RhoApp, SidebarView};
use crate::{
    design::PANE_INSET,
    right_panel::PanelLayout,
    title_bar::top_row_height,
    window_fit::{over_width, Room},
};

/// The widest the sidebar lies over the page, in rems: its titles need no
/// more.
const SIDEBAR_MOST: f32 = 24.;

/// The widest the right panel does: its diffs and files take all they get.
const PANEL_MOST: f32 = 40.;

/// How wide the sidebar lies over the page.
pub(super) fn sidebar_width(window: &Window) -> Rems {
    over_width(SIDEBAR_MOST, window)
}

/// How wide the right panel lies over the page: over all of a phone's.
pub(super) fn panel_width(window: &Window) -> Rems {
    rems((window.viewport_size().width / window.rem_size()).min(PANEL_MOST))
}

impl RhoApp {
    pub(super) fn is_covered(&self, cx: &App) -> bool {
        // Limits shows no panel.
        self.sidebar.read(cx).is_over() || self.limits.is_none() && PanelLayout::is_over(cx)
    }

    /// Where a side lies over the page, keeps the keyboard in it, as the
    /// page under it changes or a control in the side goes. Returns whether
    /// one does.
    pub(super) fn keep_in_side(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let covered = self.is_covered(cx);
        if covered && !self.over_focus.contains_focused(window, cx) {
            window.focus(&self.over_focus, cx);
        }
        covered
    }

    /// Shuts the side over the page, if any. The keyboard goes to the page,
    /// but to none of its fields: a phone would raise its own over it.
    pub(super) fn uncover(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.is_covered(cx) {
            return;
        }
        if self.sidebar.read(cx).is_over() {
            self.sidebar.update(cx, SidebarView::toggle_collapsed);
        }
        if PanelLayout::is_over(cx) {
            PanelLayout::toggle(cx);
        }
        self.focus_pane_view(window, cx);
        cx.notify();
    }

    /// Shows the right panel if it is hidden, with the keyboard in it where
    /// it lies over the page. Limits, which shows no panel, isn't covered.
    pub(super) fn reveal_panel(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.limits.is_some() && Room::of(window) == Room::Page {
            return;
        }
        PanelLayout::show(cx);
        if PanelLayout::is_over(cx) {
            window.focus(&self.over_focus, cx);
        }
    }

    /// Has Escape on `root` shut the side over the page, where nothing in
    /// the side took the key.
    pub(super) fn shut_on_escape<E: InteractiveElement>(
        &self,
        root: E,
        cx: &Context<'_, Self>,
    ) -> E {
        if !self.is_covered(cx) {
            return root;
        }
        root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                this.uncover(window, cx);
                // Pressed on a keyboard, so there is one to type with.
                this.focus_pane(window, cx);
                cx.stop_propagation();
            }
        }))
    }

    /// What lies over the page: the button that opens the sidebar, and the
    /// columns of the `sidebar` and the `panel` that are drawn, with what
    /// covers the page under the open one.
    pub(super) fn render_over(
        &self,
        sidebar: Option<Div>,
        panel: Option<Div>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        // Each has one ID, open or shutting: the scroll positions in it are
        // kept under it.
        let sidebar_open = self.sidebar.read(cx).is_over();
        // Until the sidebar, whose own toggle takes its place, is drawn.
        // Every page keeps its place in its top row
        // ([`crate::title_bar::page_row_start`]).
        let page_button = sidebar.is_none().then(|| {
            div()
                .absolute()
                .top_0()
                .left(PANE_INSET)
                .h(top_row_height(window))
                .flex()
                .items_center()
                .child(
                    self.sidebar
                        .update(cx, |sidebar, cx| sidebar.page_button(window, cx)),
                )
                .into_any_element()
        });
        let sidebar = sidebar.map(|sidebar| {
            let sidebar = lay_over(sidebar, cx).left_0();
            if sidebar_open {
                let focus = &self.over_focus;
                sidebar.focus_trap("sidebar-over", focus).into_any_element()
            } else {
                sidebar.id("sidebar-over").into_any_element()
            }
        });
        let panel = panel.map(|panel| {
            let panel = lay_over(panel, cx).right_0();
            if PanelLayout::is_over(cx) {
                let focus = &self.over_focus;
                panel.focus_trap("panel-over", focus).into_any_element()
            } else {
                panel.id("panel-over").into_any_element()
            }
        });
        let beside = self.is_covered(cx).then(|| {
            // Where the side slides to. A press there is meant for it, also
            // while it is still on its way.
            let place = div().absolute().top_0().h_full().occlude();
            let place = if sidebar_open {
                place.left_0().w(sidebar_width(window))
            } else {
                place.right_0().w(panel_width(window))
            };
            div()
                .id("beside-side")
                .test_support()
                .aria_label("Back to the page")
                .absolute()
                .inset_0()
                .occlude()
                .bg(cx.theme().overlay)
                .on_click(cx.listener(|this, _, window, cx| this.uncover(window, cx)))
                .child(place)
                .into_any_element()
        });
        // The open one last, over what covers the rest.
        let (under, over) = if sidebar_open {
            (panel, sidebar)
        } else {
            (sidebar, panel)
        };
        (page_button.into_iter())
            .chain(under)
            .chain(beside)
            .chain(over)
            .collect()
    }

    /// How much of the row the sidebar keeps from the page, as laid out in
    /// `room`: none where it opens over the page.
    pub(super) fn sidebar_beside(&self, room: Room, cx: &App) -> Rems {
        match room {
            Room::Page => Rems(0.),
            Room::Sides => self.sidebar.read(cx).width(cx),
        }
    }
}

/// `column` over the page, at whichever of the window's edges the caller
/// puts it.
fn lay_over(column: Div, cx: &App) -> Div {
    div()
        .absolute()
        .top_0()
        .h_full()
        // The panel has no color of its own.
        .bg(cx.theme().background)
        .occlude()
        .child(column)
}
