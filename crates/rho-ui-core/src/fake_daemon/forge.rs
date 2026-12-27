//! The fake daemon's forge calls (`rho/forge/*`), scripted rather than run:
//! a test says which forges it has ([`super::FakeDaemon::set_forges`]),
//! to which it adds those of the `forges` table, which Settings writes,
//! and reads back how often they were listed and what was done to which
//! pull request. What a pull request changes is scripted too
//! ([`super::FakeDaemon::set_changes`]), read at the head its detail has,
//! and so are its artifacts ([`super::FakeDaemon::set_artifacts`]). An
//! action on a host with no forge fails, as rho's does.
//! Apart from scripted Discord avatars, a fetch reads a picture over plain HTTP from the tests'
//! own server on this machine ([`TEST_SERVER`]), and refuses any other
//! address, as rho refuses a host it doesn't fetch from. It follows no
//! redirect and signs nothing; rho's own tests cover those.

use std::collections::HashMap;

use rho_protocol::{
    Caller, ConfigTable, ErrorCode, ForgeActParams, ForgeActResponse, ForgeArtifactsParams,
    ForgeArtifactsResponse, ForgeDiff, ForgeDiffParams, ForgeFetchParams, ForgeFetchResponse,
    ForgeKind, ForgeListParams, ForgeListResponse, ForgePullRequestAction, ForgeService,
    ForgeShowParams, ForgeSource, ForgeState, ForgeStatusParams, GhFoundBy, GhState, GhStatus,
    HostPath, HostStreamWriter, LeftOutFile, LeftOutWhy, ListedForge, PullRequestArtifact,
    PullRequestDetail, PullRequestId, RpcError,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::{
    config_files::forge_program,
    git::cut,
    hold::released,
    host::{failed, stream_out},
    service::Fake,
    Answers, FakeDaemon, State,
};

/// What the fake daemon's forges are, and what was done through them.
#[derive(Debug)]
pub(super) struct FakeForge {
    /// As `rho/forge/list` answers them.
    pub(super) forges: Vec<ListedForge>,
    /// How many times they were listed.
    pub(super) lists: usize,
    /// What was done to which pull request, oldest first.
    pub(super) acted: Vec<Acted>,
    avatars: HashMap<String, Vec<u8>>,
    fetched: Vec<String>,
    /// What each pull request changes, as a test scripts it.
    pub(super) changes: HashMap<PullRequestId, FakeChanges>,
    /// Each pull request whose changes were asked for, oldest first.
    pub(super) changes_asked: Vec<PullRequestId>,
    /// Each pull request's artifacts, as a test scripts them.
    pub(super) artifacts: HashMap<PullRequestId, Vec<PullRequestArtifact>>,
}

/// What a pull request changes ([`FakeDaemon::set_changes`]).
#[derive(Clone, Debug)]
pub enum FakeChanges {
    /// `patch`, git's, of all its `files` but those `left_out` and those
    /// neither names.
    Patch {
        /// How many files it changes.
        files: u64,
        /// The patch, which the call cuts to its limit.
        patch: String,
        /// The files left out, before those the limit does.
        left_out: Vec<LeftOutFile>,
    },
    /// Its forge's adapter can't read them.
    Unsupported,
    /// Its forge fails, with these words.
    Failed(String),
}

impl Default for FakeForge {
    /// Those of a machine without `gh`.
    fn default() -> Self {
        let gh = ForgeKind::Gh {
            program: None,
            found_by: None,
        };
        Self {
            forges: vec![ListedForge::new(
                "github.com",
                "GitHub",
                gh,
                ForgeSource::BuiltIn,
                ForgeState::Missing,
            )],
            lists: 0,
            acted: Vec::new(),
            avatars: HashMap::new(),
            fetched: Vec::new(),
            changes: HashMap::new(),
            changes_asked: Vec::new(),
            artifacts: HashMap::new(),
        }
    }
}

impl FakeDaemon {
    /// Serves these bytes for an unsigned Discord avatar fetch. Other avatars fail.
    pub fn serve_avatar(&self, url: &str, bytes: Vec<u8>) {
        self.service
            .lock()
            .host
            .forge
            .avatars
            .insert(url.to_owned(), bytes);
    }

    /// Avatar requests, including those that failed.
    pub fn avatar_requests(&self) -> Vec<String> {
        self.service.lock().host.forge.fetched.clone()
    }
}

/// One action on a pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Acted {
    /// The pull request it was done to.
    pub pull_request: PullRequestId,
    /// What was done.
    pub action: ForgePullRequestAction,
    /// What the person had seen of its heads in every repository.
    pub seen: Option<String>,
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

/// Whether `action` may be done to the pull request as it is now, or why
/// not, as rho decides it: a merge or a pinned custom action only while its
/// heads are the ones the person saw.
fn may_act(
    detail: &PullRequestDetail,
    action: &ForgePullRequestAction,
    seen: Option<&str>,
) -> Result<(), String> {
    let (head, then) = match action {
        ForgePullRequestAction::Merge { head_oid, .. } => (head_oid, "merge"),
        ForgePullRequestAction::Custom { id, head_oid } => {
            let offered = detail.custom_actions.iter().find(|it| it.id == *id);
            let offered = offered.ok_or("The forge doesn't offer that action.")?;
            if !offered.pinned {
                return Ok(());
            }
            let head = head_oid.as_ref();
            (
                head.ok_or("That action needs the head commit you saw, as head_oid.")?,
                "try again",
            )
        }
        _ => return Ok(()),
    };
    let summary = &detail.summary;
    if summary.head_oid == *head && summary.seen.as_deref() == seen {
        return Ok(());
    }
    Err(format!(
        "The pull request has changed since you saw it. Look at it again, then {then}."
    ))
}

impl State {
    /// The forges scripted, with those of the `forges` table in place of
    /// github.com's and those `gh` is signed in to. Each works, unless its
    /// program is under `/nonexistent/`.
    fn listed_forges(&mut self) -> Vec<ListedForge> {
        let mut forges = self.host.forge.forges.clone();
        for entry in self.config_files.entries(ConfigTable::Forges) {
            let Some(program) = forge_program(&entry.value) else {
                continue;
            };
            let missing = program.starts_with("/nonexistent/");
            let state = if missing {
                ForgeState::Missing
            } else {
                ForgeState::Ready {
                    version: Some("2.99.0".to_owned()),
                }
            };
            let (label, kind) = if entry.value.get("gh").is_some() {
                let kind = ForgeKind::Gh {
                    program: (!missing).then(|| HostPath::new(program)),
                    found_by: (!missing).then_some(GhFoundBy::Path),
                };
                ("GitHub", kind)
            } else {
                let kind = ForgeKind::Adapter {
                    program: HostPath::new(program),
                };
                ("Gitea", kind)
            };
            let forge = ListedForge::new(&entry.key, label, kind, ForgeSource::Config, state);
            match forges.iter_mut().find(|it| it.host == entry.key) {
                // Scripted as set in `config.toml`: the test says how it is.
                Some(scripted) if scripted.source == ForgeSource::Config => {}
                Some(scripted) => *scripted = forge,
                None => forges.push(forge),
            }
        }
        forges
    }
}

impl ForgeService for Fake {
    async fn list(&self, _: Caller, _: ForgeListParams) -> Result<ForgeListResponse, RpcError> {
        let (forges, wait) = {
            let mut state = self.lock();
            state.host.forge.lists += 1;
            let wait = state.answer_holds.of(Answers::ForgeLists).arrive();
            (state.listed_forges(), wait)
        };
        released(wait).await?;
        Ok(ForgeListResponse::new(forges))
    }

    /// The first `gh` among its forges, as a daemon that lists none finds
    /// it.
    #[expect(
        clippy::unused_async_trait_impl,
        reason = "the trait's method returns a future; a scripted answer has nothing to await"
    )]
    async fn status(&self, _: Caller, _: ForgeStatusParams) -> Result<GhStatus, RpcError> {
        let state = self.lock();
        let found = state.host.forge.forges.iter().find_map(|forge| {
            let ForgeKind::Gh {
                program: Some(path),
                found_by: Some(found_by),
            } = &forge.kind
            else {
                return None;
            };
            let state = match &forge.state {
                ForgeState::Ready { version } => GhState::Ready {
                    version: version.clone().unwrap_or_default(),
                    accounts: forge.accounts.clone(),
                },
                ForgeState::Broken { why } => GhState::Broken { why: why.clone() },
                _ => return None,
            };
            Some(GhStatus::Found {
                found_by: *found_by,
                path: path.clone(),
                state,
            })
        });
        Ok(found.unwrap_or(GhStatus::Missing))
    }

    #[expect(
        clippy::unused_async_trait_impl,
        reason = "the trait's method returns a future; a scripted answer has nothing to await"
    )]
    async fn act_by_host(
        &self,
        _: Caller,
        params: ForgeActParams,
    ) -> Result<ForgeActResponse, RpcError> {
        let ForgeActParams {
            pull_request,
            action,
            seen,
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
        let mut state = self.lock();
        let host = &pull_request.host;
        if !state.host.forge.forges.iter().any(|it| it.host == *host) {
            return Err(failed(format!("Nothing on this machine serves {host}.")));
        }
        if let Some(detail) = state.pull_request_detail(&pull_request) {
            may_act(detail, &action, seen.as_deref()).map_err(failed)?;
        }
        state.host.forge.acted.push(Acted {
            pull_request,
            action,
            seen,
        });
        Ok(ForgeActResponse::default())
    }

    #[expect(
        clippy::unused_async_trait_impl,
        reason = "the trait's method returns a future; a scripted answer has nothing to await"
    )]
    async fn show(
        &self,
        _: Caller,
        params: ForgeShowParams,
    ) -> Result<PullRequestDetail, RpcError> {
        self.lock().read_pull_request(&params.pull_request)
    }

    async fn diff(&self, caller: Caller, params: ForgeDiffParams) -> Result<ForgeDiff, RpcError> {
        let id = params.pull_request;
        let (changes, head_oid, wait) = {
            let mut state = self.lock();
            state.host.forge.changes_asked.push(id.clone());
            let head = state.pull_request_detail(&id);
            let head = head.map_or_default(|detail| detail.summary.head_oid.clone());
            let changes = state.host.forge.changes.get(&id).cloned();
            let wait = state.answer_holds.of(Answers::ForgeDiffs).arrive();
            (changes, head, wait)
        };
        released(wait).await?;
        let (files, patch, mut left_out) = match changes {
            Some(FakeChanges::Patch {
                files,
                patch,
                left_out,
            }) => (files, patch, left_out),
            Some(FakeChanges::Unsupported) => return Ok(ForgeDiff::Unsupported),
            Some(FakeChanges::Failed(why)) => return Err(failed(why)),
            None => return Err(failed(format!("The fake daemon has no changes of {id}."))),
        };
        let limit = usize::try_from(params.limit).unwrap_or(usize::MAX);
        let whole = patch.into_bytes();
        let (bytes, truncated) = cut(whole.clone(), limit);
        let past = String::from_utf8_lossy(&whole[bytes.len()..]).into_owned();
        let past = past.lines().filter_map(|line| line.strip_prefix("+++ b/"));
        left_out.extend(past.map(|path| LeftOutFile::new(path, 1, 1, LeftOutWhy::Limit)));
        let writer = caller.open_stream()?;
        let stream = writer.id().clone();
        let end = if truncated {
            HostStreamWriter::truncate
        } else {
            HostStreamWriter::finish
        };
        stream_out(writer, bytes, end);
        Ok(ForgeDiff::patch(head_oid, files, left_out, stream))
    }

    async fn artifacts(
        &self,
        _: Caller,
        params: ForgeArtifactsParams,
    ) -> Result<ForgeArtifactsResponse, RpcError> {
        let (artifacts, wait) = {
            let mut state = self.lock();
            let artifacts = state.host.forge.artifacts.get(&params.pull_request);
            let artifacts = artifacts.cloned();
            let wait = state.answer_holds.of(Answers::ForgeArtifacts).arrive();
            (artifacts, wait)
        };
        released(wait).await?;
        // As a host without them.
        let artifacts = artifacts.ok_or_else(|| failed("Not Found (HTTP 404)"))?;
        Ok(ForgeArtifactsResponse::new(artifacts))
    }

    async fn fetch(
        &self,
        caller: Caller,
        params: ForgeFetchParams,
    ) -> Result<ForgeFetchResponse, RpcError> {
        let limit = usize::try_from(params.byte_limit()).unwrap_or(usize::MAX);
        let url = params.url;
        let mut bytes = if params.host == "discord-avatar" && params.gh.is_none() {
            let forge = &mut self.lock().host.forge;
            forge.fetched.push(url.clone());
            forge
                .avatars
                .get(&url)
                .cloned()
                .ok_or_else(|| failed("No avatar"))?
        } else if url.starts_with(TEST_SERVER) {
            get(&url).await.map_err(failed)?
        } else {
            return Err(RpcError::new(
                ErrorCode::ForgeFetchRefused,
                format!("the fake daemon fetches from the tests' server alone, not {url}"),
            ));
        };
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
