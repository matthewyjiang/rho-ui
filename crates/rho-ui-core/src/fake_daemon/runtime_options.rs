//! The options of a session's agent, as rho 3.19's daemon serves them, and
//! the mode a new session asks for.
//!
//! - `rho/runtime/list` lists Devin's options a person chooses once a run
//!   on it showed them: Platform alone ([`DEVIN_PLATFORM`]), as Devin
//!   offered it. It names `person_runtime_options` and
//!   `new_session_permission_mode` in its hello, and marks Devin a preview.
//!   With [`super::Script::devin`] [`DevinOptions::Unseen`] no Devin session
//!   ran on the machine yet, so it lists none; with [`DevinOptions::Rho318`]
//!   it is rho 3.18's daemon: it lists every option Devin offered
//!   ([`DEVIN_RHO_OPTIONS`] too), and names neither feature nor a preview.
//! - A session on an agent's runtime opens with the options its
//!   `rho/session/new` named, and takes the `runtime_options` change, which
//!   replaces them all, until a turn's prompt first reaches its agent; then
//!   its `engine` event marks the change unavailable, with rho's reason
//!   ([`started_reason`]). Every reset replay sends its options right after
//!   its `engine`, as each change does. A session on rho's own loop takes
//!   none.
//! - A new session opens in the mode its `rho/session/new` asks for, where
//!   the daemon names `new_session_permission_mode`: on Devin, a mode but
//!   Bypass is refused.

use std::collections::{BTreeMap, BTreeSet};

use rho_protocol::{
    methods::PermissionMode, AgentRuntime, DaemonFeature, EngineUnsupported, ErrorCode, RpcError,
    RuntimeOption, RuntimeOptionValue, SeenRuntimeOptions, SessionCapability,
    SessionCapabilityStatus, SessionConfigureResponse, SessionEvent,
};

use super::{FakeDaemon, FakeSession, RuntimeMethods};
use crate::Runtime;

/// What the fake daemon knows of Devin's options ([`super::Script::devin`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DevinOptions {
    /// As rho 3.19 once a Devin run showed them: Platform alone.
    #[default]
    Seen,
    /// As rho 3.19 before any Devin run on the machine: none.
    Unseen,
    /// As rho 3.18: every option Devin offered, and no 3.19 feature.
    Rho318,
    /// As rho 3.19 on a machine without Devin: none, and Devin unavailable.
    Missing,
}

/// Devin's platform option: its id, its name, its values, its default.
pub const DEVIN_PLATFORM: (&str, &str, [&str; 3], &str) = (
    "platform",
    "Platform",
    ["linux", "macos", "windows"],
    "linux",
);

/// The options Devin offers that rho 3.19 sets or leaves, `(id, name)`,
/// which rho 3.18 lists for people too.
pub const DEVIN_RHO_OPTIONS: [(&str, &str); 3] = [
    ("org_id", "Organization"),
    ("repos", "Repositories"),
    ("persona_slug", "Persona"),
];

/// Why a session `engine` runs takes no change of its options once a turn
/// started, in rho's words.
pub fn started_reason(engine: AgentRuntime) -> String {
    let agent = Runtime::from_wire(engine).map_or("its agent", Runtime::name);
    format!(
        "the session has already started, and {agent} opened it with its options at its first turn"
    )
}

impl DevinOptions {
    /// Devin's options as `rho/runtime/list` lists them, if it does.
    pub(super) fn listed(self) -> Option<SeenRuntimeOptions> {
        let (id, name, values, default) = DEVIN_PLATFORM;
        let platform = RuntimeOption::new(
            id,
            name,
            values
                .iter()
                .map(|value| RuntimeOptionValue::new(*value, *value))
                .collect(),
            default,
        );
        let options = match self {
            Self::Seen => vec![platform],
            Self::Unseen | Self::Missing => return None,
            Self::Rho318 => DEVIN_RHO_OPTIONS
                .iter()
                .map(|(id, name)| RuntimeOption::new(*id, *name, Vec::new(), ""))
                .chain([platform])
                .collect(),
        };
        // 2026-01-01, as the fake's saved sessions; rho-ui reads none.
        Some(SeenRuntimeOptions::new(options, 1_767_225_600))
    }

    /// Whether `rho/runtime/list` marks Devin a preview.
    pub(super) fn preview(self) -> bool {
        self != Self::Rho318
    }

    /// Adds the features of rho 3.19 the daemon names.
    pub(super) fn add_features(self, features: &mut BTreeSet<DaemonFeature>) {
        features.insert(DaemonFeature::RuntimeOptions);
        if self != Self::Rho318 {
            features.insert(DaemonFeature::RuntimeDefaults);
            features.insert(DaemonFeature::PersonRuntimeOptions);
            features.insert(DaemonFeature::NewSessionPermissionMode);
        }
    }

    /// The mode a new session opens in: the one `asked`, from a daemon
    /// that takes one, else the config's.
    pub(super) fn opening_mode(
        self,
        asked: Option<PermissionMode>,
        config: Option<PermissionMode>,
    ) -> Option<PermissionMode> {
        asked.filter(|_| self != Self::Rho318).or(config)
    }
}

/// How rho 3.20 refuses to open a session `engine` runs in `mode`, in its
/// words: Devin runs only in Bypass, Antigravity only in Plan or Bypass;
/// `None` where it opens.
pub(super) fn refuses_mode(engine: AgentRuntime, mode: PermissionMode) -> Option<RpcError> {
    let why = match engine {
        AgentRuntime::Devin => {
            "Devin runs every tool on its own cloud VM and asks no permission, so Rho cannot \
             fence or approve its tool calls"
        }
        AgentRuntime::Antigravity => "Rho cannot ask a human to approve Antigravity tool calls",
        _ => return None,
    };
    let available = super::runtimes::takes(engine);
    if available.contains(&mode) {
        return None;
    }
    let slug = crate::PermissionMode::from_wire(mode).map_or("that mode", |mode| mode.slug());
    let name = Runtime::from_wire(engine).map_or("it", Runtime::name);
    let message = format!(
        "could not open session: {name} can't run {}; it takes {}: {} agents run only in {}, not \
         {slug}: {why}",
        mode_label(mode),
        mode_labels(&available, ", "),
        name.to_lowercase(),
        mode_labels(&available, " or "),
    );
    Some(mode_refusal(engine, mode, available, message))
}

/// rho's refusal, as `message` says, of `mode` for a session on `runtime`,
/// which takes the modes `available`.
pub(super) fn mode_refusal(
    runtime: AgentRuntime,
    mode: PermissionMode,
    available: Vec<PermissionMode>,
    message: String,
) -> RpcError {
    let data = rho_protocol::PermissionModeUnsupported::new(runtime, mode, available);
    RpcError::new(ErrorCode::PermissionModeUnsupported, message)
        .with_data(serde_json::to_value(data).expect("a mode refusal is JSON"))
}

pub(super) fn mode_label(mode: PermissionMode) -> &'static str {
    crate::PermissionMode::from_wire(mode).map_or("?", crate::PermissionMode::label)
}

pub(super) fn mode_labels(modes: &[PermissionMode], between: &str) -> String {
    let labels: Vec<&str> = modes.iter().map(|&mode| mode_label(mode)).collect();
    labels.join(between)
}

/// The mode the config's `behavior.permission_mode` names.
pub(super) fn mode_named(slug: &str) -> Option<PermissionMode> {
    Some(match slug {
        "auto" => PermissionMode::Auto,
        "plan" => PermissionMode::Plan,
        "allow_edits" => PermissionMode::AllowEdits,
        "supervised" => PermissionMode::Supervised,
        "bypass" => PermissionMode::Bypass,
        _ => return None,
    })
}

/// What a test has the daemon refuse.
#[derive(Debug, Default)]
pub(super) struct Refusals {
    /// What it opens no session on, and why ([`FakeDaemon::refuse_opens_on`]).
    pub(super) opens: Option<(AgentRuntime, String)>,
    /// The mode it puts no open session in ([`FakeDaemon::refuse_mode`]).
    pub(super) mode: Option<PermissionMode>,
}

impl FakeSession {
    /// The `engine` event a replay or a turn sends, from a daemon that
    /// serves `runtimes`: once a turn's prompt reached its agent, it can't
    /// change its options.
    fn engine_event(&self, runtimes: RuntimeMethods) -> Option<SessionEvent> {
        let mut event = super::runtimes::engine_event(self.engine(), runtimes)?;
        if let SessionEvent::Engine {
            engine,
            capabilities,
        } = &mut event
        {
            if self.settings.agent_started {
                capabilities
                    .retain(|status| status.capability != SessionCapability::RuntimeOptions);
                capabilities.push(SessionCapabilityStatus::new(
                    SessionCapability::RuntimeOptions,
                    Some(started_reason(*engine)),
                ));
            }
        }
        Some(event)
    }

    /// The `engine` event a reset replay sends from a daemon that serves
    /// `runtimes`, then its `runtime_options`; none from a daemon before
    /// runtimes.
    pub(super) fn runtime_events(&self, runtimes: RuntimeMethods) -> Vec<SessionEvent> {
        let Some(engine) = self.engine_event(runtimes) else {
            return Vec::new();
        };
        std::iter::once(engine)
            .chain(self.runtime_options_event())
            .collect()
    }

    /// The `runtime_options` event a replay sends, after `engine`: none on
    /// rho's own loop.
    fn runtime_options_event(&self) -> Option<SessionEvent> {
        (self.engine() != AgentRuntime::Rho).then(|| SessionEvent::RuntimeOptions {
            options: self.settings.runtime_options.clone(),
        })
    }

    /// A turn's prompt reaches the session's agent, which opens its own
    /// session on its options: they change no more, and its `engine` says
    /// so.
    pub(super) fn agent_takes_prompt(&mut self, runtimes: RuntimeMethods) {
        if self.engine() == AgentRuntime::Rho || self.settings.agent_started {
            return;
        }
        self.settings.agent_started = true;
        if let Some(event) = self.engine_event(runtimes) {
            self.publish(event);
        }
    }

    /// Takes the `runtime_options` change: `options` replace the session's
    /// own, until its agent took a prompt.
    pub(super) fn set_runtime_options(
        &mut self,
        options: BTreeMap<String, String>,
    ) -> Result<SessionConfigureResponse, RpcError> {
        let engine = self.engine();
        if engine == AgentRuntime::Rho {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "a session on rho's own loop takes no runtime options",
            ));
        }
        if self.settings.agent_started {
            let data = serde_json::to_value(EngineUnsupported::new(
                SessionCapability::RuntimeOptions,
                engine,
            ))
            .expect("an engine refusal is JSON");
            return Err(
                RpcError::new(ErrorCode::EngineUnsupported, started_reason(engine)).with_data(data),
            );
        }
        self.settings.runtime_options = options;
        if let Some(event) = self.runtime_options_event() {
            self.publish(event);
        }
        Ok(SessionConfigureResponse {
            options: self.settings.options(),
        })
    }
}

impl FakeDaemon {
    /// The options session `id`'s agent opens it with, as the daemon keeps
    /// them; `None` without the session.
    pub fn runtime_options(&self, id: &str) -> Option<BTreeMap<String, String>> {
        let state = self.service.lock();
        Some(state.sessions.get(id)?.settings.runtime_options.clone())
    }

    /// The mode the latest `rho/session/new` asked for, if it asked for one.
    pub fn asked_mode(&self) -> Option<crate::PermissionMode> {
        crate::PermissionMode::from_wire(self.service.lock().asked_mode?)
    }

    /// Has the daemon refuse to open sessions `engine` runs, as `why` says,
    /// until told `None`.
    pub fn refuse_opens_on(&self, engine: Runtime, why: Option<&str>) {
        self.service.lock().told_to_refuse.opens =
            why.map(|why| (engine.to_wire(), why.to_owned()));
    }

    /// Has the daemon refuse `mode` for an open session or its children.
    pub fn refuse_mode(&self, mode: crate::PermissionMode) {
        self.service.lock().told_to_refuse.mode = Some(mode.to_wire());
    }

    /// Gives session `id` `options`, as another client's change would, and
    /// tells its clients.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`, or it takes no options: the test
    /// has a bug.
    pub fn give_runtime_options(&self, id: &str, options: &[(&str, &str)]) {
        let options = options
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect();
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(id)
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        session
            .set_runtime_options(options)
            .expect("the session takes runtime options");
    }

    /// Puts session `id` in `mode`, as another client's change would, and
    /// tells its clients: a mode its own menu may not list, such as
    /// Bypass.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn set_permission_mode(&self, id: &str, mode: crate::PermissionMode) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(id)
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        let mode = mode.to_wire();
        session
            .configure(rho_protocol::SessionChange::PermissionMode { mode })
            .expect("a mode change applies");
    }
}
