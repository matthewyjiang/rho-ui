//! What a fake session keeps for the sessions it starts: the mode,
//! runtime, model and reasoning level a client chose, or a saved choice
//! the daemon can't read. Only older daemons hold changes until turn end.

use rho_protocol::{
    methods::{ModelRef, StartedSessionDefaults},
    AgentRuntime, ErrorCode, PermissionMode, ReasoningLevel, RpcError, SessionConfigureResponse,
    SessionEvent, SessionId, StartedSessionsSource,
};
use tokio::sync::oneshot;

use super::{FakeSession, State};

/// How a session gets the choice for its own children.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartedInheritance {
    /// Follow the starter until a person makes a choice here.
    #[default]
    Live,
    /// Copy once, and hold changes until the turn ends.
    Before,
}

/// Whether the fake daemon lets a client choose the runtime of the sessions
/// a session starts ([`super::Script::started_runtimes`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartedRuntimes {
    /// It names `started_session_runtimes`, and takes the
    /// `started_session_runtime` change.
    #[default]
    Any,
    /// As a daemon from before that: it starts them on rho's own loop, and
    /// refuses the change.
    RhoOnly,
}

/// What a client chose for the sessions a session starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum StartedChoice {
    Chosen(StartedSessionDefaults),
    /// A saved choice the daemon can't read, as a newer rho's: reported as
    /// an `unknown` mode and no model. A model is refused until a mode
    /// replaces it.
    Unreadable,
}

impl StartedChoice {
    /// What the daemon reports of it.
    pub(super) fn reported(&self) -> StartedSessionDefaults {
        match self {
            Self::Chosen(chosen) => chosen.clone(),
            Self::Unreadable => StartedSessionDefaults {
                permission_mode: Some(PermissionMode::Unknown),
                runtime: None,
                model: None,
                reasoning: None,
            },
        }
    }
}

/// A change to [`StartedChoice`], `None` clearing a part.
#[derive(Debug)]
pub(super) enum StartedChange {
    Mode(Option<PermissionMode>),
    /// A runtime and one of its models, or with `None`, its default.
    Model {
        runtime: AgentRuntime,
        model: Option<ModelRef>,
    },
    Reasoning(Option<ReasoningLevel>),
}

/// The daemon's answer to a [`StartedChange`].
pub(super) type StartedAnswer = Result<SessionConfigureResponse, RpcError>;

/// A [`StartedChange`] sent while a turn ran, waiting for its end.
#[derive(Debug)]
pub(super) struct HeldChange {
    change: StartedChange,
    answer: oneshot::Sender<StartedAnswer>,
}

impl FakeSession {
    /// Has the sessions it starts open on `runtime`, on its default model.
    pub(super) fn start_on(&mut self, runtime: AgentRuntime) {
        self.keep_started(StartedChoice::Chosen(StartedSessionDefaults {
            permission_mode: None,
            runtime: Some(runtime),
            model: None,
            reasoning: None,
        }));
    }

    /// Older daemons answer after the running turn ends.
    pub(super) fn change_started(
        &mut self,
        change: StartedChange,
        inheritance: StartedInheritance,
    ) -> oneshot::Receiver<StartedAnswer> {
        let (answer, answered) = oneshot::channel();
        if inheritance == StartedInheritance::Before && self.turn.is_some() {
            self.held_started.push(HeldChange { change, answer });
        } else {
            // The client may have gone.
            let _ = answer.send(self.apply_started(change));
        }
        answered
    }

    /// Applies, and answers, the changes held for the turn that ended.
    pub(super) fn apply_held_started(&mut self) {
        for held in std::mem::take(&mut self.held_started) {
            let _ = held.answer.send(self.apply_started(held.change));
        }
    }

    /// Applies `change`, answering with the session's own options, which
    /// stay as they were.
    fn apply_started(&mut self, change: StartedChange) -> StartedAnswer {
        match change {
            StartedChange::Mode(mode) => self.choose_started_mode(mode)?,
            StartedChange::Model { runtime, model } => {
                self.choose_started_model(runtime, model)?;
            }
            StartedChange::Reasoning(level) => self.choose_started_reasoning(level)?,
        }
        Ok(SessionConfigureResponse {
            options: self.settings.options(),
        })
    }

    /// Sets the mode the sessions it starts open in: refuses `unknown`,
    /// and replaces a saved choice it can't read, model and all.
    fn choose_started_mode(&mut self, mode: Option<PermissionMode>) -> Result<(), RpcError> {
        if mode == Some(PermissionMode::Unknown) {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "unknown is not a permission mode to start sessions in",
            ));
        }
        let kept = match &self.started {
            StartedChoice::Chosen(chosen) => chosen.clone(),
            StartedChoice::Unreadable => StartedSessionDefaults::default(),
        };
        self.keep_started(StartedChoice::Chosen(StartedSessionDefaults {
            permission_mode: mode,
            ..kept
        }));
        Ok(())
    }

    /// Sets the level the sessions it starts open at, as rho does: refuses
    /// `unknown`, and any while it keeps a saved choice it can't read.
    fn choose_started_reasoning(&mut self, level: Option<ReasoningLevel>) -> Result<(), RpcError> {
        let refuse = |why: &str| Err(RpcError::new(ErrorCode::InvalidParams, why));
        if level == Some(ReasoningLevel::Unknown) {
            return refuse("unknown is not a reasoning level to start sessions at");
        }
        let StartedChoice::Chosen(chosen) = &self.started else {
            return refuse(
                "the saved choice for started sessions can't be read: \
                 choose their permission mode first",
            );
        };
        let chosen = StartedSessionDefaults {
            reasoning: level,
            ..chosen.clone()
        };
        self.keep_started(StartedChoice::Chosen(chosen));
        Ok(())
    }

    /// Sets the runtime the sessions it starts run on, and its model, one
    /// of rho's own on rho's loop; another runtime's was checked
    /// against its list already. Refuses any while it keeps a saved choice
    /// it can't read.
    fn choose_started_model(
        &mut self,
        runtime: AgentRuntime,
        model: Option<ModelRef>,
    ) -> Result<(), RpcError> {
        let refuse = |why: &str| Err(RpcError::new(ErrorCode::InvalidParams, why));
        let StartedChoice::Chosen(chosen) = &self.started else {
            return refuse(
                "the saved choice for started sessions can't be read: \
                 choose their permission mode first",
            );
        };
        let offered = |model: &ModelRef| {
            let models = self.settings.rho_models();
            models.iter().any(|choice| choice.model == *model)
        };
        if runtime == AgentRuntime::Rho && model.as_ref().is_some_and(|model| !offered(model)) {
            return refuse("rho does not offer that model");
        }
        let chosen = StartedSessionDefaults {
            // rho reports its own loop as no runtime.
            runtime: (runtime != AgentRuntime::Rho).then_some(runtime),
            model,
            ..chosen.clone()
        };
        self.keep_started(StartedChoice::Chosen(chosen));
        Ok(())
    }

    pub(super) fn source_for_child(&self, id: &str) -> StartedSessionsSource {
        match &self.started_source {
            Some(source) if !source.overridden => source.clone(),
            _ => StartedSessionsSource::new(Some(SessionId::new(id)), false),
        }
    }

    pub(super) fn keep_started(&mut self, choice: StartedChoice) {
        let mut source = self.started_source.clone();
        if let Some(source) = &mut source {
            source.overridden = true;
        }
        self.set_started(choice, source);
    }

    fn set_started(&mut self, choice: StartedChoice, source: Option<StartedSessionsSource>) {
        if self.started == choice && self.started_source == source {
            return;
        }
        self.started = choice;
        self.publish(SessionEvent::StartedSessionDefaults(
            self.started.reported(),
        ));
        if source.is_some() || self.started_source.is_some() {
            self.publish(SessionEvent::StartedSessionsSource(
                source
                    .clone()
                    .unwrap_or_else(|| StartedSessionsSource::new(None, false)),
            ));
        }
        self.started_source = source;
    }
}

impl State {
    pub(super) fn add_started_features(
        &self,
        features: &mut std::collections::BTreeSet<rho_protocol::DaemonFeature>,
    ) {
        use rho_protocol::DaemonFeature;
        features.insert(DaemonFeature::StartedSessionReasoning);
        if self.started_runtimes == StartedRuntimes::Any {
            features.insert(DaemonFeature::StartedSessionRuntimes);
        }
        if self.started_inheritance == StartedInheritance::Live {
            features.insert(DaemonFeature::StartedSessionsInherit);
        }
    }

    pub(super) fn inherit_started(&mut self, id: &SessionId) -> Result<(), RpcError> {
        let session = self.session(id)?;
        let parent = session
            .parent
            .clone()
            .filter(|_| session.started_source.is_some());
        let (parent, starter) = parent
            .as_deref()
            .and_then(|parent| self.sessions.get_key_value(parent))
            .ok_or_else(|| RpcError::new(ErrorCode::InvalidParams, "no starter here"))?;
        let choice = starter.started.clone();
        let source = starter.source_for_child(parent);
        self.session(id)?.set_started(choice, Some(source));
        self.update_followers(id.as_str());
        Ok(())
    }

    /// Refresh direct children first. An override still names the new
    /// source, but shields its own children from the change.
    pub(super) fn update_followers(&mut self, id: &str) {
        if self.started_inheritance == StartedInheritance::Before {
            return;
        }
        let mut pending = vec![id.to_owned()];
        while let Some(parent) = pending.pop() {
            let starter = self.sessions.get(&parent);
            let source = starter.map(|session| session.source_for_child(&parent));
            let choice = starter.map(|session| session.started.clone());
            for (id, session) in &mut self.sessions {
                if session.parent.as_deref() != Some(parent.as_str()) {
                    continue;
                }
                let Some(current) = &session.started_source else {
                    continue;
                };
                if current.overridden {
                    let mut next = source.clone();
                    if let Some(next) = &mut next {
                        next.overridden = true;
                    }
                    session.set_started(session.started.clone(), next);
                } else {
                    // A deleted starter leaves its last choice with the child.
                    let kept = choice.clone().unwrap_or_else(|| session.started.clone());
                    session.set_started(kept, source.clone());
                    pending.push(id.clone());
                }
            }
        }
    }
}
