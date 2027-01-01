//! Per-follow settings. Session events own the committed values. Only the
//! choices not yet sent survive a reconnect of the same follow.

use std::sync::Arc;

use futures::FutureExt as _;

use rho_ui_core::{
    Capability, DaemonError, ModelChange, ModelRef, OptionChange, PermissionMode, ReasoningLevel,
    RunState, Runtime, SessionId, SessionOptions, Switch,
};

use super::{
    Attachment, Client, ClientError, ClientEvent, Events, Inner, MachineLink, Open, Writer,
};
use crate::{lock, start::pick, Kind, ModelPick, RuntimeChoice};

#[uniffi::remote(Enum)]
pub enum PermissionMode {
    Bypass,
    Auto,
    AllowEdits,
    Plan,
    Supervised,
}
#[uniffi::remote(Enum)]
pub enum ReasoningLevel {
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

/// The current choices and what can replace them, on this machine.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SessionSettings {
    /// Absent if the runtime does not report a permission mode.
    pub mode: Option<PermissionMode>,
    /// In desktop menu order.
    pub modes: Vec<PermissionMode>,
    /// Absent when the runtime handles reasoning itself.
    pub reasoning: Option<ReasoningLevel>,
    /// Levels for the current model.
    pub levels: Vec<ReasoningLevel>,
    /// The model the session is on, not a pending switch.
    pub model: ModelPick,
    /// The session's runtime.
    pub runtime: Runtime,
    /// A move to another runtime needs a conversation summary.
    pub summarizes: bool,
    /// Other runtimes, including those the machine says why it can't run.
    pub others: Vec<RuntimeChoice>,
    /// Those of `others` the session couldn't come back from.
    pub one_way: Vec<Runtime>,
    /// The runtime whose tool calls no longer show in the chat once the
    /// session leaves it, if there are any.
    pub hidden_tools: Option<Runtime>,
    /// Why this session can't move to another runtime.
    pub fixed: Option<String>,
    /// Models of the current runtime.
    pub models: Vec<ModelPick>,
    /// The requested model, until the daemon answers.
    pub switching: Option<ModelPick>,
    /// A handoff would begin after this turn.
    pub running: bool,
    /// Whether the switch is still held here, so it can be cancelled.
    pub waiting: bool,
    /// A choice the daemon refused, until the next choice.
    pub error: Option<String>,
}

/// One tap in the session settings.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Setting {
    /// Change the permission mode.
    Mode(PermissionMode),
    /// Change the reasoning level.
    Reasoning(ReasoningLevel),
    /// Switch models. Pass `None` first; confirm only the handoff asked about.
    Model {
        /// The target.
        to: ModelPick,
        /// The current model returned by [`Client::change_setting`], after confirmation.
        confirmed_from: Option<ModelPick>,
    },
    /// Ask for models the machine only lists on demand.
    LoadModels,
    /// Reread the machine’s runtime catalog.
    OpenPicker,
    /// Withdraw a switch held for the turn's end.
    CancelSwitch,
}

#[derive(Default)]
pub(super) struct Settings {
    observed: Option<SessionOptions>,
    next: u64,
    mode: Option<(u64, PermissionMode)>,
    reasoning: Option<(u64, ReasoningLevel)>,
    switching: Option<ModelPick>,
    held: Option<(ModelRef, ModelChange)>,
    error: Option<String>,
    /// The person stopped the switch under way, so its refusal says nothing
    /// new.
    stopped: bool,
}

impl Settings {
    pub(super) fn disconnected(&mut self) {
        let held = self.held.take();
        let switching = held.as_ref().and(self.switching.take());
        *self = Self {
            switching,
            held,
            ..Self::default()
        };
    }
}

impl SessionSettings {
    /// Where the model picker would send this session.
    #[must_use]
    pub fn destination(&self, model: &ModelPick) -> Option<&RuntimeChoice> {
        self.others
            .iter()
            .find(|r| r.unavailable.is_none() && r.models.contains(model))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ModelRead {
    List,
    Picker,
    Refresh,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Probe {
    Asking,
    Asked,
}

impl Open {
    fn settings(
        &self,
        listed: Option<&super::Listed>,
        probe: Option<Probe>,
        daemon: &rho_ui_core::DaemonInfo,
    ) -> Option<SessionSettings> {
        let runtimes = listed.map_or(&[][..], |l| l.runtimes.as_slice());
        let engine = self.session.engine();
        let options = self.session.options()?;
        let mode = options.permission_mode();
        let pending = &self.settings;
        let reasoning = options
            .reasoning()
            .filter(|_| engine.unavailable(Capability::ModelSettings).is_none());
        let choices = options.model();
        let models: Vec<_> = match engine.external() {
            None => choices.available().iter().map(pick).collect(),
            Some(runtime) => runtimes
                .iter()
                .find(|r| r.runtime == runtime)
                .map_or_else(Vec::new, |r| r.models.clone()),
        };
        let current = choices.current();
        let model = models
            .iter()
            .find(|m| m.provider == current.provider() && m.model == current.model())
            .cloned()
            .unwrap_or_else(|| ModelPick {
                levels: Vec::new(),
                provider: current.provider().to_owned(),
                model: current.model().to_owned(),
                label: choices
                    .current_choice()
                    .map_or_else(|| current.model().to_owned(), |c| c.label().to_owned()),
            });
        let runtime = engine.runtime().unwrap_or(Runtime::Rho);
        let lead = self.session.agent().map(Kind::of) == Some(Kind::Lead);
        // A lead keeps to the runtimes a lead runs on, and a Rho before 3.43
        // would make it a plain session. From an agent the way is back only.
        let fixed = if lead && !daemon.switch_keeps_agent() {
            Some("An open lead can’t switch runtimes.".to_owned())
        } else if lead && runtime == Runtime::Rho && listed.is_some_and(|l| !l.leads_on_claude) {
            Some("Claude Code isn’t available for this lead.".to_owned())
        } else {
            engine
                .unavailable(Capability::SwitchRuntime)
                .map(str::to_owned)
        };
        let mut others = Vec::new();
        if fixed.is_none() {
            // As on desktop with experimental runtimes off.
            for r in runtimes.iter().filter(|r| match r.runtime {
                Runtime::Rho => runtime != Runtime::Rho,
                Runtime::ClaudeCode => runtime == Runtime::Rho,
                Runtime::Antigravity => runtime == Runtime::Rho && !lead,
                _ => false,
            }) {
                let mut offer = r.clone();
                if offer.models.is_empty()
                    && offer.unavailable.is_none()
                    && probe == Some(Probe::Asked)
                {
                    offer.unavailable =
                        Some(format!("Couldn't list {}'s models", offer.runtime.name()));
                }
                others.push(offer);
            }
        }
        let leaving = others.iter().flat_map(|r| &r.models).next().map(|to| {
            self.session
                .switch_to(ModelRef::new(&to.provider, &to.model))
        });
        Some(SessionSettings {
            runtime,
            summarizes: matches!(leaving, Some(Switch::Ask(_))),
            one_way: others
                .iter()
                .map(|r| r.runtime)
                .filter(|r| match r {
                    Runtime::Rho => false,
                    Runtime::ClaudeCode => !daemon.switch_keeps_agent(),
                    _ => true,
                })
                .collect(),
            hidden_tools: matches!(&leaving, Some(Switch::Ask(ask)) if ask.hides_tools())
                .then_some(runtime),
            others,
            fixed,
            mode: mode.map(|m| pending.mode.map_or(m.current(), |(_, mode)| mode)),
            modes: PermissionMode::ALL
                .into_iter()
                .filter(|m| {
                    engine.unavailable(Capability::PermissionMode).is_none()
                        && mode.is_some_and(|c| c.available().contains(m))
                })
                .collect(),
            reasoning: reasoning.map(|r| pending.reasoning.map_or(r.current(), |(_, level)| level)),
            levels: reasoning.map_or_else(Vec::new, |r| r.available().to_vec()),
            model,
            models: if engine.unavailable(Capability::SwitchModel).is_none() {
                models
            } else {
                Vec::new()
            },
            switching: pending.switching.clone(),
            running: self.session.state().is_busy(),
            waiting: pending.held.is_some(),
            error: pending.error.clone(),
        })
    }

    pub(super) fn settings_changed(&mut self) -> bool {
        let options = self.session.options();
        if self.settings.observed.as_ref() == options {
            return false;
        }
        self.settings.observed = options.cloned();
        true
    }

    pub(super) fn notify_settings(&self, events: &Events, machine: &str, session: &str) {
        events.send(ClientEvent::ComposingChanged {
            machine: machine.into(),
            session: session.into(),
            composing: self.composing(),
        });
    }

    pub(super) fn release_switch(&mut self) -> Option<Write> {
        if self.session.state().is_busy() || !self.caught_up() {
            return None;
        }
        self.take_switch().map(Write::Model)
    }

    pub(super) fn leave(&mut self, daemon: &rho_ui_core::Daemon) {
        if !self.caught_up() {
            return;
        }
        if let Some(change) = self.take_switch() {
            // The protocol queues a complete request on first poll. Put it
            // before detach without waiting for this turn or the handoff.
            let _ = daemon
                .switch_model(self.session.id(), change)
                .now_or_never();
        }
    }

    fn take_switch(&mut self) -> Option<ModelChange> {
        let (from, change) = self.settings.held.take()?;
        if self
            .session
            .options()
            .is_some_and(|o| o.model().current() == &from)
            && self.writer == Writer::Person
        {
            Some(change)
        } else {
            self.settings.switching = None;
            self.settings.error = Some("Model changed".into());
            None
        }
    }
}

fn unavailable() -> ClientError {
    ClientError::Daemon {
        message: "Setting unavailable".into(),
    }
}

#[uniffi::export]
impl Client {
    /// Read after a replay or a composing change. A session observed, not written, has none.
    pub fn session_settings(&self, machine: &str, session: &str) -> Option<SessionSettings> {
        self.read_settings(machine, session, Before::Refuse)
    }

    /// Apply one available choice. Returns the model to ask about before a handoff;
    /// otherwise the result arrives through the composing event, not a blocking write.
    ///
    /// # Errors
    /// The session isn't writable or no longer offers the choice.
    pub fn change_setting(
        &self,
        machine: &str,
        session: &str,
        setting: Setting,
    ) -> Result<Option<ModelPick>, ClientError> {
        if matches!(setting, Setting::LoadModels | Setting::OpenPicker) {
            let link = self.inner.machine(machine)?;
            link.read_models(
                &self.inner,
                if setting == Setting::LoadModels {
                    ModelRead::Refresh
                } else {
                    ModelRead::Picker
                },
            );
            return Ok(None);
        }
        self.with_settings(
            machine,
            session,
            Before::Refuse,
            |link, events, open, generation, daemon, shown| {
                let pending = &mut open.settings;
                pending.next += 1;
                let request = pending.next;
                let write = match setting {
                    Setting::Mode(mode) if shown.modes.contains(&mode) => {
                        pending.mode = Some((request, mode));
                        Some(Write::Mode(request, mode))
                    }
                    Setting::Reasoning(level) if shown.levels.contains(&level) => {
                        pending.reasoning = Some((request, level));
                        Some(Write::Reasoning(request, level))
                    }
                    Setting::Model { to, confirmed_from }
                        if (shown.models.contains(&to) || shown.destination(&to).is_some())
                            && shown.switching.is_none()
                            && shown.model != to =>
                    {
                        let target = ModelRef::new(&to.provider, &to.model);
                        let change = match open.session.switch_to(target) {
                            Switch::Ask(ask) if confirmed_from.as_ref() == Some(&shown.model) => {
                                ask.confirm()
                            }
                            Switch::Ask(_) => return Ok(Some(shown.model)),
                            Switch::Go(_)
                                if shown.destination(&to).is_some()
                                    && confirmed_from.as_ref() != Some(&shown.model) =>
                            {
                                return Ok(Some(shown.model))
                            }
                            Switch::Go(change) => change,
                        };
                        pending.switching = Some(to);
                        pending.stopped = false;
                        if open.session.state().is_busy() {
                            pending.held = Some((
                                ModelRef::new(shown.model.provider, shown.model.model),
                                change,
                            ));
                            None
                        } else {
                            Some(Write::Model(change))
                        }
                    }
                    Setting::CancelSwitch if shown.waiting => {
                        pending.held = None;
                        pending.switching = None;
                        None
                    }
                    _ => return Err(unavailable()),
                };
                pending.error = None;
                open.notify_settings(events, machine, session);
                if let Some(write) = write {
                    link.configure(
                        &self.inner,
                        session,
                        Attachment {
                            generation,
                            serial: open.serial,
                        },
                        daemon,
                        write,
                    );
                }
                Ok(None)
            },
        )
    }
}

/// Where the person can write, and who speaks for a Discord channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Messaging {
    /// Ordinary session or private bot chat.
    Direct,
    /// A Discord session, including one the bot no longer answers in.
    Channel(Option<String>),
    /// Still waiting for the machine's first list or bot roster.
    Unknown,
}

/// What to do before the machine said whose session it is.
#[derive(Clone, Copy)]
enum Before {
    Allow,
    Refuse,
}

impl super::Machines {
    fn messaging(&self, machine: &str, session: &str) -> Messaging {
        if let Some(crate::bot_chat::Seat::Channel(Some(header))) = self.bots.seat(machine, session)
        {
            Messaging::Channel(Some(header.name))
        } else if self.sessions.in_channel(machine, session) {
            Messaging::Channel(None)
        } else if self.bots.roster_read(machine)
            && self
                .entries
                .get(machine)
                .is_some_and(|e| e.list_state.is_some())
        {
            Messaging::Direct
        } else {
            Messaging::Unknown
        }
    }
}

impl Client {
    /// Read when the list or bot roster changes, including after reconnecting.
    #[must_use]
    pub fn messaging(&self, machine: &str, session: &str) -> Messaging {
        lock(&self.inner.machines).messaging(machine, session)
    }

    /// The settings a message goes out under. Right after a reconnect the
    /// bots and the list are still being read again, which holds back no
    /// message: only a session known as a channel's has none.
    pub(super) fn sending_settings(&self, machine: &str, session: &str) -> Option<SessionSettings> {
        self.read_settings(machine, session, Before::Allow)
    }

    fn read_settings(
        &self,
        machine: &str,
        session: &str,
        before: Before,
    ) -> Option<SessionSettings> {
        self.with_settings(machine, session, before, |_, _, _, _, _, settings| {
            Ok(settings)
        })
        .ok()
    }

    /// Cancels the model change that writes its summary now, if any: the
    /// session keeps its model.
    pub(super) async fn stop_handoff(
        &self,
        link: &MachineLink,
        daemon: &rho_ui_core::Daemon,
        session: &str,
    ) -> Result<(), ClientError> {
        {
            let mut state = link.state();
            let open = state.open(session)?;
            if open.session.running_handoff().is_none() {
                return Ok(());
            }
            open.settings.stopped = open.settings.switching.is_some();
        }
        daemon.cancel(&SessionId::from(session), None).await?;
        Ok(())
    }

    fn with_settings<T>(
        &self,
        machine: &str,
        session: &str,
        before: Before,
        f: impl FnOnce(
            &Arc<MachineLink>,
            &Events,
            &mut Open,
            u64,
            rho_ui_core::Daemon,
            SessionSettings,
        ) -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        let link = self.inner.machine(machine)?;
        let machines = lock(&self.inner.machines);
        match (machines.messaging(machine, session), before) {
            (Messaging::Direct, _) | (Messaging::Unknown, Before::Allow) => {}
            (Messaging::Channel(_), _) | (Messaging::Unknown, Before::Refuse) => {
                return Err(unavailable());
            }
        }
        let mut state = link.state();
        if state.gone || state.suspend_close_sent || state.detached.contains(session) {
            return Err(unavailable());
        }
        let daemon = state.daemon.clone().ok_or_else(unavailable)?;
        let generation = state.generation;
        let listed = (state.models_ready == Some(generation)).then(|| Arc::clone(&state.listed));
        let probe = state
            .probe
            .filter(|(on, _)| *on == generation)
            .map(|(_, probe)| probe);
        let (events, open) = state.followed(session)?;
        if open.writer != Writer::Person
            || open.attached_on != Some(generation)
            || !open.caught_up()
            || matches!(open.session.state(), RunState::NotRestored(_))
        {
            return Err(unavailable());
        }
        let settings = open
            .settings(listed.as_deref(), probe, daemon.info())
            .ok_or_else(unavailable)?;
        f(&link, events, open, generation, daemon, settings)
    }
}

pub(super) enum Write {
    Mode(u64, PermissionMode),
    Reasoning(u64, ReasoningLevel),
    Model(ModelChange),
}

impl MachineLink {
    // The answer can wait an entire turn. Don't hold a WriteLease: suspend must
    // be able to close this connection. On replay the daemon's values win.
    pub(super) fn configure(
        self: &Arc<Self>,
        inner: &Inner,
        session: &str,
        attachment: Attachment,
        daemon: rho_ui_core::Daemon,
        write: Write,
    ) {
        let link = Arc::clone(self);
        let session = session.to_owned();
        inner.spawn(async move {
            let id = SessionId::from(session.as_str());
            let result = match &write {
                Write::Mode(_, m) => {
                    daemon
                        .set_option(&id, OptionChange::PermissionMode(*m))
                        .await
                }
                Write::Reasoning(_, r) => daemon.set_option(&id, OptionChange::Reasoning(*r)).await,
                Write::Model(m) => daemon.switch_model(&id, m.clone()).await,
            };
            let mut state = link.state();
            if !state.current(&session, attachment) {
                return;
            }
            let Some((events, open)) = state.session(&session) else {
                return;
            };
            let pending = &mut open.settings;
            // In particular, a later permission change must go out before the
            // turn ends, not wait for the answer to a superseded Bypass.
            let why = match write {
                Write::Mode(n, _) if pending.mode.is_some_and(|(id, _)| id == n) => {
                    pending.mode = None;
                    "Couldn't change mode"
                }
                Write::Reasoning(n, _) if pending.reasoning.is_some_and(|(id, _)| id == n) => {
                    pending.reasoning = None;
                    "Couldn't change reasoning"
                }
                Write::Model(_) => {
                    pending.switching = None;
                    if std::mem::take(&mut pending.stopped)
                        && matches!(result, Err(DaemonError::HandoffFailed(_)))
                    {
                        open.notify_settings(events, &link.id, &session);
                        return;
                    }
                    "Couldn't switch model"
                }
                _ => return,
            };
            if let Err(error) = result {
                pending.error = Some(format!("{why}: {error}"));
            }
            open.notify_settings(events, &link.id, &session);
        });
    }
}
