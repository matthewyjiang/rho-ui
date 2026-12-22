//! Hold the daemon's first read until a test supplies a response. The server
//! still owns authorization, offsets, transfer handles and cancellation.

pub use rho_protocol::{
    ErrorCode, RpcError, SessionExportBeginParams, SessionWorkspaceDigest, TranscriptBytes,
    TranscriptFormat, TranscriptPart, TranscriptReceipt,
};
use sha2::{Digest as _, Sha256};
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

    /// Answers the export the page asked for with `bytes`, in two parts.
    ///
    /// # Panics
    ///
    /// If none was asked for, or it was called off.
    pub fn send_export(&self, bytes: &[u8]) {
        let (_, reply) = self.take_export().expect("an export asked for");
        let (first, rest) = bytes.split_at(bytes.len() / 2);
        let part = |bytes: &[u8]| {
            TranscriptPart::Data(TranscriptBytes::new(bytes.to_vec()).expect("a short part"))
        };
        let receipt = TranscriptReceipt {
            bytes: u64::try_from(bytes.len()).expect("fits"),
            sha256: Sha256::digest(bytes).into(),
        };
        for part in [part(first), part(rest), TranscriptPart::Complete(receipt)] {
            assert!(
                reply.try_send(Ok(part)).is_ok(),
                "the export was called off"
            );
        }
    }

    /// Hold the next delete between the client's detach and the daemon's check.
    pub fn hold_delete(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (arrived, wait) = oneshot::channel();
        let (release, resume) = oneshot::channel();
        self.service.lock().delete_gate = Some((arrived, resume));
        (wait, release)
    }
}
