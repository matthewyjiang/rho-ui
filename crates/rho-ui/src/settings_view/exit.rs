//! The ways out of a dialog over Settings that saves: Cancel, Escape, the ×
//! and a click outside. They work whatever the dialog waits for: while a
//! save is on its way they ask first, as rho may still carry it out.
//!
//! A question never outlives what it says. Once the save is answered it
//! goes, and with it the dialog if that is saved; and only the dialog's own
//! ID closes it, so a late answer closes no other.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    dialog::{Dialog, DialogEntrance, DialogId},
    WindowExt as _,
};
use gpui_kit::{App, Context, Entity, ParentElement as _, Render, SharedString, Window};

use crate::confirm::{open_dialog, Confirmation, Stakes};
use crate::failure;

/// Where a dialog stands with its ways out.
#[derive(Default)]
pub(super) struct Exit {
    /// The dialog, once open.
    dialog: Option<DialogId>,
    /// The question asked last before the user leaves or loses something.
    question: Option<DialogId>,
    closed: bool,
}

impl Exit {
    /// Whether the dialog closed, so a late answer has nowhere to show.
    pub(super) fn is_closed(&self) -> bool {
        self.closed
    }
}

/// What a question before a loss says.
#[derive(Clone, Copy)]
pub(super) struct Loss {
    pub(super) title: &'static str,
    pub(super) consequence: &'static str,
    /// The button that agrees to it.
    pub(super) confirm: &'static str,
}

/// What closing over a save on its way may lose.
const SENT: Loss = Loss {
    title: "Close before it's saved?",
    consequence: "Your changes were already sent and may still be saved. If they aren't, \
                  they're lost.",
    confirm: "Close",
};

/// The content of a dialog that saves.
pub(super) trait Leaves: Render + Sized {
    fn exit(&mut self) -> &mut Exit;

    /// Whether a save is on its way.
    fn is_saving(&self) -> bool;

    /// What the user would lose by Escape, the × or a click outside, while
    /// no save is on its way; `None` closes at once.
    fn unsaved(&self, _: &App) -> Option<Loss> {
        None
    }

    /// Drops what it was about to do and hasn't sent, as the user leaves or
    /// is asked whether to.
    fn stop(&mut self) {}
}

/// Opens the dialog that shows `view`, as `build` lays it out.
pub(super) fn open<T: Leaves>(
    view: Entity<T>,
    window: &mut Window,
    cx: &mut App,
    build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
) {
    let opened = view.downgrade();
    let id = open_dialog(window, cx, move |dialog, window, cx| {
        let (content, closing, leaving) = (view.clone(), view.downgrade(), view.downgrade());
        build(dialog, window, cx)
            .entrance(DialogEntrance::Fade)
            // Escape, the × and a click outside; Cancel is the dialog's own.
            .on_cancel(move |_, window, cx| {
                leaving
                    .update(cx, |this, cx| may_leave(this, window, cx))
                    .unwrap_or(true)
            })
            .on_close(move |_, _, cx| {
                let _ = closing.update(cx, |this, _| {
                    this.stop();
                    this.exit().closed = true;
                });
            })
            .content(move |body, _, _| body.child(content.clone()))
    });
    let _ = opened.update(cx, |this, _| this.exit().dialog = Some(id));
}

/// Whether the dialog may close now; when not, it has asked.
fn may_leave<T: Leaves>(this: &mut T, window: &mut Window, cx: &mut Context<'_, T>) -> bool {
    let loss = if this.is_saving() {
        Some(SENT)
    } else {
        this.unsaved(cx)
    };
    let may = loss.is_none();
    if let Some(loss) = loss {
        ask(this, loss, window, cx, close);
    }
    may
}

/// What Cancel does. It says itself that it discards, so it asks only over
/// a save on its way.
pub(super) fn cancel<T: Leaves>(this: &mut T, window: &mut Window, cx: &mut Context<'_, T>) {
    if !this.is_saving() || may_leave(this, window, cx) {
        close(this, window, cx);
    }
}

/// Asks before the user loses `loss`; `then` runs once they agree.
pub(super) fn ask<T: Leaves>(
    this: &mut T,
    loss: Loss,
    window: &mut Window,
    cx: &mut Context<'_, T>,
    then: fn(&mut T, &mut Window, &mut Context<'_, T>),
) {
    this.stop();
    cx.notify();
    let view = cx.entity().downgrade();
    let question = Confirmation {
        icon: Lucide::Trash,
        stakes: Stakes::Loss,
        title: loss.title.into(),
        consequence: loss.consequence.into(),
        confirm: loss.confirm.into(),
    }
    .ask(window, cx, move |window, cx| {
        let _ = view.update(cx, |this, cx| then(this, window, cx));
    });
    this.exit().question = Some(question);
}

/// Takes back the question on screen, if any: what it said no longer holds.
pub(super) fn take_back<T: Leaves>(this: &mut T, window: &mut Window, cx: &mut App) {
    if let Some(question) = this.exit().question.take() {
        window.close_dialog_by_id(question, cx);
    }
}

/// A form's save was answered: closes the dialog, or returns why it stays
/// open. One closed already leaves a notice instead, titled `title`.
pub(super) fn answered<T: Leaves>(
    this: &mut T,
    saved: Result<(), SharedString>,
    title: &'static str,
    window: &mut Window,
    cx: &mut Context<'_, T>,
) -> Option<SharedString> {
    let why = match saved {
        Ok(()) => {
            close(this, window, cx);
            return None;
        }
        Err(why) => why,
    };
    if this.exit().closed {
        failure::tell(title, why, window, cx);
        return None;
    }
    take_back(this, window, cx);
    Some(why)
}

/// Closes the dialog, and the question over it.
pub(super) fn close<T: Leaves>(this: &mut T, window: &mut Window, cx: &mut Context<'_, T>) {
    take_back(this, window, cx);
    this.stop();
    this.exit().closed = true;
    if let Some(dialog) = this.exit().dialog {
        window.close_dialog_by_id(dialog, cx);
    }
}
