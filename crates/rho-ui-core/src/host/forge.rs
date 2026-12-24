//! A machine's source control forges, through its daemon (`rho/forge/*`):
//! which there are and whether each works, acting on a pull request
//! through the one that serves its host, and fetching a forge's pictures.

use std::path::Path;

use rho_protocol::{
    methods, ErrorCode, ForgeActParams, ForgeFetchParams, ForgeListParams, ForgeStatusParams,
    GhStatus, ListedForge, FORGE_FETCH_MAX_BYTES,
};

use super::{host_path, Host, HostError, Streamed};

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
