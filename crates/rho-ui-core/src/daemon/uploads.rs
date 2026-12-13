//! Publishing files and sending the message are separate decisions. Keep the
//! original prompt for recovery; never swap a published path into a draft.

use std::{
    fmt,
    future::Future,
    sync::{Arc, Weak},
};

use rho_protocol::{
    methods::{self, SessionPromptSentParams, UploadLimit},
    Client, ClientError, ContentBlock, DaemonFeature, DaemonId, ErrorCode, FrameError,
    SessionPromptParams, SessionSteerParams, SessionSteerQuery, UploadError,
};

use super::{Daemon, DaemonInfo, PromptKey, SessionId};
use crate::{prompt::link_note, Attachment, Prompt, SteerId, TurnId};

/// What the person chose to send, before transfer starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UploadAction {
    /// Begin a turn.
    Prompt,
    /// Stage input only in the named turn.
    Steer(TurnId),
}

/// The daemon has acknowledged these bytes in one path-only file.
#[derive(Clone, Copy, Debug)]
pub struct UploadProgress {
    /// Zero-based index among uploaded files, excluding inline attachments.
    pub file: u32,
    /// Starts at zero when the reader opens.
    pub acknowledged: u64,
}

/// What stopped a remote send. Never contains a path or a remote error string.
#[derive(Debug, thiserror::Error)]
pub enum RemoteSendError {
    /// Missing feature or method.
    #[error("update Rho on the other machine to send files")]
    Unsupported,
    /// Not a native selection, or changed since selection.
    #[error("couldn't read the selected file; attach it again")]
    Source,
    /// A transfer was cancelled before dispatch.
    #[error("upload cancelled")]
    Cancelled,
    /// A named, measured limit, from the client or daemon.
    #[error("{name}: asked {asked}, limit {limit}")]
    Limit {
        /// A known budget name.
        name: String,
        /// Requested amount.
        asked: u64,
        /// Allowed amount.
        limit: u64,
    },
    /// No message was sent.
    #[error("the connection or session changed")]
    TargetChanged,
    /// The session was busy or not taking a steer for this turn.
    #[error("the session can't take this message now")]
    Busy,
    /// No dispatch followed a failed upload.
    #[error("the upload connection was interrupted")]
    Interrupted,
    /// A refusal, without echoing arbitrary daemon text.
    #[error("Rho couldn't accept the files or message")]
    Refused,
    /// A send or receipt query had no conclusive reply. Never resend automatically.
    #[error("delivery uncertain; check the conversation before sending again")]
    Uncertain,
}

impl From<UploadError> for RemoteSendError {
    fn from(error: UploadError) -> Self {
        match error {
            UploadError::Unsupported => Self::Unsupported,
            UploadError::Cancelled => Self::Cancelled,
            UploadError::Connection => Self::Interrupted,
            UploadError::Source { .. } => Self::Source,
            UploadError::Limit(UploadLimit::Exceeded { name, asked, limit }) => Self::Limit {
                name: format!("{name:?}"),
                asked,
                limit,
            },
            _ => Self::Refused,
        }
    }
}

/// The receipt for a prepared message.
#[derive(Debug)]
pub enum UploadReceipt {
    /// A prompt began this turn.
    Prompt(TurnId),
    /// A steer was staged, not necessarily applied.
    Steer(SteerId),
}

/// An immutable message with published links, bound to the connection that
/// uploaded them. Retain it for a receipt lookup, not for automatic retry.
pub struct PreparedUpload {
    client: Weak<Client>,
    identity: Option<DaemonId>,
    session: SessionId,
    request: Request,
}

enum Request {
    Prompt(SessionPromptParams),
    Steer(SessionSteerQuery),
}

impl fmt::Debug for PreparedUpload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedUpload").finish_non_exhaustive()
    }
}

impl DaemonInfo {
    /// Whether this frontend connection supports atomic session uploads.
    pub fn uploads_attachments(&self) -> bool {
        self.features.contains(&DaemonFeature::SessionUploads)
    }
}

impl Daemon {
    /// On the caller's background executor, upload just the selected links,
    /// preserving the order of all attachments. Call on explicit Send only,
    /// after attaching to the final session. Resolving `cancel` or dropping
    /// this future requests abort; neither undoes completed publication.
    ///
    /// # Errors
    ///
    /// Unsupported action, missing or changed selection, cancellation,
    /// connection loss or daemon refusal. No message is sent.
    pub async fn prepare_remote(
        &self,
        id: &SessionId,
        original: &Prompt,
        action: UploadAction,
        cancel: impl Future<Output = ()>,
        mut progress: impl FnMut(UploadProgress),
    ) -> Result<PreparedUpload, RemoteSendError> {
        if !self.info.uploads_attachments()
            || (matches!(action, UploadAction::Steer(_)) && !self.info.steers_with_attachments())
        {
            return Err(RemoteSendError::Unsupported);
        }
        let mut sources = Vec::new();
        for attachment in original.attachments() {
            if let Attachment::File(file) = attachment {
                if file.text().is_none() {
                    sources.push(file.upload().ok_or(RemoteSendError::Source)?);
                }
            }
        }
        if sources.is_empty() {
            return Err(RemoteSendError::Source);
        }
        let files = self
            .client
            .upload_attachments(id.to_wire(), sources, cancel, |p| {
                progress(UploadProgress {
                    file: p.file,
                    acknowledged: p.acknowledged,
                });
            })
            .await?;
        let mut files = files.into_iter();
        let mut blocks = Vec::new();
        if action == UploadAction::Prompt && !original.text().is_empty() {
            blocks.push(ContentBlock::Text {
                text: original.text().to_owned(),
            });
        }
        for attachment in original.attachments() {
            blocks.push(match attachment {
                Attachment::File(file) if file.text().is_none() => {
                    let uploaded = files.next().ok_or(RemoteSendError::Refused)?;
                    ContentBlock::ResourceLink {
                        description: Some(link_note(uploaded.path.as_str())),
                        name: uploaded
                            .uri
                            .rsplit('/')
                            .next()
                            .unwrap_or_default()
                            .to_owned(),
                        uri: uploaded.uri,
                    }
                }
                inline => inline.to_wire(),
            });
        }
        let key = PromptKey::generate();
        let request = match action {
            UploadAction::Prompt => Request::Prompt(self.prompt_params(id, blocks, &key)),
            UploadAction::Steer(turn) => {
                let mut query = SessionSteerQuery::new(
                    SessionSteerParams {
                        session: id.to_wire(),
                        text: original.text().to_owned(),
                    },
                    blocks,
                )
                .with_expected_turn(turn.to_wire());
                if self.info.features.contains(&DaemonFeature::SteerRetries) {
                    query = query.with_idempotency_key(key.0);
                }
                Request::Steer(query)
            }
        };
        Ok(PreparedUpload {
            client: Arc::downgrade(&self.client),
            identity: self
                .info
                .identity
                .as_ref()
                .map(|identity| identity.id.clone()),
            session: id.clone(),
            request,
        })
    }

    /// After rechecking the outgoing ticket, send once on the original
    /// connection. The protocol checks the full serialized line, including
    /// links, environment and actual request ID, before writing any bytes.
    ///
    /// # Errors
    ///
    /// A stale target, oversized message, refusal, or uncertain delivery.
    pub async fn dispatch_upload(
        &self,
        id: &SessionId,
        prepared: &PreparedUpload,
    ) -> Result<UploadReceipt, RemoteSendError> {
        if &prepared.session != id || !prepared.client.ptr_eq(&Arc::downgrade(&self.client)) {
            return Err(RemoteSendError::TargetChanged);
        }
        match &prepared.request {
            Request::Prompt(params) => self
                .client
                .request::<methods::SessionPrompt>(params)
                .await
                .map(|r| UploadReceipt::Prompt(TurnId::from_wire(&r.turn))),
            Request::Steer(query) => self
                .client
                .request::<methods::SessionSteerQueried>(query)
                .await
                .map(|r| UploadReceipt::Steer(SteerId(r.id.as_str().to_owned()))),
        }
        .map_err(dispatch_error)
    }

    /// Look up an uncertain prompt after reconnecting to the same daemon.
    /// `None` is not proof of non-delivery. Never sends the message again.
    ///
    /// # Errors
    ///
    /// No matching target, no prompt receipt support, or a failed query.
    pub async fn prompt_sent(
        &self,
        id: &SessionId,
        prepared: &PreparedUpload,
    ) -> Result<Option<TurnId>, RemoteSendError> {
        if &prepared.session != id
            || prepared.identity.is_none()
            || prepared.identity.as_ref()
                != self.info.identity.as_ref().map(|identity| &identity.id)
        {
            return Err(RemoteSendError::TargetChanged);
        }
        let Request::Prompt(request) = &prepared.request else {
            return Err(RemoteSendError::Unsupported);
        };
        if !self.info.features.contains(&DaemonFeature::PromptRetries) {
            return Err(RemoteSendError::Unsupported);
        }
        let key = request
            .idempotency_key
            .clone()
            .ok_or(RemoteSendError::Unsupported)?;
        let params = SessionPromptSentParams::new(id.to_wire(), key);
        let result = self
            .client
            .request::<methods::SessionPromptSent>(&params)
            .await
            .map_err(|_| RemoteSendError::Uncertain)?;
        Ok(result
            .answer
            .map(|answer| TurnId::from_wire(&answer.response.turn)))
    }
}

fn dispatch_error(error: ClientError) -> RemoteSendError {
    match error {
        ClientError::Frame(FrameError::LineTooLong { limit, observed }) => RemoteSendError::Limit {
            name: "message bytes".to_owned(),
            asked: u64::try_from(observed).unwrap_or(u64::MAX),
            limit: u64::try_from(limit).unwrap_or(u64::MAX),
        },
        ClientError::Rpc { error, .. } => match error.error_code() {
            Some(ErrorCode::SessionBusy | ErrorCode::NotSteerable) => RemoteSendError::Busy,
            Some(ErrorCode::MethodNotFound) => RemoteSendError::Unsupported,
            Some(ErrorCode::DaemonStopping | ErrorCode::InternalError) | None => {
                RemoteSendError::Uncertain
            }
            _ => RemoteSendError::Refused,
        },
        _ => RemoteSendError::Uncertain,
    }
}
