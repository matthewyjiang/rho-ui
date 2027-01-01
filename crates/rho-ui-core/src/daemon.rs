//! A connection to the rho daemon and the requests the UI sends it. One
//! connection follows many sessions.
//!
//! ```ignore
//! let home = platform::rho_home().expect("a rho home");
//! let target = DaemonTarget::Home { home, rho: "rho".into() };
//! let (daemon, mut events) = Daemon::connect(target).await?;
//! let mut session = Session::from_setup(daemon.new_session(&cwd, &[], Checkout::Local, OpenWith::on(Runtime::Rho)).await?);
//! session.attached(daemon.attach(session.id(), None).await?);
//! let key = PromptKey::generate();
//! let sent_after = session.ended_turn().cloned();
//! if let Prompted::Began(turn) = daemon.prompt(session.id(), &"hello".into(), &key).await? {
//!     session.turn_began(&turn, sent_after.as_ref());
//! }
//! while let Some(event) = events.recv().await { /* route by session id */ }
//! ```
//!
//! rho-protocol's `Client` reads and writes the socket in Tokio tasks, and
//! the ssh client that carries a remote daemon's socket (`ssh.rs`) runs on
//! Tokio too, so this module keeps one small Tokio runtime for that I/O.
//! Nothing else runs on it: every method here returns a plain future that
//! any executor can await, and replies cross over on channels or task
//! handles.

#[cfg(local)]
use std::process::Command;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashSet},
    io,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock, Weak,
    },
    time::Duration,
};

use futures::channel::mpsc;
use rho_protocol::{
    methods, BotState, Client, ClientEnvironment, ClientError, ClientHello, ClientInfo,
    ConfigGetParams, ConfigLayer, ConfigNamespace, ConfigRevision, ConfigSchemaParams,
    ConfigSetParams, ConfigWriter, DaemonFeature, DaemonIdentity, DaemonNotification, DeleteWork,
    DetachReason, ErrorCode, FrameError, HandshakeOptions, HelloResponse, HolderRemoteSession,
    IdempotencyKey, IdleWake, JobChangedParams, ListedTrigger, LoginId, LoginOutcome, LoginPrompt,
    MachineStarter, ModelListParams, ModelListRefresh, Notifications, ParseError,
    RemoteSessionSummary, ReplayWindow, RestartParams, SessionAddress, SessionAnswerParams,
    SessionAttachParams, SessionAttachQuery, SessionBackgroundEndedParams,
    SessionBackgroundEndedResponse, SessionBackgroundStopParams, SessionCancelParams,
    SessionCancelQuery, SessionChange, SessionConfigureParams, SessionDeleteParams,
    SessionDetachParams, SessionForkParams, SessionHoldParams, SessionListParams, SessionNewParams,
    SessionNewQuery, SessionObserveParams, SessionObserveQuery, SessionOwnedParams,
    SessionPromptParams, SessionPromptQuery, SessionRenameParams, SessionStartedInheritParams,
    SessionSteerParams, SessionSteerQuery, SessionSurfaceActionParams, SessionUnsteerParams,
    SettingChange, SetupModel, SignIn, StatusParams, StopParams, TurnOutcome, UnsteerOutcome,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::watch,
};
use web_time::{SystemTime, UNIX_EPOCH};

use crate::bridge::BridgeRefusal;
#[cfg(not(target_family = "wasm"))]
use crate::bridge::{self, BridgeTarget, BridgeWire};
#[cfg(local)]
use crate::platform;
#[cfg(ssh)]
use crate::ssh::{self, SshTarget};
use crate::{
    agent_settings::{AgentSettings, AgentSettingsChanged, Changed, ListedModels},
    background::BackgroundId,
    exec,
    host::{Host, Shells},
    input::{Answer, InputId},
    link::Link,
    options::{
        ModelChoice, ModelRef, OptionChange, PermissionMode, SessionOptions, StartedMode,
        StartedReasoning, StartedSessionChange, StartedSessionDefaults,
    },
    prompt::{mebibytes, Prompt},
    runtime::{ModeUnsupported, OptionsListed, Runtime, RuntimeInfo},
    server::{self, LinkedTarget, ServerLink, ServerTarget},
    session::{
        Attached, Checkout, Cursor, ModelChange, SessionSetup, SessionUpdate, SteerId, TurnId,
        Worktree,
    },
    surface::SurfaceAction,
    LastTurn, RowPlace,
};

mod agents;
mod auth;
mod bedrock;
mod bot;
mod browser;
mod cliproxyapi;
mod commands;
mod config_files;
mod configured;
mod devices;
pub(crate) mod export;
mod extensions;
mod forges;
mod global_files;
pub(crate) mod guest;
mod history;
pub(crate) mod hook_trust;
mod hooks_config;
mod jobs;
mod join;
mod limits;
mod marks;
mod mcp;
mod mcp_login;
mod mcp_probe;
mod mcp_serve;
mod mcp_servers;
mod mesh;
mod models;
#[cfg(any(target_family = "wasm", test))]
pub(crate) mod page_upload;
mod plugins;
mod processes;
mod pull_requests;
mod push;
mod queue;
mod reports;
mod runtime_defaults;
pub use runtime_defaults::RuntimeDefaults;
mod runtime_sign_in;
mod search;
mod seen;
mod shared_setup;
mod skills;
mod sync_secrets;
mod tool_output;
mod tree;
mod triggers;
pub(crate) mod uploads;
mod usage;
mod worktrees;

pub use agents::AgentError;
pub use bedrock::{is_aws_login, BedrockEntry, BedrockSetup, BEDROCK};
pub use bot::{BotChannelChange, BotClient, DiscordPicture};
use browser::SharedRoutes;
pub use browser::{BrowserInputs, BrowserRefusals, BrowserSizing, BrowserWatch, BrowserWatched};
pub use cliproxyapi::ProxySetupError;
pub use config_files::{HooksFileRead, ProviderChange, TableRead};
pub use devices::{DeviceError, KeyThere, PairedDevice};
pub use forges::ForgeEditError;
pub use history::HistoryError;
pub use hook_trust::HookTrust;
pub use hooks_config::HookEditError;
use jobs::JobChanges;
pub use jobs::{FeedWait, JobFeed};
pub use join::{LinkAllOutcome, LinkedWith, RevokedEverywhere, VouchSetting};
pub use limits::{LimitsError, ProviderLimit, ProxyQuota};
pub use marks::SessionMark;
pub use mcp::{ResourceAttachment, MAX_RESOURCE_TEXT_BYTES};
pub use mcp_login::{McpLogin, McpLoginError, McpReturn, MCP_CALLBACK_PATH};
pub use mcp_probe::McpProbeError;
pub use mcp_serve::{
    GrantAccess, GrantWorkspaces, McpServe, McpServeClient, McpServeDelivery,
    McpServeDeliveryResult, McpServeServer, McpServeToken, McpServeTokenMachine, McpServeTokenUse,
    McpServeTransport, McpServeWebhook,
};
pub use mcp_servers::{LeftSecret, McpEditError, McpSave, SecretStep};
pub use mesh::{
    link_machines, Folders, Grant, GrantChange, LinkError, LinkPath, LinkSide, ListenRefusal,
    MachineLink, Mesh, MeshError,
};
pub use plugins::{Enablement, IfExists, PluginError};
pub use pull_requests::PullRequestError;
pub use push::PushError;
pub use queue::{During, Prompted, Unqueued};
pub use reports::{Report, ReportError};
pub use search::{Excerpt, ExcerptRole, Location, SearchHit, SearchPage};
pub use shared_setup::{Refusal, Stopped};
pub use tool_output::OutputError;
pub use tree::{RewindPreview, TreeError};
pub use worktrees::{FolderSizes, ReportedWorktree};

/// How to reach the daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaemonTarget {
    /// The daemon of the rho home `home`, found where rho-protocol's
    /// `LocalDaemon` says it listens. When none runs there, `rho daemon
    /// start` through the program `rho` starts it. Its sessions run in
    /// rho-ui's own environment, its PATH the login shell's folders first
    /// (`host::local_environment`).
    #[cfg(local)]
    Home {
        /// The rho home, such as `~/.rho`.
        home: PathBuf,
        /// The `rho` program that starts the daemon.
        rho: PathBuf,
    },
    /// A daemon already listening on this socket, on this machine; its
    /// sessions run as [`Self::Home`]'s do.
    #[cfg(local)]
    Socket(PathBuf),
    /// The daemon of the default rho home on another machine, reached over
    /// ssh and started there when none runs. Its sessions run in that
    /// machine's login environment.
    #[cfg(ssh)]
    Ssh(SshTarget),
    /// The daemon of the default rho home on another machine, reached over
    /// the WebSocket bridge there (`rho daemon serve --http`), which starts
    /// it when none runs. Its sessions run in that machine's login
    /// environment, from rho 3.11; in the bridge's own before.
    #[cfg(not(target_family = "wasm"))]
    Bridge(BridgeTarget),
    /// The daemon of the default rho home on the machine of a `rho-ui serve`,
    /// as rho-ui's web build reaches it; see `server.rs`.
    Server(ServerTarget),
    /// The daemon of a machine a `rho-ui serve` reaches over its bridge, by
    /// the key that server keeps, as rho-ui's web build reaches it.
    Linked(LinkedTarget),
}

impl DaemonTarget {
    /// Whether the connection is this machine's own socket or pipe, which
    /// closes for nothing but the daemon, unlike an ssh connection or a
    /// WebSocket.
    pub fn is_direct(&self) -> bool {
        match self {
            #[cfg(local)]
            Self::Home { .. } | Self::Socket(_) => true,
            _ => false,
        }
    }

    /// Whether the connection crosses the network, over ssh, a WebSocket
    /// bridge or `rho-ui serve`, so it may drop or stall by itself, as when
    /// a laptop sleeps or a plane's wifi goes.
    pub fn is_network(&self) -> bool {
        !self.is_direct()
    }

    /// The `rho-ui serve` it goes through, if it does.
    pub fn server(&self) -> Option<&ServerTarget> {
        if let Self::Server(server) = self {
            Some(server)
        } else {
            None
        }
    }
}

/// What restarting a daemon would cost, and which side of an incompatible
/// pair must change ([`DaemonError::Incompatible`]), as rho-protocol has
/// them.
pub use rho_protocol::{RestartCost, VersionFix, VersionMismatch};

/// How a daemon that says so ends ([`DaemonEvent::Stopping`]), as
/// rho-protocol has it.
pub use rho_protocol::{DaemonEnding, ServiceState};

/// Whether connecting may start the daemon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// When none runs, as [`Daemon::connect`] does.
    IfNone,
    /// Never, as [`Daemon::connect_running`] does.
    Never,
}

/// Why the daemon could not be reached, or refused a request.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DaemonError {
    /// A failure specific to reaching a machine over SSH, directly or through `rho-ui serve`.
    #[cfg(feature = "ssh")]
    #[error(transparent)]
    Ssh(crate::SshFailure),
    /// The requested session no longer exists on this daemon.
    #[error("{0}")]
    SessionMissing(String),
    /// The daemon could not be started or connected to. Holds the reason,
    /// which is meant for people.
    #[error("{0}")]
    Unreachable(String),
    /// The machine answered that no daemon runs there. Holds the reason,
    /// which is meant for people.
    #[error("{0}")]
    NotRunning(String),
    /// The machine couldn't be reached over the network, or the link to it
    /// failed while connecting: trying again may get through, as once a
    /// plane's wifi is back. Holds the reason, which is meant for people.
    #[error("{0}")]
    Offline(String),
    /// The daemon answered a request with an error. Holds its message,
    /// which is meant for people.
    #[error("{0}")]
    Refused(String),
    /// A key could not be saved to the credential store.
    #[error("{0}")]
    StoreUnavailable(String),
    /// A store choice was refused because the environment selects it.
    #[error("{0}")]
    StoreOverridden(String),
    /// The session's turn could not take the request now: a prompt found
    /// a turn under way, as one the daemon starts itself when background
    /// work finishes, or a steer found no model request taking input.
    /// Holds the daemon's message.
    #[error("{0}")]
    Busy(String),
    /// A sign-in of the same kind is under way already, from any client, so
    /// it starts no other. Holds the daemon's message.
    #[error("{0}")]
    LoginBusy(String),
    /// The daemon is stopping, or restarting in place, so it starts no
    /// turn: a prompt it had yet to start ran nothing. The connection
    /// closes next. Holds the daemon's message.
    #[error("{0}")]
    Stopping(String),
    /// The turn a prompt asked for was stopped before it began: it saved
    /// nothing and ran nothing.
    #[error("the turn was stopped before it began")]
    StoppedEarly,
    /// A settings write found the settings changed since they were read,
    /// by another client or a hand edit of the file, and wrote nothing.
    /// Holds the daemon's message.
    #[error("{0}")]
    Conflict(String),
    /// A model switch's handoff didn't complete, so the session stays on
    /// its model, with its history as it was. The handoff's compaction
    /// says why too, as it ends ([`crate::HandoffState::Failed`]), but for
    /// a switch refused before its handoff began. Holds the daemon's
    /// message.
    #[error("{0}")]
    HandoffFailed(String),
    /// The runtime a session would open on, or switch to, can't run its
    /// permission mode, so it did neither.
    #[error("{0}")]
    ModeUnsupported(ModeUnsupported),
    /// The connection is gone.
    #[error("Rho closed the connection")]
    Closed,
    /// No answer came within the caller's own limit
    /// ([`Daemon::answering_within`]). It may still do what it was asked.
    #[error("Rho didn't answer")]
    NoAnswer,
    /// The daemon refused the handshake: it speaks another protocol
    /// version. Which side must change, and with
    /// [`VersionFix::RestartDaemon`] what restarting the daemon would cost;
    /// its `Display` is rho's message for people. A remote machine's daemon
    /// that refused the rho installed there, which rho-ui's setup started
    /// it with, fails so too, when restarting it into that rho helps: then
    /// the mismatch's `client` is that rho's protocol, not rho-ui's.
    #[error("{0}")]
    Incompatible(VersionMismatch),
    /// A WebSocket bridge refused rho-ui, or rho-ui didn't send it the
    /// token: something the user fixes in the machine's settings.
    #[error(transparent)]
    Bridge(BridgeRefusal),
}

/// Who would see what a session runs without as an attach opens it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attendance {
    Person,
    Nobody,
}

/// Why a request failed whose answer this client can't read, or a
/// connection ended on an event it can't.
pub(crate) const UNREADABLE: &str =
    "Rho UI can't read what Rho sent, as Rho there seems to be newer. \
                          Update Rho UI.";

impl DaemonError {
    /// Whether the connection went, or the caller gave up, before the daemon
    /// answered, so it may have done what it was asked.
    pub fn lost_answer(&self) -> bool {
        matches!(self, Self::Closed | Self::Stopping(_) | Self::NoAnswer)
    }
}

impl From<ClientError> for DaemonError {
    fn from(error: ClientError) -> Self {
        // A prompt whose turn ended before it began says why in its outcome.
        match error.turn_ended() {
            Some(TurnOutcome::Failed { error }) => return Self::Refused(error.message),
            Some(TurnOutcome::Cancelled) => return Self::StoppedEarly,
            _ => {}
        }
        match error {
            // A line that is no JSON is one a dropped connection cut short.
            ClientError::Closed | ClientError::InvalidMessage(ParseError::Json(_)) => Self::Closed,
            // A request written as the daemon closed the connection, before
            // the client read the close, fails on the stream; every request
            // after it fails as `Closed`, and so should it. rho-protocol's
            // `Client::request` returns that write's error as is. Only a
            // close by the peer, which the event stream reports too: other
            // stream failures stay errors.
            ClientError::Frame(FrameError::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                ) =>
            {
                Self::Closed
            }
            ClientError::Rpc { error, .. } => match error.error_code() {
                Some(ErrorCode::SessionBusy | ErrorCode::NotSteerable) => Self::Busy(error.message),
                Some(ErrorCode::LoginBusy) => Self::LoginBusy(error.message),
                Some(ErrorCode::ProjectTrustMismatch) => {
                    Self::Refused(hook_trust::OTHER_TRUST.to_owned())
                }
                Some(ErrorCode::ConfigConflict) => Self::Conflict(error.message),
                Some(ErrorCode::DaemonStopping) => Self::Stopping(error.message),
                Some(ErrorCode::HandoffFailed) => Self::HandoffFailed(error.message),
                Some(ErrorCode::PermissionModeUnsupported) => {
                    match ModeUnsupported::from_wire(&error) {
                        Some(refusal) => Self::ModeUnsupported(refusal),
                        None => Self::Refused(error.message),
                    }
                }
                _ => Self::Refused(error.message),
            },
            ClientError::VersionMismatch(mismatch) => Self::Incompatible(mismatch),
            // Rho's protocol only adds within a major, so what it sends
            // reads but for a Rho newer than this client, or a development
            // build.
            ClientError::DecodeResult { .. }
            | ClientError::UnreadableHello(_)
            | ClientError::InvalidMessage(ParseError::Invalid { .. }) => {
                Self::Unreachable(UNREADABLE.to_owned())
            }
            // Each of these names the daemon and what to do, as rho's own
            // frontends show them.
            other => Self::Unreachable(other.to_string()),
        }
    }
}

/// A prompt's or steer's request error: one too long for the daemon to read
/// is refused before any of it was written, which says what to send instead.
fn message_error(error: ClientError) -> DaemonError {
    match error {
        ClientError::Frame(FrameError::LineTooLong { limit, observed }) => {
            DaemonError::Refused(format!(
                "it is {} encoded, over the {} Rho reads in one message; \
                 send fewer or smaller attachments",
                mebibytes(observed),
                mebibytes(limit)
            ))
        }
        other => other.into(),
    }
}

/// Why the daemon did not take an action on a surface
/// ([`Daemon::surface_action`]).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SurfaceActionError {
    /// The session does not have the surface as shown, so it takes no
    /// action from it. Holds the daemon's message.
    #[error("{0}")]
    Stale(String),
    /// The action did not reach the session; it can be sent again.
    #[error(transparent)]
    Failed(#[from] DaemonError),
}

/// A session ID. Only the daemon issues them.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(Arc<str>);

impl SessionId {
    /// The ID as the daemon sent it.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The ID on its own machine: Rho's tools name a session on another one
    /// `machine:id`.
    pub fn bare(&self) -> &str {
        self.0.rsplit_once(':').map_or(&*self.0, |(_, id)| id)
    }

    fn to_wire(&self) -> rho_protocol::SessionId {
        rho_protocol::SessionId::new(&*self.0)
    }
}

/// For IDs read back from storage, such as rho-ui's state database.
impl From<&str> for SessionId {
    fn from(id: &str) -> Self {
        Self(id.into())
    }
}

impl From<rho_protocol::SessionId> for SessionId {
    fn from(id: rho_protocol::SessionId) -> Self {
        Self(id.as_str().into())
    }
}

/// For a [`rho_protocol::Trigger`] that runs in the session.
impl From<SessionId> for rho_protocol::SessionId {
    fn from(id: SessionId) -> Self {
        id.to_wire()
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The daemon that answered `rho/hello`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaemonInfo {
    version: String,
    skew: Option<RestartCost>,
    home: Option<PathBuf>,
    paths: crate::HostPathStyle,
    /// What it does that an earlier daemon may not, as its hello named.
    features: BTreeSet<DaemonFeature>,
    /// Which daemon it is, as its hello named it; `None` from a rho before
    /// 3.16, which names none.
    identity: Option<DaemonIdentity>,
}

impl DaemonInfo {
    /// rho's version, such as `3.0.0`.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Set when the daemon speaks this client's protocol version but is
    /// another build, so a request may fail: what restarting it, into the
    /// rho installed there, would have cost as it answered.
    pub fn skew(&self) -> Option<RestartCost> {
        self.skew
    }

    /// The home directory of the user the daemon runs as, on its machine:
    /// what `~` means in that machine's paths. `None` when this process has
    /// no `HOME`, for a daemon on this machine.
    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// The path syntax used by this daemon.
    pub fn paths(&self) -> crate::HostPathStyle {
        self.paths
    }

    /// Which daemon it is: its id, which outlasts restarts, upgrades and
    /// renames, and its machine's name. `None` from a rho before 3.16.
    pub fn identity(&self) -> Option<&DaemonIdentity> {
        self.identity.as_ref()
    }

    /// Whether it links with other machines' daemons (`mesh`, rho 3.16 on),
    /// and so lists them ([`Daemon::links`]) and the sessions its own
    /// started on them.
    pub fn links_machines(&self) -> bool {
        self.features.contains(&DaemonFeature::Mesh)
    }

    /// Whether it changes only the parts of a linked machine's grant a
    /// change names (`rho/mesh/grant/update`, rho 3.17 on). An earlier
    /// daemon sets a whole grant, so one with a mode Rho UI doesn't know
    /// can't be changed there.
    pub fn updates_grants(&self) -> bool {
        self.features.contains(&DaemonFeature::GrantUpdates)
    }

    /// Whether the daemon says how it ends before it closes a connection
    /// ([`DaemonEvent::Stopping`]), so a close without that means it
    /// ended some other way, as by a crash. Earlier daemons close without
    /// a word.
    pub fn says_how_it_ends(&self) -> bool {
        self.features.contains(&DaemonFeature::StoppingNotice)
    }

    /// Whether it keeps each session's ended background work and lists it
    /// (`ended_background`, rho 3.14 on).
    pub(crate) fn keeps_ended_background(&self) -> bool {
        self.features.contains(&DaemonFeature::EndedBackground)
    }

    /// Whether it pushes what changes in its job list (`job_changes`).
    pub(crate) fn pushes_jobs(&self) -> bool {
        self.features.contains(&DaemonFeature::JobChanges)
    }

    /// Whether the daemon has a browser for its sessions: it serves the
    /// `rho/browser/*` methods. A rho before 3.10, or one built without
    /// the browser feature, has none.
    pub fn has_browser(&self) -> bool {
        self.features.contains(&DaemonFeature::Browser)
    }

    /// Whether user messages distinguish Rho and other sessions from the person, even on replay.
    pub fn marks_message_origins(&self) -> bool {
        self.features.contains(&DaemonFeature::MessageOrigins)
    }

    /// Whether a steer can carry attachments (`steer_attachments`). An
    /// earlier daemon steers with the text alone, dropping them.
    pub fn steers_with_attachments(&self) -> bool {
        self.features.contains(&DaemonFeature::SteerAttachments)
    }

    /// Whether the daemon serves the host calls rho-ui reads the machine's
    /// files, git repositories and forge through (`host`, `host_fs`,
    /// `host_git` and `host_forge`), as from rho 3.11. With an earlier one,
    /// a machine reached over its bridge has its sessions alone.
    pub fn serves_host(&self) -> bool {
        [
            DaemonFeature::Host,
            DaemonFeature::HostFs,
            DaemonFeature::HostGit,
            DaemonFeature::HostForge,
        ]
        .iter()
        .all(|feature| self.features.contains(feature))
    }

    /// Whether it saves text files on its machine ([`crate::Host::write`];
    /// `host_fs_write`, rho 3.32 on).
    pub fn writes_files(&self) -> bool {
        self.features.contains(&DaemonFeature::HostFsWrite)
    }

    /// Whether an MCP server's stored secrets can be sealed from it and to
    /// it, copied with the server (`stored_mcp_secrets`, rho 3.28 on).
    pub(crate) fn copies_stored_secrets(&self) -> bool {
        self.features.contains(&DaemonFeature::StoredMcpSecrets)
    }

    /// Whether it keeps messages sent while a session is busy, and runs
    /// them after the turn (`prompt_queue`, rho 3.37 on). An earlier daemon
    /// refuses them ([`DaemonError::Busy`]).
    pub fn keeps_queue(&self) -> bool {
        self.features.contains(&DaemonFeature::PromptQueue)
    }

    /// Whether it keeps a message for the turn under way in the session's
    /// queue until that turn reads it (`prompt_steers`): send one with
    /// [`Daemon::prompt_during`] and [`During::Steer`]. With an earlier one,
    /// [`Daemon::steer`] sends it, and the client must keep it.
    pub fn keeps_steers(&self) -> bool {
        self.features.contains(&DaemonFeature::PromptSteers)
    }

    /// Whether a staged steer can move a running shell to the background.
    pub fn supports_send_now(&self) -> bool {
        self.features.contains(&DaemonFeature::SendNow)
    }

    /// Whether private bot chats support replies and reactions.
    pub fn prompt_about(&self) -> bool {
        self.features.contains(&DaemonFeature::PromptAbout)
    }

    /// Whether it chooses the forge that serves a pull request's host
    /// (`forges`, rho 3.29 on): it serves [`crate::Host::forges`] and
    /// [`crate::Host::act_on_pull_request`], and says what can be done to
    /// each pull request ([`crate::PullRequestDetail::actions`]).
    pub fn chooses_forges(&self) -> bool {
        self.features.contains(&DaemonFeature::Forges)
    }

    /// Whether it reads what a pull request changes
    /// ([`crate::Host::pull_request_changes`]; `forge_diff`).
    pub fn reads_changes(&self) -> bool {
        self.features.contains(&DaemonFeature::ForgeDiff)
    }

    /// Whether it reads a pull request no session links
    /// ([`crate::Daemon::read_pull_request`]; `forge_show`).
    pub fn reads_unlinked(&self) -> bool {
        self.features.contains(&DaemonFeature::ForgeShow)
    }

    /// Whether it updates the rho it runs from, for a person's frontend
    /// (`daemon_update`, rho 3.11 on).
    pub fn updates_rho(&self) -> bool {
        self.features.contains(&DaemonFeature::DaemonUpdate)
    }

    /// Whether the sessions a session starts can run on another runtime
    /// than rho's own loop (`started_session_runtimes`): it takes
    /// [`StartedSessionChange::Model`] on another runtime. An earlier daemon
    /// refuses that, and
    /// starts them on rho's loop.
    pub fn chooses_started_runtimes(&self) -> bool {
        self.features
            .contains(&DaemonFeature::StartedSessionRuntimes)
    }

    /// Whether it runs an agent written for rho's own loop, such as
    /// [`LEAD_AGENT`], on another runtime too (`agent_runtimes`, rho 3.30
    /// on). Whether it runs a given one there is that agent's to say
    /// ([`Daemon::leads_run_on_claude_code`]).
    pub fn runs_agents_on_runtimes(&self) -> bool {
        self.features.contains(&DaemonFeature::AgentRuntimes)
    }

    /// Whether a session that switches runtime keeps its agent, and may
    /// switch while the sessions it started work (`switch_keeps_agent`): an
    /// earlier daemon would make a lead on Claude Code a plain session.
    pub fn switch_keeps_agent(&self) -> bool {
        self.features.contains(&DaemonFeature::SwitchKeepsAgent)
    }

    /// Whether child sessions inherit the choice live and changes apply
    /// even during a turn (`started_sessions_inherit`).
    pub fn inherits_started_sessions(&self) -> bool {
        self.features
            .contains(&DaemonFeature::StartedSessionsInherit)
    }

    /// Whether it takes [`StartedSessionChange::Reasoning`]
    /// (`started_session_reasoning`): an earlier daemon refuses it.
    pub fn chooses_started_reasoning(&self) -> bool {
        self.features
            .contains(&DaemonFeature::StartedSessionReasoning)
    }
}

/// What [`Daemon::new_session`] opens a session with besides its folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenWith {
    /// What runs its turns.
    pub runtime: Runtime,
    /// The permission mode it opens in; `None`, the one rho's config or
    /// its starter's choice gives it. rho saves one asked for as the
    /// session's own, which no later change to the config moves, so ask
    /// only for one that differs. A daemon before rho 3.19 ignores it.
    pub mode: Option<PermissionMode>,
    /// The options of the runtime's agent, by id, such as Devin's
    /// `platform`; one left out keeps the agent's default.
    pub runtime_options: BTreeMap<String, String>,
    /// The model a session on rho's own loop opens on in place of rho's
    /// conversation model, without which rho refuses to open one that
    /// names none. A daemon that doesn't name `setup_models` ignores it:
    /// switch the session once it opened.
    pub model: Option<ModelRef>,
}

impl OpenWith {
    /// On `runtime`, in the mode and with the options it opens with by
    /// default.
    pub fn on(runtime: Runtime) -> Self {
        Self {
            runtime,
            ..Self::default()
        }
    }
}

/// rho's built-in agent that runs a goal through other sessions it starts,
/// by id. Its sessions are leads.
pub const LEAD_AGENT: &str = "lead";

/// How many sessions a page of the list asks for: the most rho serves
/// ([`SessionListParams::limit`]). It scans every saved
/// session for each page: listing 1,500 took a daemon a second of CPU at
/// its default of 100, and 0.2 s at this, in answers of under 400 KB.
const SESSIONS_PAGE: NonZeroU32 = NonZeroU32::new(1000).expect("not zero");

/// What [`Daemon::list_sessions`] lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionListing {
    /// The saved sessions, newest first.
    pub sessions: Vec<SessionSummary>,
    /// The sessions its sessions started on linked machines, as the daemon
    /// last heard of them, whether or not those machines are reachable.
    /// Empty from a rho before 3.16.
    pub remote: Vec<RemoteSessionSummary>,
    /// The sessions its outside agents, such as an MCP client of its
    /// `rho mcp serve`, started on linked machines, as the daemon last
    /// heard of them. Empty from a rho before 3.18.
    pub by_holder: Vec<HolderRemoteSession>,
}

/// A saved session, as [`Daemon::list_sessions`] lists it: from
/// `rho/session/list_detailed`, or from `rho/session/list` on a rho from
/// before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSummary {
    id: SessionId,
    cwd: PathBuf,
    added_dirs: Vec<PathBuf>,
    title: Option<String>,
    updated_at: u64,
    agent: Option<String>,
    parent: Option<SessionId>,
    parent_address: Option<SessionAddress>,
    started_by_machine: Option<MachineStarter>,
    mark: Option<SessionMark>,
    place: Option<RowPlace>,
    runtime: Option<Runtime>,
    bot_channel: Option<String>,
    last_turn: LastTurn,
}

impl SessionSummary {
    /// A row of `rho/session/list`, which names no agent, parent or mark.
    fn from_wire(session: rho_protocol::SessionSummary) -> Self {
        Self {
            id: session.session.into(),
            cwd: session.cwd,
            added_dirs: session.added_dirs,
            title: session.title.or(session.first_user_message),
            updated_at: session.updated_at,
            agent: None,
            parent: None,
            parent_address: None,
            started_by_machine: None,
            mark: None,
            place: None,
            runtime: None,
            bot_channel: None,
            last_turn: LastTurn::default(),
        }
    }

    /// A row of `rho/session/list_detailed`.
    fn from_detailed(session: rho_protocol::DetailedSessionSummary) -> Self {
        Self {
            agent: session.agent,
            parent: session.parent.map(SessionId::from),
            parent_address: session.parent_address,
            started_by_machine: session.started_by_machine,
            mark: session.mark.as_ref().and_then(SessionMark::from_wire),
            place: session.place,
            runtime: session.engine.and_then(Runtime::from_wire),
            bot_channel: session.bot_channel,
            last_turn: LastTurn {
                seen: session.seen,
                ..LastTurn::default()
            },
            ..Self::from_wire(session.summary)
        }
    }

    /// Pass to [`Daemon::attach`].
    pub fn id(&self) -> &SessionId {
        &self.id
    }

    /// The workspace the session runs in.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The directories the session's tools reach besides its workspace,
    /// as last saved.
    pub fn added_dirs(&self) -> &[PathBuf] {
        &self.added_dirs
    }

    /// rho's title for the session, or until it has one, its first prompt
    /// on one line.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Its last turn, of which a list says only [`LastTurn::seen`].
    pub fn last_turn(&self) -> LastTurn {
        self.last_turn
    }

    /// When the session was last saved, in Unix seconds.
    pub fn updated_at(&self) -> u64 {
        self.updated_at
    }

    /// The agent the session runs as, by id (`default` for the default
    /// agent, [`LEAD_AGENT`] for a lead); `None` from a rho that
    /// doesn't say.
    pub fn agent(&self) -> Option<&str> {
        self.agent.as_deref()
    }

    /// The session that started this one through session control, as rho's
    /// `sessions` tool does. The list may not hold it: it may be deleted, a
    /// fork, unsaved or elsewhere, and a caller treats one it can't find as
    /// none. `None` from a rho that doesn't say.
    pub fn parent(&self) -> Option<&SessionId> {
        self.parent.as_ref()
    }

    /// The session of another machine that started this one through
    /// session control, while the daemon's job for it says; [`Self::parent`]
    /// is then `None`. `None` from a rho before 3.16.
    pub fn parent_address(&self) -> Option<&SessionAddress> {
        self.parent_address.as_ref()
    }

    /// The linked machine that started this one for an outside agent there,
    /// with no session of its own, while the daemon's job for it says;
    /// [`Self::parent`] and [`Self::parent_address`] are then `None`.
    /// `None` from a rho before 3.18.
    pub fn started_by_machine(&self) -> Option<&MachineStarter> {
        self.started_by_machine.as_ref()
    }

    /// How the user marked the session, as its daemon keeps it; `None`
    /// while it has no mark, and from a daemon that keeps none.
    pub fn mark(&self) -> Option<SessionMark> {
        self.mark
    }

    /// Where the user put the session among the pinned ones, as its daemon
    /// keeps it; `None` while they never moved it, and from a daemon that
    /// keeps no order ([`DaemonInfo::keeps_order`]).
    pub fn place(&self) -> Option<&RowPlace> {
        self.place.as_ref()
    }

    /// What runs the session's turns; `None` from a rho before 3.10, which
    /// runs every session on its own loop.
    pub fn runtime(&self) -> Option<Runtime> {
        self.runtime
    }

    /// The Discord channel the session answers in as the machine's bot, by
    /// id, also once another session took its place; `None` for any other.
    pub fn bot_channel(&self) -> Option<&str> {
        self.bot_channel.as_deref()
    }
}

/// What became of a steer [`Daemon::unsteer`] asked to withdraw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsteered {
    /// It is gone before the model read it; forget it with
    /// [`crate::Session::withdraw_steer`].
    Withdrawn,
    /// Too late: the model has it, or will at its next request.
    Kept,
}

/// What became of an answer [`Daemon::answer`] sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answered {
    /// The daemon took it; the request is closed.
    Taken,
    /// The session has no open request of that id, so the answer went
    /// nowhere: another client answered first, or the request timed out,
    /// was withdrawn, went with its session's unload ([`InputId`]), or
    /// never was.
    NotOpen,
}

/// What `rho/daemon/status` says of the running daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaemonStatus {
    /// How many things stopping or restarting it would cut short: turns
    /// under way or waiting for a person, logins, and sessions with
    /// background work.
    pub in_progress: u64,
    /// How many other clients are connected, which stopping or restarting
    /// it would disconnect; `None` from a daemon older than rho 3.9, which
    /// doesn't count them.
    pub clients: Option<u64>,
    /// The upgrade it waits to run, if its program was replaced.
    pub upgrade: Option<PendingUpgrade>,
    /// Whether Rho's service there starts the daemon again; `None` where the
    /// daemon can't tell, or predates saying so.
    pub service: Option<ServiceState>,
}

/// A newer rho the daemon has found installed over its own program, and
/// runs once nothing would be cut short.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingUpgrade {
    /// The newer rho's version, such as `3.2.0`.
    pub version: String,
    /// How many things it waits for: turns under way or waiting for a
    /// person, logins, and sessions with background work.
    pub waiting_for: u64,
}

/// Why the daemon stopped sending a session's events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detached {
    /// A newer daemon ended the subscription without a known recovery action.
    Unknown,
    /// The session's events moved past what this client had read: it fell
    /// too far behind, the daemon unloaded the session, or the
    /// conversation moved to another branch. Attach again with the
    /// session's cursor ([`crate::Session::reattach`]) to carry on.
    Behind,
    /// The session was deleted.
    Deleted,
    /// An observed session is not loaded: its replay was all of it, or the
    /// subagent run that wrote it ended. Nothing more follows; observe it
    /// again to read it afresh.
    Unloaded,
    /// The daemon is restarting in place, as it does to upgrade. The
    /// connection closes next; connect again, and attach with the
    /// session's cursor.
    Restarting,
    /// The daemon is stopping, as `rho daemon stop` asks. The connection
    /// closes next, and nothing answers until someone starts it again.
    Stopping,
}

/// Everything the daemon pushes without being asked.
#[derive(Debug)]
pub enum DaemonEvent {
    /// A change to one session; apply it with [`crate::Session::apply`].
    Update {
        /// The session the change belongs to.
        session: SessionId,
        /// The change itself.
        update: SessionUpdate,
    },
    /// The daemon no longer sends this session's events.
    Detached {
        /// The session that was followed.
        session: SessionId,
        /// Why.
        reason: Detached,
    },
    /// rho's own settings on the daemon's machine changed, by any client
    /// or a hand edit of `config.toml`, or the models a model setting may
    /// take did, as a sign-in does. Sent once [`Daemon::agent_settings`]
    /// has read them; apply it with [`AgentSettings::apply`].
    AgentSettingsChanged(AgentSettingsChanged),
    /// What [`Daemon::shared_setup`] answers changed: a setting of the
    /// machine, what it shares, or with which machines. Sent once it was
    /// read; read it again. An edit of `config.toml` by hand counts from when
    /// anything next has Rho read the file.
    SharedSetupChanged,
    /// The daemon's saved sessions changed in a way its jobs don't say, as
    /// those of a machine linked with it do: list them again. Sent once
    /// [`Daemon::follow_jobs`] follows the jobs.
    SessionsChanged,
    /// What the user must do to finish a login [`Daemon::login`] started:
    /// open a page, and for a device code enter the code there.
    LoginPrompt {
        /// The login, as [`Daemon::login`] returned it.
        login: LoginId,
        /// The page to open, any code to enter there, and what to do.
        prompt: LoginPrompt,
    },
    /// A login [`Daemon::login`] started ended, its last event. One that
    /// succeeded signed the daemon in for every session.
    LoginFinished {
        /// The login, as [`Daemon::login`] returned it.
        login: LoginId,
        /// Whether it succeeded, failed (and why) or was cancelled.
        outcome: LoginOutcome,
        /// The provider's model lists the daemon then fetched.
        refreshed: Vec<ModelListRefresh>,
    },
    /// The machine's triggers, by name, after any of them changed: sent
    /// once [`Daemon::triggers`] has read them.
    TriggersChanged(Vec<ListedTrigger>),
    /// The machine's bot, whole, after it changed. Sent once
    /// [`Daemon::bot`] has read it.
    BotChanged(BotState),
    /// The daemon closes the connection next, and what it does then: the
    /// last event, after every [`Self::Detached`]. Only from a daemon that
    /// [`DaemonInfo::says_how_it_ends`].
    Stopping(DaemonEnding),
    /// Nothing has come over the ssh link or the WebSocket for a while, though the host was asked to answer: what the daemon sends
    /// is held up, maybe for long. Connecting again opens a fresh link
    /// beside this one, which [`Daemon::close`] then lets go of.
    Stalled {
        /// How long nothing had come over it, in wall time, so a laptop's
        /// sleep counts.
        quiet: Duration,
    },
    /// Something came over a stalled link again.
    Flowing,
}

/// The daemon's event stream. It ends when the connection does.
pub struct DaemonEvents {
    notifications: Notifications,
    /// Where the job list's changes go, to [`Daemon::follow_jobs`]'s feed:
    /// they are no event of their own. Dropping it ends the feed.
    job_changes: mpsc::UnboundedSender<JobChangedParams>,
    /// Where each browser watch's frames go: they are no event of their
    /// own either.
    browser_watches: SharedRoutes,
    /// Whether the ssh link or the WebSocket stalled, for a daemon reached
    /// over one, until it is gone.
    stalls: Option<watch::Receiver<Option<Duration>>>,
}

impl std::fmt::Debug for DaemonEvents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DaemonEvents").finish_non_exhaustive()
    }
}

/// What [`DaemonEvents::recv`] waited for. A notification is boxed: it is
/// far larger than the other waits.
enum Next {
    Notification(Option<Box<DaemonNotification>>),
    /// The link stalled after this long quiet, or (`None`) flows again.
    Stalled(Option<Duration>),
    /// The link is gone; the notifications say the rest.
    LinkGone,
}

impl DaemonEvents {
    /// Waits for the next event; `None` once the connection has closed.
    pub async fn recv(&mut self) -> Option<DaemonEvent> {
        loop {
            let next = match &mut self.stalls {
                // Both waits are cancel-safe: whichever loses keeps its
                // message for the next call.
                Some(stalls) => tokio::select! {
                    notification = self.notifications.recv() => {
                        Next::Notification(notification.map(Box::new))
                    }
                    changed = stalls.changed() => match changed {
                        Ok(()) => Next::Stalled(*stalls.borrow_and_update()),
                        Err(_) => Next::LinkGone,
                    },
                },
                None => Next::Notification(self.notifications.recv().await.map(Box::new)),
            };
            let notification = match next {
                Next::Notification(Some(notification)) => *notification,
                Next::Notification(None) => {
                    self.job_changes.close_channel();
                    self.browser_watches.close();
                    return None;
                }
                Next::Stalled(Some(quiet)) => return Some(DaemonEvent::Stalled { quiet }),
                Next::Stalled(None) => return Some(DaemonEvent::Flowing),
                Next::LinkGone => {
                    self.stalls = None;
                    continue;
                }
            };
            match notification {
                DaemonNotification::SessionEventEnvelope(envelope) => {
                    let (session, update) = SessionUpdate::from_wire(envelope);
                    return Some(DaemonEvent::Update { session, update });
                }
                DaemonNotification::SessionDetached(detached) => {
                    let reason = match detached.reason {
                        DetachReason::Lagged => Detached::Behind,
                        DetachReason::Deleted => Detached::Deleted,
                        DetachReason::Restarting => Detached::Restarting,
                        DetachReason::NotLoaded => Detached::Unloaded,
                        DetachReason::DaemonStopping => Detached::Stopping,
                        _ => Detached::Unknown,
                    };
                    return Some(DaemonEvent::Detached {
                        session: detached.session.into(),
                        reason,
                    });
                }
                DaemonNotification::ConfigChanged(changed)
                    if changed.namespace == ConfigNamespace::Agent =>
                {
                    return Some(DaemonEvent::AgentSettingsChanged(AgentSettingsChanged(
                        Changed::Config(changed),
                    )));
                }
                DaemonNotification::ModelsChanged(models) => {
                    return Some(DaemonEvent::AgentSettingsChanged(AgentSettingsChanged(
                        Changed::Models(models),
                    )));
                }
                DaemonNotification::SharedChanged(_) => {
                    return Some(DaemonEvent::SharedSetupChanged);
                }
                DaemonNotification::RemoteSessionsChanged(_) => {
                    return Some(DaemonEvent::SessionsChanged);
                }
                DaemonNotification::LoginPrompt(prompt) => {
                    return Some(DaemonEvent::LoginPrompt {
                        login: prompt.login,
                        prompt: prompt.prompt,
                    });
                }
                DaemonNotification::LoginFinished(finished) => {
                    return Some(DaemonEvent::LoginFinished {
                        login: finished.login,
                        outcome: finished.outcome,
                        refreshed: finished.refreshed,
                    });
                }
                DaemonNotification::TriggersChanged(list) => {
                    return Some(DaemonEvent::TriggersChanged(list.triggers));
                }
                DaemonNotification::BotChanged(state) => {
                    return Some(DaemonEvent::BotChanged(state));
                }
                DaemonNotification::DaemonStopping(stopping) => {
                    return Some(DaemonEvent::Stopping(stopping.ending));
                }
                // Only a feed follows them, which may have ended.
                DaemonNotification::JobChanged(changed) => {
                    let _ = self.job_changes.unbounded_send(changed);
                }
                DaemonNotification::BrowserFrame(frame) => {
                    self.browser_watches.route(frame);
                }
                DaemonNotification::BrowserCursor(cursor) => {
                    self.browser_watches.route_cursor(cursor);
                }
                // Other clients' settings, which this client does not use.
                _ => {}
            }
        }
    }
}

/// A connected daemon. Cheap to clone; the connection closes when the last
/// clone is dropped, and the daemon keeps running, with its sessions.
#[derive(Clone)]
pub struct Daemon {
    client: Arc<Client>,
    info: Arc<DaemonInfo>,
    /// What every request that carries an environment sends, which rho
    /// makes the session's whole process environment.
    environment: Arc<ClientEnvironment>,
    link: Option<Link>,
    /// What carries a daemon reached over its bridge.
    wire: Option<Wire>,
    /// Its machine's files and folders, for a daemon that serves host
    /// calls.
    host: Option<Host>,
    /// Its machine's terminals, for a daemon that runs them.
    shells: Option<Shells>,
    /// Set once the daemon answers `rho/session/list_detailed` with
    /// `MethodNotFound`: this connection lists with `rho/session/list`
    /// alone from then on, and a new one asks again.
    plain_lists: Arc<AtomicBool>,
    /// The job list's changes, for [`Self::follow_jobs`] to take.
    job_changes: JobChanges,
    /// Where the frames of this connection's browser watches go.
    browser_watches: SharedRoutes,
    /// Why the machine's last guest pack download failed, if it did; held
    /// while one runs (`guest_pack.rs`).
    pub(crate) guest_install: Arc<futures::lock::Mutex<Option<crate::GuestPackError>>>,
    /// How long this clone waits for an answer about shared settings
    /// ([`Self::answering_within`]).
    answer_limit: Option<shared_setup::AnswerLimit>,
}

/// Which connection something was asked on, kept without holding the
/// connection open ([`Daemon::connection`]).
#[derive(Clone, Debug)]
pub struct Connection(Weak<Client>);

impl Connection {
    /// Whether `daemon` is this connection, not one made since.
    pub fn is_of(&self, daemon: &Daemon) -> bool {
        std::ptr::eq(self.0.as_ptr(), Arc::as_ptr(&daemon.client))
    }

    /// Whether nothing holds the connection any more.
    pub fn is_gone(&self) -> bool {
        self.0.strong_count() == 0
    }
}

/// The machine the daemon runs on, as the sessions this client opens see it.
#[derive(Debug)]
pub(crate) struct Machine {
    /// The environment sessions run in.
    pub(crate) environment: ClientEnvironment,
    /// The home directory there.
    pub(crate) home: Option<PathBuf>,
    pub(crate) paths: crate::HostPathStyle,
    /// How to run commands there, for a machine reached through ssh or
    /// `rho-ui serve`.
    pub(crate) link: Option<Link>,
    /// What carries the connection to a machine reached over its bridge,
    /// where rho-ui runs no script.
    pub(crate) wire: Option<Wire>,
}

/// What carries the connection to a daemon behind its machine's bridge.
#[derive(Clone, Debug)]
pub(crate) enum Wire {
    /// The bridge's own WebSocket.
    #[cfg(not(target_family = "wasm"))]
    Bridge(Arc<BridgeWire>),
    /// One to the `rho-ui serve` that reaches the bridge.
    Server(ServerLink),
}

impl Wire {
    /// How long nothing had moved when it stalled, now and as it changes;
    /// `None` while it flows.
    pub(crate) fn stalls(&self) -> Option<watch::Receiver<Option<Duration>>> {
        match self {
            #[cfg(not(target_family = "wasm"))]
            Self::Bridge(wire) => Some(wire.stalls()),
            Self::Server(server) => server.stalls(),
        }
    }

    /// Cuts it at once, as one a fresh connection replaced.
    fn close(&self) {
        match self {
            #[cfg(not(target_family = "wasm"))]
            Self::Bridge(wire) => wire.close(),
            Self::Server(server) => server.close(),
        }
    }
}

impl Machine {
    /// The machine of the daemon `client` reaches over `wire`, as it says
    /// itself: its home and login environment, from the hello's answer (rho
    /// 3.12) or else `rho/host/info` (rho 3.11), answered within `limit`. An
    /// earlier daemon says neither, and its sessions get the environment the
    /// bridge's own process has.
    ///
    /// # Errors
    ///
    /// As [`crate::host::served_machine_info`]'s.
    pub(crate) async fn unscripted(
        client: &Client,
        wire: Wire,
        limit: Duration,
    ) -> Result<Self, DaemonError> {
        let info = crate::host::served_machine_info(client, limit).await?;
        let (environment, home, paths) = info.map_or_else(
            || {
                let paths = crate::HostPathStyle::Unknown;
                (ClientEnvironment::default(), None, paths)
            },
            |info| {
                let home = PathBuf::from(info.home.as_str());
                (info.login_environment, Some(home), info.paths)
            },
        );
        Ok(Self {
            environment,
            home,
            paths,
            link: None,
            wire: Some(wire),
        })
    }
}

#[cfg(local)]
impl Machine {
    /// This machine, whose daemon `client` reaches: sessions run in this
    /// process's environment, its PATH the login shell's folders first, as
    /// the daemon reads them ([`crate::host::local_environment`]).
    ///
    /// # Errors
    ///
    /// Fails if the connection is gone, or the daemon doesn't say its
    /// machine within [`MACHINE_DEADLINE`].
    async fn this_one(client: &Client) -> Result<Self, DaemonError> {
        // Windows has no login shell, and a program the Start menu starts
        // has the user's whole PATH already.
        let login = if cfg!(windows) {
            None
        } else {
            match crate::host::served_machine_info(client, MACHINE_DEADLINE).await {
                Ok(info) => info,
                // A daemon that can't say, as where a home isn't UTF-8,
                // or that is stopping, which closes the connection next:
                // this process's PATH alone, as before rho 3.11.
                Err(DaemonError::Refused(_) | DaemonError::Stopping(_)) => None,
                Err(error) => return Err(error),
            }
        };
        let login_path = login.as_ref().and_then(|info| {
            info.login_environment
                .iter()
                .find(|(name, _)| *name == "PATH")
                .map(|(_, path)| path)
        });
        let environment = ClientEnvironment::of_this_process();
        // Tests may run in a shell whose session trusts its project's
        // hooks, which would fix every test's trust.
        #[cfg(feature = "test-support")]
        let environment = environment
            .into_iter()
            .filter(|(name, _)| *name != hook_trust::TRUST_PROJECT_HOOKS)
            .collect();
        Ok(Self {
            environment: crate::host::local_environment(environment, login_path),
            home: platform::home_dir(),
            paths: crate::HostPathStyle::native(),
            link: None,
            wire: None,
        })
    }
}

impl std::fmt::Debug for Daemon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Daemon")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

// UI code hands these to background tasks; keep them thread-safe.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    const fn assert_send<T: Send>() {}
    assert_send_sync::<Daemon>();
    assert_send::<DaemonEvents>();
};

/// How long a daemon may take to answer the handshake once its socket
/// connected, at a socket target or over an ssh channel. A daemon that accepts
/// and never answers would otherwise hold the connection attempt forever.
/// The default local target has none: rho-protocol's `LocalDaemon` does
/// that handshake itself, with no deadline, until rho-protocol adds one.
/// The handshake is one round trip over a socket that already connected,
/// so this is a tripwire, not a budget: it matches the ssh setup's
/// deadline, which covers a whole login and `rho daemon start`.
pub(crate) const HANDSHAKE_DEADLINE: Duration = Duration::from_secs(30);

/// How long rho's daemon may take to read its machine before it says it,
/// in the answer to a bridge's hello that asked, or to
/// `rho/host/info`: its login shell's deadline, 30 s
/// (`LOGIN_SHELL_DEADLINE`, in rho since 3.11), on the first read after
/// it starts. A hung login profile then isn't taken for a daemon
/// that doesn't answer.
const MACHINE_READ_DEADLINE: Duration = Duration::from_secs(30);

/// How long a daemon may take to say which machine it runs on. It bounds
/// the bridge's hello that asks (rho 3.12) and every `rho/host/info`
/// (`host::machine_info`): a connect's, to an earlier daemon or bridge or
/// to this machine's, and [`crate::Host::info`]'s when the hello didn't
/// say. One round trip's tripwire and the read it waits on
/// ([`MACHINE_READ_DEADLINE`]). Against
/// rho 3.14, `rho/host/info` took 0.3 ms at p99 through its bridge on
/// loopback (180 asks) and 0.1 ms over its socket (200), and 15 ms at most
/// when it read the login shell, first after the daemon started (20
/// restarts).
pub(crate) const MACHINE_DEADLINE: Duration =
    HANDSHAKE_DEADLINE.saturating_add(MACHINE_READ_DEADLINE);

/// A daemon's stream: what [`handshake`] runs the connection's I/O on.
/// Natively the I/O runtime runs it, so it must be `Send`; a browser runs
/// it on the page's one thread.
#[cfg(not(target_family = "wasm"))]
pub(crate) trait DaemonStream: AsyncRead + AsyncWrite + Send + 'static {}
#[cfg(not(target_family = "wasm"))]
impl<S: AsyncRead + AsyncWrite + Send + 'static> DaemonStream for S {}
#[cfg(target_family = "wasm")]
pub(crate) trait DaemonStream: AsyncRead + AsyncWrite + 'static {}
#[cfg(target_family = "wasm")]
impl<S: AsyncRead + AsyncWrite + 'static> DaemonStream for S {}

/// Where a daemon is from this app, which says how its messages should
/// travel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// A socket on this machine: the messages come as JSON lines, as
    /// compressing them costs CPU and saves nothing.
    #[cfg_attr(
        not(local),
        expect(
            dead_code,
            reason = "only this machine's daemon is reached so, which needs `local`"
        )
    )]
    Local,
    /// Another machine, over ssh, its daemon's WebSocket bridge, or
    /// `rho-ui serve`, from the desktop app or a browser: the daemon is
    /// asked for zstd. On emulated plane wifi, a 64 KiB replay window then
    /// takes 2.1 to 2.8 times fewer bytes than with ssh's zlib alone (55-60
    /// KB down to 20-29 KB), and paints in 3.9-4.0 s rather than 4.7-4.8 s
    /// (medians of 5, sessions at the p50 and p90 of size). A rho 3.10
    /// daemon sends plain lines. A bridge must run the daemon's own rho: a
    /// 3.10 bridge passes the offer on to a 3.11 daemon, then can't read
    /// its zstd, and the connection fails. ssh and `rho-ui serve` learn
    /// the machine from their setup.
    Remote,
    /// Another machine over its daemon's WebSocket bridge: as
    /// [`Self::Remote`], and the hello asks for the daemon's machine, which
    /// comes with its answer rather than a round trip after it (rho 3.12;
    /// an older daemon leaves it out). A bridge has no other way to learn
    /// it.
    Bridge,
}

/// Completes rho's handshake as `hello` over `stream`, to the daemon
/// `where_` (in words for an error, such as `at /run/rho.sock`), within
/// [`HANDSHAKE_DEADLINE`], asking for the daemon's messages as `reach`
/// calls for, and runs the connection's I/O with [`exec::spawn_io`]. Natively,
/// call it on the I/O runtime.
///
/// # Errors
///
/// Fails if the daemon doesn't answer in time or the stream fails; a
/// daemon that answers with another protocol version says which side to
/// update.
pub(crate) async fn handshake(
    stream: impl DaemonStream,
    hello: ClientHello,
    where_: &str,
    reach: Reach,
) -> Result<(Client, Notifications, HelloResponse), DaemonError> {
    let (options, deadline) = match reach {
        Reach::Local => (HandshakeOptions::default(), HANDSHAKE_DEADLINE),
        Reach::Remote => (
            HandshakeOptions::compressed().with_host_info(),
            HANDSHAKE_DEADLINE,
        ),
        Reach::Bridge => (
            HandshakeOptions::compressed().with_host_info(),
            MACHINE_DEADLINE,
        ),
    };
    let options = options.with_hooks_setting();
    let (handshake, io) = Client::handshake_with_io_options(stream, hello, options);
    exec::spawn_io(io);
    match exec::within(deadline, handshake).await {
        Err(_) => Err(DaemonError::Unreachable(format!(
            "Rho {where_} didn't answer the handshake within {} s",
            deadline.as_secs()
        ))),
        Ok(Ok(connected)) => Ok(connected),
        // The daemon answered; its message names the side to update.
        Ok(Err(
            error @ (ClientError::VersionMismatch(_)
            | ClientError::Rpc { .. }
            | ClientError::UnreadableHello(_)),
        )) => Err(error.into()),
        Ok(Err(error)) => Err(DaemonError::Unreachable(format!(
            "couldn't reach Rho {where_}: {error}"
        ))),
    }
}

/// rho-ui's hello: a person's frontend, which answers questions.
pub(crate) fn hello() -> ClientHello {
    ClientHello::frontend(ClientInfo {
        name: "rho-ui".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    })
}

async fn open(target: DaemonTarget, start: Start) -> Result<(Daemon, DaemonEvents), DaemonError> {
    let hello = hello();
    let (client, notifications, hello, machine) = match target {
        #[cfg(local)]
        DaemonTarget::Home { home, rho } => {
            let (client, notifications, hello) = match start {
                Start::IfNone => {
                    let rho = Command::new(crate::rho_install::find_rho(&rho));
                    platform::endpoint::connect_or_start(home, rho, hello).await?
                }
                Start::Never => platform::endpoint::connect_running(home, hello).await?,
            };
            let machine = Machine::this_one(&client).await?;
            (client, notifications, hello, machine)
        }
        #[cfg(local)]
        DaemonTarget::Socket(socket) => {
            let stream = platform::endpoint::connect(&socket)
                .await
                .map_err(|error| {
                    DaemonError::Unreachable(format!(
                        "could not connect to Rho at {}: {error}",
                        socket.display()
                    ))
                })?;
            let where_ = format!("at {}", socket.display());
            let (client, notifications, hello) =
                handshake(stream, hello, &where_, Reach::Local).await?;
            let machine = Machine::this_one(&client).await?;
            (client, notifications, hello, machine)
        }
        #[cfg(ssh)]
        DaemonTarget::Ssh(target) => ssh::connect(&target, hello, start).await?,
        #[cfg(not(target_family = "wasm"))]
        DaemonTarget::Bridge(target) => bridge::connect(&target, hello).await?,
        DaemonTarget::Server(target) => Box::pin(server::connect(&target, hello, start)).await?,
        DaemonTarget::Linked(target) => Box::pin(target.connect(hello)).await?,
    };
    let info = DaemonInfo {
        features: client.daemon_features().clone(),
        version: hello.daemon.version,
        skew: hello.skew.map(|skew| skew.restart),
        home: machine.home,
        paths: machine.paths,
        identity: client.daemon_identity().cloned(),
    };
    let (sender, changes) = mpsc::unbounded();
    let stalls = machine.link.as_ref().and_then(Link::stalls);
    let stalls = stalls.or_else(|| machine.wire.as_ref().and_then(Wire::stalls));
    let browser_watches = SharedRoutes::default();
    let client = Arc::new(client);
    let host = info.serves_host().then(|| Host::new(&client));
    let environment = Arc::new(machine.environment);
    let shells = host
        .clone()
        .and_then(|host| Shells::new(host, Arc::clone(&environment), &info.features));
    let daemon = Daemon {
        host,
        shells,
        client,
        info: Arc::new(info),
        environment,
        link: machine.link,
        wire: machine.wire,
        plain_lists: Arc::default(),
        job_changes: Arc::new(Mutex::new(Some(changes))),
        browser_watches: browser_watches.clone(),
        guest_install: Arc::default(),
        answer_limit: None,
    };
    // Each event with when it happened, and a card with what it is about.
    let events = DaemonEvents {
        notifications: notifications.with_session_event_envelopes(),
        job_changes: sender,
        browser_watches,
        stalls,
    };
    Ok((daemon, events))
}

/// A name unique to this run of the app: its process ID, or in a browser,
/// which has none, a random number, and when it was first asked for.
fn run_name() -> &'static str {
    static RUN: OnceLock<String> = OnceLock::new();
    RUN.get_or_init(|| {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        #[cfg(not(target_family = "wasm"))]
        let run = std::process::id();
        #[cfg(target_family = "wasm")]
        let run = js_sys::Math::random().to_bits();
        format!("rho-ui-{run}-{nanos}")
    })
}

/// Names this process's settings writes (see `ConfigSetParams::writer`):
/// a revision stays good for a writer while only its own writes followed
/// it, so two quick changes from this app never conflict with each other.
fn writer() -> &'static ConfigWriter {
    static WRITER: OnceLock<ConfigWriter> = OnceLock::new();
    WRITER.get_or_init(|| ConfigWriter::new(run_name()))
}

/// rho-ui's own name for one prompt, which makes sending it again safe:
/// the daemon starts no second turn for a prompt whose key is that of the
/// session's latest turn, and answers with that turn. Make one per prompt
/// and send it with every try of that prompt ([`Daemon::prompt`]), as
/// after a connection that closed before the daemon answered.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct PromptKey(IdempotencyKey);

impl PromptKey {
    /// A key no other prompt of this run, or of any earlier one, has.
    pub fn generate() -> Self {
        static SENT: AtomicU64 = AtomicU64::new(0);
        let n = SENT.fetch_add(1, Ordering::Relaxed);
        Self(IdempotencyKey::new(format!("{}-{n}", run_name())))
    }
}

/// What every session this client opens gets, as rho's terminal UI asks:
/// `idle_wake: turn`, so a turn ends while the background work it started
/// runs on, and the daemon starts a turn of its own when that work
/// finishes; and `sign_in: later`, so a session whose model has no
/// credentials opens signed out, for the user to sign in from it.
///
/// This is the one place a session's setup is made, for `rho/session/new`,
/// `rho/session/fork` and `rho/session/attach` alike; a new lead's adds the
/// directories it reaches ([`Daemon::new_lead`]). rho-ui draws the
/// surfaces a session's `ui` tool shows (`surface.rs`), so it also asks for
/// `surfaces: drawn`: a session it opens has the tool, and every attach
/// counts it among the clients a waiting `ui` call can be answered in.
/// The input card masks a secret, so it asks for `session_secret_asks:
/// shown`: a session it opens may ask the user for one for its commands.
/// It asks for `secret_asks: shown` too, which only a Rho before 3.16
/// reads: there the agent asks for an MCP server's secret instead. An
/// attach leaves both as the session's opener set them.
fn session_setup() -> rho_protocol::SessionSetup {
    rho_protocol::SessionSetup {
        idle_wake: IdleWake::Turn,
        sign_in: SignIn::Later,
        surfaces: rho_protocol::Surfaces::Drawn,
        secret_asks: rho_protocol::SecretAsks::Shown,
        session_secret_asks: rho_protocol::SecretAsks::Shown,
        ..Default::default()
    }
}

/// How many bytes of a session's newest saved entries an attach or observe
/// replays: rho #2242 measured 64 KiB to open p50, p90 and p99 sessions
/// in about 5 s cold on the plane-geo netem rig, where a whole replay of a
/// p99 one took minutes. The entries before them page in on scroll
/// ([`Daemon::history`]). A daemon from before windows replays it all.
pub(crate) const REPLAY_WINDOW_BYTES: u64 = 64 * 1024;

/// The window every attach and observe asks for, local or remote alike.
fn window() -> ReplayWindow {
    ReplayWindow::new(REPLAY_WINDOW_BYTES)
}

impl Daemon {
    /// Connects to the daemon, starting it first if `target` says how.
    /// Dropping the future gives up the attempt: whatever it started to
    /// reach the daemon, such as an ssh connection still signing in or the
    /// setup script on the machine, stops with it. An ssh connection that
    /// signed in stays for 10 minutes, for the next attempt to reach that
    /// machine.
    ///
    /// # Errors
    ///
    /// Fails if no daemon runs and rho cannot be run or its daemon does not
    /// start, the socket refuses the connection, ssh cannot reach the
    /// machine, the daemon doesn't answer the handshake in time, or it
    /// speaks another protocol version; the message then says which side
    /// to update.
    pub async fn connect(target: DaemonTarget) -> Result<(Daemon, DaemonEvents), DaemonError> {
        exec::on_io(open(target, Start::IfNone)).await?
    }

    /// Connects to the daemon as [`Self::connect`] does, but never starts
    /// one: for a daemon that said it restarts, or that another client
    /// replaces ([`DaemonEnding`]), which must not find a second one
    /// started meanwhile. A socket left listening across a restart, as on
    /// Unix, has the handshake wait until the daemon answers.
    ///
    /// # Errors
    ///
    /// As [`Self::connect`], and when no daemon answers yet.
    pub async fn connect_running(
        target: DaemonTarget,
    ) -> Result<(Daemon, DaemonEvents), DaemonError> {
        exec::on_io(open(target, Start::Never)).await?
    }

    /// Whether `other` is this same connection, not one made since: a
    /// browser watch lives only as long as the connection that made it.
    pub fn is_same_connection(&self, other: &Daemon) -> bool {
        Arc::ptr_eq(&self.client, &other.client)
    }

    /// Which connection this is, to tell it from another later.
    pub fn connection(&self) -> Connection {
        Connection(Arc::downgrade(&self.client))
    }

    /// Who answered `rho/hello`.
    pub fn info(&self) -> &DaemonInfo {
        &self.info
    }

    /// How to run scripts on the daemon's machine, for one reached through
    /// ssh or `rho-ui serve`.
    pub fn link(&self) -> Option<&Link> {
        self.link.as_ref()
    }

    /// Whether its daemon listens on this machine, reached at its own
    /// socket or pipe.
    #[cfg(local)]
    pub(crate) fn is_direct(&self) -> bool {
        self.link.is_none() && self.wire.is_none()
    }

    /// Its machine's files, folders and forge CLI, through host calls:
    /// `None` from a daemon before rho 3.11, which has none of them.
    pub fn host(&self) -> Option<&Host> {
        self.host.as_ref()
    }

    /// Its machine's terminals: `None` from a daemon before rho 3.12, which
    /// runs none.
    pub fn shells(&self) -> Option<&Shells> {
        self.shells.as_ref()
    }

    /// The PATH its sessions find programs on.
    pub fn session_path(&self) -> Option<&str> {
        let mut variables = self.environment.iter();
        variables.find_map(|(name, value)| (name == "PATH").then_some(value))
    }

    /// Closes the ssh link or the WebSocket under this connection, as when a fresh one replaced it after it stalled
    /// ([`DaemonEvent::Stalled`]): requests still waiting on it fail as
    /// [`DaemonError::Closed`], and its events end. An ssh link's scripts
    /// end too. Does nothing for a daemon reached another way.
    pub fn close(&self) {
        if let Some(link) = &self.link {
            link.close();
        }
        if let Some(wire) = &self.wire {
            wire.close();
        }
    }

    /// Saved sessions in every workspace, newest first, each with the agent
    /// it runs as, the session that started it and its mark, and the
    /// sessions they started on linked machines. A rho from before
    /// `rho/session/list_detailed` (`MethodNotFound`), as on a machine not
    /// updated yet, lists them with none of those, and isn't asked for it
    /// again on this connection.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn list_sessions(&self) -> Result<SessionListing, DaemonError> {
        self.list_sessions_by_page(|_| {}).await
    }

    /// [`Self::list_sessions`], which, when it takes several pages, hands
    /// `part` each as it lands: a busy daemon takes seconds for each. From a
    /// rho whose first page brings the later ones' sessions that place all
    /// others, `part` gets that page with those, and no other.
    ///
    /// # Errors
    ///
    /// As [`Self::list_sessions`], also once `part` had some pages.
    pub async fn list_sessions_by_page(
        &self,
        mut part: impl FnMut(&SessionListing),
    ) -> Result<SessionListing, DaemonError> {
        if !self.plain_lists.load(Ordering::Relaxed) {
            let detailed = self
                .list_pages::<methods::SessionListDetailed>(&mut part, |page| {
                    let sessions = page.sessions.into_iter();
                    let listing = SessionListing {
                        sessions: sessions.map(SessionSummary::from_detailed).collect(),
                        remote: page.remote,
                        by_holder: page.remote_by_holder,
                    };
                    let top = page.top.into_iter().map(SessionSummary::from_detailed);
                    (listing, page.next_cursor, top.collect())
                })
                .await;
            match detailed {
                Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => {
                    self.plain_lists.store(true, Ordering::Relaxed);
                }
                listed => return listed.map_err(DaemonError::from),
            }
        }
        let listing = self
            .list_pages::<methods::SessionList>(&mut part, |page| {
                let sessions = page.sessions.into_iter();
                let listing = SessionListing {
                    sessions: sessions.map(SessionSummary::from_wire).collect(),
                    ..SessionListing::default()
                };
                (listing, page.next_cursor, Vec::new())
            })
            .await?;
        Ok(listing)
    }

    /// Every page of the session list method `M`, from the first, each read
    /// by `read` into its sessions, with the sessions started elsewhere that
    /// it lists (on the first page alone), and the next page's cursor;
    /// newest first, each session once. A session saved while the pages are
    /// read moves ahead of the cursor, onto the first page, so no later page
    /// lists it: with more than one page, the first is read again, and its
    /// rows win. `part` is given each before the next is asked for.
    async fn list_pages<M>(
        &self,
        part: &mut impl FnMut(&SessionListing),
        read: impl Fn(M::Result) -> (SessionListing, Option<String>, Vec<SessionSummary>),
    ) -> Result<SessionListing, ClientError>
    where
        M: methods::Method<Params = SessionListParams>,
    {
        let page = async |cursor, limit| {
            let params = SessionListParams {
                cwd: None,
                cursor,
                limit,
            };
            Ok::<_, ClientError>(read(self.client.request::<M>(&params).await?))
        };
        let (mut listing, mut next, top) = page(None, Some(SESSIONS_PAGE)).await?;
        if next.is_none() {
            return Ok(listing);
        }
        // `top` is shown but not kept: its sessions come again on their pages.
        let (alone, has_top) = (listing.sessions.len(), !top.is_empty());
        listing.sessions.extend(top);
        part(&listing);
        listing.sessions.truncate(alone);
        while let Some(cursor) = next {
            let (more, after, _) = page(Some(cursor), Some(SESSIONS_PAGE)).await?;
            if !has_top {
                part(&more);
            }
            listing.sessions.extend(more.sessions);
            next = after;
        }
        // Rho's own page size, 100, holds all that was saved meanwhile.
        let (first, ..) = page(None, None).await?;
        let mut listed = HashSet::new();
        let mut sessions: Vec<_> = first
            .sessions
            .into_iter()
            .chain(listing.sessions)
            .filter(|session| listed.insert(session.id.clone()))
            .collect();
        sessions.sort_by_key(|session| Reverse(session.updated_at));
        Ok(SessionListing { sessions, ..first })
    }

    /// What the daemon is doing now: what stopping or restarting it would
    /// cut short, and the upgrade it waits to run. Nothing pushes it; ask
    /// again to refresh.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn status(&self) -> Result<DaemonStatus, DaemonError> {
        let status = self
            .client
            .request::<methods::StatusAnswered>(&StatusParams {})
            .await?;
        let (clients, service, status) = (status.clients, status.service, status.status);
        Ok(DaemonStatus {
            in_progress: status.in_progress,
            clients,
            upgrade: status.upgrade.map(|upgrade| PendingUpgrade {
                version: upgrade.version,
                waiting_for: upgrade.waiting_for,
            }),
            service,
        })
    }

    /// Stops the daemon: it closes every connection, this one too, cuts
    /// its turns short and exits. The next client that starts it, as
    /// [`Self::connect`] does, starts it afresh.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn stop(&self) -> Result<(), DaemonError> {
        self.client.request::<methods::Stop>(&StopParams {}).await?;
        Ok(())
    }

    /// Restarts the daemon in place now, into the program installed: every
    /// followed session gets [`Detached::Restarting`] and the connection
    /// closes, so connect again. Turns under way are cut short; a rho that
    /// resumes them carries each on once a client attaches to its session
    /// again, as `idle_wake: turn` (see `session_setup`) lets it start
    /// turns of its own.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn restart(&self) -> Result<(), DaemonError> {
        self.client
            .request::<methods::Restart>(&RestartParams {})
            .await?;
        Ok(())
    }

    /// Opens a new session in `cwd`, or in a new worktree of the
    /// repository `cwd` is in, as `checkout` says, whose tools reach
    /// `added_dirs` too, as they are: the other projects it works in, on
    /// the same machine. Nothing follows it yet:
    /// create its [`crate::Session`], then [`Self::attach`]. Until its
    /// first prompt the session is saved nowhere, and the daemon discards
    /// it once no client follows it, with its worktree when that is still
    /// clean.
    ///
    /// # Errors
    ///
    /// Fails if the daemon cannot open the session, as when `cwd` is in no
    /// git repository for a new worktree, an added directory isn't one, or
    /// the connection is gone. A model with no credentials opens signed
    /// out, and its turns fail until a sign-in; see
    /// [`crate::Session::auth`].
    ///
    /// On `with`'s runtime: one other than rho's own loop runs that
    /// runtime's built-in agent, with rho's prompt and tools, and only a
    /// daemon that lists its runtimes ([`Self::list_runtimes`]) opens one.
    /// A runtime this machine can't run may still open, and fail its first
    /// turn. A mode or runtime options asked for that the daemon refuses,
    /// as Devin refuses any mode but Bypass, fail the open.
    pub async fn new_session(
        &self,
        cwd: &Path,
        added_dirs: &[PathBuf],
        checkout: Checkout,
        with: OpenWith,
    ) -> Result<SessionSetup, DaemonError> {
        self.open_session(cwd, None, checkout, added_dirs, with)
            .await
    }

    /// The models rho's own loop runs that this client's credentials
    /// reach, the user's favorites first, labelled as a session's options
    /// label them (`rho/model/list`): what a session on rho may switch to,
    /// for a picker that lists them beside another runtime's session. The
    /// connection then hears of changes to them as
    /// [`DaemonEvent::AgentSettingsChanged`].
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the request or the connection is gone.
    pub async fn list_models(&self) -> Result<Vec<ModelChoice>, DaemonError> {
        let params = ModelListParams {
            environment: ClientEnvironment::clone(&self.environment),
        };
        let list = self
            .client
            .request::<methods::ModelListMethod>(&params)
            .await?;
        Ok(list.models.iter().map(ModelChoice::from_wire).collect())
    }

    /// The runtimes a new session may run on, rho's own first, each with
    /// the models it offers and why this machine can't run it, if it
    /// can't; one a newer daemon added is left out. `None` from a daemon
    /// before rho 3.10, which runs sessions on rho's own loop alone.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the request or the connection is gone.
    pub async fn list_runtimes(&self) -> Result<Option<Vec<RuntimeInfo>>, DaemonError> {
        self.request_runtimes(self.runtime_list_params()).await
    }

    /// Like [`Self::list_runtimes`], but only for a person opening the picker:
    /// Rho may check the machine's current PATH for a missing program.
    ///
    /// # Errors
    ///
    /// As [`Self::list_runtimes`].
    pub async fn discover_runtimes(&self) -> Result<Option<Vec<RuntimeInfo>>, DaemonError> {
        self.request_runtimes(self.runtime_list_params().with_path_refresh())
            .await
    }

    fn runtime_list_params(&self) -> rho_protocol::RuntimeListParams {
        rho_protocol::RuntimeListParams::new(ClientEnvironment::clone(&self.environment))
    }

    async fn request_runtimes(
        &self,
        params: rho_protocol::RuntimeListParams,
    ) -> Result<Option<Vec<RuntimeInfo>>, DaemonError> {
        match self.client.request::<methods::RuntimeList>(&params).await {
            Ok(list) => {
                let defaults = self
                    .info()
                    .features
                    .contains(&DaemonFeature::RuntimeDefaults);
                let listed = if self
                    .info()
                    .features
                    .contains(&DaemonFeature::PersonRuntimeOptions)
                {
                    OptionsListed::ForPeople
                } else {
                    OptionsListed::Every
                };
                Ok(Some(
                    list.runtimes
                        .iter()
                        .filter_map(|info| RuntimeInfo::from_wire(info, listed))
                        .map(|mut info| {
                            info.defaults &= defaults;
                            info
                        })
                        .collect(),
                ))
            }
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Installs the program `runtime`'s sessions run on the daemon's
    /// machine, where [`RuntimeInfo::install`] offers it, and waits until
    /// the install is over, which can take minutes. One under way is
    /// joined. [`Self::list_runtimes`] then says whether a session can run
    /// there: the program may still lack something it needs.
    ///
    /// # Errors
    ///
    /// Fails if the install does, saying why in the message's first line,
    /// then how the installer's output ended. With
    /// [`DaemonError::Closed`] or [`DaemonError::Stopping`] the connection
    /// went first: an install the daemon still runs goes on.
    pub async fn install_runtime(&self, runtime: Runtime) -> Result<(), DaemonError> {
        let params = rho_protocol::RuntimeInstallParams::new(runtime.to_wire());
        self.client
            .request::<methods::RuntimeInstallMethod>(&params)
            .await?;
        Ok(())
    }

    /// Opens a new session as [`LEAD_AGENT`] in `cwd`, the lead's own
    /// folder, which must exist, opened `with` its runtime and what is asked
    /// of it, whose tools reach `added_dirs` too: the
    /// projects it may work in, which its first turn knows and its options
    /// list ([`crate::Session::added_dirs`]). It is followed and saved as
    /// [`Self::new_session`] says: the directories are saved with it at its
    /// first prompt, not before.
    ///
    /// # Errors
    ///
    /// Fails if `cwd` or one of `added_dirs` is not an absolute path to an
    /// existing directory, the daemon's rho has no lead agent (an older rho
    /// refuses it as an unknown agent) or can't run it on `with`'s runtime,
    /// or the connection is gone. A daemon that runs agents on rho's own
    /// loop alone ([`DaemonInfo::runs_agents_on_runtimes`]) isn't asked for
    /// another.
    pub async fn new_lead(
        &self,
        cwd: &Path,
        added_dirs: &[PathBuf],
        with: OpenWith,
    ) -> Result<SessionSetup, DaemonError> {
        // One before rho 3.10 would open it on rho's loop without a word.
        if let Some(runtime) = with.runtime.external() {
            if !self.info().runs_agents_on_runtimes() {
                return Err(DaemonError::Refused(format!(
                    "Rho there is too old to run a lead on {}.",
                    runtime.name()
                )));
            }
        }
        self.open_session(cwd, Some(LEAD_AGENT), Checkout::Local, added_dirs, with)
            .await
    }

    /// Whether a new lead can run on Claude Code: the daemon runs agents on
    /// other runtimes, and lists it for the [`LEAD_AGENT`] a lead's folder
    /// loads, which may be the user's own.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't list its agents or the connection is gone.
    pub async fn leads_run_on_claude_code(&self) -> Result<bool, DaemonError> {
        if !self.info().runs_agents_on_runtimes() {
            return Ok(false);
        }
        let listed = self.agents(None).await?;
        Ok((listed.iter().flat_map(|listed| &listed.agents))
            .find(|agent| agent.id == LEAD_AGENT)
            .is_some_and(|lead| lead.runtimes.contains(&Runtime::ClaudeCode.to_wire())))
    }

    /// Sends `rho/session/new` as `agent`, or the default agent with `None`,
    /// for a session whose tools reach `added_dirs` besides `cwd`, opened
    /// `with` what it names. The mode goes only to a daemon that opens a
    /// session in the one asked for, and the runtime's options only to one
    /// that takes them, for another runtime than rho's, and the model only
    /// to one that opens a session on it: an earlier one ignores them.
    async fn open_session(
        &self,
        cwd: &Path,
        agent: Option<&str>,
        checkout: Checkout,
        added_dirs: &[PathBuf],
        with: OpenWith,
    ) -> Result<SessionSetup, DaemonError> {
        let features = &self.info().features;
        let mut setup = session_setup();
        setup.additional_directories = added_dirs.to_vec();
        setup.model = with
            .model
            .filter(|_| with.runtime == Runtime::Rho)
            .filter(|_| features.contains(&DaemonFeature::SetupModels))
            .map(|model| SetupModel::new(model.into_wire()));
        let params = SessionNewParams {
            cwd: cwd.to_path_buf(),
            environment: self.session_environment(),
            agent: agent.map(str::to_owned),
            setup,
            parent: None,
            grant: None,
            worktree: checkout == Checkout::NewWorktree,
        };
        let mode = with
            .mode
            .filter(|_| features.contains(&DaemonFeature::NewSessionPermissionMode));
        let runtime_options = match with.runtime.external() {
            Some(_) if features.contains(&DaemonFeature::RuntimeOptions) => with.runtime_options,
            _ => BTreeMap::new(),
        };
        // The plain request, unless there is another runtime or a mode to
        // send: a daemon before rho 3.10 reads no query.
        let response = if with.runtime.external().is_some() || mode.is_some() {
            let mut query = SessionNewQuery::new(
                params.clone(),
                with.runtime.external().map(Runtime::to_wire),
            );
            query.permission_mode = mode.map(PermissionMode::to_wire);
            query.runtime_options = runtime_options;
            self.client
                .request::<methods::SessionNewQueried>(&query)
                .await?
        } else {
            self.client.request::<methods::SessionNew>(&params).await?
        };
        Ok(SessionSetup {
            id: response.session.into(),
            options: response.options,
            worktree: response.worktree.map(|worktree| Worktree {
                branch: worktree.branch,
                path: worktree.path,
            }),
            agent: params.agent,
        })
    }

    /// Opens a fork of saved session `id`: a side chat that starts from its
    /// conversation as last saved and never writes back to it. It works
    /// where `id` does, as its agent, on its model, in supervised mode (or
    /// plan mode, when `id` is in it). Nothing follows it yet: create its
    /// [`crate::Session`], then [`Self::attach`], which replays the
    /// conversation it forked. The daemon lists no fork, and deleting `id`
    /// deletes its forks.
    ///
    /// # Errors
    ///
    /// Fails if `id` has saved nothing yet, is a fork itself or a
    /// subagent's session, another process has it open, the daemon is
    /// older than forks (`MethodNotFound`), or the connection is gone.
    pub async fn fork_session(&self, id: &SessionId) -> Result<SessionSetup, DaemonError> {
        let params = SessionForkParams {
            session: id.to_wire(),
            environment: self.session_environment(),
            setup: session_setup(),
        };
        let response = self.client.request::<methods::SessionFork>(&params).await?;
        Ok(SessionSetup {
            id: response.session.into(),
            options: response.options,
            worktree: None,
            agent: None,
        })
    }

    /// Follows session `id`, reopening it in the daemon if it was unloaded.
    /// The daemon replays the conversation as [`DaemonEvent::Update`]s,
    /// then sends what happens next. With `after`, from
    /// [`crate::Session::reattach`], it replays only the events after it,
    /// if it still has them, or else those after the last saved entry
    /// `after` names, which only a daemon that resumes from one marks. The
    /// replay may arrive before this returns, so create the session's
    /// [`crate::Session`] first; it keeps the events until
    /// [`crate::Session::attached`] gets this answer. The session's ended
    /// background work comes with it, from a daemon that keeps it.
    ///
    /// # Errors
    ///
    /// Fails if the session does not exist, another process such as a 2.x
    /// rho has it open, or the connection is gone.
    pub async fn attach(
        &self,
        id: &SessionId,
        after: Option<&Cursor>,
    ) -> Result<Attached, DaemonError> {
        self.attach_as(id, after, Attendance::Person).await
    }

    /// [`Self::attach`], where the person doesn't see what the session runs
    /// without ([`crate::Session::missing_hooks`]): rho refuses to open it
    /// while a hook that blocks tools may be missing. One it has loaded is
    /// attached to as it is, and a daemon older than that opens any.
    ///
    /// # Errors
    ///
    /// As [`Self::attach`], and [`DaemonError::Refused`] for a missing hook.
    pub async fn attach_unattended(
        &self,
        id: &SessionId,
        after: Option<&Cursor>,
    ) -> Result<Attached, DaemonError> {
        self.attach_as(id, after, Attendance::Nobody).await
    }

    async fn attach_as(
        &self,
        id: &SessionId,
        after: Option<&Cursor>,
        attendance: Attendance,
    ) -> Result<Attached, DaemonError> {
        let (after, entry, known) = Cursor::parts(after);
        let params = SessionAttachParams {
            session: id.to_wire(),
            after,
            environment: self.session_environment(),
            setup: session_setup(),
        };
        let mut query = SessionAttachQuery::new(params)
            .with_window(window())
            .with_known_surfaces(known.iter().cloned());
        if attendance == Attendance::Nobody {
            query = query.unattended();
        }
        if let Some(entry) = entry {
            query = query.with_after_entry(entry);
        }
        if let Some(deferral) = self.deferral() {
            query = query.with_defer_tool_output(deferral);
        }
        let attach = self.client.request::<methods::SessionAttachQueried>(&query);
        let (ended, answer) = futures::future::join(self.ended_background(id), attach).await;
        Ok(Attached {
            observed: false,
            answer: Box::new(answer.map_err(|error| match error {
                ClientError::Rpc { error, .. }
                    if error.error_code() == Some(ErrorCode::SessionNotFound) =>
                {
                    DaemonError::SessionMissing(error.message)
                }
                other => DaemonError::from(other),
            })?),
            ended: ended?,
        })
    }

    /// Follows session `id` without taking part in it, as for a subagent's
    /// session while its run writes it, which can't be attached to then;
    /// an attach once the run ended keeps the parent from following the
    /// subagent up. A loaded session is followed as [`Self::attach`] follows it; an
    /// unloaded one replays as saved, then [`Detached::Unloaded`] ends it,
    /// as it ends a subagent's run. Events arrive as for an attach, so
    /// create the session's [`crate::Session`] first. `after` is as for
    /// [`Self::attach`]; a session observed unloaded has no stream, so it
    /// resumes after its saved entry or replays whole.
    ///
    /// # Errors
    ///
    /// Fails if the session does not exist, a subagent's run has not opened
    /// it yet, or the connection is gone.
    pub async fn observe(
        &self,
        id: &SessionId,
        after: Option<&Cursor>,
    ) -> Result<Attached, DaemonError> {
        let (after, entry, known) = Cursor::parts(after);
        let params = SessionObserveParams {
            session: id.to_wire(),
            after,
        };
        let mut query = SessionObserveQuery::new(params)
            .with_window(window())
            .with_known_surfaces(known.iter().cloned());
        if let Some(entry) = entry {
            query = query.with_after_entry(entry);
        }
        if let Some(deferral) = self.deferral() {
            query = query.with_defer_tool_output(deferral);
        }
        let observe = self
            .client
            .request::<methods::SessionObserveQueried>(&query);
        let (ended, answer) = futures::future::join(self.ended_background(id), observe).await;
        Ok(Attached {
            observed: true,
            answer: Box::new(answer?),
            ended: ended?,
        })
    }

    /// The settings of session `id`, read once: as it runs where the daemon
    /// has it loaded, else as saved, without loading it. This connection
    /// must not follow the session, and may only once this is done: it would
    /// stop following it.
    ///
    /// # Errors
    ///
    /// Fails if the session does not exist, or the connection is gone.
    pub async fn read_options(&self, id: &SessionId) -> Result<SessionOptions, DaemonError> {
        let params = SessionObserveParams {
            session: id.to_wire(),
            after: None,
        };
        // Nothing of the conversation is wanted: the window's least.
        let mut query = SessionObserveQuery::new(params).with_window(ReplayWindow::new(0));
        if let Some(deferral) = self.deferral() {
            query = query.with_defer_tool_output(deferral);
        }
        let observe = self
            .client
            .request::<methods::SessionObserveQueried>(&query);
        let answer = observe.await?;
        // One the daemon has loaded is followed now.
        self.detach(id).await?;
        Ok(SessionOptions::from_wire(&answer.response.options))
    }

    /// What the daemon kept of session `id`'s ended background work, for
    /// [`Self::attach`] and [`Self::observe`], asked for alongside them, so
    /// opening a session waits no longer; `None` from a daemon that keeps
    /// none. A piece both it and the attach's list or events name is told
    /// apart by its ID ([`crate::Session::attached`]).
    async fn ended_background(
        &self,
        id: &SessionId,
    ) -> Result<Option<SessionBackgroundEndedResponse>, DaemonError> {
        if !self.info.keeps_ended_background() {
            return Ok(None);
        }
        let params = SessionBackgroundEndedParams::new(id.to_wire());
        let ended = self
            .client
            .request::<methods::SessionBackgroundEnded>(&params)
            .await?;
        Ok(Some(ended))
    }

    /// Stops following session `id`. The session and any turn it runs stay
    /// in the daemon.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn detach(&self, id: &SessionId) -> Result<(), DaemonError> {
        let params = SessionDetachParams {
            session: id.to_wire(),
        };
        self.client
            .request::<methods::SessionDetach>(&params)
            .await?;
        Ok(())
    }

    /// A prompt that waits in a busy session's queue, if the daemon keeps
    /// one, and there does as `during` says.
    fn prompt_query(
        &self,
        id: &SessionId,
        prompt: &Prompt,
        key: &PromptKey,
        during: During,
    ) -> Option<SessionPromptQuery> {
        let query = SessionPromptQuery::new(SessionPromptParams {
            session: id.to_wire(),
            content: prompt.to_wire(),
            timeout_ms: None,
            environment: self.prompt_environment(),
            grant: None,
            idempotency_key: Some(key.0.clone()),
            author: rho_protocol::PromptAuthor::Person,
        });
        if let Some(about) = prompt.about() {
            return self
                .info
                .prompt_about()
                .then(|| query.steering().about(about.clone()));
        }
        Some(match during {
            During::Steer if self.info.keeps_steers() => query.steering(),
            _ if self.info.keeps_queue() => query.queued(),
            _ => query,
        })
    }

    /// Sends a prompt, named `key`. Returns once its turn began; pass the
    /// turn to [`crate::Session::turn_began`]. The turn itself streams as
    /// events. In a session with a turn under way, a daemon that
    /// [`DaemonInfo::keeps_queue`] keeps it for a turn of its own. Sending it
    /// again with the same key, on this connection or a later one, answers
    /// with the same turn, though others may have run since, and starts no
    /// other. A daemon without [`DaemonFeature::PromptRetries`] forgets the
    /// key once another turn starts on the session.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the prompt, or the turn ended before it
    /// began; [`DaemonError::Busy`] when the session already runs a turn and
    /// the daemon didn't keep the prompt, as it never keeps a command.
    /// Nothing was added to the session in that case. A prompt too large
    /// for one message to the daemon (see [`crate::MAX_PROMPT_ATTACHMENT_BYTES`])
    /// is [`DaemonError::Refused`], and the connection stays up.
    /// [`DaemonError::Stopping`] and [`DaemonError::Closed`] may come
    /// before or after the turn began: send it again, with `key`, once
    /// connected again.
    pub async fn prompt(
        &self,
        id: &SessionId,
        prompt: &Prompt,
        key: &PromptKey,
    ) -> Result<Prompted, DaemonError> {
        self.prompt_during(id, prompt, key, During::Wait).await
    }

    /// [`Self::prompt`], but a session with a turn under way does with it as
    /// `during` says: a daemon that [`DaemonInfo::keeps_steers`] keeps one
    /// with [`During::Steer`] until that turn reads it, or else ends.
    ///
    /// # Errors
    ///
    /// As [`Self::prompt`].
    pub async fn prompt_during(
        &self,
        id: &SessionId,
        prompt: &Prompt,
        key: &PromptKey,
        during: During,
    ) -> Result<Prompted, DaemonError> {
        let query = self
            .prompt_query(id, prompt, key, during)
            .ok_or_else(|| DaemonError::Refused("Update Rho to reply or react.".into()))?;
        let answer = self
            .client
            .request::<methods::SessionPromptQueried>(&query)
            .await
            .map_err(message_error)?;
        Ok(Prompted::from_wire(&answer))
    }

    /// Adds `steer` to the running turn's next model request, whichever
    /// client started the turn. Returns once the turn accepted it; record
    /// it with [`crate::Session::steer_sent`]. It reaches the conversation
    /// as a user message when the model reads it, and a turn that ends
    /// first drops it. Send attachments only to a daemon that
    /// [`DaemonInfo::steers_with_attachments`]: an earlier one drops them.
    /// Reuse `key` only for retries of this steer. Where supported, `turn`
    /// stops a delayed request from steering the next turn.
    ///
    /// # Errors
    ///
    /// Fails with [`DaemonError::Busy`] if no model request is taking
    /// input, as between turns, and with [`DaemonError::Refused`] if the
    /// attachments don't fit in one message or the daemon refuses one.
    pub async fn steer(
        &self,
        id: &SessionId,
        steer: &Prompt,
        key: &PromptKey,
        turn: Option<&TurnId>,
    ) -> Result<SteerId, DaemonError> {
        if steer.about().is_some() {
            return Err(DaemonError::Refused(
                "Send replies and reactions as messages instead.".into(),
            ));
        }
        let params = SessionSteerParams {
            session: id.to_wire(),
            text: steer.text().to_owned(),
        };
        let mut query = SessionSteerQuery::new(params, steer.attachments_to_wire());
        if self.info.features.contains(&DaemonFeature::SteerRetries) {
            query = query.with_idempotency_key(key.0.clone());
        }
        if let Some(turn) = turn.filter(|_| self.info.uploads_attachments()) {
            query = query.with_expected_turn(turn.to_wire());
        }
        let response = self
            .client
            .request::<methods::SessionSteerQueried>(&query)
            .await
            .map_err(message_error)?;
        Ok(SteerId(response.id.as_str().to_owned()))
    }

    /// Withdraws steer `steer` of session `id` before the model reads it.
    ///
    /// # Errors
    ///
    /// Fails if no model request is taking input, as between turns, or the
    /// connection is gone.
    pub async fn unsteer(&self, id: &SessionId, steer: &SteerId) -> Result<Unsteered, DaemonError> {
        let params = SessionUnsteerParams {
            session: id.to_wire(),
            id: rho_protocol::SteerId::new(steer.0.as_str()),
        };
        let response = self
            .client
            .request::<methods::SessionUnsteer>(&params)
            .await?;
        Ok(match response.outcome {
            // `not_found`: the turn that held it ended, which dropped it.
            UnsteerOutcome::Withdrawn | UnsteerOutcome::NotFound => Unsteered::Withdrawn,
            _ => Unsteered::Kept,
        })
    }

    /// Stops the running turn, if any: only `turn`, where given, so a stop
    /// that comes as it ends never reaches the queued message that runs
    /// next. A daemon that doesn't [`DaemonInfo::keeps_queue`] stops
    /// whichever runs.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn cancel(&self, id: &SessionId, turn: Option<&TurnId>) -> Result<(), DaemonError> {
        let params = SessionCancelParams {
            session: id.to_wire(),
        };
        let query = match turn {
            Some(turn) => SessionCancelQuery::of_turn(params, turn.to_wire()),
            None => params.into(),
        };
        self.client
            .request::<methods::SessionCancelQueried>(&query)
            .await?;
        Ok(())
    }

    /// Asks the daemon to stop background work `work` of session `id`.
    /// Returns once the stop is asked for: the work ends shortly after,
    /// and the session's background list then says how.
    ///
    /// # Errors
    ///
    /// Fails if the work already ended or the session does not know it,
    /// the session is not loaded, or the connection is gone.
    pub async fn stop_background(
        &self,
        id: &SessionId,
        work: &BackgroundId,
    ) -> Result<(), DaemonError> {
        let params = SessionBackgroundStopParams {
            session: id.to_wire(),
            work: work.0.clone(),
        };
        self.client
            .request::<methods::SessionBackgroundStop>(&params)
            .await?;
        Ok(())
    }

    /// Answers open request `request` of session `id` with `answer`, and
    /// says whether the daemon took it ([`Answered`]).
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the answer, which leaves any request of
    /// that id open, or the connection is gone, when the answer may or may
    /// not have arrived.
    pub async fn answer(
        &self,
        id: &SessionId,
        request: InputId,
        answer: &Answer,
    ) -> Result<Answered, DaemonError> {
        let params = SessionAnswerParams {
            session: id.to_wire(),
            request: rho_protocol::InputRequestId(request.0),
            answer: answer.0.clone(),
        };
        match self.client.request::<methods::SessionAnswer>(&params).await {
            Ok(_) => Ok(Answered::Taken),
            Err(error) if error.error_code() == Some(ErrorCode::InputNotOpen) => {
                Ok(Answered::NotOpen)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Hands session `id` what the user did on a surface its `ui` tool
    /// showed ([`crate::surface::SurfaceStore::act`]). A `ui` call waiting
    /// on the surface returns the action; otherwise the model reads it at
    /// its turn's next boundary, or in a turn the daemon starts for it.
    ///
    /// # Errors
    ///
    /// [`SurfaceActionError::Stale`] if the session has no such surface,
    /// or no such action on it, as after the daemon reloaded the session
    /// from a block it now reads differently: the surface shown is not
    /// the session's. [`SurfaceActionError::Failed`] if the daemon refuses
    /// for another reason or the connection is gone; the action can be
    /// sent again.
    pub async fn surface_action(
        &self,
        id: &SessionId,
        action: &SurfaceAction,
    ) -> Result<(), SurfaceActionError> {
        let params = SessionSurfaceActionParams {
            session: id.to_wire(),
            surface: action.surface().to_owned(),
            action: action.action.clone(),
            data_model: action.data_model.clone(),
        };
        match self
            .client
            .request::<methods::SessionSurfaceAction>(&params)
            .await
        {
            Ok(_) => Ok(()),
            // rho has no error code of its own for a surface the session
            // does not have; it answers `InvalidParams`, which a request
            // this client builds is not otherwise.
            Err(error) if error.error_code() == Some(ErrorCode::InvalidParams) => Err(
                SurfaceActionError::Stale(DaemonError::from(error).to_string()),
            ),
            Err(error) => Err(SurfaceActionError::Failed(error.into())),
        }
    }

    /// Stops open request `request`'s timeout, so it waits for an answer,
    /// as once the user starts on it. The session then hears the request
    /// was held. A request that closed meanwhile needs no holding.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses or the connection is gone; the request
    /// may then still time out.
    pub async fn hold(&self, id: &SessionId, request: InputId) -> Result<(), DaemonError> {
        let params = SessionHoldParams {
            session: id.to_wire(),
            request: rho_protocol::InputRequestId(request.0),
        };
        match self.client.request::<methods::SessionHold>(&params).await {
            Ok(_) => Ok(()),
            Err(error) if error.error_code() == Some(ErrorCode::InputNotOpen) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Applies `change` to session `id`'s settings, returning all of them as
    /// they stand now. Changing one setting can move others (a new model has
    /// different reasoning levels or fast mode). While a turn runs, the daemon
    /// applies the change, and answers, once the turn ends. A new model for
    /// a session with a reply since its first turn or its last handoff
    /// hands it off first, as [`Self::switch_model`] says. A model sent
    /// here skips the question [`crate::Session::switch_to`] says to ask:
    /// send one only to a session just opened, and switch any other
    /// through [`Self::switch_model`].
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the change or the connection is gone.
    pub async fn set_option(
        &self,
        id: &SessionId,
        change: OptionChange,
    ) -> Result<SessionOptions, DaemonError> {
        self.configure(id, change.into_wire()).await
    }

    /// Switches session `id` to the model `change` names, as
    /// [`crate::Session::switch_to`] cleared it, returning the session's
    /// settings as they stand now. A session with a reply since its first
    /// turn or its last handoff is handed off first: its model summarizes
    /// the conversation for the new one, and the daemon answers once the
    /// handoff ends: with [`DaemonError::HandoffFailed`], the session on
    /// its model, if it failed or was cancelled. While a turn runs, the
    /// daemon switches, and answers, once the turn ends.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the switch, the handoff fails, or the
    /// connection is gone.
    pub async fn switch_model(
        &self,
        id: &SessionId,
        change: ModelChange,
    ) -> Result<SessionOptions, DaemonError> {
        self.set_option(id, OptionChange::Model(change.into_model()))
            .await
    }

    /// Applies `change` to what the sessions session `id` starts through
    /// session control open with, returning the session's own settings,
    /// which stay as they are. The session hears of the new choice as an
    /// event, which [`crate::Session::started_session_defaults`] follows.
    /// A daemon without [`DaemonInfo::inherits_started_sessions`] waits
    /// until a running turn ends to apply the change and answer.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the change, as `auto` with no
    /// permission-classifier model, or a model while the session keeps a
    /// choice the daemon can't read, or if the connection is gone.
    pub async fn set_started_session_default(
        &self,
        id: &SessionId,
        change: StartedSessionChange,
    ) -> Result<SessionOptions, DaemonError> {
        self.configure(id, change.into_wire()).await
    }

    /// Removes the override of the choice for children of `id`. The
    /// session reports the inherited choice and its source as events.
    ///
    /// # Errors
    ///
    /// Fails without a local starter, if the daemon can't resolve its
    /// choice, doesn't support inheritance, or the connection is gone.
    pub async fn inherit_started_sessions(&self, id: &SessionId) -> Result<(), DaemonError> {
        self.client
            .request::<methods::SessionStartedInherit>(&SessionStartedInheritParams {
                session: id.to_wire(),
            })
            .await?;
        Ok(())
    }

    /// Replaces the options session `id`'s agent opens it with, such as
    /// Devin's platform, with `options`: every one the session has
    /// ([`crate::Session::runtime_options`]), the one changed among them,
    /// as an option left out goes back to the agent's default. Returns the
    /// session's settings, which stay as they are; the session hears of its
    /// options as an event.
    ///
    /// # Errors
    ///
    /// Fails, with rho's reason, once a turn's prompt reached the session's
    /// agent ([`crate::Capability::RuntimeOptions`]), for an option the
    /// agent doesn't offer, or if the connection is gone.
    pub async fn set_runtime_options(
        &self,
        id: &SessionId,
        options: BTreeMap<String, String>,
    ) -> Result<SessionOptions, DaemonError> {
        self.configure(id, SessionChange::RuntimeOptions { options })
            .await
    }

    /// Gives session `id`, whose choice for the sessions it starts is
    /// `current`, the parts of `wanted` that differ, such as another
    /// session's, a part not chosen included: the mode, then the runtime
    /// and model, then the reasoning level, from a daemon that
    /// [takes one](DaemonInfo::chooses_started_reasoning). An unknown mode,
    /// runtime or level is not copied.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects a part or the connection is gone; a mode
    /// set before a refused model stays.
    pub async fn match_started_session_defaults(
        &self,
        id: &SessionId,
        current: &StartedSessionDefaults,
        wanted: &StartedSessionDefaults,
    ) -> Result<(), DaemonError> {
        let mode = match wanted.mode() {
            StartedMode::Chosen(mode) => Some(Some(mode)),
            StartedMode::Default => Some(None),
            StartedMode::Unknown => None,
        }
        .filter(|_| wanted.mode() != current.mode())
        .map(StartedSessionChange::PermissionMode);
        let model = wanted
            .runtime()
            .filter(|_| (wanted.runtime(), wanted.model()) != (current.runtime(), current.model()))
            .map(|runtime| StartedSessionChange::Model {
                runtime,
                model: wanted.model().cloned(),
            });
        let reasoning = match wanted.reasoning() {
            StartedReasoning::Chosen(level) => Some(Some(level)),
            StartedReasoning::Default => Some(None),
            StartedReasoning::Unknown => None,
        }
        .filter(|_| wanted.reasoning() != current.reasoning())
        .filter(|_| self.info().chooses_started_reasoning())
        .map(StartedSessionChange::Reasoning);
        for change in [mode, model, reasoning].into_iter().flatten() {
            self.set_started_session_default(id, change).await?;
        }
        Ok(())
    }

    /// Sends `change` for session `id`, returning the session's settings
    /// as the daemon answered.
    async fn configure(
        &self,
        id: &SessionId,
        change: SessionChange,
    ) -> Result<SessionOptions, DaemonError> {
        let params = SessionConfigureParams {
            session: id.to_wire(),
            change,
        };
        let response = self
            .client
            .request::<methods::SessionConfigure>(&params)
            .await?;
        Ok(SessionOptions::from_wire(&response.options))
    }

    /// Sets session `id`'s settings, now `current`, to those of `wanted`,
    /// such as another session's: the model first, since a model offers
    /// its own reasoning levels and fast mode, then the rest. A setting the
    /// session lacks is skipped. Returns the settings as the last change left
    /// them.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects a value or the connection is gone; the
    /// changes before it stay.
    pub async fn match_options(
        &self,
        id: &SessionId,
        wanted: &SessionOptions,
        mut current: SessionOptions,
    ) -> Result<SessionOptions, DaemonError> {
        if current.model().current() != wanted.model().current() {
            current = self
                .set_option(id, OptionChange::Model(wanted.model().current().clone()))
                .await?;
        }
        if let (Some(want), Some(now)) = (wanted.reasoning(), current.reasoning()) {
            if now.current() != want.current() {
                current = self
                    .set_option(id, OptionChange::Reasoning(want.current()))
                    .await?;
            }
        }
        if let (Some(want), Some(now)) = (wanted.fast_mode(), current.fast_mode()) {
            if now != want {
                current = self.set_option(id, OptionChange::FastMode(want)).await?;
            }
        }
        if let (Some(want), Some(now)) = (wanted.permission_mode(), current.permission_mode()) {
            if now.current() != want.current() {
                current = self
                    .set_option(id, OptionChange::PermissionMode(want.current()))
                    .await?;
            }
        }
        Ok(current)
    }

    /// rho's own settings on the daemon's machine: every setting the daemon
    /// describes, with its value, and the models a model setting may take.
    /// From then on the connection sends
    /// [`DaemonEvent::AgentSettingsChanged`] whenever a value, the file's
    /// problems or the models change, whoever changed them; reading again
    /// replaces that.
    ///
    /// # Errors
    ///
    /// Fails if the daemon has no settings to describe, as an older rho, or
    /// the connection is gone. A daemon that can't list the models still
    /// gives the settings, and [`AgentSettings::models`] says why; the
    /// list stays failed until a [`DaemonEvent::AgentSettingsChanged`]
    /// brings one, or the next read.
    pub async fn agent_settings(&self) -> Result<AgentSettings, DaemonError> {
        let schema = self
            .client
            .request::<methods::ConfigSchemaAnswered>(&ConfigSchemaParams {})
            .await?;
        let params = ConfigGetParams {
            namespace: ConfigNamespace::Agent,
        };
        let read = self.client.request::<methods::ConfigGet>(&params).await?;
        let models = self.setting_models().await?;
        Ok(AgentSettings::new(schema, read, models))
    }

    /// The models a model setting may take, listed afresh, for
    /// [`AgentSettings::set_models`]: what [`Self::agent_settings`] reads
    /// of them, without the settings.
    ///
    /// # Errors
    ///
    /// Fails if the connection is gone. [`ListedModels`] says why a daemon
    /// can't list them.
    pub async fn setting_models(&self) -> Result<ListedModels, DaemonError> {
        let params = ModelListParams {
            environment: ClientEnvironment::clone(&self.environment),
        };
        match self
            .client
            .request::<methods::ModelListMethod>(&params)
            .await
        {
            Ok(models) => Ok(ListedModels::Listed(models)),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => {
                Ok(ListedModels::Unsupported)
            }
            Err(error) => match DaemonError::from(error) {
                DaemonError::Closed => Err(DaemonError::Closed),
                error => Ok(ListedModels::Failed(error.to_string())),
            },
        }
    }

    /// Writes `changes` to the user's own `config.toml`, all of them or
    /// none, against `revision`, the one [`AgentSettings::revision`] held
    /// when the user made them. Send the next write only once this
    /// returns: writes in flight together may land in either order. The
    /// new values arrive as [`DaemonEvent::AgentSettingsChanged`].
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if another client or a hand edit changed
    /// the settings since `revision`: read them again. Also fails if the
    /// daemon refuses a value, the file doesn't load, or the connection is
    /// gone. Nothing was written then.
    pub async fn set_agent_settings(
        &self,
        revision: ConfigRevision,
        changes: Vec<SettingChange>,
    ) -> Result<(), DaemonError> {
        let params = ConfigSetParams {
            namespace: ConfigNamespace::Agent,
            layer: ConfigLayer::Global,
            revision,
            writer: Some(writer().clone()),
            changes,
        };
        self.client.request::<methods::ConfigSet>(&params).await?;
        Ok(())
    }

    /// Saves `title` as the session's title, which a generated title never
    /// replaces. Clients attached to it get the title as a
    /// `TitleChanged` event.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the title (empty, a control character,
    /// or over its 500 characters), doesn't know the session, or the
    /// connection is gone.
    pub async fn rename_session(&self, id: &SessionId, title: &str) -> Result<(), DaemonError> {
        let params = SessionRenameParams {
            session: id.to_wire(),
            title: title.to_owned(),
        };
        self.client
            .request::<methods::SessionRename>(&params)
            .await?;
        Ok(())
    }

    /// Lets session `id`'s tools reach the directory `path`, an absolute
    /// path on the daemon's machine, from its next turn on. The daemon
    /// saves it with the session, saving even a session no prompt has
    /// yet, and sends every attached client the session's options with
    /// it, which [`crate::Session::added_dirs`] then lists. While a turn
    /// runs, the daemon adds it, and answers, once the turn ends.
    ///
    /// # Errors
    ///
    /// Fails if `path` is not a directory there, the session reaches it
    /// already, or the connection is gone.
    pub async fn add_directory(&self, id: &SessionId, path: &Path) -> Result<(), DaemonError> {
        let params = SessionConfigureParams {
            session: id.to_wire(),
            change: SessionChange::AddDirectory {
                path: path.to_path_buf(),
            },
        };
        self.client
            .request::<methods::SessionConfigure>(&params)
            .await?;
        Ok(())
    }

    /// Whether the daemon has anything saved as session `id`.
    /// [`Self::list_sessions`] leaves out more than the deleted ones: a
    /// subagent's, or one whose folder isn't there now.
    ///
    /// # Errors
    ///
    /// Fails if the daemon is too old to say, or the connection is gone.
    pub async fn has_session(&self, id: &SessionId) -> Result<bool, DaemonError> {
        let params = SessionOwnedParams::new(id.to_wire());
        match self.client.request::<methods::SessionOwned>(&params).await {
            Ok(_) => Ok(true),
            Err(ClientError::Rpc { error, .. })
                if error.error_code() == Some(ErrorCode::SessionNotFound) =>
            {
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Deletes a saved session for good, unless a client follows it: the
    /// daemon then refuses, so a session open in rho's terminal UI is not
    /// deleted under it. [`Self::detach`] this client's own attachment
    /// first.
    ///
    /// # Errors
    ///
    /// Fails if the session is busy or followed, the daemon rejects the
    /// request, or the connection is gone.
    pub async fn delete_session(&self, id: &SessionId) -> Result<(), DaemonError> {
        let params = SessionDeleteParams {
            session: id.to_wire(),
            unless_attached: true,
            work: DeleteWork::Refuse,
        };
        self.client
            .request::<methods::SessionDelete>(&params)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A write that failed because the daemon closed the connection is a
    /// closed connection, as every request after it is; any other stream
    /// failure stays an error.
    #[test]
    fn a_write_the_daemons_close_broke_is_a_closed_connection() {
        let failed = |kind: io::ErrorKind| {
            DaemonError::from(ClientError::Frame(FrameError::Io(kind.into())))
        };
        for kind in [io::ErrorKind::BrokenPipe, io::ErrorKind::ConnectionReset] {
            assert_eq!(failed(kind), DaemonError::Closed, "{kind:?}");
        }
        let denied = failed(io::ErrorKind::PermissionDenied);
        assert!(matches!(denied, DaemonError::Unreachable(_)), "{denied:?}");
    }
}
