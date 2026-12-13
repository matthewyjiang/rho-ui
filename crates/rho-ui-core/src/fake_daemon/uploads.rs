//! An opt-in upload peer. Acknowledges chunks without keeping file data.

use std::collections::HashMap;

use rho_protocol::{
    methods::{
        UploadAbortParams, UploadAbortResponse, UploadBeginParams, UploadBeginResponse,
        UploadFinishParams, UploadFinishResponse, UploadId, UploadWriteParams, UploadWriteResponse,
        UploadedAttachment,
    },
    Caller, ErrorCode, HostPath, RpcError, UploadService,
};

use super::{hold, service::Fake, Answers, FakeDaemon};

#[derive(Default, Debug)]
pub(super) struct Uploads {
    next: u64,
    pub(super) lose_prompt_reply: bool,
    pub(super) looked_up: bool,
    sessions: Vec<String>,
    active: HashMap<UploadId, Vec<UploadedAttachment>>,
}

impl FakeDaemon {
    /// The sessions the user started uploading to, in request order.
    pub fn upload_sessions(&self) -> Vec<String> {
        self.service
            .lock()
            .uploads
            .as_ref()
            .map_or_else(Vec::new, |uploads| uploads.sessions.clone())
    }

    /// Return an ambiguous error after accepting the next prompt.
    pub fn lose_prompt_reply(&self) {
        self.service
            .lock()
            .uploads
            .get_or_insert_default()
            .lose_prompt_reply = true;
    }

    /// Whether a client looked for a receipt after an ambiguous answer.
    pub fn checked_prompt(&self) -> bool {
        self.service
            .lock()
            .uploads
            .as_ref()
            .is_some_and(|uploads| uploads.looked_up)
    }

    /// Advertise session uploads to subsequent connections, returning
    /// generated Windows links, including to a Unix client.
    pub fn enable_uploads(&self) {
        self.service.lock().uploads = Some(Uploads::default());
    }
}

fn refused() -> RpcError {
    RpcError::new(ErrorCode::InvalidParams, "unknown batch")
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the in-memory peer needs no disk waits"
)]
impl UploadService for Fake {
    async fn begin(
        &self,
        _: Caller,
        params: UploadBeginParams,
    ) -> Result<UploadBeginResponse, RpcError> {
        let mut state = self.lock();
        let uploads = state.uploads.as_mut().ok_or_else(refused)?;
        uploads.next += 1;
        uploads.sessions.push(params.session.as_str().to_owned());
        let upload = UploadId::try_from(format!("00000000-0000-0000-0000-{:012x}", uploads.next))
            .map_err(|_| refused())?;
        let files = params
            .files
            .into_iter()
            .enumerate()
            .map(|(i, file)| {
                let suffix = file
                    .extension
                    .map_or_else(String::new, |ext| format!(".{ext}"));
                let path = format!(r"C:\Rho UI\{}\{i}{suffix}", uploads.next);
                UploadedAttachment::new(HostPath::new(path), file.bytes).map_err(|_| refused())
            })
            .collect::<Result<_, _>>()?;
        uploads.active.insert(upload.clone(), files);
        Ok(UploadBeginResponse {
            upload,
            max_chunk_bytes: 256 * 1024,
        })
    }

    async fn write(
        &self,
        _: Caller,
        params: UploadWriteParams,
    ) -> Result<UploadWriteResponse, RpcError> {
        let bytes = u64::try_from(params.data.as_bytes().len()).map_err(|_| refused())?;
        Ok(UploadWriteResponse {
            next_offset: params.offset + bytes,
        })
    }

    async fn finish(
        &self,
        _: Caller,
        params: UploadFinishParams,
    ) -> Result<UploadFinishResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::Uploads).arrive();
        hold::released(wait).await?;
        let files = self
            .lock()
            .uploads
            .as_mut()
            .and_then(|u| u.active.remove(&params.upload))
            .ok_or_else(refused)?;
        Ok(UploadFinishResponse { files })
    }

    fn abort(&self, _: Caller, params: UploadAbortParams) -> Result<UploadAbortResponse, RpcError> {
        if let Some(uploads) = &mut self.lock().uploads {
            uploads.active.remove(&params.upload);
        }
        Ok(UploadAbortResponse {})
    }
}
