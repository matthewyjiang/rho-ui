//! One upload, one dispatch. Only a receipt lookup may cross a reconnect.

use std::{
    future::Future,
    path::PathBuf,
    sync::{Arc, Weak},
};

use futures::FutureExt;
use rho_ui_core::{
    Attachment, Capability, During, PreparedUpload, Prompt, RemoteSendError, SelectedFile,
    SessionId, UploadAction,
};

use super::{Client, MachineLink, PromptKey};
use crate::{outgoing, OutgoingAttachment, RunningTurn};

/// One attachment, in composer order.
#[expect(
    missing_debug_implementations,
    reason = "private paths and inline content"
)]
pub enum UploadPart {
    /// A picture or text resource sent with the message.
    Inline(OutgoingAttachment),
    /// A private staged original, kept available until upload finishes.
    File {
        /// Local source of the bytes.
        path: PathBuf,
        /// Original basename from the picker.
        name: String,
    },
}

/// A receipt to look up, never a request to retry.
#[expect(missing_debug_implementations, reason = "private session and message")]
pub struct UploadTicket {
    pairing: Weak<MachineLink>,
    session: SessionId,
    prepared: Box<PreparedUpload>,
    queryable: bool,
}

impl UploadTicket {
    /// Only prompts and kept steers offer receipt lookup.
    pub fn queryable(&self) -> bool {
        self.queryable
    }
}

/// How an upload stopped.
#[expect(missing_debug_implementations, reason = "contains a private receipt")]
pub enum UploadError {
    /// Stopped before dispatch.
    Cancelled,
    /// The message could not be sent.
    Refused(String),
    /// The reply was lost. Check with [`Client::upload_known`].
    Uncertain(UploadTicket),
}

fn refused(error: &RemoteSendError) -> UploadError {
    UploadError::Refused(error.to_string())
}

fn read_parts(
    text: &str,
    parts: Vec<UploadPart>,
    reply: Option<rho_ui_core::chat::PromptAbout>,
) -> Result<Prompt, UploadError> {
    let mut attachments = Vec::with_capacity(parts.len());
    for part in parts {
        attachments.push(match part {
            UploadPart::Inline(inline) => outgoing::attachment_for(inline)
                .map_err(|error| UploadError::Refused(error.to_string()))?,
            UploadPart::File { path, name } => {
                let file = SelectedFile::read_staged(&path, name).map_err(|_| {
                    UploadError::Refused("Couldn't read file. Attach it again.".into())
                })?;
                Attachment::File(file.linked())
            }
        });
    }
    let prompt = outgoing::checked_prompt(text, attachments)
        .map_err(|error| UploadError::Refused(error.to_string()))?;
    Ok(match reply {
        Some(about) => prompt.with_about(about),
        None => prompt,
    })
}

impl Client {
    /// Whether this connection takes file uploads.
    pub fn uploads_files(&self, machine: &str) -> bool {
        self.daemon(machine)
            .is_ok_and(|daemon| daemon.info().uploads_attachments())
    }

    /// Send a message containing at least one staged file. Progress counts
    /// only uploaded files. `Some` gives the index and acknowledged bytes;
    /// `None` ends the cancellable transfer just before dispatch.
    /// Keep polling after cancellation: once dispatched, the reply decides.
    /// `keep` gets the message's key just before that, to ask with
    /// [`Client::steer_known`] if the app ends before the reply. If it can't
    /// keep the key (`false`), nothing is sent.
    ///
    /// # Errors
    /// Returns cancellation, refusal or an uncertain receipt. Never resends.
    #[expect(
        clippy::too_many_arguments,
        reason = "one send with cancellation and progress"
    )]
    pub async fn upload(
        &self,
        machine: &str,
        session: &str,
        text: &str,
        reply: Option<&crate::Reply>,
        parts: Vec<UploadPart>,
        turn: Option<RunningTurn>,
        cancel: impl Future<Output = ()>,
        mut progress: impl FnMut(Option<(u32, u64)>),
        keep: impl FnOnce(PromptKey) -> bool,
    ) -> Result<(), UploadError> {
        let changed = || refused(&RemoteSendError::TargetChanged);
        let link = self.inner.machine(machine).map_err(|_| changed())?;
        let attachment = {
            let state = link.state();
            super::Attachment {
                generation: state.generation,
                serial: state.sessions.get(session).ok_or_else(changed)?.serial,
            }
        };
        let (daemon, _write) = link.daemon_for_write(machine).map_err(|_| changed())?;
        let settings = self
            .sending_settings(machine, session)
            .ok_or_else(changed)?;
        if let Some(reply) = reply {
            self.check_reply(machine, session, reply)
                .map_err(|e| UploadError::Refused(e.to_string()))?;
        }
        let action = match &turn {
            _ if reply.is_some() => UploadAction::Prompt(During::Steer),
            None => UploadAction::Prompt(During::Wait),
            Some(_) if daemon.info().keeps_steers() && !settings.waiting => {
                UploadAction::Prompt(During::Steer)
            }
            Some(turn) => UploadAction::Steer(turn.key.as_ref().ok_or_else(changed)?.0.clone()),
        };
        let check = || {
            if self.machine_pairing(machine) != Some(link.pairing)
                || !self
                    .sending_settings(machine, session)
                    .is_some_and(|current| {
                        current.runtime == settings.runtime
                            && current.mode == settings.mode
                            && current.model.provider == settings.model.provider
                            && current.model.model == settings.model.model
                            && current.reasoning == settings.reasoning
                            && current.switching == settings.switching
                            && current.waiting == settings.waiting
                    })
            {
                return Err(changed());
            }
            let state = link.state();
            if !state.current(session, attachment) {
                return Err(changed());
            }
            let open = state.sessions.get(session).ok_or_else(changed)?;
            if open.attached_on != Some(attachment.generation)
                || open.session.state().is_busy() != turn.is_some()
                || open.session.running_turn()
                    != turn.as_ref().and_then(|t| t.key.as_ref()).map(|k| &k.0)
            {
                return Err(changed());
            }
            if let Some(reason) = open.session.engine().unavailable(Capability::Attachments) {
                return Err(UploadError::Refused(reason.to_owned()));
            }
            Ok(())
        };
        check()?;
        tokio::pin!(cancel);
        let (text, about) = (text.to_owned(), reply.map(|r| r.about().clone()));
        let prompt = tokio::select! {
            biased;
            () = &mut cancel => return Err(UploadError::Cancelled),
            read = self.inner.handle.spawn_blocking(move || read_parts(&text, parts, about)) => {
                read.map_err(|_| refused(&RemoteSendError::Refused))??
            }
        };
        check()?;
        let id = SessionId::from(session);
        let prepared = daemon
            .prepare_remote(&id, &prompt, action, &mut cancel, |p| {
                progress(Some((p.file, p.acknowledged)));
            })
            .await
            .map_err(|error| match error {
                RemoteSendError::Cancelled => UploadError::Cancelled,
                other => refused(&other),
            })?;
        check()?;
        if cancel.now_or_never().is_some() {
            return Err(UploadError::Cancelled);
        }
        let key = prepared.key().map(|key| PromptKey(key, Arc::default()));
        if key.is_some_and(|key| !keep(key)) {
            return Err(UploadError::Refused("can’t save draft".into()));
        }
        progress(None);
        match daemon.dispatch_upload(&id, &prepared).await {
            Ok(_) => Ok(()),
            Err(RemoteSendError::Uncertain) => Err(UploadError::Uncertain(UploadTicket {
                pairing: Arc::downgrade(&link),
                session: id,
                queryable: prepared.key().is_some(),
                prepared: Box::new(prepared),
            })),
            Err(error) => Err(refused(&error)),
        }
    }

    /// True only for a confirmed prompt on the original pairing, daemon
    /// and session. Direct steers have no receipt.
    pub async fn upload_known(&self, machine: &str, session: &str, ticket: &UploadTicket) -> bool {
        let Some(link) = ticket.pairing.upgrade() else {
            return false;
        };
        if link.id != machine || ticket.session.as_str() != session {
            return false;
        }
        let Ok((current, daemon, _write)) = self.daemon_for_pairing_write(machine, link.pairing)
        else {
            return false;
        };
        if !Arc::ptr_eq(&current, &link) {
            return false;
        }
        matches!(
            daemon.prompt_sent(&ticket.session, &ticket.prepared).await,
            Ok(Some(_))
        ) && self.machine_pairing(machine) == Some(link.pairing)
    }
}
