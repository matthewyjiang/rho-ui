//! Going on in Bypass from a runtime's refusal of the session's permission
//! mode, as Devin, which runs in no other, refuses Auto: the button on the
//! refusal, which asks before anything changes ([`NeedsBypass::button`]),
//! and the switch of an open session, which puts its mode back if the model
//! doesn't switch ([`ModelSwitch::send`]). A draft opens its session again
//! instead (`draft.rs`). Only that session's mode changes, never the one rho
//! opens sessions in.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{button::Button, Sizable as _};
use gpui_kit::{App, Context, Window};
use rho_ui_core::{
    Daemon, DaemonError, ModelChange, ModelRef, OptionChange, PermissionMode, Runtime, SessionId,
    SessionOptions,
};

use super::{Change, SessionSettings};
use crate::confirm::{Confirmation, Stakes};
use crate::design::TOOL;

/// What Bypass allows, as every question before it says.
pub(crate) const BYPASS_ALLOWS: &str = "Nothing will ask you before a command runs.";

/// A runtime that refused a session for its mode, and runs in Bypass alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NeedsBypass {
    runtime: Runtime,
    /// The mode it refused.
    from: PermissionMode,
}

/// The session that would run in Bypass, which the question tells of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asker {
    /// A draft's, which can go back to a Rho model.
    Draft,
    /// An open one, which can't.
    Session,
}

impl NeedsBypass {
    /// What `error` refused, if Bypass is the one way on: a runtime that
    /// takes a stricter mode too, as Antigravity takes Plan, offers none.
    pub(crate) fn of(error: &DaemonError) -> Option<Self> {
        match error {
            DaemonError::ModeUnsupported(refusal)
                if refusal.takes() == [PermissionMode::Bypass] =>
            {
                Some(Self {
                    runtime: refusal.runtime(),
                    from: refusal.mode(),
                })
            }
            _ => None,
        }
    }

    pub(crate) fn runtime(self) -> Runtime {
        self.runtime
    }

    /// The refusal's button. It asks before `asker` goes on in Bypass;
    /// `confirmed` runs on a yes.
    pub(crate) fn button(
        self,
        asker: Asker,
        confirmed: impl Fn(&mut Window, &mut App) + Clone + 'static,
    ) -> Button {
        Button::new("use-in-bypass")
            .outline()
            .with_size(TOOL)
            .label(format!("Use {} in Bypass…", self.runtime.name()))
            .on_click(move |_, window, cx| self.ask(asker, window, cx, confirmed.clone()))
    }

    fn ask(
        self,
        asker: Asker,
        window: &mut Window,
        cx: &mut App,
        confirmed: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        let (name, from) = (self.runtime.name(), self.from.label());
        let consequence = match asker {
            Asker::Draft => format!(
                "{BYPASS_ALLOWS} Only this new session changes, \
                 from {from} to Bypass, and it stays in Bypass if you go back to a Rho model."
            ),
            Asker::Session => format!(
                "{BYPASS_ALLOWS} Only this session changes, from \
                 {from} to Bypass, and for good: {name} runs in no other mode, and the session \
                 can't switch back to Rho."
            ),
        };
        Confirmation {
            icon: Lucide::ShieldOff,
            stakes: Stakes::Loss,
            title: format!("Use {name} in Bypass?").into(),
            consequence: consequence.into(),
            confirm: "Use in Bypass".into(),
        }
        .ask(window, cx, confirmed);
    }
}

/// A switch of the session's model on its way to the daemon, or queued for
/// the turn's end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ModelSwitch {
    to: ModelChange,
    /// The mode the session goes to first, where the person agreed to one.
    mode: Option<PermissionMode>,
}

impl From<ModelChange> for ModelSwitch {
    fn from(to: ModelChange) -> Self {
        Self { to, mode: None }
    }
}

impl ModelSwitch {
    /// A switch to `to` that puts the session in Bypass first.
    pub(super) fn in_bypass(to: ModelChange) -> Self {
        Self {
            to,
            mode: Some(PermissionMode::Bypass),
        }
    }

    pub(super) fn model(&self) -> &ModelRef {
        self.to.model()
    }

    pub(super) fn mode(&self) -> Option<PermissionMode> {
        self.mode
    }

    /// Sends it for `session`, now in mode `from`. The protocol changes one
    /// setting at a time, so a mode it takes goes first, and goes back if
    /// the model then doesn't switch.
    pub(super) async fn send(
        self,
        daemon: &Daemon,
        session: &SessionId,
        from: Option<PermissionMode>,
    ) -> Result<SessionOptions, Unswitched> {
        let Some(mode) = self.mode.filter(|mode| Some(*mode) != from) else {
            return Ok(daemon.switch_model(session, self.to).await?);
        };
        let set = |mode| daemon.set_option(session, OptionChange::PermissionMode(mode));
        let switched = match set(mode).await {
            Ok(_) => daemon.switch_model(session, self.to).await,
            Err(error) => Err(error),
        };
        let error = match switched {
            Ok(options) => return Ok(options),
            Err(error) => error,
        };
        let restored = match from {
            Some(from) => set(from).await.is_ok(),
            None => false,
        };
        Err(Unswitched {
            error,
            left_in: (!restored).then_some(mode),
        })
    }
}

/// Why a change didn't happen.
pub(super) struct Unswitched {
    pub(super) error: DaemonError,
    /// The mode the session may still be in, as its own couldn't be put
    /// back.
    pub(super) left_in: Option<PermissionMode>,
}

impl From<DaemonError> for Unswitched {
    fn from(error: DaemonError) -> Self {
        Self {
            error,
            left_in: None,
        }
    }
}

impl SessionSettings {
    /// Puts the session in Bypass and makes `switch`, which the person
    /// agreed to; while a turn runs, both wait for its end.
    pub(crate) fn switch_in_bypass(
        &mut self,
        switch: ModelChange,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let switch = ModelSwitch::in_bypass(switch);
        self.request(Change::Model(switch), window, cx);
    }
}
