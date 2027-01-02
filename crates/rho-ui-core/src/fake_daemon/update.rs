//! The fake daemon updating its rho for a person's frontend
//! (`rho/daemon/update` and `rho/daemon/update/result`, rho 3.11): it
//! prints what [`FakeUpdate::said`] says on the update's stream, which
//! ends once [`super::Answers::Updates`] lets it, and answers what
//! [`FakeUpdate::outcome`] says. Once it installed a rho, it moves onto
//! it: it runs that version and restarts, or, refusing hellos as a daemon
//! of an older protocol ([`super::FakeDaemon::speak_older_protocol`]),
//! is replaced by one that accepts them. It serves the update on such a
//! refused connection too, by hand, as rho-protocol's server speaks only
//! its own protocol. Asked whether a newer rho is out
//! (`rho/daemon/update/check`, after rho 3.11.0), it answers what
//! [`FakeCheck`] says, once a test said; until then it is a daemon of
//! rho 3.11.0, which can't tell.

use base64::Engine as _;
use rho_protocol::{
    Caller, DaemonUpdateCheck, DaemonUpdateCheckParams, DaemonUpdateParams, DaemonUpdateResponse,
    DaemonUpdateResult, DaemonUpdateResultParams, ErrorCode, HostStreamCloseResponse,
    HostStreamEnd, HostStreamId, HostStreamReadResponse, ReleaseChannel, RpcError, UpdateMethod,
    UpdateOutcome, UpdateRestarting,
};
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncWrite, AsyncWriteExt as _, Lines};

use super::{
    hold::{released, Answers},
    host::failed,
    service::Fake,
    FakeDaemon,
};

/// What the fake daemon's updater does.
#[derive(Clone, Debug)]
pub struct FakeUpdate {
    /// The lines it prints.
    pub said: Vec<String>,
    /// What the update did, or why it failed, with the end of what the
    /// updater printed, as rho says it.
    pub outcome: Result<UpdateOutcome, String>,
}

impl Default for FakeUpdate {
    /// Finds the newest rho running, printing nothing.
    fn default() -> Self {
        Self {
            said: Vec::new(),
            outcome: Ok(UpdateOutcome::UpToDate),
        }
    }
}

impl FakeUpdate {
    /// Prints `said`, then installs rho `to`, which the daemon restarts
    /// onto at once, as nothing is in progress.
    pub fn installs(to: &str, said: &[&str]) -> Self {
        Self {
            said: lines(said),
            outcome: Ok(UpdateOutcome::installed(
                to,
                UpdateMethod::Script,
                UpdateRestarting::when_idle(0),
            )),
        }
    }

    /// Installs rho `to`, which the daemon moves onto once `waiting_for`
    /// things in progress end: its status says so only once a test has it
    /// ([`super::FakeDaemon::replace_program`]), as rho's does up to a
    /// second after the update's answer; a daemon that refused the client
    /// restarts onto it once [`super::Answers::Updates`] lets it.
    pub fn installs_when_idle(to: &str, waiting_for: u64) -> Self {
        Self {
            said: Vec::new(),
            outcome: Ok(UpdateOutcome::installed(
                to,
                UpdateMethod::Script,
                UpdateRestarting::when_idle(waiting_for),
            )),
        }
    }

    /// Finds rho `latest` out, which only `command` in a terminal installs,
    /// as when a program runs from a Scoop install's folder.
    pub fn needs_terminal(latest: &str, command: &str) -> Self {
        Self {
            said: Vec::new(),
            outcome: Ok(UpdateOutcome::needs_terminal(latest, command)),
        }
    }

    /// Prints `said`, then fails, saying `why`.
    pub fn fails(why: &str, said: &[&str]) -> Self {
        Self {
            said: lines(said),
            outcome: Err(why.to_owned()),
        }
    }

    /// What it prints, as the stream carries it.
    fn output(&self) -> Vec<u8> {
        self.said
            .iter()
            .flat_map(|line| format!("{line}\n").into_bytes())
            .collect()
    }
}

/// What the fake daemon finds when asked whether a newer rho is out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FakeCheck {
    /// The latest release is the one the daemon runs.
    UpToDate,
    /// The latest release is this version, which the daemon runs or not.
    Latest(String),
    /// The lookup fails, this being why, in rho's words.
    Fails(String),
}

impl FakeDaemon {
    /// Has the daemon tell whether a newer rho is out as `check` says,
    /// naming the `daemon_update_check` feature from its next hello on.
    pub fn answer_update_checks(&self, check: FakeCheck) {
        self.service.lock().host.check = Some(check);
    }

    /// Has the daemon know of Stable and the beta, as from rho 3.46, its rho
    /// installed by `method`: only the install script has the beta. A
    /// daemon of a newer protocol ([`Self::speak_newer_protocol`]) then
    /// serves its update to this older client too, as from rho 4.0.
    pub fn know_releases(&self, method: UpdateMethod) {
        self.service.lock().host.releases = Some(method);
    }

    /// The releases each update that switched them asked for.
    pub fn switches(&self) -> Vec<ReleaseChannel> {
        self.service.lock().host.switches.clone()
    }

    /// How many times clients asked whether a newer rho is out.
    pub fn update_checks(&self) -> usize {
        self.service.lock().host.checks
    }

    /// Has the next updates do as `update` says.
    pub fn answer_updates(&self, update: FakeUpdate) {
        self.service.lock().host.update = update;
    }

    /// How many updates clients started.
    pub fn updates(&self) -> usize {
        self.service.lock().host.updates
    }
}

impl Fake {
    /// Whether a newer rho is out than the one the daemon runs, as the
    /// test's [`FakeCheck`] says.
    pub(super) fn check_update(
        &self,
        params: &DaemonUpdateCheckParams,
    ) -> Result<DaemonUpdateCheck, RpcError> {
        let mut state = self.lock();
        state.host.checks += 1;
        let method = state.host.releases;
        let current = state.version.clone();
        let latest = match state.host.check.clone() {
            Some(FakeCheck::UpToDate) => current.clone(),
            Some(FakeCheck::Latest(latest)) => latest,
            Some(FakeCheck::Fails(why)) => return Err(failed(why)),
            None => {
                return Err(RpcError::new(
                    ErrorCode::MethodNotFound,
                    "this daemon can't tell whether a newer rho is out",
                ))
            }
        };
        let by = method.unwrap_or(UpdateMethod::Script);
        let check = if latest == current {
            DaemonUpdateCheck::up_to_date(current, latest, by, false)
        } else {
            DaemonUpdateCheck::available(current, latest, by, "rho update", false)
        };
        Ok(match (method, params.channel) {
            (None, _) => check,
            (Some(UpdateMethod::Script), Some(channel)) => check.with_channel(channel),
            (Some(_), _) => check.with_channel(ReleaseChannel::Stable),
        })
    }

    /// Starts an update for `caller`: its output streams, and ends once
    /// [`Answers::Updates`] lets it.
    pub(super) fn start_update(
        &self,
        caller: &Caller,
        params: &DaemonUpdateParams,
    ) -> Result<DaemonUpdateResponse, RpcError> {
        let (output, wait, from) = {
            let mut state = self.lock();
            state.host.updates += 1;
            state.host.switches.extend(params.channel);
            let wait = state.answer_holds.of(Answers::Updates).arrive();
            (state.host.update.output(), wait, state.version.clone())
        };
        let mut writer = caller.open_stream()?;
        let progress = writer.id().clone();
        tokio::spawn(async move {
            if writer.write(output).await.is_err() {
                return;
            }
            match released(wait).await {
                Ok(()) => writer.finish(),
                Err(stopped) => writer.fail(stopped.message),
            }
        });
        Ok(DaemonUpdateResponse::new(progress, from))
    }

    /// What the update did; one that installed a rho moves the daemon
    /// onto it, after this answer, as rho's does: it restarts, unless it
    /// waits for something in progress.
    pub(super) fn finish_update(
        &self,
        _: &DaemonUpdateResultParams,
    ) -> Result<DaemonUpdateResult, RpcError> {
        let (outcome, installed) = self.update_over()?;
        if let Some((to, 0)) = installed {
            self.lock().version = to;
            // The connection answers what it has read before it closes.
            self.restart_now();
        }
        Ok(DaemonUpdateResult::new(outcome))
    }

    /// What the update did and, if it installed a rho, which version, and
    /// how many things in progress the daemon waits for before it moves
    /// onto it.
    fn update_over(&self) -> Result<(UpdateOutcome, Option<(String, u64)>), RpcError> {
        let outcome = self.lock().host.update.outcome.clone().map_err(failed)?;
        let UpdateOutcome::Installed { to, restart, .. } = &outcome else {
            return Ok((outcome, None));
        };
        let waits = match restart {
            UpdateRestarting::WhenIdle { waiting_for, .. } => *waiting_for,
            _ => 0,
        };
        let installed = Some((to.clone(), waits));
        Ok((outcome, installed))
    }
}

/// Serves the update on a connection whose hello `service` refused for its
/// version, reading `lines` and answering on `writer`, until the client
/// leaves or a rho is installed, which replaces this daemon with one that
/// speaks the client's protocol. Its output comes whole, at once: a test
/// holds [`Answers::Updates`] on an accepted connection alone.
pub(super) async fn serve_refused<R, W>(mut lines: Lines<R>, mut writer: W, service: &Fake)
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    const PROGRESS: &str = "update-output";
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            return;
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // Once a rho is installed: a daemon that waits to move onto it
        // waits for a release.
        let mut moves = None;
        let answer = match method {
            "rho/daemon/update" => {
                let from = {
                    let mut state = service.lock();
                    state.host.updates += 1;
                    let params: DaemonUpdateParams = asked(&request);
                    state.host.switches.extend(params.channel);
                    state.version.clone()
                };
                Ok(result(DaemonUpdateResponse::new(
                    HostStreamId::new(PROGRESS),
                    from,
                )))
            }
            "rho/host/stream/read" => {
                let output = service.lock().host.update.output();
                let offset = request
                    .pointer("/params/offset")
                    .and_then(Value::as_u64)
                    .and_then(|offset| usize::try_from(offset).ok())
                    .unwrap_or_default();
                let unread = output.get(offset..).unwrap_or_default();
                let data = base64::engine::general_purpose::STANDARD.encode(unread);
                Ok(result(HostStreamReadResponse::new(
                    data,
                    Some(HostStreamEnd::Done),
                )))
            }
            "rho/host/stream/close" => Ok(result(HostStreamCloseResponse::default())),
            "rho/daemon/update/check" => service.check_update(&asked(&request)).map(result),
            "rho/daemon/update/result" => service.update_over().map(|(outcome, installed)| {
                moves = installed.map(|(to, waits)| {
                    let wait = (waits > 0)
                        .then(|| service.lock().answer_holds.of(Answers::Updates).arrive());
                    (to, wait)
                });
                result(DaemonUpdateResult::new(outcome))
            }),
            _ => Err(RpcError::new(
                ErrorCode::HandshakeRequired,
                "a refused connection serves the update alone",
            )),
        };
        let mut message = match answer {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
        }
        .to_string();
        message.push('\n');
        if writer.write_all(message.as_bytes()).await.is_err() {
            break;
        }
        if let Some((to, wait)) = moves {
            if let Some(wait) = wait {
                let _ = released(wait).await;
            }
            // A daemon of the client's protocol, running `to`, replaces
            // this one.
            let mut state = service.lock();
            state.version = to;
            state.older = None;
            state.newer = false;
            break;
        }
    }
    let _ = writer.shutdown().await;
}

fn lines(said: &[&str]) -> Vec<String> {
    said.iter().map(|line| (*line).to_owned()).collect()
}

/// What `request` asks.
fn asked<T: serde::de::DeserializeOwned + Default>(request: &Value) -> T {
    let params = request.get("params").cloned();
    params.map_or_default(|params| serde_json::from_value(params).expect("params this crate sends"))
}

fn result(answer: impl serde::Serialize) -> Value {
    serde_json::to_value(answer).expect("an answer is JSON")
}
