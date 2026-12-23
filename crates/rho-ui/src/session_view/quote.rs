//! "Add to prompt": offers the text selected in the transcript to the
//! composer, on a button that floats over the transcript.

use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{Positioner, TestSupportExt as _, TextSelection};
use gpui_kit::component::{button::Button, ElementExt as _, Sizable as _, ThemeStyled as _};
use gpui_kit::{
    deferred, div, point, px, Anchor, Context, Focusable as _, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Point, Styled as _, Task, Window,
};

use super::SessionView;
use crate::design::TOOL;

/// The "Add to prompt" button of the text selected in the transcript.
#[derive(Default)]
pub(super) enum QuoteOffer {
    #[default]
    None,
    /// It floats above this point of the window.
    At(Point<Pixels>),
    /// The transcript scrolls: it comes back once that rests.
    Scrolling { _rests: Task<()> },
}

/// How long after its last scroll event the transcript rests: over the gap
/// between a turning wheel's steps, and short of a wait.
const SCROLL_RESTS: Duration = Duration::from_millis(200);

impl SessionView {
    /// Offers what is selected in the transcript as a quote, above `at`, or
    /// takes the offer back.
    pub(super) fn offer_quote(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<'_, Self>) {
        let Some(at) = at.filter(|_| self.takes_messages()) else {
            return self.dismiss_quote(cx);
        };
        self.quote = QuoteOffer::At(at);
        cx.notify();
    }

    /// Whether the button shows.
    pub(super) fn offers_quote(&self) -> bool {
        matches!(self.quote, QuoteOffer::At(_))
    }

    /// Takes back the offer of a quote.
    pub(super) fn dismiss_quote(&mut self, cx: &mut Context<'_, Self>) {
        if self.offers_quote() {
            cx.notify();
        }
        self.quote = QuoteOffer::None;
    }

    /// Hides the offer of a quote until the transcript rests.
    pub(super) fn hide_quote_while_scrolling(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !TextSelection::has_selection(window, cx) {
            return self.dismiss_quote(cx);
        }
        let rests = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SCROLL_RESTS).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let at = this.selection_in_view(window, cx);
                this.offer_quote(at, cx);
            });
        });
        let hides = self.offers_quote();
        self.quote = QuoteOffer::Scrolling { _rests: rests };
        // Not on each scroll event: that would draw the whole view each time.
        if hides {
            cx.notify();
        }
    }

    /// The "Add to prompt" button floating over the transcript, while text
    /// selected there is offered.
    pub(super) fn render_add_to_prompt(
        &self,
        cx: &mut Context<'_, Self>,
    ) -> Option<impl IntoElement> {
        let QuoteOffer::At(at) = self.quote else {
            return None;
        };
        let button = Button::new("add-to-prompt")
            .with_size(TOOL)
            .icon(Lucide::TextQuote)
            .label("Add to prompt")
            .on_click(cx.listener(move |this, _, window, cx| {
                let text = this.selected_text(window, cx);
                this.quote = QuoteOffer::None;
                TextSelection::clear(window, cx);
                this.composer.update(cx, |composer, cx| {
                    composer.add_quote(&text, cx);
                    window.focus(&composer.focus_handle(cx), cx);
                });
                cx.notify();
            }));
        // Its bottom left corner 8px above the pointer, which the platform
        // draws at its own size, and kept 8px inside the window.
        #[expect(
            clippy::disallowed_methods,
            reason = "the pointer is the platform's, in pixels"
        )]
        let gap = px(8.);
        let corner = at - point(Pixels::ZERO, gap);
        Some(deferred(
            Positioner::corner(Anchor::BottomLeft, corner)
                .margin(gap)
                .boundary(self.held_rows.borrow().area().inset(gap))
                .occlude()
                .child(
                    div()
                        .id("add-to-prompt-popover")
                        .test_support()
                        .popover_style(cx)
                        .p_0p5()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| this.dismiss_quote(cx)))
                        .child(button)
                        // The press leaves the text selected, for the click.
                        .keep_text_selection("add-to-prompt-keeps")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                ),
        ))
    }
}
