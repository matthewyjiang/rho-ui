//! Hold the daemon's first read until a test supplies a response. The server
//! still owns authorization, offsets, transfer handles and cancellation.

pub use rho_protocol::{
    ErrorCode, RpcError, SessionExportBeginParams, SessionWorkspaceDigest, TranscriptBytes,
    TranscriptFailure, TranscriptFormat, TranscriptPart, TranscriptReceipt,
};
use tokio::sync::{mpsc, oneshot};

use super::FakeDaemon;

/// Whether this daemon offers export.
#[derive(Clone, Copy, Debug, Default)]
pub enum Exports {
    /// A daemon from before Rho 3.25.
    #[default]
    Absent,
    /// A download controlled by the test.
    Held,
}

/// Producer side of the daemon's stream.
pub type Reply = mpsc::Sender<Result<TranscriptPart, RpcError>>;

impl FakeDaemon {
    /// Whether a read awaits a response.
    pub fn export_requested(&self) -> bool {
        self.service.lock().pending_export.is_some()
    }

    /// Take the last request that reached the renderer.
    pub fn take_export(&self) -> Option<(SessionExportBeginParams, Reply)> {
        self.service.lock().pending_export.take()
    }

    /// Hold the next delete between the client's detach and the daemon's check.
    pub fn hold_delete(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (arrived, wait) = oneshot::channel();
        let (release, resume) = oneshot::channel();
        self.service.lock().delete_gate = Some((arrived, resume));
        (wait, release)
    }
}
