//! The fake daemon's answer to each protocol method.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rho_protocol::{
    methods::{
        HistoryFilter, JobId, JobKind, JobListResponse, JobLive, JobState, JobSummary, MessageId,
        Resolution, SessionConfigureParams, SessionConfigureResponse, SessionDeleteParams,
        SessionDeleteResponse, SessionHistoryParams, SessionHistoryResponse, SessionId,
        SessionListParams, SessionListResponse, SessionObserveQuery, SessionRenameParams,
        SessionRenameResponse, SessionReportParams, SessionReportResponse, SessionRewindParams,
        SessionRewindPreviewParams, SessionRewindPreviewResponse, SessionRewindResponse,
        SessionSummary, SessionToolOutputParams, SessionToolOutputResponse, SessionTreeParams,
        SessionTreeResponse, SessionUnsteerParams, SessionUnsteerResponse, SharedFollowParams,
        SharedGetParams, SharedItem, SharedOnlyHereParams, SharedSetParams, SharedSetup,
        SharedStartParams, SharedStopParams, SharedStopResponse, StreamId, ToolOutputItem,
    },
    AgentRuntime, ApprovalAsk, ApprovalSource, Ask, AuthChooseStoreParams, AuthChooseStoreResponse,
    AuthKeyParams, AuthKeyResponse, AuthListParams, AuthListResponse, AuthLoginCancelParams,
    AuthLoginCancelResponse, AuthLoginParams, AuthLoginResponse, AuthLogoutParams,
    AuthLogoutResponse, BackgroundStatus, BuildId, BuiltJobs, CardTone, ChildInfo, ChildRole,
    ClientInfo, ConfigGetParams, ConfigSchemaAnswer, ConfigSetParams, ConfigSetResponse,
    ConfigTableGetParams, ConfigTableGetResponse, ConfigTableSetParams, ConfigTableSetResponse,
    ConfigWatch, ContentBlock, DaemonEnding, DaemonFeature, DaemonStatus, DaemonStatusAnswer,
    DetachReason, DetailedSessionSummary, ErrorCode, HooksConfigGetParams, HooksConfigGetResponse,
    HooksConfigSetParams, HooksConfigSetResponse, HooksFileGetParams, HooksFileGetResponse,
    HooksFileSetParams, HooksFileSetResponse, HooksListParams, HooksListResponse, InputAnswer,
    InputAsker, InputRequest, InputRequestId, InputTimeout, JobWatch, ListedBackgroundWork,
    ListedSessionBackground, LoginStream, McpConfigGetParams, McpConfigGetResponse,
    McpConfigSetParams, McpConfigSetResponse, McpListParams, McpListResponse,
    McpLoginCompleteParams, McpLoginCompleteResponse, McpLoginParams, McpLoginResponse,
    McpProbeParams, McpProbeResponse, McpSecretDeleteParams, McpSecretDeleteResponse,
    McpSecretSetParams, McpSecretSetResponse, ModelListParams, ModelWatch, Operation,
    PermissionMode, PlanApprovalAsk, PluginsInstallParams, PluginsInstallResponse,
    PluginsListParams, PluginsListResponse, PluginsRemoveParams, PluginsRemoveResponse,
    PluginsSetEnabledParams, PluginsSetEnabledResponse, PluginsUpdateParams, PluginsUpdateResponse,
    ProtocolVersion, QuestionAsk, ReplaceParams, ReplaceResponse, RestartCost, RpcError,
    RuntimeListParams, RuntimeListResponse, SecretAsk, Service, SessionAnswerParams,
    SessionAnswerResponse, SessionAttachAnswer, SessionAttachQuery, SessionBackgroundEndedParams,
    SessionBackgroundEndedResponse, SessionBackgroundListAnswer, SessionBackgroundStopParams,
    SessionBackgroundStopResponse, SessionCancelParams, SessionCancelResponse, SessionCapability,
    SessionChange, SessionEvent, SessionForkParams, SessionForkResponse, SessionHoldParams,
    SessionHoldResponse, SessionHooksReloadParams, SessionHooksReloadResponse,
    SessionListDetailedResponse, SessionMarkParams, SessionMarkResponse, SessionMcpCatalog,
    SessionMcpCatalogParams, SessionMcpCompleteParams, SessionMcpCompleteResponse,
    SessionMcpInventoryAnswer, SessionMcpParams, SessionMcpReloadAnswer, SessionMcpReloadParams,
    SessionMcpResourceParams, SessionMcpResourceResponse, SessionNewParams, SessionNewQuery,
    SessionNewResponse, SessionOwnedParams, SessionOwnedResponse, SessionProcessesParams,
    SessionProcessesResponse, SessionPromptAnswer, SessionPromptParams, SessionPromptQuery,
    SessionPromptResponse, SessionPullRequestLinkParams, SessionPullRequestLinkResponse,
    SessionPullRequestListParams, SessionPullRequestListResponse, SessionPullRequestShowParams,
    SessionPullRequestShowResponse, SessionPullRequestUnlinkParams,
    SessionPullRequestUnlinkResponse, SessionSearchParams, SessionSearchResponse, SessionSecretAsk,
    SessionSeenParams, SessionSeenResponse, SessionSteerQuery, SessionSteerResponse,
    SessionSurfaceActionParams, SessionSurfaceActionResponse, SessionWorktree, SettingsService,
    SignIn, StreamEvent, Subscription, SyncCompareParams, SyncCompareResponse, SyncDiscardParams,
    SyncDiscardResponse, SyncExportParams, SyncExportResponse, SyncImportKeysParams,
    SyncImportKeysResponse, SyncRecipientParams, SyncRecipientResponse, SyncRevertParams,
    SyncRevertResponse, SyncStatusParams, SyncStatusResponse, ToolKind, ToolOutputGone, ToolStatus,
    TurnOutcome, UnsteerOutcome, WorktreePruneParams, WorktreePruneResponse, PROTOCOL_VERSION,
};

use rho_protocol::{
    methods::CONVERSATION_MODEL, ProviderListParams, ProviderListResponse, SessionActivity,
    SettingValue,
};
use rho_protocol::{
    BrowserCloseParams, BrowserCloseResponse, BrowserControlDriver, BrowserControlParams,
    BrowserControlResponse, BrowserDriver, BrowserFrameAckParams, BrowserFrameAckResponse,
    BrowserFrames, BrowserInputParams, BrowserInputResponse, BrowserNavigateParams,
    BrowserNavigateResponse, BrowserState, BrowserTabParams, BrowserTabResponse,
    BrowserUnwatchParams, BrowserUnwatchResponse, BrowserViewportParams, BrowserViewportResponse,
    BrowserWatchParams, BrowserWatchResponse,
};

use super::hooks_files::Observers;
use super::{
    bedrock::{AWS_KEY, AWS_LOGIN},
    bot::BotMethods,
    browser::BrowserCall,
    devices::DeviceMethods,
    hold::{self, Answers},
    hook_trust,
    host::{failed, HostMethods},
    model_handoff::NOTHING_TO_HAND_OFF,
    reasoning_levels, report,
    runtimes::{self, Antigravity, RuntimeMethods},
    secrets::StoredSecretCopies,
    shell_card, shell_output,
    started::{StartedChange, StartedInheritance, StartedRuntimes},
    steers, surface,
    worktrees::WorktreeMethods,
    Card, FakeSession, Holders, JobLists, Prompter, SavedReplay, SessionLists, Settings, Stamp,
    Started, State, Turn, AGENTS_SESSION, AGENTS_SESSION_TITLE, KEY_AUTH, TOOL_IMAGE,
};

/// The features every fake daemon names, whatever its script.
const ALWAYS_NAMED: [DaemonFeature; 8] = [
    DaemonFeature::EntryCursors,
    DaemonFeature::SetupModels,
    DaemonFeature::StartedSessionReasoning,
    DaemonFeature::ReplayWindows,
    DaemonFeature::DeferredToolOutput,
    DaemonFeature::ToldStarter,
    DaemonFeature::MessageOrigins,
    DaemonFeature::SessionSeen,
];

#[derive(Debug)]
pub(super) struct Fake {
    pub(super) state: Mutex<State>,
    /// Counts restarts, which each start another stream.
    pub(super) restarted: tokio::sync::watch::Sender<usize>,
    /// Changes at each restart and stop; every connection ends then, as
    /// a daemon restarting or stopping closes them.
    pub(super) closed: tokio::sync::watch::Sender<()>,
    /// Changes at each crash, which drops every connection as it is, with
    /// the calls it has yet to answer.
    pub(super) crashed: tokio::sync::watch::Sender<()>,
    /// The job list, published again whenever a change to the state
    /// changes it, for the clients that follow it.
    pub(super) jobs: tokio::sync::watch::Sender<Arc<BuiltJobs>>,
    /// Changes at each word that the saved sessions changed, for the
    /// clients that follow the jobs.
    pub(super) sessions_changed: tokio::sync::watch::Sender<()>,
}

impl Fake {
    fn stage_steer(&self, query: SessionSteerQuery) -> Result<SessionSteerResponse, RpcError> {
        let mut state = self.lock();
        if state.uploads.is_none() && query.idempotency_key.is_some() {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "unexpected steer key",
            ));
        }
        state.steers.record(&query);
        state.require(&query.params.session, SessionCapability::Steer)?;
        if let Some(key) = &query.idempotency_key {
            if let Some(id) = state.session(&query.params.session)?.staged.get(key) {
                return Ok(SessionSteerResponse { id: id.clone() });
            }
        }
        if let Some(expected) = &query.expected_turn {
            let active = state.session(&query.params.session)?.turn.as_ref();
            if active.is_none_or(|turn| &turn.id != expected) {
                return Err(not_steerable());
            }
        }
        let id = state.steers.name(&query)?;
        let content = steers::user_content(&query);
        let params = query.params;
        let date = state.next_date();
        let session = state.session(&params.session)?;
        session.allow_prompt(&content)?;
        let Some(turn) = session.turn.as_mut().filter(|turn| turn.input.is_none()) else {
            return Err(not_steerable());
        };
        if let Some(key) = query.idempotency_key {
            session.staged.insert(key, id.clone());
        }
        if steers::stays_unread(&params.text) {
            turn.queued.push(id.clone());
            return Ok(SessionSteerResponse { id });
        }
        if params.text == "taken" {
            turn.queued.push(id.clone());
            turn.delivered.push(id.clone());
            session.publish(SessionEvent::SteeringDelivered { id: id.clone() });
            return Ok(SessionSteerResponse { id });
        }
        // The steer is saved with the session, as a prompt is.
        session.updated_at = date;
        session.show_steer(&id, content, None);
        session.answer_steer(&id, &params.text);
        Ok(SessionSteerResponse { id })
    }

    /// Shows a turn of `session` as running until [`Answers::PromptStarts`]
    /// is released, if it is held.
    async fn start_slowly(&self, session: &SessionId) -> Result<(), RpcError> {
        let (wait, turn) = {
            let mut state = self.lock();
            let wait = state.answer_holds.of(Answers::PromptStarts).arrive();
            if !wait.is_held() {
                return Ok(());
            }
            let turn = state.next_turn();
            let id = turn.id.clone();
            let session = state.session(session)?;
            if session.turn.is_some() {
                return Err(busy());
            }
            session.turn = Some(turn);
            session.state(JobState::Running);
            (wait, id)
        };
        hold::released(wait).await?;
        let mut state = self.lock();
        let running = &mut state.session(session)?.turn;
        if running.take_if(|running| running.id == turn).is_some() {
            return Ok(());
        }
        let cancelled =
            serde_json::to_value(TurnOutcome::Cancelled).expect("an outcome serializes");
        let message = "the turn was cancelled before it started";
        Err(RpcError::new(ErrorCode::TurnEnded, message).with_data(cancelled))
    }

    pub(super) fn lock(&self) -> Locked<'_> {
        Locked {
            state: self
                .state
                .lock()
                .expect("no test panics holding the fake daemon's state"),
            jobs: &self.jobs,
        }
    }

    /// Restarts in place, as rho does: the restarted daemon runs the new
    /// program, so no upgrade waits; every attached session is detached as
    /// restarting, new sessions no prompt saved are gone, the answers a
    /// test held end, then every connection closes.
    pub(super) fn restart_now(&self) {
        let mut state = self.lock();
        let upgrade = state.upgrade.take();
        state.ending = Some(upgrade.map_or(DaemonEnding::Restart, |upgrade| {
            DaemonEnding::upgrade(upgrade.version)
        }));
        // It runs the program installed, rho-ui's own build.
        state.skew = None;
        state.answer_holds.end();
        state.agent_logins.end();
        state
            .sessions
            .retain(|_, session| session.saved || session.subagent);
        for session in state.sessions.values_mut() {
            for publisher in session.publishers.drain(..) {
                publisher.close(DetachReason::Restarting);
            }
            session.reload();
        }
        // The TUI attaches again at once.
        if let Some(session) = state.sessions.get_mut(super::TUI_SESSION) {
            session.at_restart = super::TurnAtRestart::Kept;
        }
        drop(state);
        self.restarted.send_modify(|restarts| *restarts += 1);
        self.closed.send_replace(());
    }

    /// Waits while a test holds [`Answers::EntryWrites`].
    pub(super) async fn entry_write(&self) -> Result<(), RpcError> {
        let wait = self.lock().answer_holds.of(Answers::EntryWrites).arrive();
        hold::released(wait).await
    }

    /// Drops every connection without a word, nor an answer to what it was
    /// asked; no client follows a session any more.
    pub(super) fn crash(&self) {
        self.crashed.send_replace(());
        for session in self.lock().sessions.values_mut() {
            session.publishers.clear();
        }
    }

    /// Stops, as `rho/daemon/stop` asks.
    pub(super) fn stop_now(&self) {
        self.lock().stops += 1;
        self.end(DaemonEnding::Stop);
    }

    /// Ends as `ending`: every attached session is detached as the daemon
    /// stopping, then every connection closes. The next client to start
    /// the daemon starts the program installed, so it serves that one as
    /// rho-ui's own build.
    pub(super) fn end(&self, ending: DaemonEnding) {
        let mut state = self.lock();
        state.ending = Some(ending);
        state.upgrade = None;
        state.skew = None;
        state.answer_holds.end();
        state.agent_logins.end();
        for session in state.sessions.values_mut() {
            for publisher in session.publishers.drain(..) {
                publisher.close(DetachReason::DaemonStopping);
            }
        }
        drop(state);
        self.closed.send_replace(());
    }

    /// The stream of a session in this run of the daemon, once it was
    /// at `generation`: a restart or a reset of the session starts another.
    fn stream(&self, generation: u64) -> StreamId {
        StreamId::new(format!("stream-{}-{generation}", *self.restarted.borrow()))
    }
}

/// One page of the saved sessions, by id, and the next page's cursor.
struct SavedPage<'state> {
    sessions: Vec<(&'state str, &'state FakeSession)>,
    next_cursor: Option<String>,
}

impl State {
    pub(super) fn delete_conversation(&mut self, id: &str) {
        if let Some(session) = self.sessions.remove(id) {
            self.update_followers(id);
            for publisher in session.publishers {
                publisher.close(DetachReason::Deleted);
            }
        }
    }

    /// The saved sessions that `rho/session/list` and `rho/session/search`
    /// cover, newest first, leaving out forks, subagents', those a bot's
    /// channels have now unless pinned, and those whose folder is missing.
    pub(super) fn saved(&self) -> Vec<(&str, &FakeSession)> {
        let mut saved: Vec<(&str, &FakeSession)> = self
            .sessions
            .iter()
            .filter(|(_, session)| session.saved && session.fork_of.is_none())
            .filter(|(_, session)| !session.subagent)
            .filter(|(id, session)| {
                session.bot_channel.is_none()
                    || matches!(session.mark, Some(rho_protocol::SessionMark::Pinned { .. }))
                    || self.left_channel(id, session)
            })
            .filter(|(id, _)| !self.unlisted.contains(*id) && !self.folderless.contains(*id))
            .map(|(id, session)| (id.as_str(), session))
            .collect();
        saved.sort_by_key(|(_, session)| std::cmp::Reverse(session.updated_at));
        saved
    }

    /// The page of saved sessions after `cursor` that `rho/session/list`
    /// and `list_detailed` answer.
    fn saved_page(&self, cursor: Option<&str>) -> Result<SavedPage<'_>, RpcError> {
        let saved = self.saved();
        let start = match cursor.map(str::parse::<usize>) {
            None => 0,
            Some(Ok(start)) => start,
            Some(Err(_)) => {
                return Err(RpcError::new(ErrorCode::InvalidParams, "not a list cursor"));
            }
        };
        let end = start.saturating_add(self.sessions_page);
        let next_cursor = (end < saved.len()).then(|| end.to_string());
        let sessions = saved
            .into_iter()
            .skip(start)
            .take(self.sessions_page)
            .collect();
        Ok(SavedPage {
            sessions,
            next_cursor,
        })
    }
}

/// Why the daemon refuses a list of its sessions while
/// [`super::Script::failed_session_lists`] has failures left.
const SESSIONS_UNREAD: &str = "could not list sessions: database is locked";

/// Refuses a request with `message` while `left`, the failures a
/// [`super::Script`] asked for, has some, and counts this one off.
fn refuse(left: &mut usize, message: &str) -> Result<(), RpcError> {
    if *left == 0 {
        return Ok(());
    }
    *left -= 1;
    Err(RpcError::new(ErrorCode::InternalError, message))
}

/// Session `id` as a row of `rho/session/list_detailed`, with its engine
/// unless the daemon is from before `runtimes`.
pub(super) fn detailed(
    id: &str,
    session: &FakeSession,
    runtimes: RuntimeMethods,
) -> DetailedSessionSummary {
    let row = DetailedSessionSummary::new(
        summary(id, session),
        Some(session.agent.clone()),
        session.parent.as_deref().map(SessionId::new),
        session.mark.clone(),
    )
    .with_parent_address(session.parent_address.clone())
    .with_started_by_machine(session.started_by_machine.clone())
    .with_place(session.place.clone())
    .with_created_at(session.created_at)
    .with_bot_channel(session.bot_channel.clone())
    .with_seen(session.seen);
    match runtimes {
        RuntimeMethods::Absent => row,
        RuntimeMethods::Listed
        | RuntimeMethods::ClaudeDelegates
        | RuntimeMethods::SwitchesLeads
        | RuntimeMethods::BeforeSwitch => row.on_engine(session.engine()),
    }
}

/// Session `id` as a row of `rho/session/list`.
fn summary(id: &str, session: &FakeSession) -> SessionSummary {
    SessionSummary {
        session: SessionId::new(id),
        cwd: session.cwd.clone(),
        added_dirs: session.settings.added_dirs.clone(),
        title: session.title.clone(),
        first_user_message: session.first_user_message(),
        last_user_message: None,
        updated_at: session.updated_at,
    }
}

fn checked_text(params: &SessionPromptParams) -> Result<String, RpcError> {
    let prompt = match params.content.first() {
        Some(ContentBlock::Text { text }) => text.clone(),
        _ => String::new(),
    };
    if let Some(refusal) = refused_prompt(&prompt) {
        return Err(refusal);
    }
    Ok(prompt)
}

/// Starts the turn of the prompt `params` from `prompter`, as each prompt
/// scripts it.
pub(super) fn start_prompt(
    state: &mut State,
    params: &SessionPromptParams,
    prompter: Prompter,
    about: Option<&rho_protocol::PromptAbout>,
) -> Result<SessionPromptResponse, RpcError> {
    let prompt = checked_text(params)?;
    let date = state.next_date();
    let turn = state.next_turn();
    let holders = state.holders;
    let runtimes = state.runtimes;
    let claude_lacks = state.claude_lacks();
    let turn_id = turn.id.clone();
    let engine = state.session(&params.session)?.engine();
    let signed_out = state.fails_signed_out(&params.session, engine);
    let session = state.session(&params.session)?;
    if session.turn.is_some() {
        return Err(busy());
    }
    if prompt == "/handoff" && !session.replied() {
        return Err(RpcError::new(ErrorCode::InvalidParams, NOTHING_TO_HAND_OFF));
    }
    session.prompted(date);
    if let Some(about) = about {
        session.take_about(turn, params, Box::new(about.clone()));
        return Ok(SessionPromptResponse { turn: turn_id });
    }
    if prompt.ends_with("busy") && !session.refused_busy {
        session.refused_busy = true;
        run_own_turn(session, turn);
        return Err(busy());
    }
    if prompt == "subagent" {
        return subagent_turn(state, params, turn);
    }
    if prompt == "agents" {
        return agents_turn(state, params, turn);
    }
    if let Some(outcome) = runtimes::fails_at_once(&prompt, engine, claude_lacks).or(signed_out) {
        session.fail_at_once(turn, echo(&turn_id, params), outcome);
        return Ok(SessionPromptResponse { turn: turn_id });
    }
    session.agent_takes_prompt(runtimes);
    if let Some((start, reply)) = starts_process(&prompt) {
        session.turn = Some(turn);
        session.state(JobState::Running);
        session.publish(echo(&turn_id, params));
        start(session, format!("p-{turn_id}"));
        session.answer(&format!("m-{turn_id}"), reply);
        return Ok(SessionPromptResponse { turn: turn_id });
    }
    // Prompts whose turn the session runs from its echo.
    let scripted: Option<fn(&mut FakeSession, Turn, SessionEvent)> = match prompt.as_str() {
        "/compact" => Some(FakeSession::compact),
        "/handoff" => Some(FakeSession::restart),
        "long" => Some(FakeSession::long),
        "flaky" => Some(FakeSession::flaky),
        "stream" => Some(start_stream),
        "figures" => Some(FakeSession::figures),
        _ => None,
    };
    if let Some(run) = scripted {
        run(session, turn, echo(&turn_id, params));
        return Ok(SessionPromptResponse { turn: turn_id });
    }
    if prompt == "cards" || prompt == "older cards" {
        session.turn = Some(turn);
        session.state(JobState::Running);
        session.publish(echo(&turn_id, params));
        let sender = if prompt == "cards" {
            super::cards::Sender::Typed
        } else {
            super::cards::Sender::Older
        };
        session.say_cards(&format!("m-{turn_id}"), sender);
        session.answer(
            &format!("m-{turn_id}"),
            "One test fails; the rest is good news.",
        );
        return Ok(SessionPromptResponse { turn: turn_id });
    }
    if prompt == "report" {
        session.turn = Some(turn);
        session.state(JobState::Running);
        session.publish(echo(&turn_id, params));
        session.stream_answer(&format!("m-{turn_id}"), &report());
        return Ok(SessionPromptResponse { turn: turn_id });
    }
    if let Some(shown) = Shown::by(&prompt) {
        session.show_surface(turn, echo(&turn_id, params), shown);
        return Ok(SessionPromptResponse { turn: turn_id });
    }
    if let Some((call, reply)) = one_call(&prompt) {
        session.turn = Some(turn);
        session.state(JobState::Running);
        session.publish(echo(&turn_id, params));
        call(session, &format!("call-{turn_id}"));
        session.answer(&format!("m-{turn_id}"), reply);
        return Ok(SessionPromptResponse { turn: turn_id });
    }
    let (ask, timeout) = other_ask(&prompt, session.secret_asks)
        .unwrap_or_else(|| (ls_approval(&session.cwd), None));
    session.ask(params, (turn, prompter), ask, timeout, holders);
    Ok(SessionPromptResponse { turn: turn_id })
}

fn start_stream(session: &mut FakeSession, turn: Turn, echo: SessionEvent) {
    session.turn = Some(turn);
    session.state(JobState::Running);
    session.publish(echo);
    session.publish(SessionEvent::ProviderRequest);
}

impl super::FakeDaemon {
    /// Advance the prompt "stream" by one event, leaving time to draw it.
    ///
    /// # Panics
    /// If `id` has no turn running.
    pub fn stream(&self, id: &super::UiSessionId, event: StreamPart<'_>) {
        let mut state = self.service.lock();
        let session = state.sessions.get_mut(id.as_str()).expect("a test session");
        let turn = &session.turn.as_ref().expect("a streaming turn").id;
        match event {
            StreamPart::Thought(text) => session.publish(SessionEvent::ThoughtChunk {
                message: MessageId::new(format!("th-{turn}")),
                text: text.to_owned(),
            }),
            StreamPart::Reply(text) => session.say(&format!("m-{turn}"), text),
            StreamPart::React(emoji) => session.bot_call(
                &format!("react-{turn}"),
                "react",
                serde_json::json!({"emoji":emoji}),
                Ok("Done."),
            ),
            StreamPart::Post(status, text) => {
                session.publish(SessionEvent::tool_call(super::ToolCallUpdate {
                    id: super::ToolCallId::new(format!("post-{turn}")),
                    title: Some("message_channel".to_owned()),
                    kind: Some(ToolKind::Other),
                    status: Some(match status {
                        crate::ToolStatus::Pending => ToolStatus::Pending,
                        crate::ToolStatus::Running => ToolStatus::InProgress,
                        crate::ToolStatus::Done => ToolStatus::Completed,
                        crate::ToolStatus::Failed => ToolStatus::Failed,
                        crate::ToolStatus::Cancelled => ToolStatus::Cancelled,
                    }),
                    raw_input: text.map(|text| serde_json::json!({"text": text})),
                    content: None,
                    locations: None,
                    display: None,
                }));
            }
            StreamPart::Tool => session.move_file(&format!("move-{turn}")),
            StreamPart::Tell(to, text) => {
                let call = format!("tell-{}-{turn}", to.0);
                session.tell(&call, "prompt", to, text, Ok(()));
            }
            StreamPart::Surface(call, surface, messages) => session.ui(
                &super::ToolCallId::new(call),
                ToolStatus::Completed,
                surface,
                messages.to_vec(),
                None,
            ),
            StreamPart::Read => session.tool(
                &super::ToolCallId::new(format!("read-{turn}")),
                ("read_file(src/lib.rs)", ToolKind::Read),
                ToolStatus::InProgress,
                Vec::new(),
                super::card(
                    ToolStatus::InProgress,
                    super::ToolFamily::FileCommand,
                    super::ToolHeader::call("read_file", Some("src/lib.rs".into())),
                ),
            ),
            StreamPart::CancelRead => {
                session.cancelled(&super::ToolCallId::new(format!("read-{turn}")));
            }
            StreamPart::Done(text) => session.answered(text, rho_protocol::AnswerStop::EndTurn),
            StreamPart::Failed => session.failed("Interrupted"),
            StreamPart::FailedWith(reason) => session.failed(reason),
            StreamPart::Refused => session.answered("", rho_protocol::AnswerStop::Refusal),
            StreamPart::TokenLimit => session.answered("", rho_protocol::AnswerStop::MaxTokens),
        }
    }
}

/// The event to send in the prompt "stream".
#[derive(Clone, Copy, Debug)]
pub enum StreamPart<'a> {
    /// A reaction the bot sent.
    React(&'a str),
    /// A bot post, with its text on delivery only.
    Post(crate::ToolStatus, Option<&'a str>),
    /// Append to this turn's reasoning.
    Thought(&'a str),
    /// Append to this turn's answer.
    Reply(&'a str),
    /// Begin a file read.
    Read,
    /// Update the earlier read in place.
    CancelRead,
    /// Hand off to a file edit.
    Tool,
    /// Message the session with this id and title.
    Tell((&'a str, &'a str), &'a str),
    /// Show a surface: the call ID, surface ID and A2UI messages.
    Surface(&'a str, &'a str, &'a [serde_json::Value]),
    /// End with the complete answer.
    Done(&'a str),
    /// End without an answer.
    Failed,
    /// The same, as this says why.
    FailedWith(&'a str),
    /// End as the model refuses.
    Refused,
    /// End at the output token limit.
    TokenLimit,
}

/// How long after its turn began a prompt is answered, from
/// `RHO_UI_FAKE_PROMPT_DELAY_MS`: a run of the UI tests with it finds those
/// that take a turn on screen for an answered prompt.
///
/// # Panics
///
/// If it isn't a whole number: the run would test nothing.
fn prompt_delay() -> Option<Duration> {
    let delay = std::env::var("RHO_UI_FAKE_PROMPT_DELAY_MS").ok()?;
    let delay = delay.parse().expect("whole milliseconds");
    Some(Duration::from_millis(delay))
}

/// The refusal of a prompt the fake daemon never runs: "fail", refused
/// outright, and "deleting", as of a session being deleted.
pub(super) fn refused_prompt(prompt: &str) -> Option<RpcError> {
    match prompt {
        "fail" => Some(RpcError::new(
            ErrorCode::InvalidParams,
            "the fake daemon refuses this prompt",
        )),
        "deleting" => Some(RpcError::new(
            ErrorCode::SessionBusy,
            "the session is being deleted",
        )),
        _ => None,
    }
}

/// Starts a background process of a session with the ID it is given.
type StartProcess = fn(&mut FakeSession, String);

/// How a prompt whose turn starts a background process starts it, and its
/// reply: "background" starts a task, `sleep 30`, and "service" a service,
/// `npm run dev`.
fn starts_process(prompt: &str) -> Option<(StartProcess, &'static str)> {
    match prompt {
        "background" => Some((FakeSession::start_background, "Started `sleep 30`.")),
        "service" => Some((FakeSession::start_service, "Started `npm run dev`.")),
        _ => None,
    }
}

/// Tool calls that publish call `id` of a session's turn, or calls `id-0`,
/// `id-1`, and so on.
type Call = fn(&mut FakeSession, &str);

/// The calls and the reply of a prompt whose turn is just those:
/// "pictures" reads an image, "browse" opens a page in the session's
/// browser ([`super::browser`]), "move" moves a file, "sessions" works with
/// another session ([`super::sessions`]), and a prompt starting "paths"
/// reads and edits files its reply names in many ways ([`PATHS`]), or
/// names links ([`LINKS`]), or links one file ([`FILE_LINK`]).
fn one_call(prompt: &str) -> Option<(Call, &'static str)> {
    match prompt {
        "pictures" => Some((FakeSession::read_image, PICTURES)),
        "browse" => Some((super::browser::browse, "The docs are open.")),
        "move" => Some((FakeSession::move_file, "Moved.")),
        "sessions" => Some((FakeSession::sessions_calls, "Fix fold jump is done.")),
        paths if paths.starts_with("paths") => Some((FakeSession::read_and_edit, PATHS)),
        "file link" => Some((FakeSession::read_and_edit, FILE_LINK)),
        links if links.starts_with("links") => Some((FakeSession::read_and_edit, LINKS)),
        _ => None,
    }
}

/// Runs `turn`, one of the daemon's own begun just before a prompt came,
/// to its end: it answers at once.
fn run_own_turn(session: &mut FakeSession, turn: Turn) {
    let id = turn.id.clone();
    let told = "Nothing new from the background.";
    let result = Card::new("Checked · background", told, CardTone::Neutral);
    session.wake(turn, &result, told);
    session.answer(&format!("m-{id}-done"), "Back to you.");
}

fn busy() -> RpcError {
    RpcError::new(
        ErrorCode::SessionBusy,
        "session already has a turn in progress",
    )
}

impl FakeSession {
    /// The fake bot reads a reaction or reply without posting anything.
    pub(super) fn take_about(
        &mut self,
        turn: Turn,
        params: &SessionPromptParams,
        about: Box<rho_protocol::PromptAbout>,
    ) {
        let id = self.begin_own_turn(turn);
        self.left_queue();
        self.publish_with(echo(&id, params), Stamp::Timed(None), None, Some(about));
        self.answered("", rho_protocol::AnswerStop::EndTurn);
    }

    /// The conversation has steer `id`.
    pub(super) fn show_steer(
        &mut self,
        id: &rho_protocol::SteerId,
        content: Vec<ContentBlock>,
        about: Option<Box<rho_protocol::PromptAbout>>,
    ) {
        self.publish_with(
            SessionEvent::UserMessage {
                message: MessageId::new(format!("u-{id}")),
                content,
                steer: Some(id.clone()),
            },
            Stamp::Timed(None),
            None,
            about,
        );
    }

    /// The model answers steer `id`, which says `text`.
    pub(super) fn answer_steer(&mut self, id: &rho_protocol::SteerId, text: &str) {
        if text == "keep going" {
            return;
        }
        if let Some((start, _)) = starts_process(text) {
            start(self, format!("p-{id}"));
        }
        self.answer(&format!("m-{id}"), &format!("steered: {text}"));
    }
}

fn not_steerable() -> RpcError {
    RpcError::new(ErrorCode::NotSteerable, "no model request is taking input")
}

/// The user message a prompt for turn `turn` becomes, with all its content
/// blocks, as the daemon echoes it.
fn echo(turn: &rho_protocol::TurnId, prompt: &SessionPromptParams) -> SessionEvent {
    SessionEvent::UserMessage {
        message: MessageId::new(format!("u-{turn}")),
        content: prompt.content.clone(),
        steer: None,
    }
}

/// Runs `turn` for the prompt "subagent": it starts a subagent in a
/// session of its own, then ends while the subagent runs on.
fn subagent_turn(
    state: &mut State,
    params: &SessionPromptParams,
    turn: Turn,
) -> Result<SessionPromptResponse, RpcError> {
    let id = turn.id.clone();
    delegate(state, params, turn)?;
    state
        .session(&params.session)?
        .answer(&format!("m-{id}"), "Started a subagent.");
    Ok(SessionPromptResponse { turn: id })
}

/// Runs `turn` for the prompt "agents", as a lead splits its work: it
/// starts a subagent, as "subagent" does, and a session on Claude Code,
/// [`AGENTS_SESSION`], then ends while both work on.
fn agents_turn(
    state: &mut State,
    params: &SessionPromptParams,
    turn: Turn,
) -> Result<SessionPromptResponse, RpcError> {
    let id = turn.id.clone();
    delegate(state, params, turn)?;
    let parent = params.session.as_str();
    state
        .start_session(
            Some(parent),
            AGENTS_SESSION,
            AGENTS_SESSION_TITLE,
            Started::Working,
        )
        .run_on(AgentRuntime::ClaudeCli);
    let session = state.session(&params.session)?;
    session.start_through_sessions(
        &format!("sessions-{id}"),
        AGENTS_SESSION,
        AGENTS_SESSION_TITLE,
    );
    session.answer(&format!("m-{id}"), "Split it in two.");
    Ok(SessionPromptResponse { turn: id })
}

/// Starts `turn` in the prompted session, which calls `agent` to run a
/// subagent in a session of its own, "sub-N".
fn delegate(state: &mut State, params: &SessionPromptParams, turn: Turn) -> Result<(), RpcError> {
    let turn_id = turn.id.clone();
    let child = format!("sub-{}", turn.number);
    let run = state.next_turn();
    let engine = state.subagent_engine;
    let session = state.session(&params.session)?;
    let cwd = session.cwd.clone();
    session.turn = Some(turn);
    session.state(JobState::Running);
    session.publish(echo(&turn_id, params));
    let ran = format!("run-{turn_id}");
    session.delegate(&format!("agent-{turn_id}"), &ran, &child);
    session.start_subagent(ran, &child);
    let mut subagent = FakeSession::subagent(&cwd, run);
    if let Some(engine) = engine {
        subagent.run_on(engine);
    }
    subagent.parent = Some(params.session.as_str().to_owned());
    state.sessions.insert(child, subagent);
    Ok(())
}

/// The reply to the prompt "figures": a diagram, one wider than the
/// transcript, a display formula, an inline one, and prices that stay prose.
const FIGURES: &str = r"Here is the connection:

```mermaid
sequenceDiagram
    participant UI as rho-ui
    participant D as daemon
    UI->>D: handshake
    D-->>UI: session events
    Note over UI: draws the transcript
```

A turn, end to end:

```mermaid
flowchart LR
    Prompt --> Daemon --> Model --> Tools --> Approval --> Model2[Model again] --> Reply --> Transcript
```

The roots of $ax^2 + bx + c$ are

$$
x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}
$$

It cost $5 and $10 to run.
";

/// The reply to a prompt starting "paths": files named bare, with a line,
/// as inline code, two of the same name, one that isn't there, and one in
/// a code block.
const PATHS: &str = "Found it. `Fold::height` in src/fold.rs:42 reads the row before the \
    list lays it out, so the first resize uses a stale height. I moved the measure into \
    `src/transcript.rs`, after layout.\n\n\
    Both src/ui/mod.rs and `src/core/mod.rs` export `Fold`, so the fix covers both. I noted it \
    in docs/guide.md; no change to `Cargo.toml`. A test would go in `src/fold_tests.rs`, which \
    doesn't exist yet.\n\n\
    ```sh\ncargo test fold  # src/fold.rs\n```\n";

/// The reply to the prompt "links": a file, a PDF, and web links, one to
/// `localhost` and one to a pull request.
const LINKS: &str = "Fixed in src/fold.rs:42; the numbers are in docs/report.pdf.\n\n\
    - [Kit's menu docs](https://gpui-kit.com/docs/components/menu)\n\
    - [The dev server](http://localhost:5173/) • [GitHub](https://github.com/o/rho) • [GitLab](https://gitlab.com/o/rho)\n\
    - [Merged PR #12](https://github.com/o/rho/pull/12) fixes [#9](https://github.com/o/rho/issues/9) in [a1bc234](https://github.com/o/rho/commit/a1bc234). See the [docs](https://gpui-kit.com/docs).\n";

/// The reply to the prompt "file link": a Markdown link to a file in the
/// session's folder, whose name has a space.
const FILE_LINK: &str = "[Notes on the fold fix, and where it landed](docs/my%20notes.md)";

/// The reply to the prompt "pictures": an image in the session's folder,
/// and one that isn't there.
const PICTURES: &str = "Here is the plot:\n\n![The plot, a square on blue](plot.png)\n\nAnd the chart:\n\n![A missing chart](missing.png)\n";

/// The turn's reply to `answer`.
fn reply(answer: &InputAnswer) -> String {
    let chose = |name: &str, text: &Option<String>| match text {
        Some(text) => format!("you chose {name}: {text}"),
        None => format!("you chose {name}"),
    };
    match answer {
        InputAnswer::AllowOnce => chose("allow_once", &None),
        InputAnswer::AllowForSession => chose("allow_for_session", &None),
        InputAnswer::Deny { reason } => chose("deny", reason),
        InputAnswer::ApprovePlan { feedback, .. } => chose("approve_plan", feedback),
        InputAnswer::KeepPlanning { feedback } => chose("keep_planning", feedback),
        InputAnswer::Answers { answers } => {
            let answers = answers
                .iter()
                .map(|(id, values)| format!("{id}={}", values.join(",")));
            format!("you answered {}", answers.collect::<Vec<_>>().join("; "))
        }
        InputAnswer::Decline => "you declined".to_owned(),
        // Never the value: rho keeps it from the agent.
        InputAnswer::Secret { .. } => "you gave the secret".to_owned(),
        _ => "you chose something else".to_owned(),
    }
}

/// What the prompt `prompt` asks, if it asks something other than to run
/// `ls`: [`super::questions`], with [`super::QUESTION_REASON`] for "questions
/// why", [`super::QUESTION_REASON_AT_LENGTH`] for "questions why at length",
/// a timeout for "questions timeout", [`super::long_questions`] for
/// "questions long", and one whose clock waits, as if
/// behind an older request, for "questions queued"; a plan approval; or,
/// for "secret", where the session's opener shows `secret_asks`,
/// [`super::SECRET_NAME`] of MCP server [`super::SECRET_SERVER`]; or, for
/// "session secret", where it shows `session_secret_asks`,
/// [`super::SESSION_SECRET_NAME`] for the session's commands.
fn other_ask(
    prompt: &str,
    secret_asks: super::SecretAsksShown,
) -> Option<(Ask, Option<InputTimeout>)> {
    let questions = |reason: Option<&str>| {
        Ask::Question(QuestionAsk {
            title: "Set up the tool".to_owned(),
            reason: reason.map(str::to_owned),
            questions: super::questions(),
        })
    };
    match prompt {
        "questions" => Some((questions(None), None)),
        "questions why" => Some((questions(Some(super::QUESTION_REASON)), None)),
        "questions why at length" => {
            Some((questions(Some(super::QUESTION_REASON_AT_LENGTH)), None))
        }
        "questions timeout" => Some((questions(None), Some(lang_timeout()))),
        "questions long" => Some((
            Ask::Question(QuestionAsk {
                title: "Plan the change".to_owned(),
                reason: None,
                questions: super::long_questions(),
            }),
            None,
        )),
        "questions queued" => {
            // Its earliest deadline, which no client counts down to: a
            // minute from now, short of the whole timeout it gets on start.
            let earliest = SystemTime::now() + Duration::from_secs(60);
            let queued = InputTimeout {
                deadline_ms: unix_ms(earliest),
                queued: true,
                ..lang_timeout()
            };
            Some((questions(None), Some(queued)))
        }
        "plan" => Some((
            Ask::PlanApproval(PlanApprovalAsk {
                plan: super::PLAN.to_owned(),
                modes: vec![PermissionMode::AllowEdits, PermissionMode::Auto],
            }),
            None,
        )),
        "secret" if secret_asks.mcp => Some((
            Ask::Secret(SecretAsk {
                server: super::SECRET_SERVER.to_owned(),
                name: super::SECRET_NAME.to_owned(),
                reason: Some("To read the repo's pull requests".to_owned()),
                destination: rho_protocol::SecretDestination::Http {
                    url: "https://api.githubcopilot.com/mcp/".to_owned(),
                },
            }),
            None,
        )),
        "session secret" if secret_asks.session => Some((
            Ask::SessionSecret(SessionSecretAsk::new(
                super::SESSION_SECRET_NAME,
                Some("Exa API key, to store for the exa MCP server".to_owned()),
            )),
            None,
        )),
        _ => None,
    }
}

/// How long a timed question's clock runs, once it starts.
const QUESTION_TIMEOUT: Duration = Duration::from_secs(300);

/// When a timed question started now is answered, Unix time in
/// milliseconds.
pub(super) fn question_deadline_ms() -> u64 {
    unix_ms(SystemTime::now() + QUESTION_TIMEOUT)
}

/// `time` as Unix time in milliseconds.
pub(super) fn unix_ms(time: SystemTime) -> u64 {
    let ms = time
        .duration_since(UNIX_EPOCH)
        .expect("the clock is past 1970")
        .as_millis();
    u64::try_from(ms).expect("a time before 2554")
}

/// The running timeout of the questions about the language.
fn lang_timeout() -> InputTimeout {
    let assumption = "The repo is Rust, so you want Rust".to_owned();
    InputTimeout {
        deadline_ms: question_deadline_ms(),
        queued: false,
        answer: InputAnswer::Answers {
            answers: [("lang".to_owned(), vec!["rust".to_owned()])].into(),
        },
        reason: assumption.clone(),
        assumption: Some(assumption),
    }
}

/// Why rho would refuse `answer` to `ask`: only a secret ask takes a
/// secret, and it takes nothing else but a decline.
fn refusal(ask: &Ask, answer: &InputAnswer) -> Option<String> {
    match (ask, answer) {
        (Ask::Secret(_) | Ask::SessionSecret(_), InputAnswer::Secret { value }) => {
            secret_refusal(ask, value.expose())
        }
        (Ask::Secret(_) | Ask::SessionSecret(_), InputAnswer::Decline) => None,
        (Ask::Secret(_) | Ask::SessionSecret(_), _) => {
            Some("a secret takes a value or a decline".to_owned())
        }
        (_, InputAnswer::Secret { .. }) => Some("only a secret ask takes a secret".to_owned()),
        _ => None,
    }
}

/// Why rho would refuse `value` for secret ask `ask`: it is empty, or, for
/// the session's commands, shorter than rho's `MIN_SECRET_CHARS`, 8. The
/// fake also refuses "refuse" for an MCP server, so a test can make an
/// answer fail.
fn secret_refusal(ask: &Ask, value: &str) -> Option<String> {
    let chars = value.chars().count();
    match ask {
        _ if chars == 0 => Some("a secret must not be empty".to_owned()),
        Ask::Secret(_) if value == "refuse" => {
            Some("the fake daemon refuses this secret".to_owned())
        }
        Ask::SessionSecret(_) if chars < 8 => Some(format!(
            "a secret must be at least 8 characters; this one has {chars}"
        )),
        _ => None,
    }
}

/// The approval a prompt asks for: to run `ls` in `cwd`.
pub(super) fn ls_approval(cwd: &Path) -> Ask {
    Ask::Approval(ApprovalAsk {
        source: ApprovalSource::BuiltInTool {
            name: "bash".to_owned(),
        },
        operation: Operation::RunProcess {
            program: PathBuf::from("ls"),
            args: Vec::new(),
            shell_command: Some("ls".to_owned()),
            cwd: cwd.to_owned(),
        },
        reason: "the fake asks before every command".to_owned(),
    })
}

impl FakeSession {
    /// Closes `request` as `resolution` and runs the turn on with `answer`:
    /// the `ls` call `tool` it asked to run, if it asked, then the reply.
    pub(super) fn go_on(
        &mut self,
        (request, resolution, answer): (&InputRequest, Resolution, &InputAnswer),
        tool: &rho_protocol::ToolCallId,
        turn: &rho_protocol::TurnId,
    ) {
        self.publish(SessionEvent::InputResolved {
            id: request.id,
            resolution,
        });
        self.state(JobState::Running);
        // Only the approval asks for a tool call, `ls`.
        if request.tool_call.is_some() {
            if matches!(answer, InputAnswer::Deny { .. }) {
                self.tool(
                    tool,
                    ("ls", ToolKind::Execute),
                    ToolStatus::Failed,
                    Vec::new(),
                    shell_card("ls", ToolStatus::Failed, None),
                );
            } else {
                let output = "a.rs\nb.rs";
                self.tool(
                    tool,
                    ("ls", ToolKind::Execute),
                    ToolStatus::Completed,
                    vec![shell_output(output)],
                    shell_card("ls", ToolStatus::Completed, Some(output)),
                );
            }
        }
        self.answer(&format!("m-{turn}"), &reply(answer));
    }

    /// Starts `turn` for the prompt `params` from `prompter`, which waits on
    /// `ask`. An approval asks for the turn's tool call, `ls`, which shows
    /// pending. A question for the starter names it as `holders` says.
    pub(super) fn ask(
        &mut self,
        params: &SessionPromptParams,
        (turn, prompter): (Turn, Prompter),
        ask: Ask,
        timeout: Option<InputTimeout>,
        holders: Holders,
    ) {
        let (turn_id, tool) = (turn.id.clone(), turn.tool.clone());
        let runs_ls = matches!(ask, Ask::Approval(_));
        // rho gives the starter a question of the turn it prompted.
        let to_starter = matches!(ask, Ask::Question(_)) && prompter == Prompter::Starter;
        let starter = self.parent.as_deref().filter(|_| to_starter);
        let mut request = InputRequest {
            id: InputRequestId(turn.number),
            ask,
            tool_call: runs_ls.then(|| tool.clone()),
            timeout,
            asker: InputAsker::Turn,
            subagent: None,
            told_starter: false,
            held_by: None,
        };
        if holders == Holders::Named {
            request.set_held_by(starter.map(SessionId::new));
        } else {
            request.told_starter = starter.is_some();
        }
        self.turn = Some(Turn {
            input: Some(request.clone()),
            ..turn
        });
        self.state(JobState::Running);
        self.left_queue();
        let writer = self.messages.writer(&turn_id);
        self.publish_as(echo(&turn_id, params), Stamp::Timed(None), writer);
        if runs_ls {
            self.tool(
                &tool,
                ("ls", ToolKind::Execute),
                ToolStatus::Pending,
                Vec::new(),
                shell_card("ls", ToolStatus::Pending, None),
            );
        }
        self.publish(SessionEvent::InputRequested {
            request: Box::new(request),
        });
        self.state(JobState::WaitingForInput);
    }

    /// Runs the session on `model` from now on, at the nearest level it
    /// takes to the session's, as rho keeps a session's level across a
    /// switch.
    pub(super) fn switch_model(&mut self, model: rho_protocol::ModelRef) {
        let levels: Vec<crate::ReasoningLevel> = reasoning_levels(&model)
            .into_iter()
            .filter_map(crate::ReasoningLevel::from_wire)
            .collect();
        let nearest = crate::ReasoningLevel::from_wire(self.settings.reasoning)
            .and_then(|level| level.nearest_in(&levels));
        if let Some(level) = nearest {
            self.settings.reasoning = level.to_wire();
        }
        self.settings.model = model;
    }

    /// Applies `change` to the session's own settings at once, and tells
    /// clients its options.
    pub(super) fn configure(
        &mut self,
        change: SessionChange,
    ) -> Result<SessionConfigureResponse, RpcError> {
        match change {
            SessionChange::PermissionMode { mode } => self.settings.mode = mode,
            SessionChange::Model { model, .. } => self.switch_model(model),
            SessionChange::Reasoning { level } => self.settings.reasoning = level,
            SessionChange::FastMode { enabled } => self.settings.fast = enabled,
            // rho saves the session it adds a directory to.
            SessionChange::AddDirectory { path } => {
                self.settings.add_directory(path)?;
                self.saved = true;
            }
            // Moving the conversation changes no option, so clients get
            // none: the detach says it moved.
            SessionChange::SelectNode { node } => {
                self.select_node(&node)?;
                return Ok(SessionConfigureResponse {
                    options: self.settings.options(),
                });
            }
            SessionChange::RuntimeOptions { options } => return self.set_runtime_options(options),
            _ => {
                return Err(RpcError::new(
                    ErrorCode::MethodNotFound,
                    "the fake daemon does not serve that session change",
                ))
            }
        }
        let options = self.settings.options();
        self.publish(SessionEvent::OptionsChanged {
            options: Box::new(options.clone()),
        });
        Ok(SessionConfigureResponse { options })
    }
}

/// What a prompt that calls the `ui` tool shows.
#[derive(Clone, Copy)]
enum Shown {
    /// The form, which the call waits on.
    Form,
    /// The gallery, which the call shows without waiting.
    Gallery,
    Sections,
    /// The form, changed, which the call shows without waiting.
    Widened,
}

impl Shown {
    /// What `prompt` shows, if it calls the `ui` tool.
    fn by(prompt: &str) -> Option<Self> {
        match prompt {
            "ui" => Some(Self::Form),
            "gallery" => Some(Self::Gallery),
            "sections" => Some(Self::Sections),
            "widen" => Some(Self::Widened),
            _ => None,
        }
    }
}

impl FakeSession {
    /// Runs `turn` for "figures", from its `echo`: a reply of [`FIGURES`].
    fn figures(&mut self, turn: Turn, echo: SessionEvent) {
        let id = turn.id.clone();
        self.turn = Some(turn);
        self.state(JobState::Running);
        self.publish(echo);
        self.answer(&format!("m-{id}"), FIGURES);
    }

    /// Runs `turn`, which calls the `ui` tool to show `shown`: the form's
    /// call stays in progress until an action comes; any other is done,
    /// and the turn answers at once.
    fn show_surface(&mut self, turn: Turn, echo: SessionEvent, shown: Shown) {
        let (call, id) = (turn.tool.clone(), turn.id.clone());
        self.turn = Some(turn);
        self.state(JobState::Running);
        self.publish(echo);
        match shown {
            Shown::Form => self.ui(
                &call,
                ToolStatus::InProgress,
                surface::FORM_SURFACE,
                surface::form(),
                None,
            ),
            Shown::Gallery => {
                self.ui(
                    &call,
                    ToolStatus::Completed,
                    surface::GALLERY_SURFACE,
                    surface::gallery(TOOL_IMAGE),
                    None,
                );
                self.answer(&format!("m-{id}"), "Here is every component.");
            }
            Shown::Sections => {
                self.ui(
                    &call,
                    ToolStatus::Completed,
                    surface::DETAILS,
                    surface::sections(),
                    None,
                );
                self.answer(&format!("m-{id}"), "Here are the results.");
            }
            Shown::Widened => {
                self.ui(
                    &call,
                    ToolStatus::Completed,
                    surface::FORM_SURFACE,
                    surface::widened(),
                    None,
                );
                self.answer(&format!("m-{id}"), "The form takes more now.");
            }
        }
    }
}

/// The worktree the daemon adds for a session in `cwd`, at the top of its
/// repository, named after it and `suffix` as rho names one. The fake
/// makes nothing on disk; its git reads answer for it (`git.rs`).
pub(super) fn worktree_of(cwd: &Path, suffix: &str) -> SessionWorktree {
    let name = cwd.file_name().unwrap_or_default().to_string_lossy();
    let name = format!("{name}-{suffix}");
    SessionWorktree {
        branch: format!("rho/{name}"),
        // Spelled out, not joined, so it reads the same on Windows.
        path: PathBuf::from(format!("/rho/worktrees/{name}")),
        origin: cwd.to_path_buf(),
    }
}

/// What a `rho/session/new` query asks for besides its params.
#[derive(Default)]
struct Asked {
    mode: Option<PermissionMode>,
    runtime_options: BTreeMap<String, String>,
}

/// Opens "new-N" for `params`, as `rho/session/new` does, with its turns
/// run by `engine`: rho's own loop, as the agent `params` names, or an
/// agent's runtime, as its built-in agent, in the mode and with the
/// options `asked` names.
fn open_session(
    state: &mut State,
    mut params: SessionNewParams,
    engine: AgentRuntime,
    asked: Asked,
) -> Result<SessionNewResponse, RpcError> {
    state.check_bot_folder(&params.cwd)?;
    let model = params.setup.model.take().map(|setup| setup.model);
    if engine == AgentRuntime::Rho
        && model.is_none()
        && state.config.value(CONVERSATION_MODEL).is_none()
    {
        return Err(RpcError::new(
            ErrorCode::ModelRequired,
            "choose a model first: run rho, or open rho-ui",
        ));
    }
    // An agent's runtime signs in itself.
    if engine == AgentRuntime::Rho
        && params.setup.sign_in == SignIn::Required
        && !state.auth.is_signed_in(KEY_AUTH)
    {
        return Err(RpcError::new(
            ErrorCode::SignInRequired,
            format!("sign in to {KEY_AUTH} first"),
        ));
    }
    // rho opens a session in the mode asked for, else the config's; the
    // fake's config says Auto unless it names another.
    let config = match state.config.value("behavior.permission_mode") {
        Some(SettingValue::Text(mode)) => super::runtime_options::mode_named(&mode),
        _ => None,
    };
    state.asked_mode = asked.mode;
    let mode = (state.devin)
        .opening_mode(asked.mode, config)
        .unwrap_or(PermissionMode::Auto);
    if let Some(refusal) = super::runtime_options::refuses_mode(engine, mode) {
        return Err(refusal);
    }
    let takes_dirs = engine == AgentRuntime::Rho
        || (engine == AgentRuntime::ClaudeCli && state.runtimes.claude_delegates());
    if !takes_dirs && !params.setup.additional_directories.is_empty() {
        return Err(RpcError::new(
            ErrorCode::SessionOpenFailed,
            "could not open session: an agent of another runtime takes no added directories",
        ));
    }
    if let Some((_, why)) = state
        .told_to_refuse
        .opens
        .as_ref()
        .filter(|(on, _)| *on == engine)
    {
        return Err(RpcError::new(ErrorCode::SessionOpenFailed, why.clone()));
    }
    let secret_asks = super::SecretAsksShown::of(&params.setup);
    let mut settings = Settings::opened_with(params.setup.additional_directories)?;
    settings.mode = mode;
    if engine != AgentRuntime::Rho {
        settings.runtime_options = asked.runtime_options;
    }
    state.new_sessions += 1;
    state.new_session_environment = Some(params.environment.clone());
    let id = format!("new-{}", state.new_sessions);
    state.worktrees += usize::from(params.worktree);
    let worktree = params
        .worktree
        .then(|| worktree_of(&params.cwd, &format!("{:08}", state.new_sessions)));
    let cwd = worktree
        .as_ref()
        .map_or(&params.cwd, |worktree| &worktree.path);
    let mut session = FakeSession::new(&cwd.to_string_lossy(), None, 0);
    session.saved = false;
    session.created_at = state.next_date();
    session.settings = settings;
    session.hook_trust = Some(hook_trust::of(
        &params.environment,
        state.config.hook_trust(),
    ));
    session.secret_asks = secret_asks;
    session.worktree.clone_from(&worktree);
    session.run_on(engine);
    if let Some(agent) = params.agent {
        // Its workers open there too, as rho saves for such a lead.
        if engine == AgentRuntime::ClaudeCli && agent == crate::LEAD_AGENT {
            session.start_on(engine);
        }
        session.agent = agent;
    }
    if let Some(model) = model.filter(|_| engine == AgentRuntime::Rho) {
        session.settings.model = model;
    }
    let options = session.settings.options();
    state.sessions.insert(id.clone(), session);
    Ok(SessionNewResponse {
        session: SessionId::new(id),
        options,
        worktree,
    })
}

impl Fake {
    pub(super) async fn try_prompt(
        &self,
        params: SessionPromptParams,
        about: Option<&rho_protocol::PromptAbout>,
    ) -> Result<SessionPromptResponse, RpcError> {
        if std::mem::take(&mut self.lock().restart_at_prompt) {
            self.restart_now();
            return Err(RpcError::new(
                ErrorCode::DaemonStopping,
                "the daemon is restarting",
            ));
        }
        let wait = self.lock().answer_holds.of(Answers::Prompts).arrive();
        hold::released(wait).await?;
        self.start_slowly(&params.session).await?;
        let (started, wait) = {
            // One lock from the key's check to its record, so two tries of one
            // prompt can't both start a turn.
            let mut state = self.lock();
            let retain_receipts = state.uploads.is_some() || about.is_some();
            let session = state.session(&params.session)?;
            session.refuse_other_hook_trust(&params.environment)?;
            let again = session
                .last_prompt
                .as_ref()
                .filter(|(key, _)| params.idempotency_key.as_ref() == Some(key))
                .map(|(_, turn)| turn)
                .or_else(|| {
                    session
                        .prompt_receipts
                        .get(params.idempotency_key.as_ref()?)
                });
            if let Some(turn) = again {
                return Ok(SessionPromptResponse { turn: turn.clone() });
            }
            if params
                .idempotency_key
                .as_ref()
                .and_then(|key| session.messages.sent_with(key))
                .is_some()
            {
                return Err(busy());
            }
            session.allow_prompt(&params.content)?;
            session.refuse_prompt_in_handoff()?;
            let started = start_prompt(&mut state, &params, Prompter::Person, about)?;
            let engine = {
                let session = state.session(&params.session)?;
                session.prompts += 1;
                if retain_receipts {
                    if let Some(key) = params.idempotency_key {
                        session.prompt_receipts.insert(key, started.turn.clone());
                    }
                } else {
                    session.last_prompt = params
                        .idempotency_key
                        .map(|key| (key, started.turn.clone()));
                }
                session.engine()
            };
            if engine == AgentRuntime::Antigravity && state.antigravity == Antigravity::Unlisted {
                state.antigravity = Antigravity::Installed;
            }
            if state
                .uploads
                .as_mut()
                .is_some_and(|uploads| std::mem::take(&mut uploads.lose_prompt_reply))
            {
                return Err(RpcError::new(ErrorCode::InternalError, "lost answer"));
            }
            let wait = state.answer_holds.of(Answers::PromptAnswers).arrive();
            (started, wait)
        };
        hold::released(wait).await?;
        if let Some(delay) = prompt_delay() {
            // timing-ok: a slow link, for runs by hand that ask for one
            tokio::time::sleep(delay).await;
        }
        Ok(started)
    }

    /// Stops the turn under way, if it is `only` where that names one.
    pub(super) async fn stop(
        &self,
        params: SessionCancelParams,
        only: Option<rho_protocol::TurnId>,
    ) -> Result<SessionCancelResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::Cancels).arrive();
        hold::released(wait).await?;
        let mut state = self.lock();
        let session = state.session(&params.session)?;
        // A held handoff runs between turns, so no turn runs beside it.
        session.cancel_handoff();
        let meant = |turn: &&mut Turn| only.as_ref().is_none_or(|only| turn.id == *only);
        if let Some(turn) = session.turn.as_mut().filter(meant) {
            let tool = turn.tool.clone();
            let request_was_ls = turn
                .input
                .as_ref()
                .is_some_and(|request| request.tool_call.is_some());
            if let Some(request) = turn.input.take() {
                session.publish(SessionEvent::InputResolved {
                    id: request.id,
                    resolution: Resolution::Withdrawn,
                });
            }
            if request_was_ls {
                session.cancelled(&tool);
            }
            session.end_turn(TurnOutcome::Cancelled, JobState::Cancelled);
        }
        Ok(SessionCancelResponse {})
    }
}

/// The methods rho-ui sends, plus those every `Service` must answer (the
/// handshake hooks, status, stop, restart, and the job list). Every other
/// one answers rho-protocol's default, not served.
#[expect(
    clippy::unused_async_trait_impl,
    reason = "the trait's methods return futures; a scripted answer has nothing to await"
)]
impl Service for Fake {
    fn refused_newer(&self, _: ProtocolVersion) -> RestartCost {
        RestartCost {
            in_progress: 0,
            clients: 0,
        }
    }

    fn hello(&self, _: &ClientInfo) {
        self.lock().hellos += 1;
    }

    fn skewed(&self, _: &ClientInfo, _: &BuildId) -> RestartCost {
        self.lock().skew.unwrap_or(RestartCost {
            in_progress: 0,
            clients: 0,
        })
    }

    async fn status(&self) -> DaemonStatus {
        let (status, wait) = {
            let mut state = self.lock();
            let status = DaemonStatus {
                pid: std::process::id(),
                version: "9.9.9".to_owned(),
                protocol: PROTOCOL_VERSION,
                started_at: 0,
                uptime_secs: 0,
                jobs: 0,
                in_progress: state.in_progress,
                socket: PathBuf::new(),
                credential_store: state.auth.store(),
                upgrade: state.upgrade.clone(),
            };
            (status, state.answer_holds.of(Answers::Statuses).arrive())
        };
        // A daemon stopping meanwhile closes the connection anyway.
        let _ = hold::released(wait).await;
        status
    }

    async fn answer_status(&self) -> DaemonStatusAnswer {
        let clients = self.lock().clients;
        let mut answer = DaemonStatusAnswer::new(self.status().await, clients);
        answer.service = self.lock().service;
        answer
    }

    async fn stop(&self) {
        self.stop_now();
    }

    async fn replace(&self, _: ReplaceParams) -> Result<ReplaceResponse, RpcError> {
        self.end(DaemonEnding::Replace);
        Ok(ReplaceResponse::default())
    }

    fn features(&self) -> BTreeSet<DaemonFeature> {
        let state = self.lock();
        let mut features = BTreeSet::new();
        if state.limits.answer.is_some() {
            features.insert(DaemonFeature::DeviceLimits);
        }
        features.extend(state.guest_features());
        if matches!(state.exports, super::export::Exports::Held) {
            features.insert(DaemonFeature::SessionExport);
        }
        if state.says_how_it_ends {
            features.insert(DaemonFeature::StoppingNotice);
        }
        if state.job_pushes != JobLists::Polled {
            features.insert(DaemonFeature::JobChanges);
        }
        if !state.browsers.none {
            features.insert(DaemonFeature::Browser);
        }
        features.extend(ALWAYS_NAMED);
        if state.keeps_order() {
            features.extend([DaemonFeature::CustomOrder, DaemonFeature::SessionPlace]);
        }
        if let Some(uploads) = &state.uploads {
            features.extend(uploads.names.then_some(DaemonFeature::UploadNames));
            features.extend([
                DaemonFeature::SessionUploads,
                DaemonFeature::PromptRetries,
                DaemonFeature::SteerRetries,
            ]);
        }
        features.extend(state.steers.features());
        if state.started_runtimes == StartedRuntimes::Any {
            features.insert(DaemonFeature::StartedSessionRuntimes);
        }
        if state.started_inheritance == StartedInheritance::Live {
            features.insert(DaemonFeature::StartedSessionsInherit);
        }
        state.runtimes.add_features(&mut features);
        if state.worktree_dir.methods == WorktreeMethods::Served {
            features.insert(DaemonFeature::WorktreeDelete);
        }
        if state.triggers.served() {
            features.extend([
                DaemonFeature::Triggers,
                DaemonFeature::TriggerDailyLimit,
                DaemonFeature::TriggerAgentAndMode,
                DaemonFeature::TriggerOnce,
            ]);
        }
        bot_features(&state, &mut features);
        if state.holders == Holders::Named {
            features.insert(DaemonFeature::HeldQuestions);
        }
        if state.secrets.copies == StoredSecretCopies::Served {
            features.insert(DaemonFeature::StoredMcpSecrets);
        }
        if state.ended_work == super::ended::EndedWork::Kept {
            features.insert(DaemonFeature::EndedBackground);
        }
        state.host.methods.add_features(&mut features);
        if state.host.shells.kept.is_some()
            && features.contains(&DaemonFeature::HostShellForeground)
        {
            features.insert(DaemonFeature::HostKeptShells);
        }
        if state.host.methods != HostMethods::Missing && state.host.check.is_some() {
            features.insert(DaemonFeature::DaemonUpdateCheck);
        }
        if state.host.releases.is_some() {
            features.insert(DaemonFeature::ReleaseChannels);
        }
        if state.devices.methods != DeviceMethods::Missing {
            features.insert(DaemonFeature::Devices);
            features.insert(DaemonFeature::DevicesInBridgeStore);
        }
        if state.devices.methods == DeviceMethods::Served {
            features.insert(DaemonFeature::Push);
        }
        if state.mesh.identity().is_some() {
            features.insert(DaemonFeature::Mesh);
        }
        if state.mesh.updates_grants() {
            features.insert(DaemonFeature::GrantUpdates);
        }
        if state.mesh.joins_once() {
            features.insert(DaemonFeature::JoinOnce);
        }
        if state.shared.methods == super::SharedSettings::Served {
            features.insert(DaemonFeature::SharedSetup);
        }
        if state.mcp_serve.is_some() {
            features.insert(DaemonFeature::McpStatus);
        }
        if state.agent_logins.served() {
            features.insert(DaemonFeature::RuntimeSignIn);
        }
        if state.runtimes != RuntimeMethods::Absent {
            state.devin.add_features(&mut features);
        }
        features
    }

    fn identity(&self) -> Option<rho_protocol::DaemonIdentity> {
        self.lock().mesh.identity()
    }

    fn host(&self) -> &impl rho_protocol::HostService {
        self
    }

    fn ending(&self) -> Option<DaemonEnding> {
        let state = self.lock();
        state
            .says_how_it_ends
            .then(|| state.ending.clone())
            .flatten()
    }

    async fn restart(&self) {
        self.restart_now();
    }

    async fn new_session(&self, params: SessionNewParams) -> Result<SessionNewResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::NewSessions).arrive();
        hold::released(wait).await?;
        open_session(
            &mut self.lock(),
            params,
            AgentRuntime::Rho,
            Asked::default(),
        )
    }

    /// Opens the session on the runtime the query names, as rho #2158
    /// does; a daemon from before runtimes ignores it, as an older rho
    /// reads no `runtime` field, and runs rho's own loop.
    async fn new_session_query(
        &self,
        query: SessionNewQuery,
    ) -> Result<SessionNewResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::NewSessions).arrive();
        hold::released(wait).await?;
        let mut state = self.lock();
        state.asked_runtime = query.runtime;
        let asked = Asked {
            mode: query.permission_mode,
            runtime_options: query.runtime_options,
        };
        let engine = match state.runtimes {
            RuntimeMethods::Listed
            | RuntimeMethods::ClaudeDelegates
            | RuntimeMethods::SwitchesLeads
            | RuntimeMethods::BeforeSwitch => runtimes::opened_on(
                query.runtime,
                query.params.agent.as_deref(),
                &state.agents.runtimes_of(crate::LEAD_AGENT),
                state.antigravity,
                state.claude_missing(&query.params.environment),
            )?,
            // It reads no runtime, and runs rho's own loop.
            RuntimeMethods::Absent => AgentRuntime::Rho,
        };
        open_session(&mut state, query.params, engine, asked)
    }

    async fn fork_session(
        &self,
        params: SessionForkParams,
    ) -> Result<SessionForkResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::Forks).arrive();
        hold::released(wait).await?;
        let mut state = self.lock();
        let parent = state.session(&params.session)?;
        parent.require(SessionCapability::SideChat)?;
        if !parent.saved {
            return Err(RpcError::new(
                ErrorCode::SessionNotFound,
                format!("session {} has saved nothing yet", params.session),
            ));
        }
        if parent.fork_of.is_some() || parent.subagent {
            return Err(RpcError::new(
                ErrorCode::SessionOpenFailed,
                "a fork or a subagent's session can't be forked",
            ));
        }
        let mut fork = parent.fork(params.session.as_str());
        let trust = hook_trust::of(&params.environment, state.config.hook_trust());
        fork.hook_trust = Some(trust);
        let options = fork.settings.options();
        state.forks += 1;
        let id = format!("fork-{}", state.forks);
        state.sessions.insert(id.clone(), fork);
        Ok(SessionForkResponse {
            session: SessionId::new(id),
            options,
        })
    }

    async fn prompt_sent(
        &self,
        params: rho_protocol::SessionPromptSentParams,
    ) -> Result<rho_protocol::SessionPromptSentResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::Receipts).arrive();
        hold::released(wait).await?;
        let mut state = self.lock();
        if let Some(uploads) = &mut state.uploads {
            uploads.looked_up = true;
        }
        let answer = state
            .sessions
            .get(params.session.as_str())
            .and_then(|session| {
                let key = &params.idempotency_key;
                let answer =
                    |turn| SessionPromptAnswer::retry(SessionPromptResponse { turn }, None);
                let ran = session.prompt_receipts.get(key).cloned().map(answer);
                let waits = || Some(answer(session.messages.sent_with(key)?).waiting());
                ran.or_else(waits)
            });
        Ok(rho_protocol::SessionPromptSentResponse::new(answer))
    }

    async fn prompt_session(
        &self,
        params: SessionPromptParams,
    ) -> Result<SessionPromptResponse, RpcError> {
        self.try_prompt(params, None).await
    }

    async fn answer_prompt_query(
        &self,
        query: SessionPromptQuery,
    ) -> Result<SessionPromptAnswer, RpcError> {
        self.prompt_or_queue(query).await
    }

    async fn cancel_session(
        &self,
        params: SessionCancelParams,
    ) -> Result<SessionCancelResponse, RpcError> {
        self.stop(params, None).await
    }

    async fn steer_session_query(
        &self,
        query: SessionSteerQuery,
    ) -> Result<SessionSteerResponse, RpcError> {
        let answer = self.stage_steer(query)?;
        let wait = self.lock().answer_holds.of(Answers::Steers).arrive();
        hold::released(wait).await?;
        Ok(answer)
    }

    async fn unsteer_session(
        &self,
        params: SessionUnsteerParams,
    ) -> Result<SessionUnsteerResponse, RpcError> {
        let mut state = self.lock();
        state.require(&params.session, SessionCapability::Steer)?;
        let Some(turn) = &mut state.session(&params.session)?.turn else {
            return Err(not_steerable());
        };
        let queued = turn.queued.iter().position(|id| *id == params.id);
        let outcome = match queued {
            Some(_) if turn.delivered.contains(&params.id) => UnsteerOutcome::Delivered,
            Some(at) => {
                turn.queued.remove(at);
                UnsteerOutcome::Withdrawn
            }
            None => UnsteerOutcome::NotFound,
        };
        Ok(SessionUnsteerResponse { outcome })
    }

    async fn answer_session(
        &self,
        params: SessionAnswerParams,
    ) -> Result<SessionAnswerResponse, RpcError> {
        if let InputAnswer::Answers { answers } = &params.answer {
            if answers.values().flatten().any(|value| value == "refuse") {
                return Err(RpcError::new(
                    ErrorCode::InvalidParams,
                    "the fake daemon refuses this answer",
                ));
            }
        }
        let mut state = self.lock();
        let work_fails = state.bot.work_fails;
        let session = state.session(&params.session)?;
        let inputs = session.inputs();
        let asked = inputs.iter().find(|request| request.id == params.request);
        if let Some(refused) = asked.and_then(|request| refusal(&request.ask, &params.answer)) {
            return Err(RpcError::new(ErrorCode::InvalidParams, refused));
        }
        let mut bot_asks = session.bot_asks.iter();
        if let Some((_, task)) = bot_asks.find(|(request, _)| request.id == params.request) {
            let task = task.clone();
            let starts = params.answer == InputAnswer::AllowOnce;
            if let Some(why) = work_fails.filter(|_| starts) {
                return Err(failed(why));
            }
            session.answer_bot(params.request, &params.answer);
            if starts {
                state.start_work(&task);
            }
            return Ok(SessionAnswerResponse {});
        }
        let open = session
            .turn
            .as_mut()
            .and_then(|turn| turn.input.take_if(|request| request.id == params.request));
        let (Some(request), Some(turn)) = (open, &session.turn) else {
            return Err(RpcError::new(
                ErrorCode::InputNotOpen,
                "the input request is not open",
            ));
        };
        let (tool, turn_id) = (turn.tool.clone(), turn.id.clone());
        let answered = (&request, Resolution::Answered, &params.answer);
        session.go_on(answered, &tool, &turn_id);
        // The daemon stores an MCP server's secret itself, as
        // `rho/mcp/secret/set` does, and gives the session's commands one
        // of their own.
        match (&request.ask, &params.answer) {
            (Ask::Secret(ask), InputAnswer::Secret { value }) => {
                let slot = (ask.server.clone(), ask.name.clone());
                state.secrets.stored.insert(slot, value.expose().to_owned());
            }
            (Ask::SessionSecret(ask), InputAnswer::Secret { value }) => {
                let value = value.expose().to_owned();
                session.secrets.insert(ask.name.clone(), value);
            }
            _ => {}
        }
        Ok(SessionAnswerResponse {})
    }

    async fn surface_action(
        &self,
        params: SessionSurfaceActionParams,
    ) -> Result<SessionSurfaceActionResponse, RpcError> {
        let mut state = self.lock();
        let session = state.session(&params.session)?;
        let name = params.action["action"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let source = params.action["action"]["sourceComponentId"].clone();
        let shown = params.surface.clone();
        session.surface_actions.push(params);
        if name == surface::REFUSED_EVENT {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                format!("the session has no surface {shown}"),
            ));
        }
        if name == surface::FAILED_EVENT {
            return Err(RpcError::new(
                ErrorCode::InternalError,
                "the fake daemon failed",
            ));
        }
        // The prompt "ui" left its call waiting on the form.
        let waiting = session
            .turn
            .as_ref()
            .filter(|_| shown == surface::FORM_SURFACE)
            .map(|turn| (turn.tool.clone(), turn.id.clone()));
        if let Some((call, turn)) = waiting {
            session.ui(
                &call,
                ToolStatus::Completed,
                surface::FORM_SURFACE,
                surface::form(),
                Some(serde_json::json!({"name":name,"sourceComponentId":source})),
            );
            session.answer(&format!("m-{turn}"), &format!("you sent {name}"));
        }
        Ok(SessionSurfaceActionResponse {})
    }

    async fn hold_session(
        &self,
        params: SessionHoldParams,
    ) -> Result<SessionHoldResponse, RpcError> {
        let mut state = self.lock();
        state.session_holds += 1;
        let session = state.session(&params.session)?;
        let open = session
            .turn
            .as_mut()
            .and_then(|turn| turn.input.as_mut())
            .filter(|request| request.id == params.request);
        let Some(request) = open else {
            return Err(RpcError::new(
                ErrorCode::InputNotOpen,
                "the input request is not open",
            ));
        };
        if request.timeout.take().is_some() {
            session.publish(SessionEvent::InputHeld { id: params.request });
        }
        Ok(SessionHoldResponse {})
    }

    async fn configure_session(
        &self,
        params: SessionConfigureParams,
    ) -> Result<SessionConfigureResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::Configures).arrive();
        hold::released(wait).await?;
        // Some changes wait for turn end. Release the lock so it can end.
        let answered = 'configure: {
            let mut state = self.lock();
            state.allow_change(&params.session, &params.change)?;
            if let SessionChange::PermissionMode { mode }
            | SessionChange::StartedSessionPermissionMode { mode: Some(mode) } = &params.change
            {
                if state.told_to_refuse.mode == Some(*mode) {
                    return Err(RpcError::new(ErrorCode::InvalidParams, "not that mode"));
                }
            }
            if let SessionChange::StartedSessionPermissionMode {
                mode: Some(PermissionMode::Auto),
            } = &params.change
            {
                if !state.config.runs_auto() {
                    return Err(RpcError::new(
                        ErrorCode::InvalidParams,
                        "permission mode auto requires a configured permission-classifier model",
                    ));
                }
            }
            if let SessionChange::StartedSessionRuntime { runtime, model } = &params.change {
                state.check_started_runtime(*runtime, model.as_ref())?;
            }
            let inheritance = state.started_inheritance;
            let session = state.session(&params.session)?;
            let change = match params.change {
                SessionChange::StartedSessionPermissionMode { mode } => StartedChange::Mode(mode),
                SessionChange::StartedSessionModel { model } => StartedChange::Model {
                    runtime: AgentRuntime::Rho,
                    model,
                },
                SessionChange::StartedSessionRuntime { runtime, model } => {
                    StartedChange::Model { runtime, model }
                }
                SessionChange::StartedSessionReasoning { level } => StartedChange::Reasoning(level),
                SessionChange::Model { model, .. }
                    if runtimes::model_runtime(&model) != session.engine() =>
                {
                    break 'configure session.switch_runtime(model)?;
                }
                SessionChange::Model { model, .. } if session.hands_off(&model) => {
                    break 'configure session.hand_off(model);
                }
                change => return session.configure(change),
            };
            let answer = session.change_started(change, inheritance);
            state.update_followers(params.session.as_str());
            answer
        };
        answered.await.unwrap_or_else(|_| {
            Err(RpcError::new(
                ErrorCode::InternalError,
                "the session went before its turn ended",
            ))
        })
    }

    async fn attach_session_query(
        &self,
        query: SessionAttachQuery,
    ) -> Result<(SessionAttachAnswer, Subscription), RpcError> {
        let params = &query.params;
        let wait = self.lock().answer_holds.of(Answers::Attaches).arrive();
        hold::released(wait).await?;
        let mut state = self.lock();
        let runtimes = state.runtimes;
        let trust = hook_trust::of(&params.environment, state.config.hook_trust());
        let folderless = state.folderless.contains(params.session.as_str());
        let session = state.session(&params.session)?;
        // As rho refuses to load it.
        let loaded = session.publishers.iter().any(|client| !client.is_gone());
        if folderless && !loaded {
            return Err(RpcError::new(
                ErrorCode::SessionOpenFailed,
                "its workspace is no longer an accessible directory",
            ));
        }
        // As rho refuses it.
        if session.jobs.is_run() && session.turn.is_some() {
            return Err(RpcError::new(
                ErrorCode::SessionBusy,
                format!("job job-{0} is writing session {0}", params.session),
            ));
        }
        if let Some(refused) = &mut session.refused_attaches {
            *refused += 1;
            return Err(RpcError::new(
                ErrorCode::SessionBusy,
                format!("session {} is busy", params.session),
            ));
        }
        let opens_with = session.hook_trust.unwrap_or(trust);
        if !loaded {
            let cwd = session.cwd.clone();
            let missing = state.hooks_files.missing(&cwd, opens_with);
            // As rho refuses it where nobody would see the warning.
            if let Some(hook) = missing.iter().find(|it| query.unattended && it.may_block) {
                return Err(RpcError::new(
                    ErrorCode::SessionOpenFailed,
                    format!("could not open session: {}", hook.error),
                ));
            }
            state.session(&params.session)?.missing_hooks = missing;
        }
        let session = state.session(&params.session)?;
        session.attaches += 1;
        session.at_restart = super::TurnAtRestart::Kept;
        session.hook_trust = Some(opens_with);
        let (response, follower, subscription) = session.follow(
            self.stream(session.stream_generation),
            params.after.as_ref(),
            query.after_entry.as_ref(),
            (query.window.as_ref(), query.defer_tool_output),
            runtimes,
        );
        session.publishers.push(follower);
        Ok((response, subscription))
    }

    /// Follows a session while a turn of it runs, a subagent's run
    /// included, or a subagent's stays loaded after a turn of its own; any
    /// other counts as unloaded, as does one whose turn a restart cut short:
    /// it replays, then the observe ends.
    async fn observe_session_query(
        &self,
        query: SessionObserveQuery,
    ) -> Result<(SessionAttachAnswer, Subscription), RpcError> {
        let params = &query.params;
        let mut state = self.lock();
        let runtimes = state.runtimes;
        let session = state.session(&params.session)?;
        let cut_short = session.at_restart == super::TurnAtRestart::CutShort;
        let loaded = session.turn.is_some() && !cut_short || session.jobs.is_loaded();
        // A session observed unloaded has no stream: it resumes after a
        // saved entry, or replays whole.
        let after = params.after.as_ref().filter(|_| loaded);
        let (mut response, follower, subscription) = session.follow(
            self.stream(session.stream_generation),
            after,
            query.after_entry.as_ref(),
            (query.window.as_ref(), query.defer_tool_output),
            runtimes,
        );
        if loaded {
            session.publishers.push(follower);
        } else {
            if cut_short {
                response.response.state = JobState::Interrupted;
                response.response.turn = None;
                response.response.turn_elapsed_ms = None;
                response.response.inputs.clear();
            }
            follower.close(DetachReason::NotLoaded);
        }
        let (cwd, trust) = (session.cwd.clone(), session.hook_trust);
        response.missing = match state.hooks_files.observers {
            Observers::Told if loaded => {
                let trust = trust.unwrap_or(crate::HookTrust::Untrusted);
                state.hooks_files.missing(&cwd, trust)
            }
            Observers::Told | Observers::Untold => Vec::new(),
        };
        Ok((response, subscription))
    }

    async fn session_history(
        &self,
        params: SessionHistoryParams,
    ) -> Result<SessionHistoryResponse, RpcError> {
        let (page, wait) = {
            let mut state = self.lock();
            let wait = state.answer_holds.of(Answers::HistoryPages).arrive();
            let session = state.session(&params.session)?;
            let SavedReplay {
                conversation,
                unmarked,
                ..
            } = session.saved_replay();
            let conversation: Vec<StreamEvent> = conversation
                .into_iter()
                .map(|sent| super::deferral::thinned(sent, params.defer_tool_output.as_ref()))
                .collect();
            let page = super::history::page(
                &conversation,
                unmarked.as_ref(),
                &params.through,
                params.max_bytes,
            );
            let page = match params.only {
                Some(HistoryFilter::Messages) => page.map(super::history::messages),
                _ => page,
            };
            (page, wait)
        };
        hold::released(wait).await?;
        if self.lock().on_demand.history == super::HistoryPages::Refused {
            return Err(RpcError::new(
                ErrorCode::InternalError,
                "the session's file could not be read",
            ));
        }
        page
    }

    async fn session_tool_output(
        &self,
        params: SessionToolOutputParams,
    ) -> Result<SessionToolOutputResponse, RpcError> {
        let (found, wait) = {
            let mut state = self.lock();
            state.on_demand.output_reads += 1;
            let wait = state.answer_holds.of(Answers::ToolOutputs).arrive();
            let session = state.session(&params.session)?;
            let found: Vec<_> = params
                .items
                .iter()
                .map(|item| (item.clone(), super::deferral::find(&session.history, item)))
                .collect();
            (found, wait)
        };
        hold::released(wait).await?;
        let outputs = self.lock().on_demand.outputs;
        let gone: Vec<_> = found
            .iter()
            .filter(|(_, content)| content.is_none() || outputs == super::ToolOutputs::Gone)
            .map(|(item, _)| item.clone())
            .collect();
        if outputs == super::ToolOutputs::Failing {
            return Err(RpcError::new(
                ErrorCode::InternalError,
                "the session's file could not be read",
            ));
        }
        if !gone.is_empty() {
            let data = serde_json::to_value(ToolOutputGone::new(gone)).unwrap_or_default();
            return Err(
                RpcError::new(ErrorCode::ToolOutputGone, "the output is gone").with_data(data),
            );
        }
        let items = found
            .into_iter()
            .filter_map(|(item, content)| Some(ToolOutputItem::new(item, content?)))
            .collect();
        Ok(SessionToolOutputResponse::new(items))
    }

    async fn session_background_stop(
        &self,
        params: SessionBackgroundStopParams,
    ) -> Result<SessionBackgroundStopResponse, RpcError> {
        let mut state = self.lock();
        let turn = state.next_turn();
        let session = state.session(&params.session)?;
        let Some(work) = session
            .background
            .iter_mut()
            .find(|work| work.item == params.work && work.status.is_running())
        else {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "could not stop background work: it is not running",
            ));
        };
        work.status = BackgroundStatus::Cancelled;
        let told = format!("`{}` was stopped.", work.title);
        let result = Card::new(
            &format!("Stopped · {}", work.title),
            &told,
            CardTone::Neutral,
        );
        session.report_background();
        if session.turn.is_none() {
            session.wake(turn, &result, &told);
        }
        Ok(SessionBackgroundStopResponse {})
    }

    async fn session_background_ended(
        &self,
        params: SessionBackgroundEndedParams,
    ) -> Result<SessionBackgroundEndedResponse, RpcError> {
        self.lock().ended_background(&params)
    }

    async fn answer_session_background_list(
        &self,
    ) -> Result<SessionBackgroundListAnswer, RpcError> {
        let mut state = self.lock();
        state.background_lists += 1;
        if state.session_lists == SessionLists::Plain {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "this rho daemon does not serve rho/session/background/list",
            ));
        }
        refuse(
            &mut state.failed_job_reads,
            "could not list background work: database is locked",
        )?;
        let sessions = state
            .sessions
            .iter()
            .filter(|(_, session)| !session.background.is_empty())
            .map(|(id, session)| {
                let work = session.background.iter().map(|work| {
                    let awaited = session.awaits(&work.item);
                    ListedBackgroundWork::new(work.clone(), Some(awaited))
                });
                ListedSessionBackground::new(SessionId::new(id.as_str()), work.collect())
            })
            .collect();
        Ok(SessionBackgroundListAnswer::new(sessions))
    }

    async fn refresh_session_commands(
        &self,
        params: rho_protocol::SessionCommandsRefreshParams,
    ) -> Result<rho_protocol::SessionCommandsRefreshResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::CommandReads).arrive();
        hold::released(wait).await?;
        self.lock().refresh_commands(&params)
    }

    async fn session_processes(
        &self,
        params: SessionProcessesParams,
    ) -> Result<SessionProcessesResponse, RpcError> {
        let mut state = self.lock();
        state.process_reads += 1;
        let session = state.session(&params.session)?;
        Ok(session.processes.read(&session.background, &params))
    }

    async fn list_sessions(
        &self,
        params: SessionListParams,
    ) -> Result<SessionListResponse, RpcError> {
        let (answer, wait) = {
            let mut state = self.lock();
            refuse(&mut state.failed_session_lists, SESSIONS_UNREAD)?;
            let answer =
                state
                    .saved_page(params.cursor.as_deref())
                    .map(|page| SessionListResponse {
                        sessions: page
                            .sessions
                            .iter()
                            .map(|(id, session)| summary(id, session))
                            .collect(),
                        next_cursor: page.next_cursor,
                    });
            (
                answer,
                state.answer_holds.of(Answers::SessionLists).arrive(),
            )
        };
        hold::released(wait).await?;
        answer
    }

    async fn list_sessions_detailed(
        &self,
        params: SessionListParams,
    ) -> Result<SessionListDetailedResponse, RpcError> {
        let (answer, wait) = {
            let mut state = self.lock();
            state.detailed_lists += 1;
            if state.session_lists == SessionLists::Plain {
                return Err(RpcError::new(
                    ErrorCode::MethodNotFound,
                    "this rho daemon does not serve rho/session/list_detailed",
                ));
            }
            refuse(&mut state.failed_session_lists, SESSIONS_UNREAD)?;
            let runtimes = state.runtimes;
            // The sessions started on linked machines come on the first
            // page alone.
            let before = state.mesh.before_machine_starters;
            let (remote, by_holder) = match params.cursor {
                None if !before => (state.mesh.remote.clone(), state.mesh.by_holder.clone()),
                None => (state.mesh.remote.clone(), Vec::new()),
                Some(_) => (Vec::new(), Vec::new()),
            };
            let is_first = params.cursor.is_none();
            let keeps_order = state.keeps_order();
            let detailed = |id: &str, session: &FakeSession| {
                let mut row = detailed(id, session, runtimes);
                row.created_at = row.created_at.filter(|_| keeps_order);
                row
            };
            let answer = state.saved_page(params.cursor.as_deref()).map(|page| {
                let saved = state.saved();
                let top = saved
                    .iter()
                    .filter(|(id, _)| is_first && state.top.contains(*id));
                let top = top.map(|(id, session)| detailed(id, session));
                let sessions = page
                    .sessions
                    .iter()
                    .map(|(id, session)| {
                        let mut row = detailed(id, session);
                        let pinned =
                            matches!(row.mark, Some(rho_protocol::SessionMark::Pinned { .. }));
                        if state.left_channel(id, session) && !pinned {
                            row.mark = Some(rho_protocol::SessionMark::Done {
                                at: session.updated_at,
                            });
                        }
                        row
                    })
                    .map(|row| {
                        if before {
                            row.with_started_by_machine(None)
                        } else {
                            row
                        }
                    });
                SessionListDetailedResponse::new(sessions.collect(), page.next_cursor)
                    .with_remote(remote)
                    .with_remote_by_holder(by_holder)
                    .with_top(top.collect())
            });
            (
                answer,
                state.answer_holds.of(Answers::SessionLists).arrive(),
            )
        };
        hold::released(wait).await?;
        answer
    }

    async fn search_sessions(
        &self,
        params: SessionSearchParams,
    ) -> Result<SessionSearchResponse, RpcError> {
        self.lock().search(&params)
    }

    /// Stamps the mark with the time, as rho does, and refuses a kind it
    /// does not know and a session that has saved nothing. A daemon from
    /// before `list_detailed` has no marks.
    async fn mark_session(
        &self,
        params: SessionMarkParams,
    ) -> Result<SessionMarkResponse, RpcError> {
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::SessionChanges)
            .arrive();
        hold::released(wait).await?;
        let mut state = self.lock();
        if state.session_lists == SessionLists::Plain {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "this rho daemon does not serve rho/session/mark",
            ));
        }
        let at = state.mark_time();
        let place = params.place.filter(|_| state.keeps_order());
        let mark = match &params.mark {
            None => None,
            Some(new) => Some(crate::SessionMark::stamp(new, at).ok_or_else(|| {
                RpcError::new(
                    ErrorCode::InvalidParams,
                    "the fake daemon does not know that mark",
                )
            })?),
        };
        let session = state.session(&params.session)?;
        if !session.saved {
            return Err(RpcError::new(
                ErrorCode::SessionNotFound,
                format!("session {} has saved nothing yet", params.session),
            ));
        }
        // A session moved stays pinned since when it was.
        let pinned = |mark: &_| matches!(mark, Some(rho_protocol::SessionMark::Pinned { .. }));
        let moved = place.is_some() && pinned(&session.mark);
        let mark = if moved { session.mark.clone() } else { mark };
        session.remark(mark.clone(), place);
        Ok(SessionMarkResponse::new(mark))
    }

    /// Records the sight while the session is Done, as rho does, never
    /// before its turn's end; the lock's release pushes the changed job.
    async fn see_session(
        &self,
        params: SessionSeenParams,
    ) -> Result<SessionSeenResponse, RpcError> {
        let mut state = self.lock();
        let session = state.session(&params.session)?;
        session.sights += 1;
        let seen = &mut session.seen;
        if let Some(ended) = seen.turn_ended_at_ms.filter(|_| seen.ended_unseen()) {
            seen.seen_at_ms = Some(unix_ms(SystemTime::now()).max(ended));
        }
        Ok(SessionSeenResponse::new(*seen))
    }

    /// Refuses a blank title or one with a control character, as rho does.
    async fn rename_session(
        &self,
        params: SessionRenameParams,
    ) -> Result<SessionRenameResponse, RpcError> {
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::SessionChanges)
            .arrive();
        hold::released(wait).await?;
        let title = params.title.trim();
        if title.is_empty() || title.chars().any(char::is_control) {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "a title must be one line of text",
            ));
        }
        let mut state = self.lock();
        let session = state.session(&params.session)?;
        session.title = Some(title.to_owned());
        session.publish(SessionEvent::TitleChanged {
            title: title.to_owned(),
        });
        Ok(SessionRenameResponse {})
    }

    /// None of its sessions own another: a client asks only whether
    /// `session` is there.
    async fn list_owned_sessions(
        &self,
        params: SessionOwnedParams,
    ) -> Result<SessionOwnedResponse, RpcError> {
        self.lock().session(&params.session)?;
        Ok(SessionOwnedResponse::new(Vec::new(), None))
    }

    async fn delete_session(
        &self,
        params: SessionDeleteParams,
    ) -> Result<SessionDeleteResponse, RpcError> {
        let gate = self.lock().delete_gate.take();
        if let Some((arrived, wait)) = gate {
            let _ = arrived.send(());
            let _ = wait.await;
        }
        let mut state = self.lock();
        let session = state.session(&params.session)?;
        let followed = session.publishers.iter().any(|client| !client.is_gone());
        if params.unless_attached && followed {
            return Err(RpcError::new(
                ErrorCode::SessionInUse,
                "a client is attached to the session",
            ));
        }
        let id = params.session.as_str();
        let forks: Vec<String> = state
            .sessions
            .iter()
            .filter(|(_, session)| session.fork_of.as_deref() == Some(id))
            .map(|(fork, _)| fork.clone())
            .collect();
        for gone in forks.iter().map(String::as_str).chain([id]) {
            state.delete_conversation(gone);
        }
        Ok(SessionDeleteResponse {})
    }

    async fn list_providers(
        &self,
        _: ProviderListParams,
    ) -> Result<ProviderListResponse, RpcError> {
        let mut state = self.lock();
        refuse(
            &mut state.failed_provider_lists,
            "could not load config: expected `=`",
        )?;
        Ok(ProviderListResponse::new(state.providers()))
    }

    async fn list_auths(&self, _: AuthListParams) -> Result<AuthListResponse, RpcError> {
        let (auths, wait) = {
            let mut state = self.lock();
            let mut auths = state.auth.list();
            auths.extend(state.bedrock_profiles());
            (auths, state.answer_holds.of(Answers::AuthLists).arrive())
        };
        hold::released(wait).await?;
        Ok(AuthListResponse { auths })
    }

    async fn save_auth_key(&self, params: AuthKeyParams) -> Result<AuthKeyResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::AuthKeys).arrive();
        hold::released(wait).await?;
        let mut state = self.lock();
        if params.auth == AWS_KEY {
            state.save_bedrock_key(&params.key)?;
            return Ok(AuthKeyResponse::default());
        }
        let saved = state.auth.save_key(&params)?;
        state.signed_in();
        Ok(saved)
    }

    async fn logout_auth(&self, params: AuthLogoutParams) -> Result<AuthLogoutResponse, RpcError> {
        let mut state = self.lock();
        if [AWS_KEY, AWS_LOGIN].contains(&params.auth.as_str()) {
            state.log_out_of_bedrock();
        }
        Ok(state.auth.logout(&params))
    }

    async fn login(
        &self,
        params: AuthLoginParams,
    ) -> Result<(AuthLoginResponse, LoginStream), RpcError> {
        let mut state = self.lock();
        if params.auth == AWS_LOGIN {
            return state.log_in_to_bedrock(params.flow);
        }
        state.auth.login(&params)
    }

    async fn cancel_login(
        &self,
        params: AuthLoginCancelParams,
    ) -> Result<AuthLoginCancelResponse, RpcError> {
        let mut state = self.lock();
        if state.cancel_mcp_login(&params.login) || state.agent_logins.cancel(&params.login) {
            return Ok(AuthLoginCancelResponse {});
        }
        state.auth.cancel_login(&params)
    }

    async fn choose_store(
        &self,
        params: AuthChooseStoreParams,
    ) -> Result<AuthChooseStoreResponse, RpcError> {
        Ok(AuthChooseStoreResponse {
            credential_store: self.lock().auth.choose_store(params.store),
        })
    }

    async fn watch_browser(
        &self,
        params: BrowserWatchParams,
    ) -> Result<(BrowserWatchResponse, BrowserFrames), RpcError> {
        self.lock().watch_browser(params)
    }

    async fn ack_browser_frame(
        &self,
        params: BrowserFrameAckParams,
    ) -> Result<BrowserFrameAckResponse, RpcError> {
        self.lock().ack_browser_frame(&params)
    }

    async fn unwatch_browser(
        &self,
        params: BrowserUnwatchParams,
    ) -> Result<BrowserUnwatchResponse, RpcError> {
        Ok(self.lock().unwatch_browser(&params))
    }

    async fn control_browser(
        &self,
        params: BrowserControlParams,
    ) -> Result<BrowserControlResponse, RpcError> {
        // As rho: a take-over may name the person's viewport, which the
        // tabs take; a hand-back names none, and puts them back at the
        // agent's.
        let (driver, viewport) = match (params.driver, params.viewport) {
            (BrowserControlDriver::User, viewport) => (BrowserDriver::User, viewport),
            (BrowserControlDriver::Agent, None) => (BrowserDriver::Agent, None),
            (BrowserControlDriver::Agent, Some(_)) => {
                return Err(RpcError::new(
                    ErrorCode::InvalidParams,
                    "a hand-back names no viewport",
                ));
            }
            _ => {
                return Err(RpcError::new(
                    ErrorCode::InvalidParams,
                    "an unknown browser driver",
                ));
            }
        };
        let call = BrowserCall::Control(params.driver, params.viewport);
        // As rho, a person's take-over of a browser that isn't running
        // starts it first, the driver unchanged, and answers once it runs.
        if driver == BrowserDriver::User && !self.lock().browser_runs(&params.session)? {
            self.lock()
                .start_browser(&params.session, BrowserState::Starting)?;
            let wait = self.lock().answer_holds.of(Answers::BrowserStarts).arrive();
            hold::released(wait).await?;
            self.lock()
                .start_browser(&params.session, BrowserState::Running)?;
        }
        let mut state = self.lock();
        state.drive_browser(&params.session, call, |browser| {
            browser.driver = driver;
            Ok(())
        })?;
        state.forget_pointer(&params.session);
        let applied = match (driver, viewport) {
            // A take-over without a viewport keeps the tabs' size.
            (BrowserDriver::User, None) => state.viewport_of(params.session.as_str()),
            (_, viewport) => state.size_tabs(&params.session, viewport),
        };
        Ok(BrowserControlResponse::new(applied))
    }

    async fn browser_viewport(
        &self,
        params: BrowserViewportParams,
    ) -> Result<BrowserViewportResponse, RpcError> {
        let (applied, wait) = {
            let mut state = self.lock();
            let call = BrowserCall::Viewport(params.viewport);
            state.drive_browser(&params.session, call, |_| Ok(()))?;
            let applied = state.size_tabs(&params.session, Some(params.viewport));
            (
                applied,
                state.answer_holds.of(Answers::BrowserViewports).arrive(),
            )
        };
        hold::released(wait).await?;
        Ok(BrowserViewportResponse::new(applied))
    }

    async fn browser_input(
        &self,
        params: BrowserInputParams,
    ) -> Result<BrowserInputResponse, RpcError> {
        let call = BrowserCall::Input(params.tab.clone(), params.input.clone());
        let mut state = self.lock();
        state.drive_browser(&params.session, call, |_| Ok(()))?;
        state.cursor_after_input(&params.session, &params.tab, &params.input);
        Ok(BrowserInputResponse::default())
    }

    async fn navigate_browser(
        &self,
        params: BrowserNavigateParams,
    ) -> Result<BrowserNavigateResponse, RpcError> {
        let call = BrowserCall::Navigate(params.tab.clone(), params.to.clone());
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::BrowserActions)
            .arrive();
        hold::released(wait).await?;
        self.lock()
            .drive_browser(&params.session, call, |browser| {
                super::browser::navigate(browser, &params.tab, &params.to)
            })?;
        Ok(BrowserNavigateResponse::default())
    }

    async fn browser_tab(&self, params: BrowserTabParams) -> Result<BrowserTabResponse, RpcError> {
        let call = BrowserCall::Tab(params.action.clone());
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::BrowserActions)
            .arrive();
        hold::released(wait).await?;
        let opened = self
            .lock()
            .drive_browser(&params.session, call, |browser| {
                super::browser::tab(browser, &params.action)
            })?;
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::BrowserTabAnswers)
            .arrive();
        hold::released(wait).await?;
        Ok(BrowserTabResponse::new(opened))
    }

    async fn close_browser(
        &self,
        params: BrowserCloseParams,
    ) -> Result<BrowserCloseResponse, RpcError> {
        self.lock()
            .drive_browser(&params.session, BrowserCall::Close, |browser| {
                browser.tabs.clear();
                browser.current = None;
                Ok(())
            })?;
        Ok(BrowserCloseResponse::default())
    }

    async fn list_session_pull_requests(
        &self,
        params: SessionPullRequestListParams,
    ) -> Result<SessionPullRequestListResponse, RpcError> {
        self.lock().list_pull_requests(&params)
    }

    async fn show_session_pull_request(
        &self,
        params: SessionPullRequestShowParams,
    ) -> Result<SessionPullRequestShowResponse, RpcError> {
        let (answer, wait) = {
            let mut state = self.lock();
            let answer = state.show_pull_request(&params);
            let holds = &mut state.answer_holds;
            (answer, holds.of(Answers::PullRequestShows).arrive())
        };
        hold::released(wait).await?;
        answer
    }

    async fn link_session_pull_request(
        &self,
        params: SessionPullRequestLinkParams,
    ) -> Result<SessionPullRequestLinkResponse, RpcError> {
        self.lock().link_pull_request(&params)
    }

    async fn unlink_session_pull_request(
        &self,
        params: SessionPullRequestUnlinkParams,
    ) -> Result<SessionPullRequestUnlinkResponse, RpcError> {
        self.lock().unlink_pull_request(&params)
    }

    async fn report_session(
        &self,
        params: SessionReportParams,
    ) -> Result<SessionReportResponse, RpcError> {
        let (answer, wait) = {
            let mut state = self.lock();
            state.require(&params.session, SessionCapability::ContextReports)?;
            let answer = state.report(&params);
            (answer, state.answer_holds.of(Answers::Reports).arrive())
        };
        hold::released(wait).await?;
        answer
    }

    async fn session_tree(
        &self,
        params: SessionTreeParams,
    ) -> Result<SessionTreeResponse, RpcError> {
        let (answer, wait) = {
            let mut state = self.lock();
            let answer = state.session_tree(&params);
            (answer, state.answer_holds.of(Answers::Trees).arrive())
        };
        hold::released(wait).await?;
        answer
    }

    async fn preview_session_rewind(
        &self,
        params: SessionRewindPreviewParams,
    ) -> Result<SessionRewindPreviewResponse, RpcError> {
        self.lock().rewind_preview(&params)
    }

    async fn rewind_session(
        &self,
        params: SessionRewindParams,
    ) -> Result<SessionRewindResponse, RpcError> {
        self.lock().rewind(params)
    }

    async fn reload_session_hooks(
        &self,
        params: SessionHooksReloadParams,
    ) -> Result<SessionHooksReloadResponse, RpcError> {
        let mut state = self.lock();
        state.require(&params.session, SessionCapability::Hooks)?;
        state.reload_hooks(&params)
    }

    async fn answer_session_mcp(
        &self,
        params: SessionMcpParams,
    ) -> Result<SessionMcpInventoryAnswer, RpcError> {
        self.lock().mcp_inventory(&params)
    }

    async fn answer_session_mcp_reload(
        &self,
        params: SessionMcpReloadParams,
    ) -> Result<SessionMcpReloadAnswer, RpcError> {
        let mut state = self.lock();
        state.require(&params.session, SessionCapability::McpReload)?;
        state.mcp_reload(&params)
    }

    async fn session_mcp_catalog(
        &self,
        params: SessionMcpCatalogParams,
    ) -> Result<SessionMcpCatalog, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::McpCatalog).arrive();
        hold::released(wait).await?;
        self.lock().mcp_catalog(&params)
    }

    async fn session_mcp_resource(
        &self,
        params: SessionMcpResourceParams,
    ) -> Result<SessionMcpResourceResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::McpReads).arrive();
        hold::released(wait).await?;
        self.lock().mcp_resource(&params)
    }

    async fn session_mcp_complete(
        &self,
        params: SessionMcpCompleteParams,
    ) -> Result<SessionMcpCompleteResponse, RpcError> {
        self.lock().mcp_complete(&params)
    }

    async fn prune_worktrees(
        &self,
        params: WorktreePruneParams,
    ) -> Result<WorktreePruneResponse, RpcError> {
        let mut state = self.lock();
        let worktrees = if params.dry_run {
            state.worktree_dir.reports()
        } else {
            state.worktree_dir.prune()
        };
        Ok(WorktreePruneResponse { worktrees })
    }

    async fn list_runtimes(
        &self,
        params: RuntimeListParams,
    ) -> Result<RuntimeListResponse, RpcError> {
        let (listed, wait) = {
            let mut state = self.lock();
            state.path_refreshes += usize::from(params.refresh_path);
            let listed = state.list_runtimes(&params.environment);
            let wait = state.answer_holds.of(Answers::RuntimeLists).arrive();
            (listed, wait)
        };
        hold::released(wait).await?;
        listed
    }

    async fn list_jobs(&self) -> JobListResponse {
        let wait = self.lock().answer_holds.of(Answers::JobLists).arrive();
        // Its connection is closing if the daemon stopped meanwhile.
        let _ = hold::released(wait).await;
        let mut state = self.lock();
        state.job_lists += 1;
        job_list(&state)
    }

    async fn watch_jobs(&self) -> Option<JobWatch> {
        let wait = self.lock().answer_holds.of(Answers::JobLists).arrive();
        let _ = hold::released(wait).await;
        let mut state = self.lock();
        if state.job_pushes == JobLists::Polled {
            return None;
        }
        state.job_lists += 1;
        Some(
            JobWatch::built(self.jobs.subscribe())
                .with_remote_sessions(self.sessions_changed.subscribe()),
        )
    }
}

/// The ID of session `session`'s job at `place` among its jobs.
fn job_id(session: &str, place: usize) -> JobId {
    JobId::new(match place {
        0 => format!("job-{session}"),
        later => format!("job-{session}-{later}"),
    })
}

/// When a session's job at `place` was made: a client lists the oldest
/// first.
fn created_at(place: usize) -> u64 {
    u64::try_from(place).unwrap_or(u64::MAX)
}

/// The job list `state` makes: a job for each session, then the runs no
/// session writes. A child's job says what it is to its parent, with the
/// agent it runs as, and a session's its agent, unless the daemon is from
/// before 3.10.
pub(super) fn job_list(state: &State) -> JobListResponse {
    let child = |session: &FakeSession| {
        session.parent.as_ref()?;
        if state.runtimes == RuntimeMethods::Absent {
            return None;
        }
        let role = if session.subagent {
            ChildRole::Delegated
        } else {
            ChildRole::Started
        };
        let child = ChildInfo::new(role).running_as(session.agent.clone(), session.engine());
        Some(match &session.title {
            Some(title) => child.titled(title.clone()),
            None => child,
        })
    };
    let listed = (state.sessions.iter()).filter(|(id, _)| !state.unlisted.contains(*id));
    let is_cut_short = |session: &FakeSession| session.at_restart == super::TurnAtRestart::CutShort;
    // rho follows a subagent's run only while it is under way.
    let is_followed = |session: &FakeSession| {
        !is_cut_short(session) && (!session.jobs.is_run() || session.state.in_progress())
    };
    let agent = |session: &FakeSession, kind| {
        let names = kind == JobKind::Session && state.runtimes != RuntimeMethods::Absent;
        names.then(|| session.agent.clone())
    };
    let last = |id: &str, session: &FakeSession| JobSummary {
        id: job_id(id, session.jobs.place()),
        kind: session.jobs.kind(),
        state: if is_cut_short(session) {
            JobState::Interrupted
        } else {
            session.state
        },
        workspace: session.cwd.clone(),
        // A session another started runs under that session's job.
        parent: session.parent.as_ref().map(|p| job_id(p, 0)),
        parent_address: session.parent_address.clone(),
        started_by_machine: (!state.mesh.before_machine_starters)
            .then(|| session.started_by_machine.clone())
            .flatten(),
        bot_channel: session.bot_channel.clone(),
        grant: None,
        grant_limit: None,
        session: Some(SessionId::new(id)),
        run: None,
        workflow_run: None,
        result_pending: false,
        created_at: created_at(session.jobs.place()),
        updated_at: session.state_changed.unwrap_or(session.updated_at),
        error: None,
        queue: session.queue,
        title: None,
        agent: agent(session, session.jobs.kind()),
        engine: None,
        worktree: session.worktree.clone(),
        worktree_stale: false,
        child: child(session),
        seen: session.seen,
        prompted_by: session.prompted_by.filter(|_| !session.jobs.is_run()),
        waiting: None,
        live: is_followed(session).then(|| JobLive {
            title: session.title.clone(),
            model: session.settings.model.clone(),
            turn_elapsed_ms: session.turn.as_ref().map(Turn::elapsed_ms),
            usage: None,
            activity: (state.job_pushes == JobLists::Pushed && !session.jobs.is_run()).then(|| {
                // rho counts the turns it started in other sessions.
                let awaits_turn = state.sessions.values().any(|other| {
                    !other.subagent && other.parent.as_deref() == Some(id) && other.turn.is_some()
                });
                if awaits_turn {
                    SessionActivity::Active
                } else {
                    session.activity()
                }
            }),
            inputs: session.inputs(),
        }),
    };
    let mut jobs = Vec::new();
    for (id, session) in listed {
        let last = last(id, session);
        jobs.extend(session.jobs.resting().iter().map(|job| JobSummary {
            id: job_id(id, job.place),
            kind: job.kind,
            agent: agent(session, job.kind),
            state: job.state,
            created_at: created_at(job.place),
            updated_at: job.changed,
            live: None,
            prompted_by: None,
            seen: rho_protocol::SessionSeen::default(),
            ..last.clone()
        }));
        jobs.push(last);
    }
    jobs.extend(state.extra_jobs.iter().cloned());
    JobListResponse { jobs }
}

/// [`job_list`] as of now.
pub(super) fn built_jobs(state: &State) -> BuiltJobs {
    BuiltJobs::new(job_list(state), SystemTime::now())
}

/// The fake daemon's state, locked. Unlocking it publishes the job list
/// again when the change made it another, as rho does, though not for a
/// turn's time alone, which rho sends every half second.
pub(super) struct Locked<'a> {
    state: MutexGuard<'a, State>,
    jobs: &'a tokio::sync::watch::Sender<Arc<BuiltJobs>>,
}

impl Deref for Locked<'_> {
    type Target = State;

    fn deref(&self) -> &State {
        &self.state
    }
}

impl DerefMut for Locked<'_> {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.state
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        let list = built_jobs(&self.state);
        // A list whose time alone moved is kept for the next follower's
        // answer, and wakes none of those following.
        self.jobs.send_if_modified(|published| {
            let moved = !same_but_time(&published.list, &list.list);
            *published = Arc::new(list);
            moved
        });
    }
}

/// Whether job lists `a` and `b` differ in no more than how long each turn
/// under way has run.
fn same_but_time(a: &JobListResponse, b: &JobListResponse) -> bool {
    let timeless = |job: &JobSummary| {
        let mut job = job.clone();
        if let Some(live) = &mut job.live {
            live.turn_elapsed_ms = None;
        }
        job
    };
    a.jobs.len() == b.jobs.len()
        && a.jobs
            .iter()
            .zip(&b.jobs)
            .all(|(a, b)| a == b || timeless(a) == timeless(b))
}

/// No settings: every `rho/config/*` method answers rho-protocol's default,
/// not served.
/// rho's own settings; see `config.rs`.
#[expect(
    clippy::unused_async_trait_impl,
    reason = "the trait's methods return futures; a scripted answer has nothing to await"
)]
impl SettingsService for Fake {
    async fn setup_provider(
        &self,
        params: rho_protocol::ProviderSetupParams,
    ) -> Result<(rho_protocol::ProviderSetupResponse, Option<LoginStream>), RpcError> {
        if params.key.is_some() {
            let wait = self.lock().answer_holds.of(Answers::AuthKeys).arrive();
            hold::released(wait).await?;
        }
        self.lock().set_up_provider(params)
    }

    async fn place_session(
        &self,
        params: rho_protocol::SessionPlaceParams,
    ) -> Result<rho_protocol::SessionPlaceResponse, RpcError> {
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::SessionChanges)
            .arrive();
        hold::released(wait).await?;
        let mut state = self.lock();
        if !state.keeps_order() {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "this rho daemon does not serve rho/session/place",
            ));
        }
        let session = state.session(&params.session)?;
        let mark = session.mark.clone();
        session.remark(mark, Some(params.place));
        Ok(rho_protocol::SessionPlaceResponse::default())
    }

    async fn inherit_started_sessions(
        &self,
        params: rho_protocol::SessionStartedInheritParams,
    ) -> Result<rho_protocol::SessionStartedInheritResponse, RpcError> {
        if self.lock().started_inheritance == StartedInheritance::Before {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                rho_protocol::methods::SESSION_STARTED_INHERIT,
            ));
        }
        let wait = self.lock().answer_holds.of(Answers::Configures).arrive();
        hold::released(wait).await?;
        self.lock().inherit_started(&params.session)?;
        Ok(rho_protocol::SessionStartedInheritResponse {})
    }

    async fn read_usage_history(
        &self,
        params: rho_protocol::UsageHistoryReadParams,
    ) -> Result<rho_protocol::UsageHistoryReadResponse, RpcError> {
        let (answer, wait) = {
            let mut state = self.lock();
            (
                state.usage.read(params.period),
                state.answer_holds.of(Answers::Usage).arrive(),
            )
        };
        hold::released(wait).await?;
        answer
    }

    async fn read_device_limits_query(
        &self,
        params: rho_protocol::LimitsReadParams,
    ) -> Result<rho_protocol::LimitsReadResponse, RpcError> {
        if !params.include_direct {
            return Err(RpcError::new(ErrorCode::LocalOnly, "limits are local only"));
        }
        self.read_limits(params, None).await
    }

    async fn read_limits(
        &self,
        params: rho_protocol::LimitsReadParams,
        _: Option<rho_protocol::ClientEnvironment>,
    ) -> Result<rho_protocol::LimitsReadResponse, RpcError> {
        let (answer, wait) = {
            let mut state = self.lock();
            (
                state.limits.read(params),
                state.answer_holds.of(Answers::Limits).arrive(),
            )
        };
        hold::released(wait).await?;
        answer
    }

    async fn shared_get(
        &self,
        _: SharedGetParams,
    ) -> Result<(SharedSetup, tokio::sync::watch::Receiver<()>), RpcError> {
        let wait = self.lock().answer_holds.of(Answers::SharedReads).arrive();
        hold::released(wait).await?;
        let read = self.lock().shared_get();
        let wait = {
            let mut service = self.lock();
            service.answer_holds.of(Answers::SharedReadAnswers).arrive()
        };
        hold::released(wait).await?;
        read
    }

    async fn shared_start(&self, _: SharedStartParams) -> Result<SharedSetup, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::SharedStarts).arrive();
        hold::released(wait).await?;
        self.lock().shared_start()
    }

    async fn shared_stop(&self, params: SharedStopParams) -> Result<SharedStopResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::SharedStops).arrive();
        hold::released(wait).await?;
        self.lock().shared_stop(params)
    }

    async fn shared_set(&self, params: SharedSetParams) -> Result<SharedItem, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::SharedWrites).arrive();
        hold::released(wait).await?;
        self.lock().shared_set(params)
    }

    async fn shared_follow(&self, params: SharedFollowParams) -> Result<SharedItem, RpcError> {
        self.lock().shared_follow(params)
    }

    async fn shared_only_here(&self, params: SharedOnlyHereParams) -> Result<SharedItem, RpcError> {
        self.lock().shared_only_here(params)
    }

    async fn answer_config_schema(&self) -> Result<ConfigSchemaAnswer, RpcError> {
        Ok(self.lock().config.schema())
    }

    async fn get_config(&self, params: ConfigGetParams) -> Result<ConfigWatch, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::ConfigReads).arrive();
        hold::released(wait).await?;
        self.lock().config.watch(&params.namespace)
    }

    async fn set_config(&self, params: ConfigSetParams) -> Result<ConfigSetResponse, RpcError> {
        self.lock().config.set(params)
    }

    async fn get_config_table(
        &self,
        params: ConfigTableGetParams,
    ) -> Result<ConfigTableGetResponse, RpcError> {
        let mut state = self.lock();
        if let Some(why) = &state.config_files.unreadable {
            return Err(RpcError::new(ErrorCode::InvalidParams, why.clone()));
        }
        Ok(state.config_files.get_table(params.table))
    }

    async fn set_config_table(
        &self,
        params: ConfigTableSetParams,
    ) -> Result<ConfigTableSetResponse, RpcError> {
        self.entry_write().await?;
        let revision = self.lock().config_files.set_table(params)?;
        Ok(ConfigTableSetResponse::new(revision))
    }

    async fn read_hooks_file(
        &self,
        _: HooksFileGetParams,
    ) -> Result<HooksFileGetResponse, RpcError> {
        Ok(self.lock().hooks_files.get_user_file())
    }

    async fn write_hooks_file(
        &self,
        params: HooksFileSetParams,
    ) -> Result<HooksFileSetResponse, RpcError> {
        let revision = self.lock().hooks_files.set_user_file(params)?;
        Ok(HooksFileSetResponse::new(revision))
    }

    async fn read_hooks_config(
        &self,
        params: HooksConfigGetParams,
    ) -> Result<HooksConfigGetResponse, RpcError> {
        self.lock().hooks_files.get_config(&params.scope)
    }

    async fn write_hooks_config(
        &self,
        params: HooksConfigSetParams,
    ) -> Result<HooksConfigSetResponse, RpcError> {
        self.entry_write().await?;
        let revision = self.lock().hooks_files.set_config(&params)?;
        Ok(HooksConfigSetResponse::new(revision))
    }

    async fn set_hooks_trust(
        &self,
        params: rho_protocol::HooksTrustSetParams,
    ) -> Result<rho_protocol::HooksTrustSetResponse, RpcError> {
        let trusted = SettingValue::Bool(params.trusted);
        self.lock().config.edit(crate::HookTrust::SETTING, trusted);
        Ok(rho_protocol::HooksTrustSetResponse::default())
    }

    async fn read_instructions_file(
        &self,
        _: rho_protocol::InstructionsFileGetParams,
    ) -> Result<rho_protocol::InstructionsFileGetResponse, RpcError> {
        self.lock().global_files.get_instructions()
    }

    async fn write_instructions_file(
        &self,
        params: rho_protocol::InstructionsFileSetParams,
    ) -> Result<rho_protocol::InstructionsFileSetResponse, RpcError> {
        self.global_file_write().await?;
        self.lock().global_files.set_instructions(params)
    }

    async fn list_prompt_templates(
        &self,
        params: rho_protocol::PromptTemplatesListParams,
    ) -> Result<rho_protocol::PromptTemplatesListResponse, RpcError> {
        self.lock().global_files.list_templates(&params)
    }

    async fn write_prompt_template_file(
        &self,
        params: rho_protocol::PromptTemplatesFileSetParams,
    ) -> Result<rho_protocol::PromptTemplatesFileSetResponse, RpcError> {
        self.global_file_write().await?;
        self.lock().global_files.set_template(params)
    }

    async fn delete_prompt_template_file(
        &self,
        params: rho_protocol::PromptTemplatesFileDeleteParams,
    ) -> Result<rho_protocol::PromptTemplatesFileDeleteResponse, RpcError> {
        self.global_file_write().await?;
        self.lock().global_files.delete_template(&params)
    }

    async fn list_model_prompts(
        &self,
        _: rho_protocol::ModelPromptsListParams,
    ) -> Result<rho_protocol::ModelPromptsListResponse, RpcError> {
        self.lock().global_files.list_model_prompts()
    }

    async fn write_model_prompt_file(
        &self,
        params: rho_protocol::ModelPromptsFileSetParams,
    ) -> Result<rho_protocol::ModelPromptsFileSetResponse, RpcError> {
        self.global_file_write().await?;
        self.lock().global_files.set_model_prompt(params)
    }

    async fn delete_model_prompt_file(
        &self,
        params: rho_protocol::ModelPromptsFileDeleteParams,
    ) -> Result<rho_protocol::ModelPromptsFileDeleteResponse, RpcError> {
        self.global_file_write().await?;
        self.lock().global_files.delete_model_prompt(&params)
    }

    async fn list_skills(
        &self,
        params: rho_protocol::SkillsListParams,
    ) -> Result<rho_protocol::SkillsListResponse, RpcError> {
        self.lock().skills.list(&params)
    }

    async fn read_skill_file(
        &self,
        params: rho_protocol::SkillsFileGetParams,
    ) -> Result<rho_protocol::SkillsFileGetResponse, RpcError> {
        self.lock().skills.get(&params)
    }

    async fn write_skill_file(
        &self,
        params: rho_protocol::SkillsFileSetParams,
    ) -> Result<rho_protocol::SkillsFileSetResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::SkillWrites).arrive();
        hold::released(wait).await?;
        self.lock().skills.set(params)
    }

    async fn delete_skill(
        &self,
        params: rho_protocol::SkillsDeleteParams,
    ) -> Result<rho_protocol::SkillsDeleteResponse, RpcError> {
        let deleted = self.lock().skills.delete(&params);
        let wait = self.lock().answer_holds.of(Answers::SkillDeletes).arrive();
        hold::released(wait).await?;
        deleted
    }

    async fn list_models(&self, _: ModelListParams) -> Result<ModelWatch, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::ModelLists).arrive();
        hold::released(wait).await?;
        let mut state = self.lock();
        refuse(
            &mut state.model_refresh.failed_lists,
            "models.json: permission denied",
        )?;
        Ok(ModelWatch::new(state.models.subscribe()))
    }

    async fn refresh_models(
        &self,
        _: rho_protocol::ModelRefreshParams,
    ) -> Result<rho_protocol::ModelRefreshResponse, RpcError> {
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::ModelRefreshes)
            .arrive();
        hold::released(wait).await?;
        Ok(self.lock().refresh_models())
    }

    async fn list_mcp_servers(&self, params: McpListParams) -> Result<McpListResponse, RpcError> {
        self.lock().configured_mcp(&params)
    }

    async fn list_hooks(&self, params: HooksListParams) -> Result<HooksListResponse, RpcError> {
        self.lock().configured_hooks(&params)
    }

    async fn list_agents(
        &self,
        params: rho_protocol::AgentsListParams,
    ) -> Result<rho_protocol::AgentsListResponse, RpcError> {
        self.lock().agents_list(&params)
    }

    async fn set_agent_model(
        &self,
        params: rho_protocol::AgentsModelSetParams,
    ) -> Result<rho_protocol::AgentsModelSetResponse, RpcError> {
        self.lock().agents_model_set(&params)
    }

    async fn read_agent_file(
        &self,
        params: rho_protocol::AgentsFileGetParams,
    ) -> Result<rho_protocol::AgentsFileGetResponse, RpcError> {
        self.lock().agents_file_get(&params)
    }

    async fn write_agent_file(
        &self,
        params: rho_protocol::AgentsFileSetParams,
    ) -> Result<rho_protocol::AgentsFileSetResponse, RpcError> {
        self.lock().agents_file_set(&params)
    }

    async fn delete_agent_file(
        &self,
        params: rho_protocol::AgentsFileDeleteParams,
    ) -> Result<rho_protocol::AgentsFileDeleteResponse, RpcError> {
        self.lock().agents_file_delete(&params)
    }

    async fn list_extensions(
        &self,
        params: rho_protocol::ExtensionsListParams,
    ) -> Result<rho_protocol::ExtensionsListResponse, RpcError> {
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::ExtensionLists)
            .arrive();
        hold::released(wait).await?;
        self.lock().extensions_list(&params)
    }

    async fn prepare_extension(
        &self,
        params: rho_protocol::ExtensionsPrepareParams,
    ) -> Result<rho_protocol::ExtensionsPrepareResponse, RpcError> {
        self.lock().extensions_prepare(&params)
    }

    async fn apply_extension(
        &self,
        params: rho_protocol::ExtensionsApplyParams,
    ) -> Result<rho_protocol::ExtensionsListResponse, RpcError> {
        self.entry_write().await?;
        self.lock().extensions_apply(&params)
    }

    async fn set_extension_enabled(
        &self,
        params: rho_protocol::ExtensionsSetEnabledParams,
    ) -> Result<rho_protocol::ExtensionsListResponse, RpcError> {
        self.lock().extensions_set_enabled(&params)
    }

    async fn set_extension_setting(
        &self,
        params: rho_protocol::ExtensionsSetSettingParams,
    ) -> Result<rho_protocol::ExtensionsListResponse, RpcError> {
        self.entry_write().await?;
        self.lock().extensions_set_setting(params)
    }

    async fn list_plugins(
        &self,
        params: PluginsListParams,
    ) -> Result<PluginsListResponse, RpcError> {
        self.lock().plugins_list(&params)
    }

    async fn install_plugin(
        &self,
        params: PluginsInstallParams,
    ) -> Result<PluginsInstallResponse, RpcError> {
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::PluginInstalls)
            .arrive();
        hold::released(wait).await?;
        self.lock().plugins_install(&params)
    }

    async fn update_plugins(
        &self,
        params: PluginsUpdateParams,
    ) -> Result<PluginsUpdateResponse, RpcError> {
        self.lock().plugins_update(&params)
    }

    async fn set_plugin_enabled(
        &self,
        params: PluginsSetEnabledParams,
    ) -> Result<PluginsSetEnabledResponse, RpcError> {
        self.lock().plugins_set_enabled(&params)
    }

    async fn remove_plugin(
        &self,
        params: PluginsRemoveParams,
    ) -> Result<PluginsRemoveResponse, RpcError> {
        self.lock().plugins_remove(&params)
    }

    async fn sync_recipient(
        &self,
        _: SyncRecipientParams,
    ) -> Result<SyncRecipientResponse, RpcError> {
        Ok(SyncRecipientResponse::new(self.lock().secrets.recipient()))
    }

    async fn sync_export(&self, params: SyncExportParams) -> Result<SyncExportResponse, RpcError> {
        let mut guard = self.lock();
        let state = &mut *guard;
        state.secrets.export(&state.auth, params)
    }

    async fn sync_compare(
        &self,
        params: SyncCompareParams,
    ) -> Result<SyncCompareResponse, RpcError> {
        let mut guard = self.lock();
        let state = &mut *guard;
        state.secrets.compare(&state.auth, &params.sealed)
    }

    async fn sync_import_keys(
        &self,
        params: SyncImportKeysParams,
    ) -> Result<SyncImportKeysResponse, RpcError> {
        let mut guard = self.lock();
        let state = &mut *guard;
        state.secrets.import_keys(&mut state.auth, &params)
    }

    async fn sync_status(&self, params: SyncStatusParams) -> Result<SyncStatusResponse, RpcError> {
        let state = self.lock();
        state.secrets.status(&state.auth, &params.sync)
    }

    async fn sync_revert(&self, params: SyncRevertParams) -> Result<SyncRevertResponse, RpcError> {
        let mut guard = self.lock();
        let state = &mut *guard;
        state.secrets.revert(&mut state.auth, params)
    }

    async fn sync_discard(
        &self,
        params: SyncDiscardParams,
    ) -> Result<SyncDiscardResponse, RpcError> {
        self.lock().secrets.discard(&params.sync)?;
        Ok(SyncDiscardResponse::default())
    }

    async fn mcp_secret_status(
        &self,
        params: rho_protocol::McpSecretStatusParams,
    ) -> Result<rho_protocol::McpSecretStatusResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::McpKeyChecks).arrive();
        hold::released(wait).await?;
        let stored = self
            .lock()
            .secrets
            .stored
            .contains_key(&(params.server, params.name));
        Ok(rho_protocol::McpSecretStatusResponse::new(stored))
    }

    async fn mcp_secret_set(
        &self,
        params: McpSecretSetParams,
    ) -> Result<McpSecretSetResponse, RpcError> {
        self.mcp_write(|state| state.set_mcp_secret(params)).await?;
        Ok(McpSecretSetResponse::default())
    }

    async fn mcp_secret_delete(
        &self,
        params: McpSecretDeleteParams,
    ) -> Result<McpSecretDeleteResponse, RpcError> {
        let deleted = self
            .mcp_write(|state| Ok(state.delete_mcp_secret(params)))
            .await?;
        Ok(McpSecretDeleteResponse::new(deleted))
    }

    async fn mcp_probe(&self, params: McpProbeParams) -> Result<McpProbeResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::McpProbes).arrive();
        hold::released(wait).await?;
        self.lock().probe_mcp(params)
    }

    async fn mcp_login(
        &self,
        params: McpLoginParams,
    ) -> Result<(McpLoginResponse, LoginStream), RpcError> {
        let (started, wait) = {
            let mut state = self.lock();
            let started = state.mcp_login(&params);
            (started, state.answer_holds.of(Answers::McpLogins).arrive())
        };
        hold::released(wait).await?;
        started
    }

    async fn complete_mcp_login(
        &self,
        params: McpLoginCompleteParams,
    ) -> Result<McpLoginCompleteResponse, RpcError> {
        self.lock().complete_mcp_login(&params)
    }

    async fn mcp_config_get(
        &self,
        _: McpConfigGetParams,
    ) -> Result<McpConfigGetResponse, RpcError> {
        Ok(self.lock().secrets.mcp_config())
    }

    async fn mcp_config_set(
        &self,
        params: McpConfigSetParams,
    ) -> Result<McpConfigSetResponse, RpcError> {
        self.entry_write().await?;
        let revision = self
            .mcp_write(|state| state.secrets.set_mcp(params))
            .await?;
        Ok(McpConfigSetResponse::new(revision))
    }
}

fn bot_features(state: &super::State, features: &mut BTreeSet<DaemonFeature>) {
    if state.bot.methods == BotMethods::Multiple {
        features.extend([DaemonFeature::MultipleBots, DaemonFeature::BotLook]);
        if state.bot.pictures {
            features.insert(DaemonFeature::BotDiscordPicture);
        }
    }
    if state.bot.methods != BotMethods::Missing {
        features.insert(DaemonFeature::Bot);
    }
    if !matches!(state.bot.methods, BotMethods::Missing | BotMethods::Alone) {
        features.insert(DaemonFeature::LinkedBot);
    }
}
