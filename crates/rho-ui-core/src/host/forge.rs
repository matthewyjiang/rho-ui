//! A machine's source control forges, through its daemon (`rho/forge/*`):
//! which there are and whether each works, acting on a pull request
//! through the one that serves its host, reading what it changes and its
//! artifacts, and fetching a forge's pictures.

use std::path::Path;

use rho_protocol::{
    methods, ErrorCode, ForgeActParams, ForgeArtifactsParams, ForgeDiff, ForgeDiffParams,
    ForgeFetchParams, ForgeListParams, ForgeStatusParams, GhStatus, LeftOutFile, ListedForge,
    PullRequestArtifact, PullRequestId, FORGE_FETCH_MAX_BYTES,
};

use super::{host_path, Host, HostError, Pieces, ReadMode, Streamed};

/// What a pull request changes: each file it changes is in the patch, in
/// [`Self::left_out`], or only counted in [`Self::files`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullRequestChanges {
    /// The pull request's head commit it was read at.
    pub head_oid: String,
    /// How many files the pull request changes. One that turns into a link,
    /// or back, is one file, though git writes it as two patches.
    pub files: u64,
    /// The files that aren't in the patch, in the forge's order.
    pub left_out: Vec<LeftOutFile>,
    /// The patch, in git's format, of whole files.
    pub patch: Vec<u8>,
    /// Whether the patch stopped at the limit asked for, which left files
    /// out.
    pub truncated: bool,
}

/// What a pull request changes, its patch yet to be read. Dropping it closes
/// the patch's stream, which stops the work that feeds it on the machine.
pub struct OpenedChanges {
    /// All but the patch.
    changes: PullRequestChanges,
    patch: Pieces,
}

impl std::fmt::Debug for OpenedChanges {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenedChanges")
            .field("head_oid", &self.changes.head_oid)
            .field("files", &self.changes.files)
            .finish_non_exhaustive()
    }
}

impl OpenedChanges {
    /// Reads the patch.
    ///
    /// # Errors
    ///
    /// Fails with the daemon's words if reading it failed partway, and if
    /// the connection is gone.
    pub async fn read(self) -> Result<PullRequestChanges, HostError> {
        let Streamed { bytes, truncated } = self.patch.collect(ReadMode::KeepPrefix).await?;
        Ok(PullRequestChanges {
            patch: bytes,
            truncated,
            ..self.changes
        })
    }
}

/// Why [`Host::fetch`] got no picture.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ForgeFetchError {
    /// Asking again won't work: a host not allowed, too many redirects,
    /// or a picture over the limit. In the daemon's words, or rho-ui's
    /// for the limit.
    #[error("{0}")]
    Refused(String),
    /// It failed this time, as on a network error.
    #[error(transparent)]
    Failed(#[from] HostError),
}

impl Host {
    /// The machine's forges, github.com's first, each with whether it
    /// works. Takes up to a minute while one hangs. Only a daemon that
    /// chooses forges ([`crate::DaemonInfo::chooses_forges`]) serves it.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the call or the connection is gone.
    pub async fn forges(&self) -> Result<Vec<ListedForge>, HostError> {
        let params = ForgeListParams::default();
        let listed = self.client.request::<methods::ForgeList>(&params).await?;
        Ok(listed.forges)
    }

    /// Finds `gh`: the program `gh` names (a path, `~/…`, or a name on the
    /// `PATH`), or else one the machine has, and says whether it runs and
    /// which accounts it is signed in to. For a daemon that serves no
    /// [`Self::forges`].
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the call or the connection is gone.
    pub async fn gh_status(&self, gh: Option<String>) -> Result<GhStatus, HostError> {
        let params = ForgeStatusParams::new(gh);
        Ok(self.client.request::<methods::ForgeStatus>(&params).await?)
    }

    /// Does `act` to its pull request through the forge that serves its
    /// host. Only a daemon that chooses forges
    /// ([`crate::DaemonInfo::chooses_forges`]) serves it. A merge or a pinned
    /// custom action carries what the person saw: the head commit, and the
    /// summary's `seen` ([`ForgeActParams::seen`]). It is refused once either
    /// moved.
    ///
    /// # Errors
    ///
    /// Fails in the forge's own words if it fails, if no forge serves the
    /// host, and if the connection is gone.
    pub async fn act_on_pull_request(&self, act: &ForgeActParams) -> Result<(), HostError> {
        self.client.request::<methods::ForgeAct>(act).await?;
        Ok(())
    }

    /// Opens what pull request `id` changes, up to `limit` bytes of patch;
    /// `None` if the adapter of its forge can't read that. Only a daemon
    /// that reads changes ([`crate::DaemonInfo::reads_changes`]) serves it.
    /// The forge's program runs to its end even if the caller stops waiting.
    ///
    /// # Errors
    ///
    /// Fails in the forge's own words if it fails, if no forge serves the
    /// host, and if the connection is gone.
    pub async fn pull_request_changes(
        &self,
        id: PullRequestId,
        limit: u64,
    ) -> Result<Option<OpenedChanges>, HostError> {
        let diffed = self
            .opening::<methods::ForgeDiffMethod>(ForgeDiffParams::new(id, limit), |diffed| {
                match diffed {
                    ForgeDiff::Patch { stream, .. } => Some(stream.clone()),
                    _ => None,
                }
            })
            .await?;
        match diffed {
            ForgeDiff::Unsupported => Ok(None),
            ForgeDiff::Patch {
                head_oid,
                files,
                left_out,
                stream,
                ..
            } => Ok(Some(OpenedChanges {
                changes: PullRequestChanges {
                    head_oid,
                    files,
                    left_out,
                    ..PullRequestChanges::default()
                },
                patch: self.pieces(stream),
            })),
            _ => Err(HostError::Unknown),
        }
    }

    /// The artifacts of pull request `id`, in the forge's order; none from a
    /// forge that has none.
    ///
    /// # Errors
    ///
    /// Fails in the forge's own words if it fails, as on a host without
    /// them, if the daemon is from before it read them, and if the
    /// connection is gone.
    pub async fn pull_request_artifacts(
        &self,
        id: PullRequestId,
    ) -> Result<Vec<PullRequestArtifact>, HostError> {
        let params = ForgeArtifactsParams::new(id);
        let answer = self
            .client
            .request::<methods::ForgeArtifacts>(&params)
            .await?;
        Ok(answer.artifacts)
    }

    /// Fetches the picture at `url` for the forge on `host`, up to
    /// [`FORGE_FETCH_MAX_BYTES`], signed with the token of `gh`, as [`Self::forges`]
    /// or [`Self::gh_status`] found it, when `url` is on `host` itself.
    ///
    /// # Errors
    ///
    /// [`ForgeFetchError::Refused`] for a fetch that won't work on asking again,
    /// a picture over the limit included; [`ForgeFetchError::Failed`] for one
    /// that failed this time.
    pub async fn fetch(
        &self,
        url: &str,
        host: &str,
        gh: Option<&Path>,
    ) -> Result<Vec<u8>, ForgeFetchError> {
        let gh = gh.map(host_path).transpose()?;
        let params = ForgeFetchParams::new(url, host, gh, FORGE_FETCH_MAX_BYTES);
        let fetched = match self
            .opening::<methods::ForgeFetch>(params, |fetched| Some(fetched.stream.clone()))
            .await
        {
            Ok(fetched) => fetched,
            Err(error) if error.error_code() == Some(ErrorCode::ForgeFetchRefused) => {
                return Err(ForgeFetchError::Refused(HostError::from(error).to_string()));
            }
            Err(error) => return Err(HostError::from(error).into()),
        };
        let Streamed { bytes, truncated } = self.read_stream(fetched.stream).await?;
        if truncated {
            return Err(ForgeFetchError::Refused(format!(
                "The picture is over {} MiB.",
                FORGE_FETCH_MAX_BYTES >> 20
            )));
        }
        Ok(bytes)
    }
}
