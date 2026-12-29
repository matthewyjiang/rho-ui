//! Uploads from a page. rho-protocol builds its upload client
//! (`Client::upload_attachments`) for the desktop only, so this speaks the
//! same requests with the client it does build for a browser. Delete it
//! once rho-protocol's builds there.

use std::{
    collections::HashSet,
    future::Future,
    io,
    sync::{Arc, Weak},
};

use futures::{
    channel::oneshot,
    future::{select, Either},
};
use rho_protocol::{
    methods::{
        DaemonFeature, NamedUploadBegin, NamedUploadBeginParams, NamedUploadFile, UploadAbort,
        UploadAbortParams, UploadChunk, UploadDigest, UploadFile, UploadFinish, UploadFinishParams,
        UploadId, UploadLimit, UploadWrite, UploadWriteParams, UploadedAttachment,
        UPLOAD_CHUNK_MAX_BYTES,
    },
    Client, ClientError, ErrorCode, SessionId,
};
use sha2::{Digest as _, Sha256};

use super::uploads::{RemoteSendError, UploadProgress};
use crate::exec::spawn_io;

/// A file read a part at a time, so no more than one part is in memory.
pub(crate) trait Slices: Sync {
    fn descriptor(&self) -> UploadFile;
    fn name(&self) -> &str;

    /// The `len` bytes from `offset`, or an error when the file has
    /// changed or can't be read.
    fn slice(&self, offset: u64, len: u32) -> impl Future<Output = io::Result<Vec<u8>>> + Send;
}

/// The daemon's side of an upload, which it gives up once this drops
/// unfinished.
struct Batch {
    client: Weak<Client>,
    upload: Option<UploadId>,
}

impl Drop for Batch {
    fn drop(&mut self) {
        let (Some(upload), Some(client)) = (self.upload.take(), self.client.upgrade()) else {
            return;
        };
        spawn_io(async move {
            // The daemon also gives it up when the connection closes.
            let _ = client
                .request::<UploadAbort>(&UploadAbortParams { upload })
                .await;
        });
    }
}

/// Uploads `sources` to `session` as one batch, in order, without sending a
/// message. Resolving `cancel` or dropping this has the daemon give up what
/// it isn't done with.
///
/// # Errors
///
/// As [`super::Daemon::prepare_remote`]; [`RemoteSendError::Source`] names
/// the file that stopped it.
pub(super) async fn upload(
    client: &Arc<Client>,
    session: SessionId,
    sources: &[impl Slices],
    cancel: impl Future<Output = ()>,
    progress: &mut impl FnMut(UploadProgress),
) -> Result<Vec<UploadedAttachment>, RemoteSendError> {
    let sending = std::pin::pin!(send(client, session, sources, progress));
    // Polls `cancel` first.
    match select(std::pin::pin!(cancel), sending).await {
        Either::Left(((), _)) => Err(RemoteSendError::Cancelled),
        Either::Right((sent, _)) => sent,
    }
}

async fn send(
    client: &Arc<Client>,
    session: SessionId,
    sources: &[impl Slices],
    progress: &mut impl FnMut(UploadProgress),
) -> Result<Vec<UploadedAttachment>, RemoteSendError> {
    let names = client
        .daemon_features()
        .contains(&DaemonFeature::UploadNames);
    let files: Vec<_> = sources
        .iter()
        .map(|source| {
            let UploadFile { bytes, extension } = source.descriptor();
            let mut file = NamedUploadFile::new(bytes);
            file.extension = extension;
            if names {
                file.name = super::uploads::upload_name(source.name()).map(str::to_owned);
            }
            file
        })
        .collect();
    let manifest = NamedUploadBeginParams::new(session, files.clone());
    manifest.total_bytes()?;
    let (mut batch, upload, chunk) = begin(client, manifest).await?;
    let mut sha256 = Vec::with_capacity(files.len());
    for ((file, source), NamedUploadFile { bytes, .. }) in (0..).zip(sources).zip(&files) {
        let mut hash = Sha256::new();
        let mut offset = 0;
        progress(UploadProgress {
            file,
            acknowledged: offset,
        });
        while offset < *bytes {
            let len = u32::try_from(*bytes - offset).map_or(chunk, |left| left.min(chunk));
            let data = source
                .slice(offset, len)
                .await
                .map_err(|_| RemoteSendError::Source { files: vec![file] })?;
            hash.update(&data);
            let write = UploadWriteParams {
                upload: upload.clone(),
                file,
                offset,
                data: UploadChunk::new(data)?,
            };
            offset += u64::from(len);
            let reply = client
                .request::<UploadWrite>(&write)
                .await
                .map_err(upload_error)?;
            if reply.next_offset != offset {
                return Err(RemoteSendError::Refused);
            }
            progress(UploadProgress {
                file,
                acknowledged: offset,
            });
        }
        sha256.push(UploadDigest::from(<[u8; 32]>::from(hash.finalize())));
    }
    let finish = UploadFinishParams { upload, sha256 };
    let answer = client
        .request::<UploadFinish>(&finish)
        .await
        .map_err(upload_error)?;
    answer.check_size()?;
    let mut uris = HashSet::new();
    let answers_each = answer.files.len() == files.len()
        && answer.files.iter().zip(&files).all(|(sent, file)| {
            sent.bytes == file.bytes && links_its_path(sent) && uris.insert(sent.uri.as_str())
        });
    if !answers_each {
        return Err(RemoteSendError::Refused);
    }
    batch.upload = None;
    Ok(answer.files)
}

/// Opens the batch `manifest` lists: what gives it up, its ID, and the most
/// bytes one write takes. The daemon may answer after the person cancelled,
/// so a task of its own waits for that, and the batch it then drops ends.
async fn begin(
    client: &Arc<Client>,
    manifest: NamedUploadBeginParams,
) -> Result<(Batch, UploadId, u32), RemoteSendError> {
    let (answer, answered) = oneshot::channel();
    let client = Arc::clone(client);
    spawn_io(async move {
        let begun = client.request::<NamedUploadBegin>(&manifest).await;
        let _ = answer.send(begun.map(|begun| {
            let batch = Batch {
                client: Arc::downgrade(&client),
                upload: Some(begun.upload.clone()),
            };
            (batch, begun.upload, begun.max_chunk_bytes)
        }));
    });
    let begun = answered
        .await
        .map_err(|_| RemoteSendError::Interrupted)?
        .map_err(upload_error)?;
    if !(1..=UPLOAD_CHUNK_MAX_BYTES).contains(&begun.2) {
        return Err(RemoteSendError::Refused);
    }
    Ok(begun)
}

/// Whether the daemon's URI for `sent` is that of the path it gives.
fn links_its_path(sent: &UploadedAttachment) -> bool {
    UploadedAttachment::new(sent.path.clone(), sent.bytes)
        .is_ok_and(|canonical| canonical.uri == sent.uri)
}

/// Why a request of an upload failed. None of them sends the message, so
/// unlike [`super::uploads`]'s `dispatch_error`, a lost connection is no doubt.
fn upload_error(error: ClientError) -> RemoteSendError {
    match error {
        ClientError::Rpc { error, .. } => {
            match error.error_code() {
                Some(ErrorCode::MethodNotFound) => return RemoteSendError::Unsupported,
                Some(ErrorCode::DaemonStopping) => return RemoteSendError::Interrupted,
                _ => {}
            }
            let limit = error
                .data
                .and_then(|data| serde_json::from_value::<UploadLimit>(data).ok());
            limit.map_or(RemoteSendError::Refused, RemoteSendError::from)
        }
        ClientError::DecodeResult { .. } => RemoteSendError::Refused,
        _ => RemoteSendError::Interrupted,
    }
}

#[cfg(all(test, local))]
#[path = "page_upload_tests.rs"]
mod tests;
