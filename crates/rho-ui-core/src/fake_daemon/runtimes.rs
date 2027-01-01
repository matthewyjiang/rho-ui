//! The runtimes the fake daemon runs sessions on, as rho #2158's daemon
//! does: `rho/runtime/list`, what each runtime's sessions can do, and the
//! refusals of what they can't.
//!
//! - `rho/runtime/list` lists rho's own loop, on `rho/model/list`'s
//!   models; Claude Code, on [`claude_models`]; and Antigravity, on the
//!   models its last session offered ([`ANTIGRAVITY_MODELS`]), in agy's
//!   order. With [`Antigravity::Unlisted`] it lists them only once a
//!   session on it ran or a full `rho/model/refresh` asked agy, as rho
//!   3.17 does. With [`super::Script::antigravity`] [`Antigravity::Missing`], it
//!   is not installed ([`ANTIGRAVITY_UNAVAILABLE`]), lists no models, and opens no
//!   session. Devin follows, on the models its last session offered
//!   ([`DEVIN_MODELS`]), as rho lists them once a run saw them, with its
//!   options ([`super::runtime_options`]). Kiro is last, on models of the
//!   fake's own ([`KIRO_MODELS`]), with its effort ([`KIRO_EFFORT`]).
//!   With [`super::Script::claude_code`] [`ClaudeCode::Missing`], Claude
//!   Code is unavailable from the start, and with [`super::Script::devin`]
//!   [`DevinOptions::Missing`] Devin is. Each lists the permission modes
//!   rho 3.27 says a session on it takes ([`takes`]), though the fake opens
//!   one on Claude Code in any.
//! - A session on Claude Code, Antigravity, Devin or Kiro runs as the
//!   runtime's built-in agent ([`CLAUDE_AGENT`], [`ANTIGRAVITY_AGENT`],
//!   [`DEVIN_AGENT`], [`KIRO_AGENT`]), on its
//!   default model, with the reasoning it runs at, which rho can't change
//!   ([`SessionCapability::ModelSettings`]), the modes it takes, and no
//!   fast mode or commands. It offers only the model it runs, named by its
//!   id, as rho's does; an Antigravity session opens on agy's own `default`.
//!   Devin runs in Bypass alone, Antigravity in Plan or Bypass, and Kiro in
//!   those or Supervised: a
//!   session opens on one only in a mode it runs in, asked for or the
//!   config's `behavior.permission_mode`, and rho refuses a switch to Devin
//!   from any other mode ([`ErrorCode::PermissionModeUnsupported`]). Its
//!   turn for [`DEVIN_SIGNED_OUT_PROMPT`] fails as rho fails one whose
//!   `devin` is signed out.
//! - [`capabilities`] is what every reset replay's `engine` event lists,
//!   and [`unavailable`] why a refusal ([`ErrorCode::EngineUnsupported`])
//!   says it can't, from one table, so the two cannot disagree. With
//!   [`RuntimeMethods::ClaudeDelegates`], a session on Claude Code can start
//!   sessions as well.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rho_protocol::{
    methods::{
        ModelChoice, ModelOptions, ModelRef, PermissionMode, PermissionModeOptions,
        ReasoningOptions, SessionOptions,
    },
    AgentRuntime, ClientEnvironment, ContentBlock, DaemonFeature, EngineUnsupported, ErrorCode,
    JobState, RpcError, RuntimeInfo, RuntimeInstall, RuntimeInstallResponse, RuntimeListResponse,
    RuntimeModels, RuntimeOption, RuntimeOptionValue, SeenRuntimeOptions, SessionCapability,
    SessionCapabilityStatus, SessionChange, SessionEvent, SessionId, TurnError, TurnErrorKind,
    TurnOutcome,
};

use super::{DevinOptions, FakeDaemon, FakeSession, Settings, StartedRuntimes, State, Turn};
use crate::{Runtime, LEAD_AGENT};

/// Whether the fake daemon runs sessions on other runtimes than rho's own
/// loop ([`super::Script::runtimes`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RuntimeMethods {
    /// As rho #2158's daemon: it lists its runtimes, opens a session on
    /// each, sends each session's `engine` in every reset replay, and lists
    /// each session's engine.
    #[default]
    Listed,
    /// As rho 3.30: as [`Self::Listed`], and a session on Claude Code can
    /// start sessions, so it takes what they open with too, and one can open
    /// with added directories. It runs rho's
    /// `lead` agent there too, and `rho/agents/list` lists where, unless
    /// [`FakeDaemon::keep_leads_on_rho`].
    ClaudeDelegates,
    /// As rho 3.43: as [`Self::ClaudeDelegates`], a lead that switches
    /// runtime stays a lead, and a session on Claude Code can switch to
    /// rho's loop.
    SwitchesLeads,
    /// As rho 3.10 to 3.16: as [`Self::Listed`], but no session can
    /// switch runtime, Rho's loop included ([`BEFORE_SWITCH`]).
    BeforeSwitch,
    /// As a daemon from before 3.10: `rho/runtime/list` answers
    /// `MethodNotFound`, sessions send no `engine` and list none, and
    /// `rho/session/new` ignores the runtime it names, as an older rho
    /// reads no such field, and opens on rho's own loop.
    Absent,
}

impl RuntimeMethods {
    /// Adds the features the daemon names for how it runs its runtimes.
    pub(super) fn add_features(self, features: &mut BTreeSet<DaemonFeature>) {
        if self.claude_delegates() {
            features.insert(DaemonFeature::AgentRuntimes);
        }
        if self == Self::SwitchesLeads {
            features.insert(DaemonFeature::SwitchKeepsAgent);
        }
    }

    /// Whether a session `engine` runs can do `capability`, which
    /// [`unavailable`] says it can't, on this daemon.
    fn adds(self, engine: AgentRuntime, capability: SessionCapability) -> bool {
        engine == AgentRuntime::ClaudeCli
            && match capability {
                SessionCapability::Delegation => self.claude_delegates(),
                SessionCapability::SwitchRuntime => self == Self::SwitchesLeads,
                _ => false,
            }
    }

    /// Whether a session on Claude Code can start sessions, and rho's
    /// `lead` agent runs there.
    pub(super) fn claude_delegates(self) -> bool {
        matches!(self, Self::ClaudeDelegates | Self::SwitchesLeads)
    }
}

/// Whether the fake daemon's machine has agy ([`super::Script::antigravity`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Antigravity {
    /// `rho/runtime/list` lists Antigravity's models as its last session
    /// offered them, and a session opens on it.
    #[default]
    Installed,
    /// Installed, before any session has run: `rho/runtime/list` lists none
    /// until one does, or a full `rho/model/refresh` asks agy for them.
    Unlisted,
    /// Installed, but agy fails the probe a full `rho/model/refresh` runs,
    /// as when signed out: `rho/runtime/list` lists none, and the refresh
    /// says nothing of it, as rho 3.17 only logs why.
    ProbeFails,
    /// Antigravity is unavailable, lists no models, and a session on it
    /// doesn't open.
    Missing,
}

/// Whether the fake daemon's machine has Claude Code's adapter as it starts
/// ([`super::Script::claude_code`]); [`FakeDaemon::install_claude_code`]
/// moves it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClaudeCode {
    /// Every PATH finds it.
    #[default]
    Installed,
    /// No PATH does: `rho/runtime/list` says [`CLAUDE_UNAVAILABLE`].
    Missing,
}

impl ClaudeCode {
    /// Where the adapter is.
    pub(super) fn adapter(self) -> ClaudeAdapter {
        match self {
            Self::Installed => ClaudeAdapter::Found,
            Self::Missing => ClaudeAdapter::In(PathBuf::from("/rho-ui-test/no-adapter")),
        }
    }
}

/// Where the fake daemon's machine has Claude Code's adapter.
#[derive(Clone, Debug)]
pub(super) enum ClaudeAdapter {
    /// Where every PATH finds it.
    Found,
    /// In this folder alone, on a daemon that serves no install.
    In(PathBuf),
    /// Nowhere, on a daemon that installs it as this says.
    Missing(FakeInstall),
    /// Installed, for a client whose PATH has no Node.js to run it.
    WithoutNode,
}

/// What comes of the fake daemon's `rho/runtime/install`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FakeInstall {
    /// Claude Code runs from then on.
    Works,
    /// It fails with this message, the adapter still missing.
    Fails(String),
    /// The adapter is installed, but the client's PATH has no Node.js:
    /// Claude Code is unavailable still ([`CLAUDE_NEEDS_NODE`]).
    WithoutNode,
}

/// The command `rho/runtime/list` says installs Claude Code's adapter.
pub const CLAUDE_INSTALL: &str = "npm install -g @agentclientprotocol/claude-agent-acp";

/// Why `rho/runtime/list` says a client whose PATH has no Node.js can't run
/// Claude Code, its adapter installed.
pub const CLAUDE_NEEDS_NODE: &str = "claude code: claude-agent-acp needs Node.js, and `node` was \
    not found on the PATH the client sent";

/// Why `rho/runtime/list` says a client's PATH can't run Claude Code, in
/// rho's words.
pub const CLAUDE_UNAVAILABLE: &str = "claude code: claude-agent-acp not found on PATH; install it \
    with `npm install -g @agentclientprotocol/claude-agent-acp` (or `bun add -g`)";

/// The provider Claude Code's models are named under.
pub const CLAUDE_PROVIDER: &str = "claude-code";

/// The built-in agent a Claude Code session runs as: the runtime's name.
pub const CLAUDE_AGENT: &str = "claude-cli";

/// Claude Code's models, `(model, label)`, its default first, as
/// `rho/runtime/list` lists them.
pub const CLAUDE_MODELS: [(&str, &str); 3] = [
    ("default", "Default"),
    ("opus", "Opus"),
    ("sonnet", "Sonnet"),
];

/// The provider Antigravity's models are named under.
pub const ANTIGRAVITY_PROVIDER: &str = "antigravity";

/// The built-in agent an Antigravity session runs as: the runtime's name.
pub const ANTIGRAVITY_AGENT: &str = "antigravity";

/// Antigravity's models, `(model, label)`, in agy's order, as its last
/// session offered them: its default, [`ANTIGRAVITY_DEFAULT`], is not
/// first.
pub const ANTIGRAVITY_MODELS: [(&str, &str); 3] = [
    ("gemini-4-flash", "Gemini 4 Flash"),
    ("gemini-4-neon", "Gemini 4 Neon"),
    ("claude-sonnet-5", "Claude Sonnet 5 (Thinking)"),
];

/// The model Antigravity's last session opened on.
pub const ANTIGRAVITY_DEFAULT: &str = "gemini-4-neon";

/// Why `rho/runtime/list` says this machine can't run Antigravity.
/// Long enough to wrap over more than one of the model list's rows.
pub const ANTIGRAVITY_UNAVAILABLE: &str = "Antigravity isn't installed on this machine: rho \
    looked for its agy command on the PATH and in Antigravity's own folder, and found neither.";

/// The prompt whose turn fails as its agent could not resume its
/// conversation ([`TurnErrorKind::ConversationNotRestored`]).
pub const LOST_PROMPT: &str = "lost";

/// The error of the turn [`LOST_PROMPT`] fails.
pub const LOST_CONVERSATION: &str = "Claude Code couldn't resume its session 7f3c9a: not found";

/// The provider Devin's models are named under.
pub const DEVIN_PROVIDER: &str = "devin";

/// The built-in agent a Devin session runs as: the runtime's name.
pub const DEVIN_AGENT: &str = "devin";

/// Devin's models, `(model, label)`, its default first, as a Devin Cloud
/// session offered them (rho's `tests/fixtures/devin_acp`, 2026-12-08),
/// some of them.
pub const DEVIN_MODELS: [(&str, &str); 4] = [
    ("devin-2-5", "devin-2-5"),
    ("devin_lite", "Lite"),
    ("devin-swe21-low", "SWE-2.1 Low (Preview)"),
    ("devin-swe21-high", "SWE-2.1 High (Preview)"),
];

/// Why `rho/runtime/list` says this machine can't run Devin, in rho's
/// words.
pub const DEVIN_UNAVAILABLE: &str = "devin: devin not found on PATH; install the Devin CLI";

/// The prompt whose turn on Devin fails as signed out ([`DEVIN_SIGNED_OUT`]).
pub const DEVIN_SIGNED_OUT_PROMPT: &str = "devin signed out";

/// Why rho 3.18 fails a Devin turn whose `devin` is signed out, in its
/// words.
pub const DEVIN_SIGNED_OUT: &str =
    "devin is not signed in: run /login devin, or `rho login devin` in a shell, then try again";

/// Devin's model `name`.
pub fn devin_model(name: &str) -> ModelRef {
    ModelRef {
        provider: DEVIN_PROVIDER.to_owned(),
        model: name.to_owned(),
    }
}

/// The provider Kiro's models are named under.
pub const KIRO_PROVIDER: &str = "kiro";

/// The built-in agent a Kiro session runs as: the runtime's name.
pub const KIRO_AGENT: &str = "kiro";

/// Kiro's models, `(model, label)`, its default first: made up, as nobody
/// has run rho on real Kiro.
pub const KIRO_MODELS: [(&str, &str); 2] =
    [("auto", "Auto"), ("claude-opus-5.6", "Claude Opus 5.6")];

/// Kiro's effort option as `rho/runtime/list` lists it: its id, its name,
/// its values, its default.
pub const KIRO_EFFORT: (&str, &str, [&str; 3], &str) =
    ("effortLevel", "Effort", ["low", "medium", "high"], "medium");

/// Kiro's model `name`.
pub fn kiro_model(name: &str) -> ModelRef {
    ModelRef {
        provider: KIRO_PROVIDER.to_owned(),
        model: name.to_owned(),
    }
}

/// Claude Code's model `name`.
pub fn claude_model(name: &str) -> ModelRef {
    ModelRef {
        provider: CLAUDE_PROVIDER.to_owned(),
        model: name.to_owned(),
    }
}

/// [`CLAUDE_MODELS`] as choices.
pub fn claude_models() -> Vec<ModelChoice> {
    CLAUDE_MODELS
        .iter()
        .map(|(name, label)| ModelChoice {
            model: claude_model(name),
            label: (*label).to_owned(),
            reasoning: None,
        })
        .collect()
}

/// The model a Claude Code session opens on.
pub fn claude_default() -> ModelRef {
    claude_model(CLAUDE_MODELS[0].0)
}

/// Antigravity's model `name`.
pub fn antigravity_model(name: &str) -> ModelRef {
    ModelRef {
        provider: ANTIGRAVITY_PROVIDER.to_owned(),
        model: name.to_owned(),
    }
}

/// The agent a session on `runtime` runs as, built in; `None` for rho's
/// own loop, which runs the agent the session names.
fn built_in_agent(runtime: AgentRuntime) -> Option<&'static str> {
    match runtime {
        AgentRuntime::ClaudeCli => Some(CLAUDE_AGENT),
        AgentRuntime::Antigravity => Some(ANTIGRAVITY_AGENT),
        AgentRuntime::Devin => Some(DEVIN_AGENT),
        AgentRuntime::Kiro => Some(KIRO_AGENT),
        _ => None,
    }
}

/// The provider `runtime` names its models under; `None` for rho's own
/// loop, which runs any provider's.
fn model_provider(runtime: AgentRuntime) -> Option<&'static str> {
    match runtime {
        AgentRuntime::ClaudeCli => Some(CLAUDE_PROVIDER),
        AgentRuntime::Antigravity => Some(ANTIGRAVITY_PROVIDER),
        AgentRuntime::Devin => Some(DEVIN_PROVIDER),
        AgentRuntime::Kiro => Some(KIRO_PROVIDER),
        _ => None,
    }
}

/// The runtimes whose built-in agent a session may run as.
const AGENT_RUNTIMES: [AgentRuntime; 4] = [
    AgentRuntime::ClaudeCli,
    AgentRuntime::Antigravity,
    AgentRuntime::Devin,
    AgentRuntime::Kiro,
];

/// The runtime that runs `model`: the agent's whose provider names it,
/// else rho's own loop.
pub(super) fn model_runtime(model: &ModelRef) -> AgentRuntime {
    AGENT_RUNTIMES
        .into_iter()
        .find(|runtime| model_provider(*runtime) == Some(model.provider.as_str()))
        .unwrap_or(AgentRuntime::Rho)
}

/// The models a session on an agent's runtime running `current` offers,
/// as rho reports one: `current` alone, named by its id.
fn offered(current: &ModelRef) -> Vec<ModelChoice> {
    vec![ModelChoice {
        model: current.clone(),
        label: current.model.clone(),
        reasoning: None,
    }]
}

/// The model a session on `runtime`, an agent's, opens on: Claude Code's
/// default, or agy's own `default`, as rho names the model an agent picks;
/// `None` for rho's own loop.
fn opening_model(runtime: AgentRuntime) -> Option<ModelRef> {
    match runtime {
        AgentRuntime::ClaudeCli => Some(claude_default()),
        AgentRuntime::Antigravity => Some(antigravity_model("default")),
        AgentRuntime::Devin => Some(devin_model(DEVIN_MODELS[0].0)),
        AgentRuntime::Kiro => Some(kiro_model(KIRO_MODELS[0].0)),
        _ => None,
    }
}

/// The permission modes a session on `runtime` takes, strictest first, as
/// rho 3.27 lists them: Devin's Bypass alone, as it asks no permission;
/// Antigravity's Plan or Bypass, as rho can't put a person in front of its
/// requests; and none of Claude Code's that let it act unasked, as rho
/// can't fence those.
pub(super) fn takes(runtime: AgentRuntime) -> Vec<PermissionMode> {
    use PermissionMode::{AllowEdits, Auto, Bypass, Plan, Supervised};
    match runtime {
        AgentRuntime::ClaudeCli | AgentRuntime::Kiro => vec![Plan, Supervised, Bypass],
        AgentRuntime::Antigravity => vec![Plan, Bypass],
        AgentRuntime::Devin => vec![Bypass],
        _ => vec![Plan, Supervised, AllowEdits, Auto, Bypass],
    }
}

/// What `rho/runtime/list` answers: every runtime, rho's first, with
/// Claude Code unavailable for the reason `claude_missing` gives, if any,
/// and installed by `claude_install` where the daemon can, and Devin as `devin` says.
fn runtime_list(
    antigravity: Antigravity,
    devin: DevinOptions,
    claude_missing: Option<&str>,
    claude_install: Option<&str>,
) -> RuntimeListResponse {
    // rho lists them whether or not the machine runs Claude Code.
    let claude = RuntimeInfo::new(
        AgentRuntime::ClaudeCli,
        claude_missing.map(str::to_owned),
        RuntimeModels::Static {
            models: claude_models(),
            default: claude_default(),
        },
    )
    .with_install(claude_install.map(RuntimeInstall::new));
    let antigravity = match antigravity {
        Antigravity::Missing => RuntimeInfo::new(
            AgentRuntime::Antigravity,
            Some(ANTIGRAVITY_UNAVAILABLE.to_owned()),
            RuntimeModels::Unlisted,
        ),
        Antigravity::Unlisted | Antigravity::ProbeFails => {
            RuntimeInfo::new(AgentRuntime::Antigravity, None, RuntimeModels::Unlisted)
        }
        Antigravity::Installed => {
            let models = ANTIGRAVITY_MODELS
                .iter()
                .map(|(name, label)| ModelChoice {
                    model: antigravity_model(name),
                    label: (*label).to_owned(),
                    reasoning: None,
                })
                .collect();
            let seen = RuntimeModels::LastSeen {
                models,
                default: antigravity_model(ANTIGRAVITY_DEFAULT),
                // 2026-01-01, as the fake's saved sessions; rho-ui reads none.
                seen_at: 1_767_225_600,
            };
            RuntimeInfo::new(AgentRuntime::Antigravity, None, seen)
        }
    };
    // Devin's models and options are seen by the same run.
    let devin_models = match devin.listed() {
        None => RuntimeModels::Unlisted,
        Some(_) => RuntimeModels::LastSeen {
            models: DEVIN_MODELS
                .iter()
                .map(|(name, label)| ModelChoice {
                    model: devin_model(name),
                    label: (*label).to_owned(),
                    reasoning: None,
                })
                .collect(),
            default: devin_model(DEVIN_MODELS[0].0),
            seen_at: 1_767_225_600,
        },
    };
    let devin_missing = (devin == DevinOptions::Missing).then(|| DEVIN_UNAVAILABLE.to_owned());
    let mut devin_info = RuntimeInfo::new(AgentRuntime::Devin, devin_missing, devin_models)
        .with_preview(devin.preview());
    if let Some(options) = devin.listed() {
        devin_info = devin_info.with_options(options);
    }
    let runtimes = [
        RuntimeInfo::new(AgentRuntime::Rho, None, RuntimeModels::ModelList),
        claude,
        antigravity,
        devin_info,
        kiro_info(),
    ];
    RuntimeListResponse::new(
        runtimes
            .into_iter()
            .map(|mut info| {
                info.defaults = info.runtime != AgentRuntime::Rho;
                info.account = info.runtime == AgentRuntime::ClaudeCli;
                let modes = takes(info.runtime);
                info.with_permission_modes(Some(modes))
            })
            .collect(),
    )
}

/// Kiro as `rho/runtime/list` lists it once a run on it showed its models
/// and its effort: a preview, installed.
fn kiro_info() -> RuntimeInfo {
    // 2026-01-01, as the fake's saved sessions; rho-ui reads none.
    let seen_at = 1_767_225_600;
    let models = RuntimeModels::LastSeen {
        models: KIRO_MODELS
            .iter()
            .map(|(name, label)| ModelChoice {
                model: kiro_model(name),
                label: (*label).to_owned(),
                reasoning: None,
            })
            .collect(),
        default: kiro_model(KIRO_MODELS[0].0),
        seen_at,
    };
    let (id, name, values, default) = KIRO_EFFORT;
    let values = values.map(|value| RuntimeOptionValue::new(value, value));
    let effort = RuntimeOption::new(id, name, values.to_vec(), default);
    RuntimeInfo::new(AgentRuntime::Kiro, None, models)
        .with_preview(true)
        .with_options(SeenRuntimeOptions::new(vec![effort], seen_at))
}

/// Every capability, in the order the `engine` event lists them, as rho's.
const ALL: [SessionCapability; 17] = [
    SessionCapability::Rewind,
    SessionCapability::Fork,
    SessionCapability::SideChat,
    SessionCapability::Compact,
    SessionCapability::SwitchModel,
    SessionCapability::ModelSettings,
    SessionCapability::PermissionMode,
    SessionCapability::AddDirectory,
    SessionCapability::AddContext,
    SessionCapability::Delegation,
    SessionCapability::McpReload,
    SessionCapability::Hooks,
    SessionCapability::ContextReports,
    SessionCapability::Attachments,
    SessionCapability::Steer,
    SessionCapability::SwitchRuntime,
    SessionCapability::RuntimeOptions,
];

/// Defines `$name`, why a session an agent of `$agent` runs can't do a
/// capability, or `None` when it can: it can switch among its runtime's
/// models and its permission mode, and change its options until a turn
/// started ([`super::runtime_options`]), and nothing else rho does for it.
macro_rules! agent_reasons {
    ($name:ident, $agent:literal) => {
        fn $name(capability: SessionCapability) -> Option<&'static str> {
            use SessionCapability as Can;
            Some(match capability {
                Can::SwitchModel | Can::PermissionMode | Can::RuntimeOptions => return None,
                Can::ModelSettings => concat!($agent, " sets its own reasoning and fast mode."),
                Can::Rewind => concat!($agent, " keeps this conversation, so rho can't rewind it."),
                Can::Fork => concat!(
                    $agent,
                    " keeps this conversation, so rho can't continue it from an earlier message."
                ),
                Can::SideChat => concat!(
                    $agent,
                    " keeps this conversation, so rho can't open a side chat beside it."
                ),
                Can::Compact => concat!($agent, " compacts its own conversation."),
                Can::AddDirectory => {
                    concat!($agent, " reaches only the directories it opened with.")
                }
                Can::AddContext => concat!($agent, " reads only what its prompts say."),
                Can::Delegation => concat!($agent, " can't start rho's subagents or sessions."),
                Can::McpReload => concat!($agent, " runs its own MCP servers."),
                Can::Hooks => concat!("Rho's hooks don't run inside ", $agent, "."),
                Can::ContextReports => {
                    concat!($agent, " keeps its own context, which rho can't report on.")
                }
                Can::Attachments => concat!($agent, " takes text prompts only."),
                Can::Steer => concat!($agent, " takes a message only between its turns."),
                Can::SwitchRuntime => {
                    concat!($agent, " can't hand the session to another runtime yet")
                }
                // `Unknown`, which the fake never asks about.
                _ => concat!($agent, " can't do that."),
            })
        }
    };
}

agent_reasons!(claude_code_reason, "Claude Code");
agent_reasons!(antigravity_reason, "Antigravity");
agent_reasons!(devin_reason, "Devin");
agent_reasons!(kiro_reason, "Kiro");

/// Why a session `engine` runs can't do `capability`, for a person, as the
/// `engine` event and the refusal say it; `None` when it can.
pub fn unavailable(engine: AgentRuntime, capability: SessionCapability) -> Option<&'static str> {
    match engine {
        AgentRuntime::ClaudeCli => claude_code_reason(capability),
        AgentRuntime::Antigravity => antigravity_reason(capability),
        AgentRuntime::Devin => devin_reason(capability),
        // Kiro reads one between its steps.
        AgentRuntime::Kiro if capability == SessionCapability::Steer => None,
        AgentRuntime::Kiro => kiro_reason(capability),
        AgentRuntime::Rho if capability == SessionCapability::RuntimeOptions => {
            Some("rho's own loop takes no runtime options")
        }
        // rho's own loop does everything else, a switch to another runtime
        // included.
        _ => None,
    }
}

/// What a session `engine` runs can do: every capability, each it can't
/// with why, as its `engine` event lists them.
pub fn capabilities(engine: AgentRuntime) -> Vec<SessionCapabilityStatus> {
    ALL.into_iter()
        .map(|capability| {
            let reason = unavailable(engine, capability).map(str::to_owned);
            SessionCapabilityStatus::new(capability, reason)
        })
        .collect()
}

/// Why no session can switch runtime on a daemon before rho 3.17, as its
/// `engine` event says.
pub const BEFORE_SWITCH: &str = "a session's runtime is fixed once it opens";

/// The `engine` event of a session `engine` runs, as a daemon that serves
/// `runtimes` sends it; none from a daemon before runtimes.
pub(super) fn engine_event(engine: AgentRuntime, runtimes: RuntimeMethods) -> Option<SessionEvent> {
    let mut capabilities = capabilities(engine);
    match runtimes {
        RuntimeMethods::Listed => {}
        RuntimeMethods::ClaudeDelegates | RuntimeMethods::SwitchesLeads => {
            for status in &mut capabilities {
                if runtimes.adds(engine, status.capability) {
                    status.unavailable = None;
                }
            }
        }
        RuntimeMethods::BeforeSwitch => {
            for status in &mut capabilities {
                if status.capability == SessionCapability::SwitchRuntime {
                    status.unavailable = Some(BEFORE_SWITCH.to_owned());
                }
            }
        }
        RuntimeMethods::Absent => return None,
    }
    Some(SessionEvent::Engine {
        engine,
        capabilities,
    })
}

/// `Ok` when a session `engine` runs can do `capability`, else rho's typed
/// refusal: the reason, with the capability and the engine as its data.
fn require(engine: AgentRuntime, capability: SessionCapability) -> Result<(), RpcError> {
    let Some(reason) = unavailable(engine, capability) else {
        return Ok(());
    };
    let data = serde_json::to_value(EngineUnsupported::new(capability, engine))
        .expect("an engine refusal is JSON");
    Err(RpcError::new(ErrorCode::EngineUnsupported, reason).with_data(data))
}

/// The capability a session `engine` runs needs to take `change`, as rho
/// asks: a model of another runtime is a switch of runtime.
fn change_needs(engine: AgentRuntime, change: &SessionChange) -> Option<SessionCapability> {
    use SessionCapability as Needs;
    use SessionChange as Change;
    Some(match change {
        Change::Model { model, .. } if model_runtime(model) != engine => Needs::SwitchRuntime,
        Change::Model { .. } => Needs::SwitchModel,
        Change::Reasoning { .. } | Change::FastMode { .. } | Change::ModelCatalog => {
            Needs::ModelSettings
        }
        Change::PermissionMode { .. } => Needs::PermissionMode,
        Change::StartedSessionPermissionMode { .. }
        | Change::StartedSessionModel { .. }
        | Change::StartedSessionRuntime { .. }
        | Change::StartedSessionReasoning { .. }
        | Change::AgentCatalog => Needs::Delegation,
        Change::Context { .. } => Needs::AddContext,
        Change::AddDirectory { .. } => Needs::AddDirectory,
        Change::SelectNode { .. } => Needs::Fork,
        Change::RewindWorkspace { .. } => Needs::Rewind,
        _ => return None,
    })
}

/// What the turn of `prompt`, in a session `engine` runs, fails with
/// before its agent answers, if it is one that does: [`LOST_PROMPT`]'s as
/// its agent could not resume its conversation, and on Devin
/// [`DEVIN_SIGNED_OUT_PROMPT`]'s as rho fails a turn whose `devin` is
/// signed out; on Claude Code any does, for the reason `claude_lacks`
/// gives ([`State::claude_lacks`]).
pub(super) fn fails_at_once(
    prompt: &str,
    engine: AgentRuntime,
    claude_lacks: Option<&'static str>,
) -> Option<TurnOutcome> {
    let (kind, message) = match (prompt, engine) {
        (LOST_PROMPT, _) => (TurnErrorKind::ConversationNotRestored, LOST_CONVERSATION),
        // rho fails an agent's run as `Other` unless it lost its conversation.
        (DEVIN_SIGNED_OUT_PROMPT, AgentRuntime::Devin) => (TurnErrorKind::Other, DEVIN_SIGNED_OUT),
        (_, AgentRuntime::ClaudeCli) => (TurnErrorKind::Other, claude_lacks?),
        _ => return None,
    };
    Some(TurnOutcome::Failed {
        error: TurnError {
            kind,
            message: message.to_owned(),
        },
    })
}

/// The options of a session on an agent's runtime, as rho reports one: its
/// runtime's models, signed in as their provider, the reasoning it runs at
/// alone, the permission modes it [`takes`], and no fast mode or commands.
pub(super) fn agent_options(settings: &Settings) -> SessionOptions {
    SessionOptions {
        model: ModelOptions {
            current: settings.model.clone(),
            // The runtime signs in itself; rho names its provider.
            auth: model_provider(settings.engine)
                .unwrap_or_default()
                .to_owned(),
            available: offered(&settings.model),
        },
        reasoning: Some(ReasoningOptions {
            current: settings.reasoning,
            available: vec![settings.reasoning],
        }),
        fast_mode: None,
        permission_mode: PermissionModeOptions {
            current: settings.mode,
            available: takes(settings.engine),
        },
        commands: Vec::new(),
        added_dirs: settings.added_dirs.clone(),
    }
}

/// The runtime a `rho/session/new` that names `asked` and `agent` opens
/// its session on, as rho picks it: an agent's runtime runs only its
/// built-in agent, or one that `lead_runs_on` lists for it the `lead`, and
/// rho's own loop any agent but those; with no
/// runtime, the agent's own, rho's for any but a built-in one. Antigravity
/// or Claude Code, when this machine is missing it, `claude_missing` saying
/// why, is refused, as rho #2197 does, with why the runtime list says.
pub(super) fn opened_on(
    asked: Option<AgentRuntime>,
    agent: Option<&str>,
    lead_runs_on: &[AgentRuntime],
    antigravity: Antigravity,
    claude_missing: Option<&str>,
) -> Result<AgentRuntime, RpcError> {
    let runtime = picked(asked, agent, lead_runs_on)?;
    let missing = match runtime {
        AgentRuntime::ClaudeCli => claude_missing,
        AgentRuntime::Antigravity if antigravity == Antigravity::Missing => {
            Some(ANTIGRAVITY_UNAVAILABLE)
        }
        _ => None,
    };
    match missing {
        Some(why) => Err(RpcError::new(
            ErrorCode::SessionOpenFailed,
            format!("could not open session: {why}"),
        )),
        None => Ok(runtime),
    }
}

/// The runtime [`opened_on`] picks, whether or not it can run.
fn picked(
    asked: Option<AgentRuntime>,
    agent: Option<&str>,
    lead_runs_on: &[AgentRuntime],
) -> Result<AgentRuntime, RpcError> {
    // The runtime whose built-in agent `agent` is, if it is one.
    let agents_runtime = agent.and_then(|agent| {
        AGENT_RUNTIMES
            .into_iter()
            .find(|runtime| built_in_agent(*runtime) == Some(agent))
    });
    match (asked, agents_runtime) {
        (None, by_agent) => Ok(by_agent.unwrap_or(AgentRuntime::Rho)),
        (Some(AgentRuntime::Rho), None) => Ok(AgentRuntime::Rho),
        (Some(AgentRuntime::Rho), Some(own)) => Err(RpcError::new(
            ErrorCode::InvalidParams,
            format!("a built-in agent runs only on its own runtime, {own:?}"),
        )),
        (Some(runtime), _) if AGENT_RUNTIMES.contains(&runtime) => match agent {
            Some(LEAD_AGENT) if lead_runs_on.contains(&runtime) => Ok(runtime),
            Some(agent) if built_in_agent(runtime) != Some(agent) => Err(RpcError::new(
                ErrorCode::InvalidParams,
                format!(
                    "a session on {runtime:?} runs as its built-in agent {}, not {agent}",
                    built_in_agent(runtime).unwrap_or_default()
                ),
            )),
            _ => Ok(runtime),
        },
        _ => Err(RpcError::new(
            ErrorCode::InvalidParams,
            "this daemon does not know that runtime",
        )),
    }
}

/// Whether the PATH of `environment` names `folder`.
fn on_path(environment: &ClientEnvironment, folder: &Path) -> bool {
    environment
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("PATH"))
        .flat_map(|(_, path)| std::env::split_paths(path))
        .any(|entry| entry == folder)
}

impl State {
    /// Answers `rho/runtime/list` for a client of `environment`, which a
    /// daemon from before runtimes does not serve; counts each request.
    pub(super) fn list_runtimes(
        &mut self,
        environment: &ClientEnvironment,
    ) -> Result<RuntimeListResponse, RpcError> {
        self.runtime_lists += 1;
        if self.runtimes == RuntimeMethods::Absent {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "this rho daemon does not serve rho/runtime/list",
            ));
        }
        let missing = self.claude_missing(environment);
        let install =
            matches!(self.claude_adapter, ClaudeAdapter::Missing(_)).then_some(CLAUDE_INSTALL);
        let mut listed = runtime_list(self.antigravity, self.devin, missing, install);
        if !self.config.lists_auto() {
            let rho = (listed.runtimes.iter_mut()).find(|info| info.runtime == AgentRuntime::Rho);
            if let Some(modes) = rho.and_then(|info| info.permission_modes.as_mut()) {
                modes.retain(|mode| *mode != PermissionMode::Auto);
            }
        }
        Ok(listed)
    }

    /// Why a client of `environment` can't run Claude Code, if it can't.
    pub(super) fn claude_missing(&self, environment: &ClientEnvironment) -> Option<&'static str> {
        match &self.claude_adapter {
            ClaudeAdapter::In(folder) if !on_path(environment, folder) => Some(CLAUDE_UNAVAILABLE),
            _ => self.claude_lacks(),
        }
    }

    /// Why a turn on Claude Code fails, if it does. `None` for an adapter in
    /// one folder: a prompt brings no environment to look for it in.
    pub(super) fn claude_lacks(&self) -> Option<&'static str> {
        match &self.claude_adapter {
            ClaudeAdapter::Found | ClaudeAdapter::In(_) => None,
            ClaudeAdapter::Missing(_) => Some(CLAUDE_UNAVAILABLE),
            ClaudeAdapter::WithoutNode => Some(CLAUDE_NEEDS_NODE),
        }
    }

    /// Answers `rho/runtime/install`, as [`FakeInstall`] says: only Claude
    /// Code's adapter installs, and one found already succeeds at once.
    pub(super) fn install_runtime(
        &mut self,
        runtime: AgentRuntime,
    ) -> Result<RuntimeInstallResponse, RpcError> {
        if runtime != AgentRuntime::ClaudeCli {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "this daemon can't install that runtime",
            ));
        }
        if let ClaudeAdapter::Missing(install) = &self.claude_adapter {
            self.claude_adapter = match install {
                FakeInstall::Works => ClaudeAdapter::Found,
                FakeInstall::WithoutNode => ClaudeAdapter::WithoutNode,
                FakeInstall::Fails(why) => {
                    return Err(RpcError::new(ErrorCode::HostCallFailed, why.clone()))
                }
            };
        }
        Ok(RuntimeInstallResponse::default())
    }

    /// Refuses, typed, what session `id`'s engine can't do. It leaves a
    /// session it doesn't have to the method's own answer.
    pub(super) fn require(
        &self,
        id: &SessionId,
        capability: SessionCapability,
    ) -> Result<(), RpcError> {
        self.sessions
            .get(id.as_str())
            .map_or(Ok(()), |session| session.require(capability))
    }

    /// Whether the sessions a session starts may run on `runtime`, on
    /// `model`, as rho checks `started_session_runtime`: a daemon without
    /// the feature can't read the change, and a model must be one the
    /// runtime lists. rho's own loop is checked as a model change is. A
    /// runtime this machine can't run is taken: starting a session on it
    /// fails instead.
    pub(super) fn check_started_runtime(
        &self,
        runtime: AgentRuntime,
        model: Option<&ModelRef>,
    ) -> Result<(), RpcError> {
        let refuse = |why: &str| Err(RpcError::new(ErrorCode::InvalidParams, why));
        if self.started_runtimes == StartedRuntimes::RhoOnly {
            return refuse("unknown variant `started_session_runtime`");
        }
        if runtime == AgentRuntime::Rho {
            return Ok(());
        }
        let listed = runtime_list(self.antigravity, self.devin, None, None)
            .runtimes
            .into_iter()
            .find(|info| info.runtime == runtime);
        let Some(info) = listed else {
            return refuse("the daemon does not run sessions on that runtime");
        };
        let lists = |model: &ModelRef| match &info.models {
            RuntimeModels::Static { models, .. } | RuntimeModels::LastSeen { models, .. } => {
                models.iter().any(|choice| choice.model == *model)
            }
            _ => false,
        };
        match model {
            Some(model) if !lists(model) => refuse("the runtime does not list that model"),
            _ => Ok(()),
        }
    }

    /// Refuses, typed, `change` where session `id`'s engine can't take it.
    /// A daemon from before runtimes refuses none.
    pub(super) fn allow_change(
        &self,
        id: &SessionId,
        change: &SessionChange,
    ) -> Result<(), RpcError> {
        if self.runtimes == RuntimeMethods::Absent {
            return Ok(());
        }
        let Some(engine) = self.sessions.get(id.as_str()).map(FakeSession::engine) else {
            return Ok(());
        };
        match change_needs(engine, change) {
            Some(needs) if !self.runtimes.adds(engine, needs) => require(engine, needs),
            _ => Ok(()),
        }
    }
}

impl FakeSession {
    /// What runs the session's turns.
    pub(super) fn engine(&self) -> AgentRuntime {
        self.settings.engine
    }

    /// Runs the session on `engine`: an agent's runtime runs it as its
    /// built-in agent, or still as a lead, on the runtime's default model.
    pub(super) fn run_on(&mut self, engine: AgentRuntime) {
        self.settings.engine = engine;
        if let Some(agent) = built_in_agent(engine).filter(|_| self.agent != LEAD_AGENT) {
            agent.clone_into(&mut self.agent);
        }
        if let Some(model) = opening_model(engine) {
            self.settings.model = model;
        }
    }

    /// Refuses, typed, what the session's engine can't do.
    pub(super) fn require(&self, capability: SessionCapability) -> Result<(), RpcError> {
        require(self.engine(), capability)
    }

    /// Refuses a prompt with an image where the engine takes text only.
    pub(super) fn allow_prompt(&self, content: &[ContentBlock]) -> Result<(), RpcError> {
        if content
            .iter()
            .any(|block| matches!(block, ContentBlock::Image { .. }))
        {
            self.require(SessionCapability::Attachments)?;
        }
        Ok(())
    }

    /// Runs `turn` to `outcome` at once ([`fails_at_once`]): the prompt,
    /// `echo`, is saved, then the turn fails.
    pub(super) fn fail_at_once(&mut self, turn: Turn, echo: SessionEvent, outcome: TurnOutcome) {
        self.turn = Some(turn);
        self.state(JobState::Running);
        self.publish(echo);
        self.end_turn(outcome, JobState::Failed);
    }
}

impl FakeDaemon {
    /// Puts Claude Code's adapter in `folder` alone, as mise's shims do:
    /// as rho looks for it, `rho/runtime/list` lists Claude Code from here
    /// on only for a request whose environment's PATH names `folder`, and
    /// else as [`CLAUDE_UNAVAILABLE`] says, as a daemon that installs no
    /// adapter does.
    pub fn install_claude_code(&self, folder: &Path) {
        self.service.lock().claude_adapter = ClaudeAdapter::In(folder.to_path_buf());
    }

    /// Takes Claude Code's adapter away, on a daemon that installs it: the
    /// list then offers [`CLAUDE_INSTALL`], and `rho/runtime/install` does
    /// what `install` says.
    pub fn lose_claude_code(&self, install: FakeInstall) {
        self.service.lock().claude_adapter = ClaudeAdapter::Missing(install);
    }

    /// How many `rho/runtime/list` requests the daemon got, each refusal
    /// one.
    pub fn runtime_lists(&self) -> usize {
        self.service.lock().runtime_lists
    }

    /// How many runtime lists asked to refresh the machine's search path.
    pub fn path_refreshes(&self) -> usize {
        self.service.lock().path_refreshes
    }

    /// What runs session `id`'s turns.
    pub fn engine(&self, id: &str) -> Option<Runtime> {
        Runtime::from_wire(self.service.lock().sessions.get(id)?.engine())
    }

    /// Runs session `id` on Claude Code from here on, as its built-in
    /// agent, as a session started on it would.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn run_on_claude(&self, id: &str) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(id)
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        session.run_on(AgentRuntime::ClaudeCli);
    }

    /// Starts the subagents of the sessions from here on on Claude Code, as
    /// its built-in agent, as an agent definition on it would.
    pub fn start_subagents_on_claude(&self) {
        self.service.lock().subagent_engine = Some(AgentRuntime::ClaudeCli);
    }

    /// The runtime the latest `rho/session/new` asked for, if it named one.
    pub fn asked_runtime(&self) -> Option<Runtime> {
        Runtime::from_wire(self.service.lock().asked_runtime?)
    }
}
