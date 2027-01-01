//! Publishing files and sending the message are separate decisions. Keep the
//! original prompt for recovery; never swap a published path into a draft.

use std::{
    fmt,
    future::Future,
    path::Path,
    sync::{Arc, Weak},
};

#[cfg(not(target_family = "wasm"))]
use rho_protocol::UploadError;
use rho_protocol::{
    methods::{self, UploadBudget, UploadLimit},
    Client, ClientError, DaemonFeature, DaemonId, ErrorCode, FrameError, SessionPromptQuery,
    SessionSteerParams, SessionSteerQuery, TurnOutcome,
};

use super::{hook_trust::OTHER_TRUST, Daemon, DaemonInfo, PromptKey, SessionId};
use crate::{AttachedFile, Attachment, During, Prompt, Prompted, SteerId, TurnId};

/// What the person chose to send, before transfer starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UploadAction {
    /// Begin a turn, or join a busy session's queue.
    Prompt(During),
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

/// Omit an unusable suggestion; the daemon can assign its own name.
pub(crate) fn upload_name(name: &str) -> Option<&str> {
    (!matches!(name.trim(), "" | "." | "..")
        && name.len() <= 255
        && !name.contains(['/', '\\'])
        && !name.contains(char::is_control))
    .then_some(name)
}

/// The extension the daemon keeps on an uploaded file: only a plain one.
pub(crate) fn upload_extension(name: &Path) -> Option<String> {
    let extension = name.extension()?.to_str()?;
    (!extension.is_empty() && extension.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then(|| extension.to_owned())
}

/// What stopped a remote send. Never contains a path or a remote error string.
#[derive(Debug, thiserror::Error)]
pub enum RemoteSendError {
    /// Missing feature or method.
    #[error("update Rho on the other machine to send files")]
    Unsupported,
    /// Not native selections, or changed since selection.
    #[error("couldn't read the selected files; attach them again")]
    Source {
        /// Every file that can't be read, in order, counted as
        /// [`UploadProgress::file`] does.
        files: Vec<u32>,
    },
    /// A transfer was cancelled before dispatch, or the prompt's turn
    /// before it began.
    #[error("upload cancelled")]
    Cancelled,
    /// A named, measured limit, from the client or daemon.
    #[error("{name}: {}", unit.compare(*asked, *limit))]
    Limit {
        /// A known budget name.
        name: String,
        /// What the amounts count.
        unit: LimitUnit,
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
    /// The session opened with other trust in its project than this client's.
    #[error("{}", OTHER_TRUST)]
    OtherTrust,
    /// A refusal, without echoing arbitrary daemon text.
    #[error("Rho couldn't accept the files or message")]
    Refused,
    /// A send or receipt query had no conclusive reply. Never resend automatically.
    #[error("delivery uncertain; check the conversation before sending again")]
    Uncertain,
}

/// What a limit of a remote send counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitUnit {
    /// Files, or other whole things.
    Count,
    /// Bytes, worded in MiB.
    Bytes,
}

impl LimitUnit {
    fn compare(self, asked: u64, limit: u64) -> String {
        let mib = (crate::mebibytes(asked), crate::mebibytes(limit));
        match self {
            Self::Bytes if mib.0 != mib.1 => format!("asked {}, limit {}", mib.0, mib.1),
            // So close that only the bytes tell them apart.
            Self::Bytes => format!("asked {asked} bytes, limit {limit}"),
            Self::Count => format!("asked {asked}, limit {limit}"),
        }
    }
}

impl From<UploadLimit> for RemoteSendError {
    fn from(limit: UploadLimit) -> Self {
        match limit {
            UploadLimit::Exceeded { name, asked, limit } => Self::Limit {
                name: match name {
                    UploadBudget::Files => "files in one message".to_owned(),
                    UploadBudget::SessionBytes => "files kept for one session".to_owned(),
                    UploadBudget::StorageBytes => "room for files on that machine".to_owned(),
                    name => format!("{name:?}"),
                },
                unit: match name {
                    UploadBudget::ExtensionBytes
                    | UploadBudget::ChunkBytes
                    | UploadBudget::BodyBytes
                    | UploadBudget::StorageBytes
                    | UploadBudget::SessionBytes => LimitUnit::Bytes,
                    _ => LimitUnit::Count,
                },
                asked,
                limit,
            },
            UploadLimit::Invalid | UploadLimit::Overflow => Self::Refused,
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl From<UploadError> for RemoteSendError {
    fn from(error: UploadError) -> Self {
        match error {
            UploadError::Unsupported => Self::Unsupported,
            UploadError::Cancelled => Self::Cancelled,
            UploadError::Connection => Self::Interrupted,
            UploadError::Source { file } => Self::Source { files: vec![file] },
            UploadError::Limit(limit) => limit.into(),
            _ => Self::Refused,
        }
    }
}

/// The receipt for a prepared message.
#[derive(Debug)]
pub enum UploadReceipt {
    /// A prompt began this turn.
    Prompt(Prompted),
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
    Prompt(SessionPromptQuery),
    Steer(SessionSteerQuery),
}

impl PreparedUpload {
    /// What [`Daemon::prompt_known`] finds its message by. A steer that
    /// goes straight to its turn has none to find.
    pub fn key(&self) -> Option<PromptKey> {
        match &self.request {
            Request::Prompt(query) => query.params.idempotency_key.clone().map(PromptKey),
            Request::Steer(_) => None,
        }
    }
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
            || (matches!(action, UploadAction::Steer(_))
                && (original.about().is_some() || !self.info.steers_with_attachments()))
        {
            return Err(RemoteSendError::Unsupported);
        }
        let mut sources = Vec::new();
        for file in to_upload(original) {
            match file.upload() {
                Some(source) => sources.push(source),
                None => return Err(unreadable(original, None).await),
            }
        }
        if sources.is_empty() {
            return Err(RemoteSendError::Source { files: Vec::new() });
        }
        #[cfg(not(target_family = "wasm"))]
        let uploaded = self
            .client
            .upload_attachments(id.to_wire(), sources, cancel, |p| {
                progress(UploadProgress {
                    file: p.file,
                    acknowledged: p.acknowledged,
                });
            })
            .await
            .map_err(RemoteSendError::from);
        #[cfg(target_family = "wasm")]
        let uploaded =
            super::page_upload::upload(&self.client, id.to_wire(), &sources, cancel, &mut progress)
                .await;
        let mut files = match uploaded {
            Err(RemoteSendError::Source { files }) => {
                return Err(unreadable(original, files.first().copied()).await)
            }
            uploaded => uploaded?.into_iter(),
        };
        let (text, mut attachments) = original.clone().into_parts();
        for attachment in &mut attachments {
            if let Attachment::File(file) = attachment {
                if file.needs_upload() {
                    *file = AttachedFile::uploaded(files.next().ok_or(RemoteSendError::Refused)?);
                }
            }
        }
        let mut message = Prompt::new(text, attachments);
        message.about.clone_from(&original.about);
        let key = PromptKey::generate();
        let request = match action {
            UploadAction::Prompt(during) => Request::Prompt(
                self.prompt_query(id, &message, &key, during)
                    .ok_or(RemoteSendError::Unsupported)?,
            ),
            UploadAction::Steer(turn) => {
                let mut query = SessionSteerQuery::new(
                    SessionSteerParams {
                        session: id.to_wire(),
                        text: message.text().to_owned(),
                    },
                    message.attachments_to_wire(),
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
            Request::Prompt(query) => self
                .client
                .request::<methods::SessionPromptQueried>(query)
                .await
                .map(|answer| UploadReceipt::Prompt(Prompted::from_wire(&answer))),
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
    /// `Interrupted` means the connection closed: retain the key until
    /// reattachment, even if the event stream has not reported the close.
    pub async fn prompt_sent(
        &self,
        id: &SessionId,
        prepared: &PreparedUpload,
    ) -> Result<Option<Prompted>, RemoteSendError> {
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
            .params
            .idempotency_key
            .clone()
            .ok_or(RemoteSendError::Unsupported)?;
        (self.prompt_known(id, &PromptKey(key)).await).map_err(|error| match error {
            super::DaemonError::Closed | super::DaemonError::Stopping(_) => {
                RemoteSendError::Interrupted
            }
            _ => RemoteSendError::Uncertain,
        })
    }
}

/// The files of `original` that go to the other machine, in order.
fn to_upload(original: &Prompt) -> impl Iterator<Item = &AttachedFile> {
    (original.attachments().iter()).filter_map(|attachment| match attachment {
        Attachment::File(file) if file.needs_upload() => Some(file),
        _ => None,
    })
}

/// Every file of `original` that can't be uploaded. A batch stops at its
/// first, `stopped_at`, so the others are opened again to tell.
async fn unreadable(original: &Prompt, stopped_at: Option<u32>) -> RemoteSendError {
    let mut files = Vec::new();
    for (at, file) in (0..).zip(to_upload(original)) {
        let readable = match file.upload() {
            Some(source) => stopped_at != Some(at) && source.readable().await,
            None => false,
        };
        if !readable {
            files.push(at);
        }
    }
    RemoteSendError::Source { files }
}

fn dispatch_error(error: ClientError) -> RemoteSendError {
    if matches!(error.turn_ended(), Some(TurnOutcome::Cancelled)) {
        return RemoteSendError::Cancelled;
    }
    match error {
        ClientError::Frame(FrameError::LineTooLong { limit, observed }) => RemoteSendError::Limit {
            name: "message size".to_owned(),
            unit: LimitUnit::Bytes,
            asked: u64::try_from(observed).unwrap_or(u64::MAX),
            limit: u64::try_from(limit).unwrap_or(u64::MAX),
        },
        ClientError::Rpc { error, .. } => match error.error_code() {
            Some(ErrorCode::SessionBusy | ErrorCode::NotSteerable) => RemoteSendError::Busy,
            Some(ErrorCode::ProjectTrustMismatch) => RemoteSendError::OtherTrust,
            Some(ErrorCode::MethodNotFound) => RemoteSendError::Unsupported,
            Some(ErrorCode::DaemonStopping | ErrorCode::InternalError) | None => {
                RemoteSendError::Uncertain
            }
            _ => RemoteSendError::Refused,
        },
        _ => RemoteSendError::Uncertain,
    }
}
