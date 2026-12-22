//! A reservation belongs to the socket that issued it, including on cancellation.

use std::{sync::Arc, time::Duration};

use futures::channel::oneshot;
use rho_protocol::{
    methods::{SessionExportBegin, SessionExportClose, SessionExportRead},
    Client, ClientError, DaemonFeature, ErrorCode, SessionExportBeginParams,
    SessionExportCloseParams, SessionExportId, SessionExportReadParams, SessionWorkspaceDigest,
    TranscriptBudget, TranscriptFailure, TranscriptFormat,
};
use sha2::{Digest as _, Sha256};

use super::{exec, Daemon, SessionId};
use crate::transcript_file::{Download, Format, Output, SaveError, Verified};

// Match the daemon's idle reservation and bridge silence deadlines. This is
// per reply, not a limit on how long a file can take to download.
const IDLE: Duration = Duration::from_secs(300);

/// Optional parts of a saved conversation. Diffs belong to their tool calls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Includes {
    /// Inline images in the saved messages.
    pub images: bool,
    /// Tool calls, diffs and results.
    pub tools_and_diffs: bool,
    /// Message timestamps.
    pub timestamps: bool,
}

impl Daemon {
    /// Whether this frontend connection advertises conversation downloads.
    pub fn supports_export(&self) -> bool {
        self.info.features.contains(&DaemonFeature::SessionExport)
    }

    /// Download the saved branch for this exact attachment. Run it off the UI
    /// thread where `file` blocks, as a local one does: this writes to it
    /// between requests. Drop to cancel.
    ///
    /// # Errors
    /// Refuses unsupported, interrupted, corrupt or unsavable downloads. No
    /// destination is published; check the attachment again before publishing.
    pub async fn export_session<O: Output>(
        &self,
        id: &SessionId,
        workspace: &str,
        include: Includes,
        mut file: Download<O>,
    ) -> Result<Verified<O>, SaveError> {
        if !self.supports_export() {
            return Err(SaveError::Unsupported);
        }
        let params = SessionExportBeginParams {
            session: id.to_wire(),
            workspace_sha256: workspace_digest(workspace),
            format: match file.format {
                Format::Html => TranscriptFormat::Html,
                Format::Json => TranscriptFormat::Json,
                Format::Markdown => TranscriptFormat::Markdown,
            },
            include_images: include.images,
            include_tools: include.tools_and_diffs,
            include_timestamps: include.timestamps,
        };
        let mut reservation = Reservation::begin(Arc::clone(&self.client), params).await?;
        loop {
            let params = SessionExportReadParams {
                transfer: reservation.id,
                offset: file.written,
            };
            let client = Arc::clone(&self.client);
            let part = exec::on_io(async move {
                exec::within(IDLE, client.request::<SessionExportRead>(&params)).await
            })
            .await
            .map_err(|_| SaveError::Interrupted)?
            .map_err(|_| SaveError::Interrupted)?
            .map_err(failure)?;
            // TranscriptBytes enforces TRANSCRIPT_CHUNK_BYTES during decoding.
            let data = part.data.as_bytes();
            if part.offset != file.written
                || part.transfer != reservation.id
                || (data.is_empty() && part.complete.is_none())
            {
                return Err(SaveError::Incomplete);
            }
            file = file.append(data)?;
            if let Some(receipt) = part.complete {
                let verified = file.verify(receipt.bytes, receipt.sha256)?;
                reservation.complete = true;
                return Ok(verified);
            }
        }
    }
}

/// As [`SessionWorkspaceDigest`]'s own `of`, which rho-protocol doesn't
/// build for the browser.
fn workspace_digest(workspace: &str) -> SessionWorkspaceDigest {
    SessionWorkspaceDigest(Sha256::digest(workspace.as_bytes()).into())
}

struct Reservation {
    client: Arc<Client>,
    id: SessionExportId,
    complete: bool,
}

impl Reservation {
    async fn begin(
        client: Arc<Client>,
        params: SessionExportBeginParams,
    ) -> Result<Self, SaveError> {
        // Cancellation must not lose the handle in a late begin reply. Sending
        // to a dropped receiver drops the reservation here and closes it.
        let (send, receive) = oneshot::channel();
        exec::spawn_io(async move {
            let result = exec::within(IDLE, client.request::<SessionExportBegin>(&params))
                .await
                .map_err(|_| SaveError::Interrupted)
                .and_then(|reply| reply.map_err(failure))
                .map(|reply| Self {
                    client,
                    id: reply.transfer,
                    complete: false,
                });
            let _ = send.send(result);
        });
        receive.await.unwrap_or(Err(SaveError::Interrupted))
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if !self.complete {
            let client = Arc::clone(&self.client);
            let params = SessionExportCloseParams { transfer: self.id };
            exec::spawn_io(async move {
                let _ = exec::within(IDLE, client.request::<SessionExportClose>(&params)).await;
            });
        }
    }
}

fn failure(error: ClientError) -> SaveError {
    let ClientError::Rpc { error, .. } = error else {
        return SaveError::Interrupted;
    };
    match error.error_code() {
        Some(ErrorCode::InvalidParams) => SaveError::InvalidRequest,
        Some(ErrorCode::MethodNotFound) => SaveError::Unsupported,
        Some(ErrorCode::CapabilityRequired | ErrorCode::NotForLinkedMachines) => SaveError::Denied,
        Some(ErrorCode::SessionNotFound) => SaveError::Missing,
        Some(ErrorCode::SessionBusy | ErrorCode::DaemonStopping) => SaveError::Unavailable,
        Some(ErrorCode::SessionExportFailed) => match error
            .data
            .and_then(|data| serde_json::from_value(data).ok())
        {
            Some(TranscriptFailure::Limit {
                budget,
                asked,
                limit,
            }) => SaveError::Limit {
                budget: match budget {
                    TranscriptBudget::ChunkBytes => "Chunk bytes",
                    TranscriptBudget::OutputBytes => "Export bytes",
                    TranscriptBudget::SourceBytes => "Saved conversation bytes",
                    TranscriptBudget::Entries => "Entries",
                    TranscriptBudget::ConcurrentExports => "Simultaneous exports",
                    _ => "Export size",
                },
                asked,
                limit,
            },
            Some(TranscriptFailure::Unavailable) => SaveError::Unavailable,
            Some(TranscriptFailure::Interrupted) => SaveError::Interrupted,
            Some(TranscriptFailure::InvalidOffset) => SaveError::Incomplete,
            Some(TranscriptFailure::Render) => SaveError::Render,
            _ => SaveError::Failed,
        },
        _ => SaveError::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rho_protocol::RpcError;

    /// The daemon refuses an export whose digest isn't rho-protocol's.
    #[test]
    fn a_workspace_has_the_protocols_digest() {
        for workspace in ["/home/me/tally", "C:\\日本 語", ""] {
            assert_eq!(
                workspace_digest(workspace),
                SessionWorkspaceDigest::of(workspace)
            );
        }
    }

    /// Only a rendering failure should suggest another format. Never relay
    /// the daemon's raw diagnostic, even when its structured data is absent.
    #[test]
    fn recovery_depends_on_the_refusal() {
        let rpc = |code| RpcError::new(code, "private diagnostic");
        for (error, expected) in [
            (rpc(ErrorCode::InvalidParams), SaveError::InvalidRequest),
            (rpc(ErrorCode::MethodNotFound), SaveError::Unsupported),
            (rpc(ErrorCode::CapabilityRequired), SaveError::Denied),
            (rpc(ErrorCode::SessionExportFailed), SaveError::Failed),
            (TranscriptFailure::Unknown.into(), SaveError::Failed),
            (TranscriptFailure::Render.into(), SaveError::Render),
            (
                TranscriptFailure::Interrupted.into(),
                SaveError::Interrupted,
            ),
            (
                TranscriptFailure::Limit {
                    budget: TranscriptBudget::Entries,
                    asked: 4,
                    limit: 3,
                }
                .into(),
                SaveError::Limit {
                    budget: "Entries",
                    asked: 4,
                    limit: 3,
                },
            ),
        ] {
            let failed = failure(ClientError::Rpc {
                method: rho_protocol::SESSION_EXPORT_READ,
                error,
            });
            assert_eq!(failed, expected);
        }
    }
}
