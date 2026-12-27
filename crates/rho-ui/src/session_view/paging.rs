//! The transcript from the keyboard: walking what folds in it
//! ([`crate::transcript::Keys`]), and scrolling it, from the composer too.

use gpui_kit::{Context, Focusable as _, Window};

use super::SessionView;
use crate::{row_keys::RowKey, scroll_keys::ScrollKey, transcript::Action};

impl SessionView {
    /// Does what a click in the transcript, or Enter on a line of it, asks.
    pub(super) fn act(&mut self, action: Action, cx: &mut Context<'_, Self>) {
        let drawn = self.loading.drawn(&self.session).unwrap_or_default();
        self.transcript.act(action, drawn, cx);
        self.fetch_outputs(cx);
        cx.notify();
    }

    /// Does what `key`, pressed in the transcript's list, asks.
    pub(super) fn row_key(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        if key == RowKey::Leave {
            window.focus(&self.focus_target(window, cx), cx);
            return;
        }
        let drawn = self.loading.drawn(&self.session).unwrap_or_default();
        if let Some(action) = self.transcript.walk(key, drawn, cx) {
            self.act(action, cx);
        }
        cx.notify();
    }

    /// Scrolls the transcript as `key` says.
    pub(super) fn scroll_key(
        &mut self,
        key: ScrollKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.hide_quote_while_scrolling(window, cx);
        match &self.messages {
            // A request may take the other half.
            Some(messages) => messages.scroll(key.distance(self.height / 2., window), cx),
            None => self.transcript.scroll(key, window, cx),
        }
        cx.notify();
    }

    /// Scrolls the transcript with a key for a page, pressed in the
    /// composer, unless the composer's own text scrolls.
    pub(super) fn page_from_composer(
        &mut self,
        key: ScrollKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let composer = self.composer.read(cx);
        if composer.focus_handle(cx).is_focused(window) && !composer.text_scrolls(cx) {
            cx.stop_propagation();
            self.scroll_key(key, window, cx);
        }
    }
}
