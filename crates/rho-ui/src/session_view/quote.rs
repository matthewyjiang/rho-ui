//! "Add to prompt": has the composer offer the text selected in the
//! transcript ([`crate::composer`]).

use gpui_kit::base::TextSelection;
use gpui_kit::{App, Context, Entity, EntityId, Window};

use super::SessionView;
use crate::composer::{ComposerState, Quoted, Quotes};

impl Quotes for SessionView {
    fn composer(&self, _: &App) -> Option<Entity<ComposerState>> {
        self.has_composer().then(|| self.composer.clone())
    }

    fn quoted(&self, window: &mut Window, cx: &mut App) -> Option<Quoted> {
        Quoted::passage(&self.selected_text(window, cx))
    }

    fn deselect(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        TextSelection::clear(window, cx);
    }
}

impl SessionView {
    /// Offers what is selected in the transcript, if anything is.
    pub(super) fn offer_quote(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(composer) = self.composer(cx) else {
            return;
        };
        if let Some(quoted) = self.quoted(window, cx) {
            let this = cx.entity();
            composer.update(cx, |composer, cx| composer.offer(&this, &quoted, cx));
        }
    }

    /// Whether the composer offers what is selected in the transcript of
    /// `this`, the view.
    pub(super) fn offers_quote(&self, this: EntityId, cx: &App) -> bool {
        self.composer.read(cx).is_offered_by(this)
    }

    /// Takes back the offer of a quote.
    pub(super) fn dismiss_quote(&self, cx: &mut Context<'_, Self>) {
        let this = cx.entity_id();
        self.composer
            .update(cx, |composer, cx| composer.take_back(this, cx));
    }
}
