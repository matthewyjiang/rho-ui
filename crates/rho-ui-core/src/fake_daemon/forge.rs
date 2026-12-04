//! The fake daemon's forge calls (`rho/forge/*`), scripted rather than run:
//! a test says what each `gh` program is ([`super::FakeDaemon::set_gh`]),
//! and reads back how often one was checked and what was done to which
//! pull request. A fetch reads a picture over plain HTTP from the tests'
//! own server on this machine ([`TEST_SERVER`]), and refuses any other
//! address, as rho refuses a host it doesn't fetch from. It follows no
//! redirect and signs nothing; rho's own tests cover those.

use rho_protocol::{
    Caller, ErrorCode, ForgeFetchParams, ForgeFetchResponse, ForgePullRequestActParams,
    ForgePullRequestActResponse, ForgePullRequestAction, ForgeService, ForgeStatusParams, GhStatus,
    HostStreamWriter, PullRequestId, RpcError,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::{
    host::{failed, stream_out},
    service::Fake,
};

/// What the fake daemon's forge is, and what was done with it.
#[derive(Debug, Default)]
pub(super) struct FakeForge {
    /// Each program a test named, with what checking it finds. Any other
    /// is missing.
    pub(super) gh: Vec<(String, GhStatus)>,
    /// How many times `gh` was checked.
    pub(super) checks: usize,
    /// What was done to which pull request, with which program, oldest
    /// first.
    pub(super) acted: Vec<Acted>,
}

/// One action on a pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Acted {
    /// The `gh` it was done with.
    pub gh: String,
    /// The pull request it was done to.
    pub pull_request: PullRequestId,
    /// What was done.
    pub action: ForgePullRequestAction,
}

/// Where the tests serve their pictures: the one place the fake fetches
/// from.
const TEST_SERVER: &str = "http://127.0.0.1:";

/// GETs `url`, an `http://host:port/path` address: the body of a 200.
async fn get(url: &str) -> Result<Vec<u8>, String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("the fake daemon fetches http alone, not {url}"))?;
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let path = if path.is_empty() { "/" } else { path };
    let mut stream = tokio::net::TcpStream::connect(authority)
        .await
        .map_err(|error| error.to_string())?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .map_err(|error| error.to_string())?;
    let end = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or("the server's answer has no end to its headers")?;
    let head = String::from_utf8_lossy(&response[..end]);
    match head.lines().next().and_then(|line| line.split(' ').nth(1)) {
        Some("200") => Ok(response[end + 4..].to_vec()),
        status => Err(format!("the server answered {}", status.unwrap_or("?"))),
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the trait's methods return futures; a scripted answer has nothing to await"
)]
impl ForgeService for Fake {
    async fn status(&self, _: Caller, params: ForgeStatusParams) -> Result<GhStatus, RpcError> {
        let mut state = self.lock();
        let forge = &mut state.host.forge;
        forge.checks += 1;
        let program = params.gh.unwrap_or_default();
        Ok(forge
            .gh
            .iter()
            .find(|(known, _)| *known == program)
            .map_or(GhStatus::Missing, |(_, status)| status.clone()))
    }

    async fn act(
        &self,
        _: Caller,
        params: ForgePullRequestActParams,
    ) -> Result<ForgePullRequestActResponse, RpcError> {
        let ForgePullRequestActParams {
            gh,
            pull_request,
            action,
            ..
        } = params;
        // As rho does, merge only a whole head commit.
        if let ForgePullRequestAction::Merge { head_oid, .. } = &action {
            let hex = head_oid.bytes().all(|byte| byte.is_ascii_hexdigit());
            if !hex || !matches!(head_oid.len(), 40 | 64) {
                return Err(RpcError::new(
                    ErrorCode::InvalidParams,
                    format!("{head_oid} isn't a whole commit"),
                ));
            }
        }
        self.lock().host.forge.acted.push(Acted {
            gh: gh.as_str().to_owned(),
            pull_request,
            action,
        });
        Ok(ForgePullRequestActResponse::default())
    }

    async fn fetch(
        &self,
        caller: Caller,
        params: ForgeFetchParams,
    ) -> Result<ForgeFetchResponse, RpcError> {
        let limit = usize::try_from(params.byte_limit()).unwrap_or(usize::MAX);
        let url = params.url;
        if !url.starts_with(TEST_SERVER) {
            return Err(RpcError::new(
                ErrorCode::ForgeFetchRefused,
                format!("the fake daemon fetches from the tests' server alone, not {url}"),
            ));
        }
        let mut bytes = get(&url).await.map_err(failed)?;
        let truncated = bytes.len() > limit;
        bytes.truncate(limit);
        let writer = caller.open_stream()?;
        let stream = writer.id().clone();
        let end = if truncated {
            HostStreamWriter::truncate
        } else {
            HostStreamWriter::finish
        };
        stream_out(writer, bytes, end);
        Ok(ForgeFetchResponse::new(stream))
    }
}
