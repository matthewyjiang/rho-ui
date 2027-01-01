//! What runs a session's turns: rho's own loop, or Claude Code,
//! Antigravity, Devin or Kiro over ACP. [`crate::Daemon::list_runtimes`] lists the
//! runtimes a new session may run on, each with the models it offers and
//! why this machine can't run it, if it can't (`rho/runtime/list`). A
//! loaded session says what runs it, and what it can't do and why, in its
//! [`Engine`], which [`crate::Session::engine`] keeps.
//!
//! The wire names a runtime by a typed value and never by a display name:
//! [`Runtime::name`] is rho-ui's own. Whether a runtime ships as a preview
//! is the daemon's to say ([`RuntimeInfo::preview`]).

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use rho_protocol::{
    AgentRuntime, DaemonFeature, RpcError, RuntimeListResponse, SessionCapability,
    SessionCapabilityStatus,
};
use serde::{Deserialize, Serialize};

use crate::{ModelChoice, ModelRef, PermissionMode};

/// What runs a session's turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Runtime {
    /// rho's own loop, on any model the session's auth reaches: what a
    /// session runs on unless one asks for another.
    #[default]
    Rho,
    /// Claude Code, running rho's built-in session agent for it.
    ClaudeCode,
    /// Antigravity, running rho's built-in session agent for it.
    Antigravity,
    /// Devin, in Devin Cloud, running rho's built-in session agent for it
    /// (rho 3.18).
    Devin,
    /// Kiro, through its CLI, running rho's built-in session agent for it.
    Kiro,
}

impl Runtime {
    /// The runtime's bare name: "Ask Devin to do something". Where rho-ui
    /// names what runs a session, it marks a preview runtime beside it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Rho => "Rho",
            Self::ClaudeCode => "Claude Code",
            Self::Antigravity => "Antigravity",
            Self::Devin => "Devin",
            Self::Kiro => "Kiro",
        }
    }

    /// The runtime, unless it is rho's own loop: what rho-ui names where a
    /// session shows what runs it.
    pub fn external(self) -> Option<Self> {
        (self != Self::Rho).then_some(self)
    }

    /// rho's built-in agent, by id, that a session on it runs as unless the
    /// session names another.
    pub(crate) fn session_agent(self) -> &'static str {
        match self {
            Self::Rho => "default",
            Self::ClaudeCode => "claude-cli",
            Self::Antigravity => "antigravity",
            Self::Devin => "devin",
            Self::Kiro => "kiro",
        }
    }

    /// `None` for a runtime a newer daemon added.
    pub fn from_wire(runtime: AgentRuntime) -> Option<Self> {
        match runtime {
            AgentRuntime::Rho => Some(Self::Rho),
            AgentRuntime::ClaudeCli => Some(Self::ClaudeCode),
            AgentRuntime::Antigravity => Some(Self::Antigravity),
            AgentRuntime::Devin => Some(Self::Devin),
            AgentRuntime::Kiro => Some(Self::Kiro),
            _ => None,
        }
    }

    pub(crate) fn to_wire(self) -> AgentRuntime {
        match self {
            Self::Rho => AgentRuntime::Rho,
            Self::ClaudeCode => AgentRuntime::ClaudeCli,
            Self::Antigravity => AgentRuntime::Antigravity,
            Self::Devin => AgentRuntime::Devin,
            Self::Kiro => AgentRuntime::Kiro,
        }
    }
}

/// A runtime's refusal of the permission mode a session would open on it,
/// or switch to it, in. Its `Display` is the daemon's message for people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModeUnsupported {
    message: String,
    runtime: Runtime,
    mode: PermissionMode,
    takes: Vec<PermissionMode>,
}

impl ModeUnsupported {
    /// `None` where the error's data doesn't read, or names a runtime or a
    /// mode of a newer daemon's: what the runtime takes is then unknown.
    pub(crate) fn from_wire(error: &RpcError) -> Option<Self> {
        let data = error.data.clone()?;
        let data: rho_protocol::PermissionModeUnsupported = serde_json::from_value(data).ok()?;
        Some(Self {
            message: error.message.clone(),
            runtime: Runtime::from_wire(data.runtime)?,
            mode: PermissionMode::from_wire(data.permission_mode)?,
            takes: (data.available.into_iter())
                .map(PermissionMode::from_wire)
                .collect::<Option<_>>()?,
        })
    }

    /// The runtime that refused.
    pub fn runtime(&self) -> Runtime {
        self.runtime
    }

    /// The mode it can't run.
    pub fn mode(&self) -> PermissionMode {
        self.mode
    }

    /// The modes it runs, strictest first.
    pub fn takes(&self) -> &[PermissionMode] {
        &self.takes
    }
}

impl fmt::Display for ModeUnsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// One runtime a new session may run on, as `rho/runtime/list` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeInfo {
    runtime: Runtime,
    /// The daemon's name and publisher, absent on older versions.
    pub name: Option<String>,
    /// The company that supplies the runtime.
    pub company: Option<String>,
    /// Whether the daemon offers per-machine defaults for this runtime.
    pub defaults: bool,
    /// Whether this runtime supports identifying an account for sign-out.
    pub account: bool,
    unavailable: Option<String>,
    install: Option<String>,
    models: RuntimeModels,
    preview: bool,
    permission_modes: Option<Vec<PermissionMode>>,
    options: Vec<RuntimeOption>,
}

impl RuntimeInfo {
    /// Which runtime it is.
    pub fn runtime(&self) -> Runtime {
        self.runtime
    }

    /// Why this machine can't run a session on it, in the daemon's words;
    /// `None` when it can.
    pub fn unavailable(&self) -> Option<&str> {
        self.unavailable.as_deref()
    }

    /// The command that installs its program by hand, while the program is
    /// missing and [`crate::Daemon::install_runtime`] can install it; never
    /// from a daemon that can't.
    pub fn install(&self) -> Option<&str> {
        self.install.as_deref()
    }

    /// The models a session on it may run.
    pub fn models(&self) -> &RuntimeModels {
        &self.models
    }

    /// Whether rho ships it as a preview, not yet proven against its live
    /// service; never from a daemon before rho 3.19, which doesn't say.
    pub fn preview(&self) -> bool {
        self.preview
    }

    /// The permission modes a new session on it takes, strictest first;
    /// `None` from a daemon that can't tell or an earlier one. rho refuses
    /// to open one in any other.
    pub fn permission_modes(&self) -> Option<&[PermissionMode]> {
        self.permission_modes.as_deref()
    }

    /// The options of its agent a person chooses for a session on it, such
    /// as Devin's platform, as its agent offered them to the last session
    /// rho opened on it: none until a session showed them, and none from a
    /// daemon before rho 3.19, which lists every option, rho's to set
    /// included.
    pub fn options(&self) -> &[RuntimeOption] {
        &self.options
    }

    pub(crate) fn from_list(
        list: &RuntimeListResponse,
        features: &BTreeSet<DaemonFeature>,
    ) -> Vec<Self> {
        let defaults = features.contains(&DaemonFeature::RuntimeDefaults);
        let listed = if features.contains(&DaemonFeature::PersonRuntimeOptions) {
            OptionsListed::ForPeople
        } else {
            OptionsListed::Every
        };
        list.runtimes
            .iter()
            .filter_map(|info| {
                let mut runtime = Self::from_wire(info, listed)?;
                runtime.defaults &= defaults;
                Some(runtime)
            })
            .collect()
    }

    /// `None` for a runtime a newer daemon added. Models a newer daemon
    /// lists in a way this build can't read are read as unlisted, as rho's
    /// protocol says, so the runtime still offers its default. Its options
    /// are read only where `listed` says the daemon lists a person's alone.
    fn from_wire(info: &rho_protocol::RuntimeInfo, listed: OptionsListed) -> Option<Self> {
        let runtime = Runtime::from_wire(info.runtime)?;
        let models = match &info.models {
            rho_protocol::RuntimeModels::ModelList => RuntimeModels::Session,
            rho_protocol::RuntimeModels::Static { models, default }
            | rho_protocol::RuntimeModels::LastSeen {
                models, default, ..
            } => RuntimeModels::listed(models, default),
            rho_protocol::RuntimeModels::Unlisted => RuntimeModels::Unlisted,
            _ => {
                warn_unread_models(runtime);
                RuntimeModels::Unlisted
            }
        };
        let options = match (listed, &info.options) {
            (OptionsListed::ForPeople, Some(seen)) => {
                seen.options.iter().map(RuntimeOption::from_wire).collect()
            }
            (OptionsListed::Every, _) | (_, None) => Vec::new(),
        };
        Some(Self {
            runtime,
            name: info.name.clone(),
            company: info.company.clone(),
            defaults: info.defaults,
            account: info.account,
            unavailable: info.unavailable.clone(),
            install: info.install.as_ref().map(|install| install.command.clone()),
            models,
            preview: info.preview,
            permission_modes: info.permission_modes.as_ref().map(|modes| {
                modes
                    .iter()
                    .filter_map(|mode| PermissionMode::from_wire(*mode))
                    .collect()
            }),
            options,
        })
    }
}

/// Which options a daemon's `rho/runtime/list` lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OptionsListed {
    /// Only those a person chooses (`person_runtime_options`, rho 3.19).
    ForPeople,
    /// Every option the agent offered, rho's to set among them.
    Every,
}

/// One option of a runtime's agent a person chooses for a session, such as
/// Devin's `platform`, with the values its agent offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeOption {
    /// What the session names it by.
    pub id: String,
    /// The agent's name for it, for people.
    pub name: String,
    /// The values it offered, in the agent's order.
    pub values: Vec<RuntimeOptionValue>,
    /// The value a session opens on when no one sets it.
    pub default: String,
}

/// One value a [`RuntimeOption`] takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeOptionValue {
    /// What the session sets the option to.
    pub value: String,
    /// The agent's name for it, for people.
    pub name: String,
}

impl RuntimeOption {
    fn from_wire(option: &rho_protocol::RuntimeOption) -> Self {
        Self {
            id: option.id.clone(),
            name: option.name.clone(),
            values: option
                .values
                .iter()
                .map(|value| RuntimeOptionValue {
                    value: value.value.clone(),
                    name: value.name.clone(),
                })
                .collect(),
            default: option.default.clone(),
        }
    }

    /// The agent's name for `value`, or `value` itself when it offered no
    /// such value.
    pub fn value_name<'a>(&'a self, value: &'a str) -> &'a str {
        self.values
            .iter()
            .find(|offered| offered.value == value)
            .map_or(value, |offered| offered.name.as_str())
    }
}

/// Says, once per run for each runtime, that a newer daemon listed
/// `runtime`'s models in a way this build can't read, which is why the
/// picker offers its default alone.
#[expect(
    clippy::print_stderr,
    reason = "rho-ui has no log; stderr reaches the terminal or the journal"
)]
fn warn_unread_models(runtime: Runtime) {
    static WARNED: std::sync::Mutex<Vec<Runtime>> = std::sync::Mutex::new(Vec::new());
    let mut warned = WARNED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !warned.contains(&runtime) {
        warned.push(runtime);
        eprintln!(
            "rho-ui: the daemon lists {}'s models in a way this rho-ui can't read; \
             it offers the runtime's default alone",
            runtime.name()
        );
    }
}

/// The models a session on a runtime may run, as far as the daemon knows
/// them before such a session opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeModels {
    /// rho's own: the models a session on rho lists in its options.
    Session,
    /// A list that ships with rho, or the models the runtime offered the
    /// last new session rho opened on it, which may have changed since
    /// (Antigravity's). A new session opens on `default`, and takes another
    /// as a model change once it opened.
    Listed {
        /// Every model on the list, `default` first when it is on it.
        models: Vec<ModelChoice>,
        /// The one a new session opens on.
        default: ModelRef,
    },
    /// Known only once a session on the runtime runs, which opens on the
    /// runtime's own default.
    Unlisted,
}

impl RuntimeModels {
    /// `models` with `default` moved first: rho ships its lists that way,
    /// and an agent offers its models in its own order.
    fn listed(models: &[rho_protocol::ModelChoice], default: &rho_protocol::ModelRef) -> Self {
        let default = ModelRef::from_wire(default);
        let mut models: Vec<ModelChoice> = models.iter().map(ModelChoice::from_wire).collect();
        if let Some(ix) = models.iter().position(|choice| choice.model() == &default) {
            models[..=ix].rotate_right(1);
        }
        Self::Listed { models, default }
    }
}

/// Something a session may do that the runtime running it may not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    /// Read the conversation's tree and rewind the workspace.
    Rewind,
    /// Continue the conversation from an earlier message.
    Fork,
    /// Open a side chat beside the session.
    SideChat,
    /// Run rho's `/compact`.
    Compact,
    /// Switch to another model of the same runtime.
    SwitchModel,
    /// Change the model's reasoning or fast mode, or read the model lists
    /// again.
    ModelSettings,
    /// Switch the permission mode.
    PermissionMode,
    /// Let the session's tools reach another directory.
    AddDirectory,
    /// Add context without a turn.
    AddContext,
    /// Start rho's subagents and sessions.
    Delegation,
    /// Reload its MCP servers.
    McpReload,
    /// Run rho's hooks.
    Hooks,
    /// Report on its context and provider requests.
    ContextReports,
    /// Take images in a prompt.
    Attachments,
    /// Take input while a turn runs.
    Steer,
    /// Switch to a model of another runtime, which hands the session off
    /// to that runtime's agent in place (rho 3.17, from rho's loop only).
    SwitchRuntime,
    /// Change the options its agent opens it with
    /// ([`crate::Daemon::set_runtime_options`]): a session on another
    /// runtime than rho's, until a turn's prompt first reaches its agent.
    RuntimeOptions,
}

impl Capability {
    /// `None` for a capability a newer daemon added.
    fn from_wire(capability: SessionCapability) -> Option<Self> {
        Some(match capability {
            SessionCapability::Rewind => Self::Rewind,
            SessionCapability::Fork => Self::Fork,
            SessionCapability::SideChat => Self::SideChat,
            SessionCapability::Compact => Self::Compact,
            SessionCapability::SwitchModel => Self::SwitchModel,
            SessionCapability::ModelSettings => Self::ModelSettings,
            SessionCapability::PermissionMode => Self::PermissionMode,
            SessionCapability::AddDirectory => Self::AddDirectory,
            SessionCapability::AddContext => Self::AddContext,
            SessionCapability::Delegation => Self::Delegation,
            SessionCapability::McpReload => Self::McpReload,
            SessionCapability::Hooks => Self::Hooks,
            SessionCapability::ContextReports => Self::ContextReports,
            SessionCapability::Attachments => Self::Attachments,
            SessionCapability::Steer => Self::Steer,
            SessionCapability::SwitchRuntime => Self::SwitchRuntime,
            SessionCapability::RuntimeOptions => Self::RuntimeOptions,
            _ => return None,
        })
    }
}

/// What runs a loaded session, and what it can't do, each with why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Engine {
    runtime: Option<Runtime>,
    unavailable: HashMap<Capability, String>,
}

impl Engine {
    /// What runs the session; `None` until the daemon says, as a daemon
    /// before rho 3.10 never does: it runs every session on rho's loop.
    pub fn runtime(&self) -> Option<Runtime> {
        self.runtime
    }

    /// What runs the session when it isn't rho's own loop; `None` for
    /// rho's, or before the daemon says.
    pub fn external(&self) -> Option<Runtime> {
        self.runtime.and_then(Runtime::external)
    }

    /// Why the session can't do `capability`, in the daemon's words;
    /// `None` when it can, as everything can on a daemon that doesn't say.
    pub fn unavailable(&self, capability: Capability) -> Option<&str> {
        self.unavailable.get(&capability).map(String::as_str)
    }

    /// From `SessionEvent::Engine`. A runtime a newer daemon added is kept
    /// as unknown, and its capabilities still read.
    pub(crate) fn from_wire(
        engine: AgentRuntime,
        capabilities: &[SessionCapabilityStatus],
    ) -> Self {
        Self {
            runtime: Runtime::from_wire(engine),
            unavailable: capabilities
                .iter()
                .filter_map(|status| {
                    let why = status.unavailable.clone()?;
                    Some((Capability::from_wire(status.capability)?, why))
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use rho_protocol::{AgentRuntime, ModelChoice as WireChoice, ModelRef as WireRef};

    use super::*;

    fn wire_choice(model: &str) -> WireChoice {
        WireChoice {
            model: WireRef {
                provider: "antigravity".to_owned(),
                model: model.to_owned(),
            },
            label: model.to_uppercase(),
            reasoning: None,
        }
    }

    /// Antigravity's models as the daemon last saw them list with the
    /// default first, whatever order agy offered them in; models listed in
    /// a way this build can't read keep the runtime, on its default alone.
    #[test]
    fn antigravity_models_read_from_the_wire() {
        let last_seen = rho_protocol::RuntimeModels::LastSeen {
            models: vec![
                wire_choice("flash"),
                wire_choice("neon"),
                wire_choice("pro"),
            ],
            default: wire_choice("neon").model,
            seen_at: 1_767_225_600,
        };
        let listed = RuntimeModels::Listed {
            models: ["neon", "flash", "pro"]
                .map(|model| ModelChoice::from_wire(&wire_choice(model)))
                .to_vec(),
            default: ModelRef::new("antigravity", "neon"),
        };
        for (models, expected) in [
            (last_seen, listed),
            (
                rho_protocol::RuntimeModels::Unknown,
                RuntimeModels::Unlisted,
            ),
        ] {
            let info = rho_protocol::RuntimeInfo::new(AgentRuntime::Antigravity, None, models);
            let read = RuntimeInfo::from_wire(&info, OptionsListed::ForPeople)
                .expect("Antigravity is a known runtime");
            assert_eq!(read.runtime(), Runtime::Antigravity);
            assert_eq!(read.models(), &expected);
        }
    }
}
