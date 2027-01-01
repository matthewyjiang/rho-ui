//! Discarding a draft, and Undo: a draft discarded with a message stays,
//! out of the sidebar, for as long as the notice that offers to undo it
//! shows, then goes, and its session with it.

use gpui_kit::component::{button::Button, notification::Notification, WindowExt as _};
use gpui_kit::{Context, ElementId, EntityId, Window};

use super::{drafts::Discard, Pane, RhoApp};
use crate::machines::MachineId;

/// Names the notice of each discarded draft, with its [`notice_key`].
struct DiscardedDraft;

fn notice_key(draft: EntityId) -> ElementId {
    ("discarded-draft", draft.as_u64()).into()
}

impl RhoApp {
    /// Discards the draft `id`, offering Undo if it holds a message.
    pub(super) fn discard_draft(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match self.drafts.discard(id, cx) {
            Some(Discard::Undoable) => offer_undo(id, window, cx),
            Some(Discard::Gone) => {}
            None => return,
        }
        if matches!(&self.pane, Pane::Draft(shown) if shown.entity_id() == id) {
            self.empty_pane(window, cx);
        } else {
            self.sync_drafts(cx);
        }
    }

    /// Lists the discarded draft `id` again where it was, and shows it if
    /// nothing else took the main pane since.
    fn undo_discard(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(view) = self.drafts.undo(id) else {
            return;
        };
        if matches!(self.pane, Pane::Empty) {
            self.replace_pane(Pane::Draft(view), window, cx);
        } else {
            self.sync_drafts(cx);
        }
    }

    /// Drops `machine`'s discarded drafts and their notices, as it is gone
    /// from the settings.
    pub(super) fn drop_discarded(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.drafts.drop_discarded(machine, cx, |id, cx| {
            window.remove_notification1::<DiscardedDraft>(notice_key(id), cx);
        });
    }
}

/// Shows the notice that the draft `id` was discarded, with Undo. The draft
/// goes as the notice does.
fn offer_undo(id: EntityId, window: &mut Window, cx: &mut Context<'_, RhoApp>) {
    let (undo, gone) = (cx.weak_entity(), cx.weak_entity());
    let notice = Notification::new()
        .id1::<DiscardedDraft>(notice_key(id))
        .message("Draft discarded")
        .action(move |_, _, cx| {
            let app = undo.clone();
            Button::new("undo-discard")
                .outline()
                .label("Undo")
                .on_click(cx.listener(move |notice, _, window, cx| {
                    notice.dismiss(window, cx);
                    let _ = app.update(cx, |app, cx| app.undo_discard(id, window, cx));
                }))
        })
        // An action keeps a notice up until it is closed; this one goes by
        // itself, as others do.
        .autohide(true)
        .on_close(move |_, cx| {
            let _ = gone.update(cx, |app, _| {
                app.drafts.dismiss(id);
            });
        });
    window.push_notification(notice, cx);
}
