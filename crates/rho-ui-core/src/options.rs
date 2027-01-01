//! A session's typed settings built from the daemon's `SessionOptions`, and
//! the typed changes sent back with [`crate::Daemon::set_option`]; and what
//! the sessions it starts open with, changed with
//! [`crate::Daemon::set_started_session_default`].

use std::fmt;

use rho_protocol::{CommandAudience, SessionCommand};
use serde::{Deserialize, Serialize};

use crate::Runtime;

/// Which tool calls a session runs without asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionMode {
    /// Run every tool call without asking.
    Bypass,
    /// Decide automatically which tool calls need approval.
    Auto,
    /// Allow file edits without asking; ask for other tool calls.
    AllowEdits,
    /// Plan changes without modifying files or running side-effecting tools.
    Plan,
    /// Ask before tool calls that change state.
    Supervised,
}

impl PermissionMode {
    /// Every mode, the most permissive first.
    pub const ALL: [Self; 5] = [
        Self::Bypass,
        Self::Auto,
        Self::AllowEdits,
        Self::Plan,
        Self::Supervised,
    ];

    /// Label to show in controls.
    pub fn label(self) -> &'static str {
        match self {
            Self::Bypass => "Bypass",
            Self::Auto => "Auto",
            Self::AllowEdits => "Allow edits",
            Self::Plan => "Plan",
            Self::Supervised => "Supervised",
        }
    }

    /// The mode rho's config names `slug`, as `behavior.permission_mode`
    /// does; `None` for one a newer rho added.
    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.slug() == slug)
    }

    pub(crate) fn slug(self) -> &'static str {
        match self {
            Self::Bypass => "bypass",
            Self::Auto => "auto",
            Self::AllowEdits => "allow_edits",
            Self::Plan => "plan",
            Self::Supervised => "supervised",
        }
    }

    /// The mode of a wire type passed on as it is, such as a bot's channel;
    /// `None` for one a newer rho added.
    pub fn from_wire(mode: rho_protocol::PermissionMode) -> Option<Self> {
        match mode {
            rho_protocol::PermissionMode::Bypass => Some(Self::Bypass),
            rho_protocol::PermissionMode::Auto => Some(Self::Auto),
            rho_protocol::PermissionMode::AllowEdits => Some(Self::AllowEdits),
            rho_protocol::PermissionMode::Plan => Some(Self::Plan),
            rho_protocol::PermissionMode::Supervised => Some(Self::Supervised),
            _ => None,
        }
    }

    /// The mode for rho-protocol's types.
    pub fn to_wire(self) -> rho_protocol::PermissionMode {
        match self {
            Self::Bypass => rho_protocol::PermissionMode::Bypass,
            Self::Auto => rho_protocol::PermissionMode::Auto,
            Self::AllowEdits => rho_protocol::PermissionMode::AllowEdits,
            Self::Plan => rho_protocol::PermissionMode::Plan,
            Self::Supervised => rho_protocol::PermissionMode::Supervised,
        }
    }
}

/// How much the model reasons on each turn, ordered lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReasoningLevel {
    /// No extended reasoning.
    Off,
    /// Minimal reasoning budget.
    Minimal,
    /// Low reasoning budget.
    Low,
    /// Medium reasoning budget.
    Medium,
    /// High reasoning budget.
    High,
    /// Extra-high reasoning budget.
    Xhigh,
    /// Maximum reasoning budget.
    Max,
}

impl ReasoningLevel {
    /// Every level, lowest first.
    pub const ALL: [Self; 7] = [
        Self::Off,
        Self::Minimal,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::Xhigh,
        Self::Max,
    ];

    /// The level of `levels` a model that takes them runs at when asked
    /// for this one, as rho rounds a level chosen for the sessions a
    /// session starts: this one, else the lowest above it, else the
    /// highest below it; `None` for no levels.
    pub fn nearest_in(self, levels: &[Self]) -> Option<Self> {
        if levels.contains(&self) {
            return Some(self);
        }
        let above = levels.iter().copied().filter(|&level| level > self).min();
        above.or_else(|| levels.iter().copied().filter(|&level| level < self).max())
    }

    /// Label to show in controls.
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Minimal => "Minimal",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Xhigh => "Extra high",
            Self::Max => "Max",
        }
    }

    /// The level rho-protocol names, as an agent's in
    /// [`crate::AgentInfo::reasoning`]; `None` for one a newer rho sends.
    pub fn from_wire(level: rho_protocol::ReasoningLevel) -> Option<Self> {
        match level {
            rho_protocol::ReasoningLevel::Off => Some(Self::Off),
            rho_protocol::ReasoningLevel::Minimal => Some(Self::Minimal),
            rho_protocol::ReasoningLevel::Low => Some(Self::Low),
            rho_protocol::ReasoningLevel::Medium => Some(Self::Medium),
            rho_protocol::ReasoningLevel::High => Some(Self::High),
            rho_protocol::ReasoningLevel::Xhigh => Some(Self::Xhigh),
            rho_protocol::ReasoningLevel::Max => Some(Self::Max),
            _ => None,
        }
    }

    pub(crate) fn to_wire(self) -> rho_protocol::ReasoningLevel {
        match self {
            Self::Off => rho_protocol::ReasoningLevel::Off,
            Self::Minimal => rho_protocol::ReasoningLevel::Minimal,
            Self::Low => rho_protocol::ReasoningLevel::Low,
            Self::Medium => rho_protocol::ReasoningLevel::Medium,
            Self::High => rho_protocol::ReasoningLevel::High,
            Self::Xhigh => rho_protocol::ReasoningLevel::Xhigh,
            Self::Max => rho_protocol::ReasoningLevel::Max,
        }
    }
}

/// A setting with its current value and the choices the session allows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choices<T> {
    current: T,
    available: Vec<T>,
}

impl<T: Copy> Choices<T> {
    /// The value in use now.
    pub fn current(&self) -> T {
        self.current
    }

    /// Every choice the session allows, in the daemon's order.
    pub fn available(&self) -> &[T] {
        &self.available
    }
}

/// One model a session can run on, named by its provider and model ID.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelRef {
    provider: String,
    model: String,
}

impl ModelRef {
    /// Names a model by its provider ID and the provider's model ID.
    pub fn new(provider: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            model: model.into(),
        }
    }

    /// The provider ID, such as `anthropic`.
    pub fn provider(&self) -> &str {
        &self.provider
    }

    /// The model ID within its provider.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Whether the model is xAI's, whose models search X by themselves: rho
    /// runs none in a bot's channel. `xai-oauth` is its earlier provider ID.
    pub fn searches_x(&self) -> bool {
        matches!(self.provider.trim(), "xai" | "xai-oauth")
    }

    pub(crate) fn from_wire(model: &rho_protocol::ModelRef) -> Self {
        Self {
            provider: model.provider.clone(),
            model: model.model.clone(),
        }
    }

    pub(crate) fn into_wire(self) -> rho_protocol::ModelRef {
        rho_protocol::ModelRef {
            provider: self.provider,
            model: self.model,
        }
    }
}

impl fmt::Display for ModelRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.provider, self.model)
    }
}

/// One model a session can switch to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelChoice {
    model: ModelRef,
    label: String,
    reasoning: Option<Vec<ReasoningLevel>>,
}

impl ModelChoice {
    /// The model's provider and model ID, for [`OptionChange::Model`].
    pub fn model(&self) -> &ModelRef {
        &self.model
    }

    /// Short display label, unique within [`ModelOptions::available`].
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The reasoning levels the model takes, lowest first: empty when its
    /// reasoning can't be set, and `None` when the daemon doesn't say, as
    /// one before rho-protocol 1.18. A level a newer rho added is left out.
    pub fn reasoning(&self) -> Option<&[ReasoningLevel]> {
        self.reasoning.as_deref()
    }

    pub(crate) fn from_wire(choice: &rho_protocol::ModelChoice) -> Self {
        let reasoning = choice.reasoning.as_ref().map(|levels| {
            levels
                .iter()
                .filter_map(|&level| ReasoningLevel::from_wire(level))
                .collect()
        });
        Self {
            model: ModelRef::from_wire(&choice.model),
            label: choice.label.clone(),
            reasoning,
        }
    }
}

/// The session's model, its billing auth profile, and the models it can
/// switch to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelOptions {
    current: ModelRef,
    auth: String,
    available: Vec<ModelChoice>,
}

impl ModelOptions {
    /// The model answering turns now.
    pub fn current(&self) -> &ModelRef {
        &self.current
    }

    /// The entry in [`Self::available`] matching [`Self::current`].
    pub fn current_choice(&self) -> Option<&ModelChoice> {
        self.available
            .iter()
            .find(|choice| choice.model == self.current)
    }

    /// The auth profile [`Self::current`] runs on, such as `openai-codex`,
    /// which names how its use is billed.
    pub fn auth(&self) -> &str {
        &self.auth
    }

    /// Every model the session can switch to, favorites first.
    pub fn available(&self) -> &[ModelChoice] {
        &self.available
    }
}

/// A session's configurable settings: permission mode, model, reasoning, and
/// fast mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionOptions {
    permission_mode: Option<Choices<PermissionMode>>,
    model: ModelOptions,
    reasoning: Option<Choices<ReasoningLevel>>,
    fast_mode: Option<bool>,
}

impl SessionOptions {
    /// The permission mode and the modes the session allows, or `None` when
    /// the current mode is one a newer daemon added.
    pub fn permission_mode(&self) -> Option<&Choices<PermissionMode>> {
        self.permission_mode.as_ref()
    }

    /// The current model, its billing auth profile, and the models on offer.
    pub fn model(&self) -> &ModelOptions {
        &self.model
    }

    /// The reasoning level and the levels the current model allows, or `None`
    /// when the model has no configurable reasoning (or uses a level a newer
    /// daemon added).
    pub fn reasoning(&self) -> Option<&Choices<ReasoningLevel>> {
        self.reasoning.as_ref()
    }

    /// Fast mode's current state, or `None` when the current model has none.
    pub fn fast_mode(&self) -> Option<bool> {
        self.fast_mode
    }

    /// Shows `change` in place, before the daemon confirms it. A change for a
    /// setting this session does not offer leaves it as it was.
    pub fn apply_change(&mut self, change: &OptionChange) {
        match change {
            OptionChange::PermissionMode(mode) => {
                if let Some(modes) = &mut self.permission_mode {
                    modes.current = *mode;
                }
            }
            OptionChange::Model(model) => {
                self.model.current.clone_from(model);
            }
            OptionChange::Reasoning(level) => {
                if let Some(reasoning) = &mut self.reasoning {
                    reasoning.current = *level;
                }
            }
            OptionChange::FastMode(enabled) => {
                if let Some(fast) = &mut self.fast_mode {
                    *fast = *enabled;
                }
            }
        }
    }

    pub(crate) fn from_wire(options: &rho_protocol::SessionOptions) -> Self {
        let permission_mode = choices(
            options.permission_mode.current,
            &options.permission_mode.available,
            PermissionMode::from_wire,
        );
        let model = ModelOptions {
            current: ModelRef::from_wire(&options.model.current),
            auth: options.model.auth.clone(),
            available: options
                .model
                .available
                .iter()
                .map(ModelChoice::from_wire)
                .collect(),
        };
        let reasoning = options.reasoning.as_ref().and_then(|reasoning| {
            choices(
                reasoning.current,
                &reasoning.available,
                ReasoningLevel::from_wire,
            )
        });
        let fast_mode = options.fast_mode.as_ref().map(|fast| fast.enabled);
        Self {
            permission_mode,
            model,
            reasoning,
            fast_mode,
        }
    }
}

/// One change to a session's settings, sent with [`crate::Daemon::set_option`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptionChange {
    /// Gate later turns' tool calls with this mode.
    PermissionMode(PermissionMode),
    /// Switch the session's model.
    Model(ModelRef),
    /// Spend this much reasoning on later turns.
    Reasoning(ReasoningLevel),
    /// Turn fast mode on or off.
    FastMode(bool),
}

impl OptionChange {
    pub(crate) fn into_wire(self) -> rho_protocol::SessionChange {
        match self {
            Self::PermissionMode(mode) => rho_protocol::SessionChange::PermissionMode {
                mode: mode.to_wire(),
            },
            Self::Model(model) => rho_protocol::SessionChange::Model {
                model: model.into_wire(),
                auth: None,
                setup: false,
            },
            Self::Reasoning(level) => rho_protocol::SessionChange::Reasoning {
                level: level.to_wire(),
            },
            Self::FastMode(enabled) => rho_protocol::SessionChange::FastMode { enabled },
        }
    }
}

/// Where a session inherits its choice for child sessions from, or
/// would inherit it from without its override.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartedSessionsSource {
    /// The nearest session above with a choice of its own.
    pub session: crate::SessionId,
    /// Whether this session chose for itself instead.
    pub overridden: bool,
}

/// What the sessions a session starts through session control open with,
/// as the daemon last reported it. The session's own settings
/// ([`SessionOptions`]) are apart from it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartedSessionDefaults {
    mode: StartedMode,
    /// `None` where it isn't known ([`Self::runtime`]).
    runtime: Option<Runtime>,
    model: Option<ModelRef>,
    reasoning: StartedReasoning,
}

impl Default for StartedSessionDefaults {
    fn default() -> Self {
        Self::new(StartedMode::Default, None)
    }
}

impl StartedSessionDefaults {
    /// A choice of `mode` and `model`, on rho's own loop; `None` leaves
    /// the model to the config.
    pub fn new(mode: StartedMode, model: Option<ModelRef>) -> Self {
        Self {
            mode,
            runtime: Some(Runtime::Rho),
            model,
            reasoning: StartedReasoning::Default,
        }
    }

    /// What a session opened as `agent`, or with `None` as its runtime's
    /// own, on `runtime` starts with, before the daemon reports it: nothing
    /// chosen, and for an agent of rho's on another runtime, as a lead on
    /// Claude Code, a runtime not known. rho has the sessions that one starts
    /// run there too, but not where a session's grant holds what it opens, as
    /// for a Rho UI launched from a session's shell.
    pub fn of_new(agent: Option<&str>, runtime: Runtime) -> Self {
        let own =
            runtime == Runtime::Rho || agent.is_none_or(|agent| agent == runtime.session_agent());
        Self {
            runtime: own.then_some(Runtime::Rho),
            ..Self::default()
        }
    }

    /// The choice, at reasoning `level` instead.
    #[must_use]
    pub fn at(self, level: ReasoningLevel) -> Self {
        Self {
            reasoning: StartedReasoning::Chosen(level),
            ..self
        }
    }

    /// The choice, on `runtime` instead, where `model` is one of its own,
    /// or with `None`, its default.
    #[must_use]
    pub fn on(self, runtime: Runtime) -> Self {
        Self {
            runtime: Some(runtime),
            ..self
        }
    }

    /// The permission mode they open in.
    pub fn mode(&self) -> StartedMode {
        self.mode
    }

    /// What runs them: rho's own loop unless chosen, and `None` where that
    /// isn't known: for a runtime a newer daemon knows that this client can't
    /// name, or before the daemon reports it ([`Self::of_new`]).
    pub fn runtime(&self) -> Option<Runtime> {
        self.runtime
    }

    /// The model they open on, unless their agent names its own: one of
    /// the runtime's, or `None` when not chosen, so they take the
    /// runtime's default, for rho's loop the config's model.
    pub fn model(&self) -> Option<&ModelRef> {
        self.model.as_ref()
    }

    /// The reasoning level they open at, where their model takes it.
    pub fn reasoning(&self) -> StartedReasoning {
        self.reasoning
    }

    /// Shows `change` in place, before the daemon reports it. A mode
    /// replaces an unknown one; a model or a level leaves the rest as it
    /// is.
    pub fn apply_change(&mut self, change: &StartedSessionChange) {
        match change {
            StartedSessionChange::PermissionMode(mode) => self.mode = StartedMode::from(*mode),
            StartedSessionChange::Model { runtime, model } => {
                self.runtime = Some(*runtime);
                self.model.clone_from(model);
            }
            StartedSessionChange::Reasoning(level) => {
                self.reasoning = StartedReasoning::from(*level);
            }
        }
    }

    pub(crate) fn from_wire(defaults: &rho_protocol::StartedSessionDefaults) -> Self {
        let mode = match defaults.permission_mode {
            None => StartedMode::Default,
            Some(rho_protocol::PermissionMode::Unknown) => StartedMode::Unknown,
            // A mode the protocol crate knows but this client doesn't.
            Some(mode) => {
                PermissionMode::from_wire(mode).map_or(StartedMode::Unknown, StartedMode::Chosen)
            }
        };
        // An absent runtime is rho's loop, as from a daemon before
        // `started_session_runtimes`.
        let runtime = defaults
            .runtime
            .map_or(Some(Runtime::Rho), Runtime::from_wire);
        let reasoning = match defaults.reasoning {
            None => StartedReasoning::Default,
            Some(level) => ReasoningLevel::from_wire(level)
                .map_or(StartedReasoning::Unknown, StartedReasoning::Chosen),
        };
        Self {
            mode,
            runtime,
            model: defaults.model.as_ref().map(ModelRef::from_wire),
            reasoning,
        }
    }
}

/// The reasoning level the sessions a session starts open at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartedReasoning {
    /// Not chosen: they take the config's.
    #[default]
    Default,
    /// This level, or the nearest their model takes.
    Chosen(ReasoningLevel),
    /// A level a newer daemon knows and this client can't name.
    Unknown,
}

impl From<Option<ReasoningLevel>> for StartedReasoning {
    fn from(level: Option<ReasoningLevel>) -> Self {
        level.map_or(Self::Default, Self::Chosen)
    }
}

/// The permission mode the sessions a session starts open in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartedMode {
    /// Not chosen: they take the config's.
    #[default]
    Default,
    /// This mode.
    Chosen(PermissionMode),
    /// A mode this client can't name. The daemon sends `unknown` for a
    /// saved choice it can't read at all, with no model, under which it
    /// starts no session and refuses a model until a mode replaces it, and
    /// for a saved mode name it doesn't know, which keeps its model and
    /// takes a new one. A mode a newer daemon knows and this client doesn't
    /// reads as unknown too, and sessions start under it. The client can't
    /// tell them apart.
    Unknown,
}

impl From<Option<PermissionMode>> for StartedMode {
    fn from(mode: Option<PermissionMode>) -> Self {
        mode.map_or(Self::Default, Self::Chosen)
    }
}

/// One change to what the sessions a session starts open with, sent with
/// [`crate::Daemon::set_started_session_default`]. `None` clears the choice,
/// so they take the config's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartedSessionChange {
    /// Open them in this mode, one their runtime takes
    /// ([`crate::RuntimeInfo::permission_modes`]).
    PermissionMode(Option<PermissionMode>),
    /// Open them on `runtime`, on `model`: for rho's own loop one of rho's
    /// ([`crate::Daemon::list_models`]), for another runtime one it lists, or
    /// with `None`, the runtime's default, for rho's loop the config's
    /// model. Another runtime than rho's takes a daemon that
    /// [chooses started runtimes](crate::DaemonInfo::chooses_started_runtimes);
    /// rho's goes as the change every daemon takes.
    Model {
        /// What runs them, as its built-in agent for another runtime.
        runtime: Runtime,
        /// One of its models, or `None` for its default.
        model: Option<ModelRef>,
    },
    /// Open them at this reasoning level, or the nearest their model
    /// takes. Takes a daemon that
    /// [chooses started reasoning](crate::DaemonInfo::chooses_started_reasoning).
    Reasoning(Option<ReasoningLevel>),
}

impl StartedSessionChange {
    pub(crate) fn into_wire(self) -> rho_protocol::SessionChange {
        match self {
            Self::PermissionMode(mode) => {
                rho_protocol::SessionChange::StartedSessionPermissionMode {
                    mode: mode.map(PermissionMode::to_wire),
                }
            }
            Self::Model {
                runtime: Runtime::Rho,
                model,
            } => rho_protocol::SessionChange::StartedSessionModel {
                model: model.map(ModelRef::into_wire),
            },
            Self::Model { runtime, model } => rho_protocol::SessionChange::StartedSessionRuntime {
                runtime: runtime.to_wire(),
                model: model.map(ModelRef::into_wire),
            },
            Self::Reasoning(level) => rho_protocol::SessionChange::StartedSessionReasoning {
                level: level.map(ReasoningLevel::to_wire),
            },
        }
    }
}

/// A slash command or skill the session offers. rho runs both itself: a
/// prompt names one as typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandInfo {
    name: String,
    kind: CommandKind,
    description: String,
    input_hint: Option<String>,
}

impl CommandInfo {
    /// The name without its sigil, such as `compact` or `prompt:review`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether a prompt names it as `/name` or as `$name`.
    pub fn kind(&self) -> CommandKind {
        self.kind
    }

    /// One line on what it does.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// What to type after the name, such as `<task>` or `[instructions]`;
    /// `None` for a command that takes nothing.
    pub fn input_hint(&self) -> Option<&str> {
        self.input_hint.as_deref()
    }
}

/// How a prompt runs a [`CommandInfo`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandKind {
    /// The prompt starts with `/name`, then the command's input.
    Slash,
    /// `$name` anywhere in the prompt loads the skill before the turn.
    Skill,
}

impl CommandKind {
    /// What a prompt puts before the name: `/` or `$`.
    pub fn sigil(self) -> char {
        match self {
            Self::Slash => '/',
            Self::Skill => '$',
        }
    }
}

/// The commands in `list` this UI knows how to offer, in the daemon's menu
/// order. A kind a newer daemon added is left out, and so is a command for
/// another audience than a person's composer, such as `/agent:<id>` for
/// orchestration tools: typed in full, it still runs, as the prompt goes
/// to the daemon as typed.
pub(crate) fn commands(list: Vec<SessionCommand>) -> Vec<CommandInfo> {
    list.into_iter()
        .filter_map(|command| {
            // A match, so an audience a newer rho adds is a decision: one
            // this UI doesn't know isn't a person's.
            match command.audience {
                CommandAudience::Everyone => {}
                _ => return None,
            }
            let kind = match command.kind {
                rho_protocol::CommandKind::Slash => CommandKind::Slash,
                rho_protocol::CommandKind::Skill => CommandKind::Skill,
                _ => return None,
            };
            Some(CommandInfo {
                name: command.name,
                kind,
                description: command.description,
                input_hint: command.input_hint,
            })
        })
        .collect()
}

/// A session's commands as the daemon lists them: those a person's
/// composer offers, and the name of every slash command, which a prompt
/// runs whoever the menu is for ([`Self::lists`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Commands {
    offered: Vec<CommandInfo>,
    slash: Vec<String>,
}

impl Commands {
    pub(crate) fn from_wire(list: Vec<SessionCommand>) -> Self {
        let slash = list
            .iter()
            .filter(|command| command.kind == rho_protocol::CommandKind::Slash)
            .map(|command| command.name.clone())
            .collect();
        Self {
            offered: commands(list),
            slash,
        }
    }

    /// The commands and skills a person's composer offers, in menu order.
    pub(crate) fn offered(&self) -> &[CommandInfo] {
        &self.offered
    }

    /// Whether a prompt runs slash command `name`, matched ignoring case
    /// as rho matches it.
    pub fn lists(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// The slash command prompt `text` starts with, as listed; see
    /// [`Self::lists`].
    pub(crate) fn command_of(&self, text: &str) -> Option<&str> {
        self.find(text.strip_prefix('/')?.split(char::is_whitespace).next()?)
    }

    fn find(&self, name: &str) -> Option<&str> {
        self.slash
            .iter()
            .map(String::as_str)
            .find(|listed| listed.eq_ignore_ascii_case(name))
    }
}

/// Choices over values this UI knows. A value a newer daemon added is left
/// out; the option itself is dropped when the current value is unknown.
fn choices<W: Copy, T: Copy>(
    current: W,
    available: &[W],
    from_wire: fn(W) -> Option<T>,
) -> Option<Choices<T>> {
    let current = from_wire(current)?;
    let available = available.iter().copied().filter_map(from_wire).collect();
    Some(Choices { current, available })
}

/// The slug and label for `mode`, for a plan approval that offers it.
pub(crate) fn mode_label(
    mode: rho_protocol::PermissionMode,
) -> Option<(&'static str, &'static str)> {
    let mode = PermissionMode::from_wire(mode)?;
    Some((mode.slug(), mode.label()))
}

#[cfg(test)]
mod tests {
    use rho_protocol::{CommandAudience, SessionCommand};

    use super::ReasoningLevel::{self, High, Low, Max, Medium, Off, Xhigh};
    use super::{Commands, Runtime, StartedSessionDefaults};

    /// rho gives an agent of its own on another runtime that runtime for the
    /// sessions it starts, or nothing, by the grant it opened under: neither
    /// is taken for granted, so the draft's choice is always sent.
    #[test]
    fn a_leads_first_choice_for_child_sessions_is_not_assumed() {
        for (agent, runtime, starts_on) in [
            (None, Runtime::Rho, Some(Runtime::Rho)),
            (Some("lead"), Runtime::Rho, Some(Runtime::Rho)),
            (None, Runtime::ClaudeCode, Some(Runtime::Rho)),
            (Some("claude-cli"), Runtime::ClaudeCode, Some(Runtime::Rho)),
            (Some("lead"), Runtime::ClaudeCode, None),
        ] {
            assert_eq!(
                StartedSessionDefaults::of_new(agent, runtime).runtime(),
                starts_on,
                "{agent:?} on {runtime:?}"
            );
        }
    }

    /// A prompt runs a slash command for any audience, which the composer
    /// doesn't offer; a skill is no slash command.
    #[test]
    fn a_session_lists_every_slash_command_it_runs() {
        let command = |name: &str, kind, audience| SessionCommand {
            name: name.to_owned(),
            kind,
            description: String::new(),
            audience,
            input_hint: None,
        };
        let commands = Commands::from_wire(vec![
            command(
                "agent:worker",
                rho_protocol::CommandKind::Slash,
                CommandAudience::Orchestration,
            ),
            command(
                "pstack",
                rho_protocol::CommandKind::Skill,
                CommandAudience::Everyone,
            ),
        ]);
        assert!(commands
            .offered()
            .iter()
            .all(|offered| offered.name() != "agent:worker"));
        assert!(commands.lists("Agent:Worker"), "case is ignored");
        assert!(!commands.lists("pstack"));
        assert_eq!(
            commands.command_of("/Agent:Worker fix\nit"),
            Some("agent:worker")
        );
    }

    /// A level a model doesn't take rounds as rho rounds it: up to the
    /// lowest level above it, else down to the highest below it.
    #[test]
    fn a_level_rounds_to_the_nearest_a_model_takes() {
        let cases: [(ReasoningLevel, &[ReasoningLevel], Option<ReasoningLevel>); 5] = [
            (Medium, &[Low, Medium, High], Some(Medium)),
            (Medium, &[Off, Max], Some(Max)),
            (Max, &[Low, Medium, High], Some(High)),
            (Off, &[Low, Xhigh], Some(Low)),
            (High, &[], None),
        ];
        for (level, levels, nearest) in cases {
            assert_eq!(level.nearest_in(levels), nearest, "{level:?} in {levels:?}");
        }
    }
}
