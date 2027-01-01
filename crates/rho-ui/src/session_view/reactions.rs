//! Bot message actions use the chat's connection, not the composer's draft.
use super::{Link, SessionView};
use crate::transcript::{ChatAction, Feed, Goal};
use gpui_kit::{Context, Window};
use rho_ui_core::{
    chat::{Actions, Chat, Reaction},
    Prompted,
};

#[derive(Default)]
pub(super) struct Sending {
    pending: Vec<Reaction>,
    active: bool,
}

impl SessionView {
    pub(super) fn chat_action(
        &mut self,
        action: ChatAction,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        if let ChatAction::Jump(target) = action {
            self.transcript
                .go_to(Goal::Quote(target), entries, &self.surfaces, cx);
            self.seek_turn(window, cx);
            cx.notify();
            return;
        }
        if self.in_channel() || self.bot_session().is_none() || !self.daemon.info().prompt_about() {
            return;
        }
        match action {
            ChatAction::Reply(about) => {
                let name = self.bot_session().and_then(|bot| bot.name.clone());
                self.composer.update(cx, |state, cx| {
                    state.reply = Some(Box::new(about));
                    state.bot_name = name;
                    cx.notify();
                });
                self.focus_composer(window, cx);
            }
            ChatAction::React(id, emoji) => {
                let Some(ix) = entries
                    .iter()
                    .position(|entry| matches!(entry,rho_ui_core::Entry::Tool(t) if t.id()==id))
                else {
                    return;
                };
                let Some(reaction) = Actions::new(&entries[ix], Chat::Private)
                    .and_then(|a| a.reaction(&emoji, self.transcript.reactions.get(ix)))
                else {
                    return;
                };
                self.reactions.pending.push(reaction);
                self.error = None;
                self.sync_marks(Feed::Live, cx);
                self.send_reaction(window, cx);
            }
            ChatAction::Jump(_) => {}
        }
        cx.notify();
    }

    pub(super) fn sync_marks(&mut self, feed: Feed, cx: &mut Context<'_, Self>) {
        if self.bot_session().is_none() {
            return;
        }
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        let pending = self.reactions.pending.iter().filter_map(Reaction::about);
        let marks = rho_ui_core::chat::Marks::new(entries, self.session.queue(), pending);
        self.transcript.set_reactions(entries, marks, feed, cx);
    }

    pub(super) fn send_reaction(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.reactions.active || self.link != Link::Following || self.session.is_replaying() {
            return;
        }
        let Some(mut reaction) = self.reactions.pending.first().cloned() else {
            return;
        };
        self.reactions.active = true;
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        let sent = self.sent_now();
        cx.spawn_in(window, async move |this, cx| {
            let result = reaction.send(&daemon, &id).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.reactions.active = false;
                if this.goes_again(&result, sent.stops) {
                    this.reactions.pending[0] = reaction;
                    return;
                }
                this.reactions.pending.remove(0);
                match result {
                    Ok(Some(receipt)) => {
                        for next in &mut this.reactions.pending {
                            if next.follows(&reaction, &receipt) {
                                break;
                            }
                        }
                        if let Prompted::Began(turn) = receipt {
                            this.session.turn_began(&turn, sent.after.as_ref());
                        }
                    }
                    Err(error) => this.error = Some(format!("Couldn't react: {error}")),
                    _ => {}
                }
                this.after_change(window, cx);
                this.send_reaction(window, cx);
            });
        })
        .detach();
    }
}
