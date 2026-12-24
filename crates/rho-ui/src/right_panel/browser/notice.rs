//! What the surface says over the page: why an address was refused, under
//! the address, and at the page's foot, why an action was refused, that the
//! page stopped, or that the connection is down. They float, so the page
//! keeps its size.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    live_region::LiveRegion,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _,
};

use super::{drive::Entered, BrowserSurface, Down};
use crate::design::space;

/// A notice over the page: `mark`, the whole of `text`, then `action`.
/// Kit's `Alert` has no room for an action, and lets the page through.
fn notice(
    id: &'static str,
    mark: AnyElement,
    text: impl Into<SharedString>,
    action: Option<Button>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .id(id)
        .test_support()
        // The page under it takes no clicks meant for it.
        .occlude()
        .w_full()
        .gap(space::SIBLING)
        .pl(space::SIBLING)
        .pr(space::PART)
        .py(space::PART)
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .text_xs()
        .shadow(theme.shadow_tokens().sm)
        .child(div().flex_shrink_0().child(mark))
        .child(
            LiveRegion::new("browser-notice-text", text)
                .flex_1()
                .min_w_0()
                .py_0p5(),
        )
        .when_some(action, |notice, action| {
            notice.child(action.flex_shrink_0())
        })
        .into_any_element()
}

/// The mark of what went wrong.
fn problem(cx: &App) -> AnyElement {
    Icon::new(Lucide::CircleAlert)
        .xsmall()
        .text_color(cx.theme().danger)
        .into_any_element()
}

impl BrowserSurface {
    /// Dismisses a notice: `clear` forgets what it said.
    fn close_notice(
        id: &'static str,
        clear: impl Fn(&mut Self) + 'static,
        cx: &Context<'_, Self>,
    ) -> Button {
        Button::new(id)
            .ghost()
            .xsmall()
            .size_6()
            .icon(Lucide::X)
            .accessibility_label("Close")
            .tooltip("Close")
            .on_click(cx.listener(move |this, _, _, cx| {
                clear(this);
                cx.notify();
            }))
    }

    /// Why the address typed was refused, under it.
    pub(super) fn url_notice(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let Some(Entered::Refused { why, .. }) = &self.driving.entered else {
            return None;
        };
        let why = why.clone();
        let close = Self::close_notice(
            "browser-url-refused-close",
            |this| this.driving.entered = None,
            cx,
        );
        let said = notice("browser-url-refused", problem(cx), why, Some(close), cx);
        Some(
            div()
                .absolute()
                .top(space::PART)
                .left(space::SIBLING)
                .right(space::SIBLING)
                .child(said)
                .into_any_element(),
        )
    }

    /// The notices at the page's foot: a refused action, and over a page
    /// drawn earlier, that its connection is `down`, or that it stopped
    /// updating as the daemon refused its watch, `stopped` why.
    pub(super) fn page_notices(
        &self,
        stopped: Option<SharedString>,
        down: Option<Down>,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let refused = self.driving.refused.clone().map(|why| {
            let close = Self::close_notice(
                "browser-action-refused-close",
                |this| this.driving.refused = None,
                cx,
            );
            notice("browser-action-refused", problem(cx), why, Some(close), cx)
        });
        let page = match (down, stopped) {
            (Some(down), _) => {
                let mark = match down {
                    Down::Reconnecting => Spinner::new().xsmall().into_any_element(),
                    Down::Lost => Icon::new(Lucide::Unplug).xsmall().into_any_element(),
                };
                Some(notice("browser-down", mark, down.says(), None, cx))
            }
            (None, Some(why)) => {
                let retry = Self::retry_button("browser-stopped-retry", cx)
                    .xsmall()
                    .h_6()
                    .tooltip(why);
                Some(notice(
                    "browser-stopped",
                    problem(cx),
                    "Page stopped updating",
                    Some(retry),
                    cx,
                ))
            }
            (None, None) => None,
        };
        (refused.is_some() || page.is_some()).then(|| {
            v_flex()
                .absolute()
                .bottom(space::SIBLING)
                .left(space::SIBLING)
                .right(space::SIBLING)
                .gap(space::PART)
                .children(page)
                .children(refused)
                .into_any_element()
        })
    }
}
