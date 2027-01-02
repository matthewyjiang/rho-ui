//! The desktop UI's rho layer: connect to the rho daemon, talk to it, and
//! keep each session's state. No GUI code lives here.

pub mod agent_settings;
mod app_offer;
mod background;
mod became;
mod bridge;
mod browser_step;
pub mod chat;
mod child;
mod completion;
mod connection;
pub mod contrast;
mod daemon;
pub mod discord;
mod exec;
#[cfg(all(feature = "test-support", local))]
pub mod fake_bridge;
#[cfg(all(feature = "test-support", local))]
pub mod fake_daemon;
#[cfg(all(feature = "test-support", ssh))]
pub mod fake_sshd;
pub mod folders;
mod forge_draft;
mod guest_pack;
mod heartbeat;
#[cfg(all(feature = "test-support", local))]
mod hold;
mod hook_draft;
mod host;
mod input;
mod jobs;
mod join;
mod keychain;
mod leads;
mod link;
mod machine;
mod marks;
mod mcp_draft;
#[cfg(not(target_family = "wasm"))]
mod oauth_redirect;
mod options;
pub mod panel;
pub mod platform;
mod pr_set;
pub mod presentation;
mod process_log;
#[cfg(feature = "project-icons")]
pub mod project_icon;
mod prompt;
mod queue;
#[cfg(local)]
pub mod release;
mod rereading;
mod rho_install;
mod runtime;
#[cfg(feature = "scaling")]
pub mod scaling;
#[cfg_attr(target_family = "wasm", path = "page_file.rs")]
mod selection;
pub mod server;
pub use selection::{SelectedFile, SelectionError};
mod session;
mod session_control;
pub mod session_list;
mod session_tree;
mod setup;
pub mod shared;
pub mod shared_setup;
#[cfg(ssh)]
mod ssh;
mod streamed_reply;
pub mod surface;
pub mod sync;
pub mod text_links;
mod timeline;
pub mod told;
mod tool_card;
mod tool_diff;
pub mod transcript_file;
mod turn_clock;
pub mod usage;
mod video;
mod visible;

pub use video::video_path;

pub use agent_settings::{AgentSettings, AgentSettingsChanged};
pub use app_offer::{AppOffer, NewerRelease, OfferState};
pub use background::{BackgroundId, BackgroundKind, BackgroundStatus, BackgroundWork};
pub use became::Became;
#[cfg(not(target_family = "wasm"))]
pub use bridge::{end_key, end_replaced_key, redeem, BridgeRoute, BridgeTarget, PairError};
pub use bridge::{
    BridgeAddress, BridgePaste, BridgeRefusal, BridgeToken, CertificateProblem, LocalNetwork,
    Network, PairingCode, PasteProblem,
};
pub use browser_step::{BrowserMark, BrowserStep, MarkAt};
pub use child::{Child, ChildRole};
pub use completion::{
    mcp_command, named_command, ArgumentAsk, ArgumentValue, Completion, Edit, Mention,
};
pub use connection::{
    Circumstances, ConnectionFailure, Redial, SshFailure, CONNECT_TIMEOUT, DAEMON_RESTART_TIMEOUT,
    REDIAL_WAIT, RESTART_DEADLINE, RETRY_WAIT_MOST,
};
pub use daemon::guest::{GuestAccess, GuestCreateResponse, GuestGrant, GuestStatusResponse};
pub use daemon::uploads::{
    LimitUnit, PreparedUpload, RemoteSendError, UploadAction, UploadProgress, UploadReceipt,
};
pub use daemon::{
    is_aws_login, link_machines, AgentError, Answered, BotChannelChange, BotClient, BrowserInputs,
    BrowserRefusals, BrowserSizing, BrowserWatch, BrowserWatched, Connection, Daemon, DaemonEnding,
    DaemonError, DaemonEvent, DaemonEvents, DaemonInfo, DaemonStatus, DaemonTarget, Detached,
    DeviceError, DiscordPicture, During, Enablement, Excerpt, ExcerptRole, FeedWait, FolderSizes,
    Folders, ForgeEditError, Grant, GrantAccess, GrantChange, GrantWorkspaces, HistoryError,
    HookEditError, HookTrust, HooksFileRead, IfExists, JobFeed, KeepsOrder, KeyThere, LeftSecret,
    LimitsError, LinkAllOutcome, LinkError, LinkPath, LinkSide, LinkedWith, ListenRefusal,
    Location, MachineLink, McpEditError, McpLogin, McpLoginError, McpProbeError, McpReturn,
    McpSave, McpServe, McpServeClient, McpServeDelivery, McpServeDeliveryResult, McpServeServer,
    McpServeToken, McpServeTokenMachine, McpServeTokenUse, McpServeTransport, McpServeWebhook,
    Mesh, MeshError, OpenWith, OutputError, PairedDevice, PendingUpgrade, PluginError, PromptKey,
    Prompted, ProviderLimit, ProxyQuota, ProxySetupError, PullRequestError, PushError, Report,
    ReportError, ReportedWorktree, ResourceAttachment, RestartCost, RevokedEverywhere,
    RewindPreview, RuntimeDefaults, SearchHit, SearchPage, SecretStep, ServiceState, SessionId,
    SessionListing, SessionMark, SessionSummary, SetupSubmit, Start, SurfaceActionError, TableRead,
    TreeError, Unqueued, Unsteered, VersionFix, VersionMismatch, VouchSetting, BEDROCK, LEAD_AGENT,
    MAX_RESOURCE_TEXT_BYTES, MCP_CALLBACK_PATH,
};
pub use forge_draft::{
    forge_host, takes_adapter, ForgeDraft, ForgeProblem, ForgeServer, ForgeVariable,
};
pub use guest_pack::{GuestPackError, GuestPackSource};
#[cfg(all(feature = "test-support", not(target_family = "wasm")))]
pub use heartbeat::HeartbeatClock;
pub use hook_draft::{
    suggested_id as suggested_hook_id, takes_tools, HookDraft, HookProblem, TimeUnit,
};
pub use host::{
    file_digest, Files, ForgeFetchError, Host, HostError, HostFile, HostShell, HostWrite,
    OpenedChanges, Patch, PullRequestChanges, ShellControl, ShellEnded, ShellError, ShellInput,
    ShellOutput, Shells, WholeFile, MAX_SHELLS,
};
pub use input::{
    Answer, ChoiceKind, Form, Holder, InputChoice, InputId, InputRequest, Question, QuestionChoice,
    Questions, SecretRefusal, SecretTarget, Subject, Suggestion, SuggestionStyle, TextBox, Timeout,
    Work, WorkAsker,
};
pub use jobs::{
    Job, JobActivity, Jobs, LastTurn, QueueBudget, QueuePlace, Run, RunEnd, RunStatus, Runs,
};
pub use join::{
    add_through, add_through_checked, AddFailure, Added, Join, JoinRow, JoinStep, NotAdded,
};
pub use keychain::KeychainError;
#[cfg(all(keychain, feature = "test-support"))]
pub use keychain::KeychainMoment;
#[cfg(keychain)]
pub use keychain::{Keychain, TokenAccount};
pub use leads::Kind;
pub use link::Link;
pub use machine::{MachineId, Place, SessionKey, LOCAL};
pub use marks::{provider_mark, Mark};
pub use mcp_draft::{
    paste as paste_mcp_config, stored_names, DraftProblem, DraftSource, DraftValue, McpRuns,
    McpServerDraft, PasteError,
};
#[cfg(not(target_family = "wasm"))]
pub use oauth_redirect::RedirectListener;
pub use options::{
    Choices, CommandInfo, CommandKind, Commands, ModelChoice, ModelOptions, ModelRef, OptionChange,
    PermissionMode, ReasoningLevel, SessionOptions, StartedMode, StartedReasoning,
    StartedSessionChange, StartedSessionDefaults, StartedSessionsSource,
};
pub use pr_set::{
    branches, found_pr, is_looking, marking_prs, same_pr, set_prs, still_looking, PrFrom, PrKey,
    SetPr,
};
pub use process_log::{LogChange, OutputLine, ProcessLog};
pub use prompt::{
    check_attachment_total, mebibytes, AttachedFile, Attachment, AttachmentsTooLarge, Image,
    ImageFormat, Prompt, MAX_ATTACHED_TEXT_CHARS, MAX_PROMPT_ATTACHMENT_BYTES,
};
pub use queue::{MessageQueue, QueuedMessage};
pub use rereading::{pull_requests_every, rest_after, PULL_REQUESTS_EVERY, REREAD};
pub use rho_install::{
    check_switch_through_bridge, check_through_bridge, update_through_bridge, DaemonUpdate,
    RhoCheck, RhoInstall, RhoSwitch, Unscripted, Update, UpdateProgress,
};
/// What a notification card is about, which [`Notice::items`] tells, as
/// rho-protocol has it.
pub use rho_protocol::display::{
    NotificationAnswer, NotificationId, NotificationItem, NotificationOutcome, NotificationSubject,
};
/// What [`Daemon::reload_hooks`] did, as rho-protocol has it.
pub use rho_protocol::methods::HooksReloadOutcome;
/// The agent setting that holds rho's conversation model, unset until
/// someone chooses one, as rho-protocol names it.
pub use rho_protocol::methods::CONVERSATION_MODEL;
pub use rho_protocol::methods::{BotLook, BotPicture, LookColor, LookDepth, LookId};
/// A session's conversation tree's rows, which [`SessionTree`] holds, what
/// [`Daemon::rewind_preview`] says a rewind would do, and what
/// [`Daemon::rewind_workspace`] says it did, as rho-protocol has them.
pub use rho_protocol::methods::{
    CaptureBudget, RewindAction, RewindConversation, RewindFile, RewoundConversation, RewoundFile,
    RewoundFileResult, SessionRewindPreviewResponse, SessionRewindResponse, SessionTreeRow,
    TreeNodeId, TreePrompt, TreePromptSource, TreeRowContent, TreeTurn, TreeTurnEnd,
    TurnCheckpoint, UntrackedEffect, UntrackedEffectKind,
};
/// A session's reports, which [`Daemon::session_report`] reads, as
/// rho-protocol has them.
pub use rho_protocol::methods::{
    ContextBasis, ContextMessageKind, ContextMessagePart, ContextPromptPart, ContextToolResultPart,
    ContextToolSchemaPart, HookActivityRecord, HookOutcome, MissingHook, PromptSourceKind,
    SessionCompactionReport, SessionContextReport, SessionHooksReport, ToolSchemaOrigin,
};
/// What turning a machine's bridge on answers ([`Daemon::listen`]).
pub use rho_protocol::MeshListenResponse;
/// The mark [`Daemon::mark_session`] sets, as rho-protocol has it.
pub use rho_protocol::NewSessionMark;
/// Where the user put a row among the pinned ones or the bots, as
/// rho-protocol has it: [`Place`] is a folder on a machine.
pub use rho_protocol::Place as RowPlace;
/// Who is behind a session's turn, which [`LastTurn::prompted_by`] holds, as
/// rho-protocol has it.
pub use rho_protocol::PromptedBy;
pub use rho_protocol::ReleaseChannel;
/// When a session's last turn ended and a person last saw it since, which
/// [`Jobs::seen`] holds, as rho-protocol has it: its `ended_unseen` is the
/// one rule for Done.
pub use rho_protocol::SessionSeen;
/// The agents a session would load, as [`Daemon::agents`] lists them and
/// its sibling methods change them, as rho-protocol has them.
pub use rho_protocol::{
    AgentAccess, AgentInfo, AgentModel, AgentModelOverride, AgentModelPolicy, AgentOrigin,
    AgentPrompt, AgentPromptPolicy, AgentRuntime, AgentTools, AgentsFileDeleteResponse,
    AgentsFileGetResponse, AgentsListResponse, SkippedAgentFile,
};
/// The auth profiles, logins and credential store [`Daemon`]'s sign-in
/// methods speak of, as rho-protocol has them.
pub use rho_protocol::{
    AuthKind, AuthStatus, AuthSummary, CredentialStoreKind, CredentialStoreStatus, LoginId,
    LoginOutcome, LoginPrompt, MonitorFailure, MonitorGetResponse, MonitorPreview, MonitorState,
    MonitorValidateResponse, ProviderEntry, ProviderOffer, ProviderSetupResponse, SetupChoice,
    SetupConnected, SetupField, SetupInput, SetupKey, SetupKeyInput, SetupKeyScope, SetupKind,
    SetupMethod, SetupPurpose, StoreSelectedBy, UncheckedKey, UncheckedReason,
};
/// Which daemon a machine runs ([`DaemonInfo::identity`]), how a session
/// anywhere in the machines a person linked is named, a session another
/// machine's sessions started there ([`SessionListing::remote`]), one an
/// outside agent of another machine's started there
/// ([`SessionListing::by_holder`], [`SessionSummary::started_by_machine`]),
/// and how a link between two machines is doing ([`MachineLink::state`]),
/// as rho-protocol has them.
pub use rho_protocol::{
    AwayReason, DaemonId, DaemonIdentity, HolderRemoteSession, LinkState, MachineStarter,
    RemoteSessionSummary, SessionAddress,
};
/// The machine's bot, as [`Daemon::bot`] reads it and its sibling methods
/// change it, as rho-protocol has it.
pub use rho_protocol::{
    Bot, BotAccount, BotChannel, BotConnection, BotDiscord, BotFace, BotFolder, BotId, BotLevel,
    BotPart, BotRemoval, BotServer, BotState, BotVisibleChannel, BotWorkApproval, DiscordMessage,
    SecretValue,
};
/// A session's pull requests, as [`Daemon::list_pull_requests`] and its
/// siblings answer and [`SessionUpdate::pull_requests`] carries them, as
/// rho-protocol has them.
pub use rho_protocol::{
    BranchLookup, BranchPullRequest, LinkedPullRequest, PullRequestActionKind, PullRequestArtifact,
    PullRequestCheck, PullRequestCheckStatus, PullRequestDetail, PullRequestId,
    PullRequestLinkOrigin, PullRequestMergeMethod, PullRequestMergeable, PullRequestPost,
    PullRequestRead, PullRequestReview, PullRequestRollup, PullRequestState, PullRequestSummary,
    PullRequestTarget, PullRequestThread, PullRequestThreadSide, PullRequestThreadState,
    PullRequestTrouble, PullRequestVerdict, RepoPullRequest, SessionPullRequestLinkResponse,
    SessionPullRequestShowResponse, SessionPullRequests,
};
/// A session's browser, as [`Session::browser`] keeps it, a watch's frames
/// and cursors, as [`BrowserWatch`] hands them on, and the element a
/// browser call acted on ([`MarkAt::Element`]), as rho-protocol has them.
pub use rho_protocol::{
    BrowserControlDriver, BrowserCursor, BrowserDestination, BrowserDriver, BrowserElement,
    BrowserFrameParams, BrowserInput, BrowserKeyAction, BrowserModifiers, BrowserMouseAction,
    BrowserMouseButton, BrowserRect, BrowserState, BrowserTab, BrowserTabAction, BrowserViewport,
    BrowserWatchId, SessionBrowser,
};
/// The tables of `config.toml` [`Daemon::config_table`] reads and
/// [`Daemon::set_config_table`] writes, as rho-protocol has them.
pub use rho_protocol::{ConfigTable, McpSecretKind, SyncId, TableChange, TableEntry};
/// What the daemon's configuration sets up, as
/// [`Daemon::configured_mcp_servers`] and [`Daemon::configured_hooks`] list
/// it, as rho-protocol has it.
pub use rho_protocol::{
    ConfiguredMcpServer, HookContract, HookEvent, HookStatus, HookTools, HookWarning, HooksFile,
    HooksFileScope, HooksFileStatus, HooksListResponse, HooksProjectTrust, McpListResponse,
    McpSeenOutcome, McpServerSeen, McpServerSource, McpTransport,
};
/// A device paired with a machine's bridge, as [`Daemon::devices`] lists it
/// in [`PairedDevice`], the push service it registered with, the pairing
/// [`Daemon::pair_device`] mints, how long its code works, and the push
/// registration [`Daemon::register_push`] takes and answers, as
/// rho-protocol has them.
pub use rho_protocol::{
    Device, DeviceKind, DevicePairResponse, DevicePushRegisterParams, DevicePushRegisterResponse,
    PushEnvironment, PAIRING_CODE_TTL_SECS,
};
/// A client's stable id, which each redeem sends ([`redeem`]), why a
/// machine refused a vouch ([`MeshError::Refused`]), the pairing one
/// mints ([`Daemon::vouch`]), and the revokes linked machines have yet to
/// make ([`Daemon::revokes`]), as rho-protocol has them.
pub use rho_protocol::{
    DeviceClientId, InvalidClientId, PendingRemoval, PendingRevoke, PendingRevokeState,
    RevokePendingOn, VouchRefusal, VouchedPairing,
};
/// The inventory [`Daemon::extensions`] reads and the edits it accepts.
pub use rho_protocol::{
    ExtensionAction, ExtensionDefinition, ExtensionEntry, ExtensionInstall, ExtensionOrigin,
    ExtensionReview, ExtensionSetting, ExtensionSettingValue, ExtensionSettings, ExtensionStatus,
    ExtensionUpdate, ExtensionsApplyParams, ExtensionsListResponse, ExtensionsPrepareParams,
    ExtensionsPrepareResponse, ExtensionsSetEnabledParams, ExtensionsSetSettingParams,
};
/// What a machine's forges are, and what to do to a pull request through
/// one, as [`Host::forges`] and [`Host::gh_status`] answer and
/// [`Host::act_on_pull_request`] takes, as rho-protocol has them.
pub use rho_protocol::{
    ForgeActParams, ForgeKind, ForgePullRequestAction, ForgeSource, ForgeState, GhAccount, GhAuth,
    GhFoundBy, GhState, GhStatus, GhTokenSource, ListedForge,
};
/// What a machine's folders are, as [`Host::look`] and [`Host::repos`] answer, as
/// rho-protocol has it.
pub use rho_protocol::{
    FsGitCheckout, FsListing, FsLookResponse, FsResolved, FsSubfolder, FsWriteOver, GitFolder,
    GitFolderRepo, GitHead, GitIcon, GitRepo, HostPath, PathStyle as HostPathStyle,
};
/// The entries of `config.toml`'s MCP servers, as [`Daemon::mcp_config`]
/// reads them for Settings' Edit, as rho-protocol has them.
pub use rho_protocol::{
    HookConfigEntry, HooksConfigGetResponse, HooksConfigScope, McpConfigGetResponse,
    McpProbeOutcome, McpServerEntry,
};
/// The global instructions, prompt templates and per-model prompts, as
/// [`Daemon::instructions_file`], [`Daemon::prompt_templates`] and
/// [`Daemon::model_prompts`] read them, as rho-protocol has them.
pub use rho_protocol::{
    InstructionsFileGetResponse, ModelPrompt, ModelPromptFile, ModelPromptMode, ModelPromptStatus,
    ModelPromptsListResponse, PromptTemplate, PromptTemplateFile, PromptTemplateOverride,
    PromptTemplateSource, PromptTemplateStatus, PromptTemplatesListResponse,
};
/// The machine's triggers, as [`Daemon::triggers`] lists them and its
/// sibling methods act on them, as rho-protocol has them.
pub use rho_protocol::{
    JobState, ListedTrigger, Trigger, TriggerHold, TriggerRun, TriggerRunAnswer, TriggerTarget,
    TriggerTime,
};
pub use rho_protocol::{KeptShell, ListedShell};
/// A file whose change a forge's answer leaves out
/// ([`PullRequestChanges::left_out`]), as rho-protocol has it.
pub use rho_protocol::{LeftOutFile, LeftOutWhy};
/// The readings in a [`ProviderLimit`] or [`ProxyQuota`].
pub use rho_protocol::{
    LimitsFailure, LimitsOrigin, LimitsProxyKind, LimitsProxyProvider, LimitsProxyWindow,
    LimitsSample, LimitsWindow,
};
/// A session's background processes and their output, as
/// [`Daemon::processes`] reads them, as rho-protocol has them.
pub use rho_protocol::{
    ListedProcess, ProcessChunk, ProcessOutput, ProcessOutputParams, ProcessState, ProcessStream,
    SessionProcess, SessionProcessesAnswer,
};
/// A session's MCP servers, as [`Daemon::mcp_servers`] reports them and
/// [`Daemon::reload_mcp_servers`] reloads them, and
/// what they offer, as [`Daemon::mcp_catalog`] lists it, as rho-protocol
/// has them.
pub use rho_protocol::{
    McpSecretSlot, SessionMcpCatalog, SessionMcpInventoryAnswer, SessionMcpPrompt,
    SessionMcpReloadAnswer, SessionMcpReloadOutcome, SessionMcpResource, SessionMcpServer,
    SessionMcpServerAnswer, SessionMcpStatus,
};
/// How each fetch of [`Daemon::refresh_models`] went, as rho-protocol has
/// it.
pub use rho_protocol::{
    ModelListKind, ModelListRefresh, ModelRefreshOutcome, ModelRefreshResponse,
};
/// A machine's agent plugins, as [`Daemon::plugins`] lists them and its
/// sibling methods change them, as rho-protocol has them.
pub use rho_protocol::{
    Plugin, PluginConflict, PluginInstallSource, PluginScope, PluginSource, PluginStatus,
    PluginTarget, PluginUpdate, PluginUpdateOutcome, PluginsUpdateResponse,
};
/// Whether an agent is signed in, as [`Daemon::sign_in_status`] answers, as
/// rho-protocol has it.
pub use rho_protocol::{RuntimeLogoutOutcome, RuntimeSignInState, RuntimeSignInStatusResponse};
/// What [`Daemon::check_worktrees`] and [`Daemon::prune_worktrees`] report
/// of each session worktree, as rho-protocol has it.
pub use rho_protocol::{SessionWorktree, WorktreeVerdict};
/// The skills a session would find, as [`Daemon::skills`] lists them and
/// [`Daemon::skill_file`] reads one, as rho-protocol has them.
pub use rho_protocol::{
    SkillAccess, SkillFile, SkillFolder, SkillInfo, SkillOverride, SkillSource, SkillStatus,
    SkillsFileGetResponse, SkillsListResponse,
};
/// What [`Daemon::worktree_folders`] lists and [`Daemon::delete_worktrees`]
/// takes and answers, as rho-protocol has it.
pub use rho_protocol::{
    WorktreeContents, WorktreeDeleteOutcome, WorktreeDeleteResult, WorktreeDeletion,
    WorktreeFolder, WorktreeHead, WorktreeLoss, WorktreeRefusal, WorktreeToDelete,
};
pub use runtime::{
    Capability, Engine, ModeUnsupported, Runtime, RuntimeInfo, RuntimeModels, RuntimeOption,
    RuntimeOptionValue,
};
pub use server::{LinkedError, LinkedTarget, ServerLink, ServerTarget};
pub use session::{
    said_about, said_with, speaks, AnswerText, Asked, Attached, CallLink, Checkout, ChildCall,
    ChildResult, Compaction, ContextSize, Continuity, Cursor, CutShort, Deferred, Delay, Earlier,
    Entry, FetchedOutput, Handoff, HandoffAsk, HandoffId, HandoffMove, HandoffSide, HandoffState,
    HistoryPage, Message, ModelChange, Notice, NoticeTone, Origin, OutputKind, OutputRef,
    PendingSteer, PermissionModeChange, PlanItem, PlanStatus, Post, Recovery, RetryReason,
    RhoNotice, RunState, Said, SentMessage, Session, SessionSetup, SessionUpdate, Side, SteerId,
    Switch, ToolCall, ToolContent, ToolKind, ToolStatus, TurnId, Urgency, Usage, UserMessage, Wake,
    Worktree,
};
pub use session_control::SessionControl;
pub use session_tree::{Outlined, SessionTree, TreeRow, Versions};
#[cfg(ssh)]
pub use ssh::{SshLink, SshTarget};
pub use timeline::{
    summary, thought_line, worst_ending, Lead, Row, Step, Summary, Synced, Timeline,
};
pub use tool_card::{FilePatch, SearchLine, ToolBody, ToolCard, ToolFact};
pub use tool_diff::text_patch;
pub use turn_clock::{TurnChange, TurnClock, TurnInstant, TurnState};
