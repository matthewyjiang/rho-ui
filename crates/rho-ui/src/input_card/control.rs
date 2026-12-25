//! An approval of what an agent does to another session: which session, rho's
//! own line, then what the agent sends, in a box of its own.
//!
//! The box alone gives way to the card's room, down to [`TEXT_LEAST_REMS`];
//! then rho's line does, down to one line. Each scrolls, and says so while
//! there is more under what shows. A window too low for that and the message
//! has the card alone ([`Shape::Alone`]), its answers still in place; only one
//! under [`PINNED_LEAST`] scrolls the answers too, after the box, so nobody
//! answers without passing it.

use gpui_kit::{Rems, ScrollHandle};
use rho_ui_core::SessionControl;

use super::*;

/// The least of the agent's text that shows, with its heading: a line of it.
const TEXT_LEAST_REMS: f32 = 3.5;

/// The most lines of rho's own line that show at once, and their height, in
/// rems. It can name every repository of a folder.
const REASON_LINES: f32 = 3.;
const REASON_LINE_REMS: f32 = 1.;

/// Under this a window has no room for the message beside the card at its
/// least, with its answers in the three rows of a phone 320 px wide: 427 px.
const WITH_MESSAGE_LEAST: Rems = Rems(27.);

/// Under this a window has no room for such a card's answers in place, even
/// without the message: 297 px.
const PINNED_LEAST: Rems = Rems(19.);

fn is_under(window: &Window, height: Rems) -> bool {
    window.viewport_size().height < height.to_pixels(window.rem_size())
}

/// Room for [`more_below`]'s words and icon, 90 px (measured).
const MORE_BELOW_REMS: f32 = 6.;

/// Something that scrolls within the card's middle.
#[derive(Default)]
pub(super) struct Part {
    view: InView<Control>,
    /// Whether the last frame had more of it under what showed.
    more: bool,
}

impl Part {
    /// Whether there is more now; less than a pixel is rounding.
    fn has_more(&self) -> bool {
        let scroll = &self.view.scroll;
        (scroll.max_offset().y + scroll.offset().y).as_f32() > 1.
    }
}

/// What only this kind of approval has.
#[derive(Default)]
pub(super) struct ControlParts {
    /// The title of the session it acts on, if the app knows it.
    name: Option<String>,
    reason: Part,
    text: Part,
}

impl ControlParts {
    /// Scrolls the first of `middle` and the parts in it that `key` moves, in
    /// reading order. Says whether one did.
    pub(super) fn scroll(&self, middle: &InView<Control>, key: ScrollKey, window: &Window) -> bool {
        let mut parts = [&self.reason.view, middle, &self.text.view];
        if matches!(key, ScrollKey::LineUp | ScrollKey::PageUp) {
            parts.reverse();
        }
        parts.iter().any(|part| {
            let shown = part.scroll.bounds().size.height;
            // Less than what shows, by a line where there are two, so none
            // passes unseen.
            let line = rems(REASON_LINE_REMS).to_pixels(window.rem_size());
            let most = (shown - line * 1.25).max(line);
            part.scroll_by(key.distance(shown, window).clamp(-most, most))
        })
    }
}

impl InputCard {
    /// Names the session the request acts on, once the app knows its title.
    pub(crate) fn name_session(&mut self, name: Option<String>, cx: &mut Context<'_, Self>) {
        if self.control.name != name {
            self.control.name = name;
            cx.notify();
        }
    }

    /// Whether `window` is too low for the card and the message under it.
    pub(crate) fn is_low(&self, window: &Window) -> bool {
        if self.sends() {
            is_under(window, WITH_MESSAGE_LEAST)
        } else {
            window_fit::is_low(window)
        }
    }

    /// Whether the card shows what an agent sends.
    fn sends(&self) -> bool {
        (self.request.control()).is_some_and(|control| control.text.is_some())
    }

    /// Whether the answers scroll with what the card asks.
    pub(super) fn answers_scroll(&self, window: &Window) -> bool {
        matches!(self.shape, Shape::Alone) && (!self.sends() || is_under(window, PINNED_LEAST))
    }

    /// The most of the session view's height the card takes, as a share. In a
    /// short window, what an agent sends needs the transcript's strip.
    pub(crate) fn most(&self, window: &Window) -> f32 {
        if self.sends() && window_fit::is_short(window) {
            1.
        } else {
            CARD_MAX_SHARE
        }
    }

    /// The whole request, as a screen reader reads it.
    pub(super) fn spoken(&self) -> String {
        let Some(control) = self.request.control() else {
            return self.request.title().to_owned();
        };
        let mut spoken = control.title(self.control.name.as_deref());
        if let Some(reason) = self.request.description() {
            spoken = format!("{spoken}\n{reason}");
        }
        if let Some(text) = &control.text {
            spoken = format!("{spoken}\n{FROM_AGENT}:\n{text}");
        }
        spoken
    }

    pub(super) fn render_control(
        &self,
        control: &SessionControl,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let place = self.render_place(control, cx);
        let reason = self.request.description().map(|reason| {
            let part = &self.control.reason;
            // One that scrolls keeps clear of the words over its last line,
            // also at its end, where they go: it must not wrap anew.
            let scrolls_now = part.view.scroll.max_offset().y.as_f32() > 1.;
            let text = div()
                .id("approval-detail")
                .test_support()
                .text_xs()
                .line_height(rems(REASON_LINE_REMS))
                .text_color(cx.theme().muted_foreground)
                .font_family(cx.theme().mono_font_family.clone())
                .when(scrolls_now, |this| this.pr(rems(MORE_BELOW_REMS)))
                .child(reason.to_owned());
            let more = part.more.then(|| {
                more_below("approval-detail-more", cx)
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .pl_1()
                    .bg(cx.theme().secondary)
                    .test_support()
            });
            scrolls("approval-detail-scroll", &part.view.scroll, text)
                .min_h(rems(REASON_LINE_REMS))
                .max_h(rems(REASON_LINES * REASON_LINE_REMS))
                .children(more)
                .into_any_element()
        });
        let text = control.text.as_ref().map(|text| self.render_text(text, cx));
        std::iter::once(place).chain(reason).chain(text).collect()
    }

    /// The session, by its title or else its ID, and its folder.
    fn render_place(&self, control: &SessionControl, cx: &Context<'_, Self>) -> AnyElement {
        let session = control.session.as_ref().map(|id| {
            let name = (self.control.name.clone()).unwrap_or_else(|| id.as_str().to_owned());
            h_flex()
                .id("approval-session")
                .aria_label(name.clone())
                .test_support()
                .min_w_0()
                .gap_1()
                .text_color(cx.theme().foreground)
                .child(Icon::new(Lucide::MessageSquare).xsmall().flex_shrink_0())
                .child(div().min_w_0().line_clamp(2).child(name))
        });
        let card = cx.entity().downgrade();
        h_flex()
            // Every such card has this row.
            .on_prepaint(move |_, window, cx| {
                // Once the frame is laid out, which says what fits.
                let _ = card.update(cx, |_, cx| {
                    cx.defer_in(window, |this, _, cx| this.look_for_more(cx));
                });
            })
            .flex_shrink_0()
            .flex_wrap()
            .gap_x(space::GROUP)
            .text_xs()
            .children(session)
            .children(self.render_folder(cx))
            .into_any_element()
    }

    /// What the agent sends, under whose it is, in a box nothing it says can
    /// leave: selectable, and plain, as Markdown would hide a comment or
    /// where a link goes.
    fn render_text(&self, text: &str, cx: &mut Context<'_, Self>) -> AnyElement {
        let part = &self.control.text;
        let heading = h_flex()
            .flex_shrink_0()
            .gap_1()
            .text_xs()
            .line_height(rems(1.))
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(Lucide::Bot).xsmall().flex_shrink_0())
            .child(div().flex_1().child(FROM_AGENT))
            .children(
                part.more
                    .then(|| more_below("approval-text-more", cx).test_support()),
            );
        let words = div()
            .id("approval-text")
            .test_support()
            .px_2()
            .py_1()
            .text_sm()
            .child(SelectableText::new("approval-text-words", text.to_owned()));
        let page = scrolls("approval-text-scroll", &part.view.scroll, words)
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background);
        v_flex()
            .min_h(rems(TEXT_LEAST_REMS))
            .gap(space::PART)
            // Before rho's line.
            .flex_shrink(1000.)
            .child(heading)
            .child(page)
            .into_any_element()
    }

    fn look_for_more(&mut self, cx: &mut Context<'_, Self>) {
        for part in [&mut self.control.reason, &mut self.control.text] {
            let more = part.has_more();
            if part.more != more {
                part.more = more;
                cx.notify();
            }
        }
    }
}

/// Over what an agent wrote. True as well of what it asks to do to a trigger.
const FROM_AGENT: &str = "From the agent";

/// `content`, scrolling in the height its parent leaves it.
fn scrolls(id: &'static str, scroll: &ScrollHandle, content: impl IntoElement) -> gpui_kit::Div {
    let page = div()
        .id(id)
        .test_support()
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(content);
    div()
        .relative()
        .flex()
        .flex_col()
        .min_h_0()
        .child(page)
        .vertical_scrollbar(scroll)
}

/// Says that there is more under what shows.
fn more_below(id: &'static str, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
    h_flex()
        .id(id)
        .flex_shrink_0()
        .gap_1()
        .text_xs()
        .line_height(rems(1.))
        .text_color(cx.theme().foreground)
        .child(Icon::new(Lucide::ChevronDown).xsmall())
        .child("More below")
}
