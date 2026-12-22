//! A send owns the original until accepted. Only preparation can be cancelled;
//! after dispatch the only safe request is a receipt lookup.

use futures::{
    channel::{mpsc, oneshot},
    StreamExt as _,
};
use rho_ui_core::{PreparedUpload, RemoteSendError, UploadAction, UploadProgress, UploadReceipt};

use super::*;
use crate::{attachments::shares_files, composer::paths};

pub(super) struct Upload {
    ticket: Rc<()>,
    original: Prompt,
    restored: Option<crate::composer::Returned>,
    action: UploadAction,
    phase: Phase,
}

enum Phase {
    Preparing {
        _cancel: oneshot::Sender<()>,
        progress: UploadProgress,
    },
    Sending {
        previous: Option<TurnId>,
    },
    Unconfirmed(Arc<PreparedUpload>),
}

impl SessionView {
    pub(crate) fn lost_first_session(&self) -> Option<Place> {
        (!self.prompted && self.is_listed() && matches!(self.link, Link::Refused(_)))
            .then(|| self.cwd.clone())
    }

    /// The app is dropping this view. Cancel preparation before moving
    /// the originals, even if another component still holds the view.
    pub(crate) fn recover_upload(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Entity<crate::composer::ComposerState>> {
        self.restore_uncertain(window, cx);
        self.outgoing = None;
        self.composer
            .read(cx)
            .has_upload()
            .then(|| self.composer.clone())
    }

    pub(super) fn needs_upload(&self, prompt: &Prompt) -> bool {
        !shares_files(&self.cwd.machine) && paths(prompt).next().is_some()
    }

    /// Whether files are attached to the message being written, or to one
    /// on its way.
    #[cfg(any(target_family = "wasm", test))]
    pub(crate) fn holds_files(&self, cx: &App) -> bool {
        let outgoing = self.outgoing.as_ref().map(|outgoing| match outgoing {
            Outgoing::Upload(upload) => &upload.original,
            Outgoing::Fork(prompt) | Outgoing::Sent(prompt) => &**prompt,
            Outgoing::Waiting(message) => &message.prompt,
        });
        self.composer.read(cx).holds_files()
            || outgoing
                .into_iter()
                .chain(self.opening.as_ref())
                .chain(self.session.held())
                .chain(self.in_flight.iter().map(|prompt| &**prompt))
                .any(|prompt| !prompt.attachments().is_empty())
    }

    fn upload(&self) -> Option<&Upload> {
        match &self.outgoing {
            Some(Outgoing::Upload(upload)) => Some(upload),
            _ => None,
        }
    }

    pub(super) fn preparing(&self) -> bool {
        matches!(
            self.upload().map(|u| &u.phase),
            Some(Phase::Preparing { .. })
        )
    }

    fn upload_allowed(
        &self,
        prompt: &Prompt,
        action: &UploadAction,
        cx: &App,
    ) -> Result<(), RemoteSendError> {
        if self.link != Link::Following
            || self.session.is_attaching()
            || self.session.is_replaying()
            || !self.holds()
            || self.settings.read(cx).changing()
            || self.discarding != Discarding::No
        {
            return Err(RemoteSendError::TargetChanged);
        }
        if self.unavailable(Capability::Attachments).is_some() {
            return Err(RemoteSendError::Refused);
        }
        if !self.daemon.info().uploads_attachments() {
            return Err(RemoteSendError::Unsupported);
        }
        match action {
            UploadAction::Prompt if !self.session.state().is_busy() => Ok(()),
            UploadAction::Steer(turn)
                if self.can_steer(prompt) && self.session.running_turn() == Some(turn) =>
            {
                Ok(())
            }
            _ => Err(RemoteSendError::Busy),
        }
    }

    pub(super) fn start_upload(
        &mut self,
        original: Prompt,
        action: UploadAction,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Err(error) = self.upload_allowed(&original, &action, cx) {
            self.return_upload(original, &error, window, cx);
            return;
        }
        let (cancel, cancelled) = oneshot::channel();
        let (tx, mut rx) = mpsc::unbounded();
        let ticket = Rc::new(());
        self.outgoing = Some(Outgoing::Upload(Upload {
            ticket: Rc::clone(&ticket),
            original: original.clone(),
            restored: None,
            action: action.clone(),
            phase: Phase::Preparing {
                _cancel: cancel,
                progress: UploadProgress {
                    file: 0,
                    acknowledged: 0,
                },
            },
        }));
        self.error = None;
        self.after_change(window, cx);
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        let generation = self.attachments;
        let prepared = cx.background_spawn(async move {
            daemon
                .prepare_remote(
                    &id,
                    &original,
                    action,
                    async {
                        let _ = cancelled.await;
                    },
                    |progress| {
                        let _ = tx.unbounded_send(progress);
                    },
                )
                .await
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Some(next) = rx.next().await {
                let updated = this.update(cx, |this, cx| {
                    let Some(Outgoing::Upload(upload)) = &mut this.outgoing else {
                        return false;
                    };
                    if !Rc::ptr_eq(&ticket, &upload.ticket) {
                        return false;
                    }
                    if let Phase::Preparing { progress, .. } = &mut upload.phase {
                        *progress = next;
                        cx.notify();
                    }
                    true
                });
                if !matches!(updated, Ok(true)) {
                    return;
                }
            }
            let result = prepared.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(upload) = this.upload() else {
                    return;
                };
                if !Rc::ptr_eq(&ticket, &upload.ticket) {
                    return;
                }
                let result = result.and_then(|prepared| {
                    if this.attachments != generation {
                        return Err(RemoteSendError::TargetChanged);
                    }
                    this.upload_allowed(&upload.original, &upload.action, cx)?;
                    Ok(prepared)
                });
                match result {
                    Ok(prepared) => this.dispatch(prepared, window, cx),
                    Err(error) => this.finish_upload(Err(error), window, cx),
                }
            });
        })
        .detach();
    }

    fn dispatch(
        &mut self,
        prepared: PreparedUpload,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(Outgoing::Upload(upload)) = &mut self.outgoing else {
            return;
        };
        upload.phase = Phase::Sending {
            previous: self.session.ended_turn().cloned(),
        };
        let prompt = upload.action == UploadAction::Prompt;
        cx.notify();
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        let send = cx.background_spawn(async move {
            let result = daemon.dispatch_upload(&id, &prepared).await;
            (result, prepared)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (result, prepared) = send.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if prompt && matches!(result, Err(RemoteSendError::Uncertain)) {
                    if let Some(Outgoing::Upload(upload)) = &mut this.outgoing {
                        upload.phase = Phase::Unconfirmed(Arc::new(prepared));
                        this.check_receipt(window, cx);
                    }
                } else {
                    this.finish_upload(result, window, cx);
                }
            });
        })
        .detach();
    }

    /// A connection may be down indefinitely. Make the original editable
    /// now, keeping its receipt for a later connection, never a resend.
    fn restore_uncertain(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(Outgoing::Upload(upload)) = &mut self.outgoing else {
            return;
        };
        if upload.restored.is_some() || matches!(upload.phase, Phase::Preparing { .. }) {
            return;
        }
        upload.restored = Some(self.composer.update(cx, |composer, cx| {
            composer.restore_uncertain(upload.original.clone(), window, cx)
        }));
    }

    pub(super) fn check_receipt(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(Upload {
            phase: Phase::Unconfirmed(prepared),
            ..
        }) = self.upload()
        else {
            return;
        };
        if matches!(
            self.link,
            Link::Reconnecting | Link::Waiting(_) | Link::Lost
        ) || (self.link == Link::Following && self.session.is_attaching())
        {
            return;
        }
        let prepared = Arc::clone(prepared);
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        let generation = self.attachments;
        cx.spawn_in(window, async move |this, cx| {
            let receipt = daemon.prompt_sent(&id, &prepared).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(Upload {
                    phase: Phase::Unconfirmed(current),
                    ..
                }) = this.upload()
                else {
                    return;
                };
                if this.attachments != generation || !Arc::ptr_eq(current, &prepared) {
                    return;
                }
                if let Ok(Some(turn)) = receipt {
                    this.finish_upload(Ok(UploadReceipt::Prompt(turn)), window, cx);
                } else if this.link == Link::Following
                    && !matches!(receipt, Err(RemoteSendError::Interrupted))
                {
                    this.finish_upload(Err(RemoteSendError::Uncertain), window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn interrupt_upload(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.restore_uncertain(window, cx);
        if let Some(Outgoing::Fork(question)) = &self.outgoing {
            let prompt = question.as_ref().clone();
            self.outgoing = None;
            self.side_chat_failed(Some(prompt), window, cx);
        }
        if self.preparing() {
            self.finish_upload(Err(RemoteSendError::Interrupted), window, cx);
        }
        if matches!(&self.outgoing,Some(Outgoing::Waiting(message)) if self.needs_upload(&message.prompt))
        {
            self.give_back_waiting(window, cx);
        }
        if self
            .session
            .held()
            .is_some_and(|prompt| self.needs_upload(prompt))
        {
            self.take_back_held(window, cx);
        }
        if self
            .opening
            .as_ref()
            .is_some_and(|prompt| self.needs_upload(prompt))
        {
            self.give_back_opening(window, cx);
        }
    }

    fn finish_upload(
        &mut self,
        result: Result<UploadReceipt, RemoteSendError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(Outgoing::Upload(upload)) = self.outgoing.take() else {
            return;
        };
        // Its turn failed before it began, unless none ever ran.
        if let (Phase::Sending { previous }, Err(RemoteSendError::Refused)) =
            (&upload.phase, &result)
        {
            let ran =
                self.session.state().is_busy() || previous.as_ref() != self.session.ended_turn();
            if upload.action == UploadAction::Prompt && ran {
                self.session.prompt_returned();
            }
        }
        if let Some(returned) = upload.restored {
            self.composer.update(cx, |composer, cx| match &result {
                Ok(_) => composer.confirmed(&returned, window, cx),
                Err(error) => composer.upload_failed(&upload.original, error, cx),
            });
            if result.is_err() {
                self.after_change(window, cx);
                return;
            }
        }
        match result {
            Ok(UploadReceipt::Prompt(turn)) => {
                // A historical receipt proves delivery, not which turn is live.
                if matches!(upload.phase,Phase::Sending{previous} if previous.as_ref()==self.session.ended_turn())
                {
                    self.session.turn_began(&turn);
                }
                self.mark_saved(cx);
            }
            Ok(UploadReceipt::Steer(id)) => {
                self.session.steer_sent(id, upload.original);
                self.give_back_dropped_steers(window, cx);
            }
            Err(error) => {
                self.return_upload(upload.original, &error, window, cx);
            }
        }
        self.after_change(window, cx);
    }

    pub(super) fn return_upload(
        &mut self,
        original: Prompt,
        error: &RemoteSendError,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.composer.update(cx, |composer, cx| {
            composer.upload_failed(&original, error, cx);
            composer.give_back(original, window, cx);
        });
    }

    /// The message `upload` sends, and how far it is; `None` once it is
    /// back in the composer, its delivery unconfirmed.
    pub(super) fn uploading<'a>(
        &self,
        upload: &'a Upload,
        cx: &App,
    ) -> Option<(&'a Prompt, SharedString)> {
        if upload.restored.is_some() {
            return None;
        }
        let progress = match &upload.phase {
            Phase::Preparing { progress, .. } => progress,
            Phase::Sending { .. } => return Some((&upload.original, "Sending…".into())),
            Phase::Unconfirmed(_) => return None,
        };
        let count = paths(&upload.original).count();
        let name = paths(&upload.original).nth(usize::try_from(progress.file).ok()?)?;
        let target = self.composer.read(cx).remote()?;
        let position = if count > 1 {
            format!("{} of {count} · ", progress.file + 1)
        } else {
            String::new()
        };
        let why = format!("{position}Uploading {name} to {target}…");
        Some((&upload.original, why.into()))
    }

    /// Stops an upload that is still being prepared; its message goes back
    /// in the composer.
    pub(super) fn cancel_upload(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.finish_upload(Err(RemoteSendError::Cancelled), window, cx);
    }
}
