//! An opt-in upload peer. Checks chunks' order and digests without keeping
//! file data.

use std::collections::HashMap;

use rho_protocol::{
    methods::{
        NamedUploadBeginParams, UploadAbortParams, UploadAbortResponse, UploadBeginResponse,
        UploadBudget, UploadDigest, UploadFinishParams, UploadFinishResponse, UploadId,
        UploadLimit, UploadWriteParams, UploadWriteResponse, UploadedAttachment,
    },
    Caller, ErrorCode, HostPath, RpcError, UploadService,
};

use sha2::{Digest as _, Sha256};

use super::{hold, service::Fake, Answers, FakeDaemon};

#[derive(Default, Debug)]
pub(super) struct Uploads {
    next: u64,
    pub(super) names: bool,
    pub(super) lose_prompt_reply: bool,
    pub(super) looked_up: bool,
    sessions: Vec<String>,
    session_bytes: Option<u64>,
    active: HashMap<UploadId, Vec<Receiving>>,
    finished: Vec<UploadDigest>,
}

#[derive(Debug)]
struct Receiving {
    file: UploadedAttachment,
    received: u64,
    hash: Sha256,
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

    /// The SHA-256 of what arrived of each file whose upload finished.
    pub fn uploaded(&self) -> Vec<UploadDigest> {
        self.service
            .lock()
            .uploads
            .as_ref()
            .map_or_else(Vec::new, |uploads| uploads.finished.clone())
    }

    /// How many uploads are neither finished nor given up.
    pub fn open_uploads(&self) -> usize {
        self.service
            .lock()
            .uploads
            .as_ref()
            .map_or(0, |uploads| uploads.active.len())
    }

    /// Refuse a batch of more than `bytes`, as a session's budget does.
    pub fn limit_uploads(&self, bytes: u64) {
        self.service
            .lock()
            .uploads
            .get_or_insert_default()
            .session_bytes = Some(bytes);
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

    /// Accept synthetic basenames in separate virtual folders per file.
    pub fn enable_named_uploads(&self) {
        self.service.lock().uploads = Some(Uploads {
            names: true,
            ..Uploads::default()
        });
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
    async fn begin_named(
        &self,
        _: Caller,
        params: NamedUploadBeginParams,
    ) -> Result<UploadBeginResponse, RpcError> {
        let mut state = self.lock();
        let uploads = state.uploads.as_mut().ok_or_else(refused)?;
        let asked = params.files.iter().map(|file| file.bytes).sum();
        if let Some(limit) = uploads.session_bytes.filter(|limit| asked > *limit) {
            let name = UploadBudget::SessionBytes;
            let limit = UploadLimit::Exceeded { name, asked, limit };
            return Err(refused().with_data(serde_json::json!(limit)));
        }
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
                let path = match file.name {
                    Some(name) if uploads.names => {
                        format!(r"C:\Rho UI\{}\{i}\{name}", uploads.next)
                    }
                    Some(_) => return Err(refused()),
                    None => format!(r"C:\Rho UI\{}\{i}{suffix}", uploads.next),
                };
                let file = UploadedAttachment::new(HostPath::new(path), file.bytes);
                file.map_err(|_| refused()).map(|file| Receiving {
                    file,
                    received: 0,
                    hash: Sha256::new(),
                })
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
        let data = params.data.as_bytes();
        let bytes = u64::try_from(data.len()).map_err(|_| refused())?;
        let mut state = self.lock();
        let file = (state.uploads.as_mut())
            .and_then(|uploads| uploads.active.get_mut(&params.upload))
            .and_then(|files| files.get_mut(usize::try_from(params.file).ok()?))
            .filter(|file| file.received == params.offset)
            .ok_or_else(refused)?;
        file.received += bytes;
        file.hash.update(data);
        Ok(UploadWriteResponse {
            next_offset: file.received,
        })
    }

    async fn finish(
        &self,
        _: Caller,
        params: UploadFinishParams,
    ) -> Result<UploadFinishResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::Uploads).arrive();
        hold::released(wait).await?;
        let mut state = self.lock();
        let uploads = state.uploads.as_mut().ok_or_else(refused)?;
        let files = uploads.active.remove(&params.upload).ok_or_else(refused)?;
        let sent =
            |file: &Receiving| UploadDigest::from(<[u8; 32]>::from(file.hash.clone().finalize()));
        let arrived: Vec<UploadDigest> = files.iter().map(sent).collect();
        if arrived != params.sha256 {
            return Err(refused());
        }
        uploads.finished.extend(arrived);
        let files = files.into_iter().map(|receiving| receiving.file).collect();
        Ok(UploadFinishResponse { files })
    }

    fn abort(&self, _: Caller, params: UploadAbortParams) -> Result<UploadAbortResponse, RpcError> {
        if let Some(uploads) = &mut self.lock().uploads {
            uploads.active.remove(&params.upload);
        }
        Ok(UploadAbortResponse {})
    }
}
