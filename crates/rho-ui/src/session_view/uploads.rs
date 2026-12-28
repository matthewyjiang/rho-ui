//! A send owns the original until accepted. Only preparation can be cancelled;
//! after dispatch the only safe request is a receipt lookup.

use futures::{
    channel::{mpsc, oneshot},
    StreamExt as _,
};
use rho_ui_core::{
    PreparedUpload, Prompted, QueuedMessage, RemoteSendError, UploadAction, UploadProgress,
    UploadReceipt,
};

use super::{unread::names, *};
use crate::{composer::paths, unsent::Message, workspaces::reads_here};

pub(super) struct Upload {
    ticket: Rc<()>,
    original: Prompt,
    restored: Option<crate::composer::Returned>,
    action: UploadAction,
    phase: Phase,
}

impl Upload {
    /// The message to keep across runs, while it isn't back in the
    /// composer.
    pub(super) fn unsent(&self) -> Option<Message> {
        self.restored.is_none().then(|| Message {
            maybe_sent: !matches!(self.phase, Phase::Preparing { .. }),
            ..Message::from(&self.original)
        })
    }
}

enum Phase {
    Preparing {
        _cancel: oneshot::Sender<()>,
        progress: UploadProgress,
    },
    Sending {
        previous: Option<TurnId>,
        /// The newest message of the conversation then, by its ID.
        after: Option<String>,
        /// Whether the queue lists it, before the answer.
        listed: bool,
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
        if self.composer.read(cx).has_upload() {
            self.take_back_held(window, cx);
        }
        self.composer
            .read(cx)
            .has_upload()
            .then(|| self.composer.clone())
    }

    pub(super) fn needs_upload(&self, prompt: &Prompt) -> bool {
        !reads_here(&self.cwd.machine) && paths(prompt).next().is_some()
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
            || self.waits_on_settings(cx)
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
            UploadAction::Prompt(_) if !self.turn_runs() || self.queues(cx) => Ok(()),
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
        if self.in_channel() {
            self.error = Some(super::CHANNEL_NOT_SENT.to_owned());
            self.cancel_upload(window, cx);
            return;
        }
        let after = self.newest_message();
        let Some(Outgoing::Upload(upload)) = &mut self.outgoing else {
            return;
        };
        upload.phase = Phase::Sending {
            previous: self.session.ended_turn().cloned(),
            after,
            listed: false,
        };
        let prompt = matches!(upload.action, UploadAction::Prompt(_));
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
                if let Ok(Some(prompted)) = receipt {
                    this.finish_upload(Ok(UploadReceipt::Prompt(prompted)), window, cx);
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
        if let (Phase::Sending { previous, .. }, Err(RemoteSendError::Refused)) =
            (&upload.phase, &result)
        {
            let ran =
                self.session.state().is_busy() || previous.as_ref() != self.session.ended_turn();
            if matches!(upload.action, UploadAction::Prompt(_)) && ran {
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
            Ok(UploadReceipt::Prompt(prompted)) => {
                // A historical receipt proves delivery, not which turn is live.
                if let (
                    Phase::Sending {
                        previous, after, ..
                    },
                    UploadAction::Prompt(during),
                ) = (&upload.phase, &upload.action)
                {
                    let (Prompted::Began(turn) | Prompted::Queued(turn)) = &prompted;
                    if matches!(prompted, Prompted::Began(_)) {
                        self.session.turn_began(turn, previous.as_ref());
                    }
                    self.uploaded_early(&upload.original, *during, turn, after.clone());
                }
                self.mark_saved(cx);
            }
            Ok(UploadReceipt::Steer(id)) => {
                self.session.steer_sent(id, upload.original);
                self.send_unread_steers(window, cx);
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

    /// The message being sent with its files, if the queue lists it as
    /// `message`: it shows there from now on.
    pub(super) fn upload_listed(
        outgoing: &mut Option<Outgoing>,
        message: &QueuedMessage,
    ) -> Option<Prompt> {
        let Some(Outgoing::Upload(Upload {
            original,
            action: UploadAction::Prompt(_),
            phase: Phase::Sending { listed, .. },
            ..
        })) = outgoing
        else {
            return None;
        };
        if *listed || !names(message, original) {
            return None;
        }
        *listed = true;
        Some(original.clone())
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
            // Its entry may come before the answer.
            Phase::Sending { after, listed, .. } => {
                let waits = !listed && !self.has_message(&upload.original, after.as_deref());
                return waits.then(|| (&upload.original, "Sending…".into()));
            }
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
