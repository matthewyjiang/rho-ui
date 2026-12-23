//! A probe uses the real daemon handshake, with a bridge token still in
//! memory. The settings observer takes over only after it succeeds.

use gpui_kit::{App, AppContext as _, Task};
use rho_ui_core::{
    server::wire::{HostKeyOffer, SshProblem},
    BridgePaste, BridgeToken, Daemon, DaemonError, DaemonId, DaemonTarget, SshFailure,
};

use super::super::bridge::{self, Note, Unkept};
use super::AddFields;
use crate::app::ProbeRemote;
use crate::machines::{self, KnownDaemons, Reach, RemoteMachine, Targets};
use crate::settings::Settings;
use crate::web_gaps::Gap;

#[derive(Clone)]
pub(super) enum Problem {
    Note(Note),
    Ssh(SshProblem),
    Setup(SshFailure),
}

impl From<Note> for Problem {
    fn from(note: Note) -> Self {
        Self::Note(note)
    }
}

impl Problem {
    pub(super) fn note(&self, host: &str) -> Note {
        match self {
            Self::Note(note) => note.clone(),
            Self::Ssh(SshProblem::Trust(key)) => {
                Note::says(format!("Trust {host}? {}", key.fingerprint))
            }
            Self::Ssh(SshProblem::Changed) => Note::says(format!(
                "{host}'s host key changed. The connection may be intercepted."
            )),
            Self::Ssh(SshProblem::Rejected) => Note::says(format!("{host} rejected your SSH key")),
            Self::Ssh(SshProblem::Offline) => Note::says(format!(
                "Can't reach {host}. Check that it's awake and online."
            )),
            Self::Ssh(SshProblem::Windows) => Note::says(SshFailure::Windows.to_string()),
            Self::Ssh(SshProblem::Failed(why)) => Note::says(why.clone()),
            Self::Setup(why) => Note::says(why.to_string()),
        }
    }
}

#[derive(Clone)]
pub(super) enum Action {
    Connect,
    Trust(HostKeyOffer),
    Install,
    Update,
}

pub(super) struct Candidate {
    pub machine: RemoteMachine,
    pub join: bool,
    pub token: Option<BridgeToken>,
    pub daemon: Option<DaemonId>,
}

impl Candidate {
    pub(super) fn available(&self, cx: &App) -> Result<(), Problem> {
        let settings = cx.global::<Settings>();
        let same_address = match &self.machine.reach {
            Reach::Ssh { host, .. } => super::ssh_host_problem(host, None, settings).is_some(),
            Reach::Bridge { address, .. } => settings.bridge_machine_at(address).is_some(),
        };
        if same_address
            || settings.machine(self.machine.id.as_str()).is_some()
            || self
                .daemon
                .as_ref()
                .is_some_and(|id| KnownDaemons::all(cx).iter().any(|(_, other)| other == id))
        {
            return Err(Note::says("That machine is on the list.").into());
        }
        Ok(())
    }

    pub(super) fn keep(
        &self,
        cx: &App,
    ) -> Result<Task<Result<(), rho_ui_core::KeychainError>>, Problem> {
        self.available(cx)?;
        Ok(match &self.token {
            Some(token) => machines::keep_token(&self.machine.id, token.secret().to_owned(), cx),
            None => Task::ready(Ok(())),
        })
    }
}

impl AddFields {
    pub(super) fn probe(
        &self,
        action: Action,
        cx: &App,
    ) -> Result<Task<(Result<Candidate, Problem>, Unkept)>, Problem> {
        let settings = cx.global::<Settings>();
        if self.adding == super::Adding::Ssh {
            let host = self.host.read(cx).value().trim().to_owned();
            if let Some(why) = super::ssh_host_problem(&host, None, settings) {
                return Err(Note::says(why).into());
            }
            let machine = RemoteMachine {
                id: settings.new_machine_id(&host),
                ..RemoteMachine::new(&host)
            };
            let targets = (cx.global::<ProbeRemote>().0)(&machine)
                .ok_or_else(|| Note::says("Can't reach this machine."))?;
            let unkept = self.unkept.clone();
            return Ok(cx.background_spawn(async move {
                let answer = ssh(&host, targets, action).await.map(|daemon| Candidate {
                    machine,
                    daemon,
                    token: None,
                    join: false,
                });
                (answer, unkept)
            }));
        }
        let paste = bridge::read_paste(&self.paste, cx)
            .ok_or_else(|| Note::says("Paste the pairing string."))?
            .map_err(Note::says)?;
        let (address, name) = match &paste {
            BridgePaste::Pairing { address, name, .. }
            | BridgePaste::Code { address, name, .. } => (address.clone(), name.clone()),
            BridgePaste::Token(_) => (
                rho_ui_core::BridgeAddress::parse(&self.address.read(cx).value())
                    .map_err(Note::says)?,
                String::new(),
            ),
        };
        if settings.bridge_machine_at(&address).is_some() {
            return Err(Note::says("That machine is on the list.").into());
        }
        let base = if name.is_empty() {
            address.host()
        } else {
            name.clone()
        };
        let id = settings.new_machine_id(&base);
        let trusted = self.trusted.clone();
        let join = self.also_add && matches!(paste, BridgePaste::Code { .. });
        let redeem = bridge::token_of(&paste, trusted.clone(), &self.unkept, cx);
        let before = self.unkept.clone();
        Ok(cx.spawn(async move |_| {
            let token = match redeem.await {
                Ok(token) => token,
                Err(note) => return (Err(note.into()), before),
            };
            let unkept = Unkept::redeemed(&paste, token.clone());
            let machine = RemoteMachine {
                label: name,
                ..RemoteMachine::bridge(id, address, trusted)
            };
            let answer = bridge_hello(&machine, token.clone())
                .await
                .map(|daemon| Candidate {
                    machine,
                    daemon,
                    token: Some(token),
                    join,
                });
            (answer, unkept)
        }))
    }
}

async fn ssh(host: &str, targets: Targets, action: Action) -> Result<Option<DaemonId>, Problem> {
    let trust = match &action {
        Action::Trust(key) => Some(key.clone()),
        _ => None,
    };
    match &targets.daemon {
        #[cfg(not(target_family = "wasm"))]
        DaemonTarget::Ssh(target) => {
            target.sign_in(trust).await.map_err(Problem::Ssh)?;
        }
        DaemonTarget::Server(server) => {
            server.ssh(trust).await.map_err(Problem::Ssh)?;
        }
        #[cfg(not(target_family = "wasm"))]
        _ => {}
    }
    if let Some(rho) = &targets.rho {
        match action {
            Action::Install => rho.install().await,
            Action::Update => rho
                .update(futures::channel::mpsc::unbounded().0)
                .await
                .map(|_| ()),
            _ => Ok(()),
        }
        .map_err(|error| Note::says(error.to_string()))?;
    }
    hello(targets.daemon).await.map_err(|error| {
        match SshFailure::of(host, &error, rho_ui_core::Circumstances::default()) {
            SshFailure::Offline(_) => Problem::Ssh(SshProblem::Offline),
            failure => Problem::Setup(failure),
        }
    })
}

async fn hello(target: DaemonTarget) -> Result<Option<DaemonId>, DaemonError> {
    let (daemon, _events) = Daemon::connect(target).await?;
    Ok(daemon.info().identity().map(|identity| identity.id.clone()))
}

#[cfg(not(target_family = "wasm"))]
async fn bridge_hello(
    machine: &RemoteMachine,
    token: BridgeToken,
) -> Result<Option<DaemonId>, Problem> {
    let Reach::Bridge { address, trusted } = &machine.reach else {
        return Err(Note::says(Gap::Bridge.why()).into());
    };
    let route = rho_ui_core::BridgeRoute::new(address.clone()).trusting(trusted.clone());
    let target = rho_ui_core::BridgeTarget::with_token(route, token);
    hello(DaemonTarget::Bridge(target))
        .await
        .map_err(|error| bridge::unpaired(&error.into()).into())
}

#[cfg(target_family = "wasm")]
async fn bridge_hello(_: &RemoteMachine, _: BridgeToken) -> Result<Option<DaemonId>, Problem> {
    Err(Note::says(Gap::Bridge.why()).into())
}
