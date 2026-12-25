//! A probe uses the real daemon handshake, with a bridge token still in
//! memory. The settings observer takes over only after it succeeds.

use gpui_kit::{App, AppContext as _, Task};
use rho_ui_core::{
    server::{
        wire::{HostKeyOffer, LinkedAsk, LinkedProblem, SshProblem},
        LinkedError,
    },
    BridgePaste, BridgeToken, Daemon, DaemonError, DaemonId, DaemonTarget, SshFailure,
};

use super::super::bridge::{self, Note, Unkept};
use super::AddFields;
use crate::app::ProbeRemote;
use crate::keys::in_page;
use crate::machines::{MachineId, PageServer, RemoteMachine, Targets, Verified};
use crate::settings::Settings;

#[derive(Clone)]
pub(super) enum Problem {
    Note(Note),
    Ssh(SshProblem),
    Setup(SshFailure),
    Restart(Option<rho_ui_core::RestartCost>),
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
            Self::Restart(_) => Note::says(SshFailure::Restart.to_string()),
        }
    }
}

#[derive(Clone)]
pub(super) enum Action {
    Connect,
    Trust(HostKeyOffer),
    Install,
    Restart,
    Update,
}

pub(super) struct Candidate {
    pub verified: Verified,
    pub join: bool,
}

/// Where a machine that answered is added.
pub(super) enum Found {
    Here(Candidate),
    /// The page's server connects to it, and adds it as it does.
    OnServer(Task<Result<MachineId, LinkedError>>),
}

type Probe = Task<(Result<Found, Problem>, Unkept)>;

impl AddFields {
    pub(super) fn probe(&self, action: Action, cx: &App) -> Result<Probe, Problem> {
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
            let targets = (cx.global::<ProbeRemote>().0)(&machine);
            let unkept = self.unkept.clone();
            return Ok(cx.background_spawn(async move {
                let answer = ssh(&host, targets, action).await.map(|daemon| {
                    Found::Here(Candidate {
                        verified: Verified {
                            machine,
                            daemon,
                            token: None,
                        },
                        join: false,
                    })
                });
                (answer, unkept)
            }));
        }
        let paste = bridge::read_paste(&self.paste, cx)
            .ok_or_else(|| Note::says("Paste the pairing string."))?
            .map_err(Note::says)?;
        if in_page(cx) && !matches!(paste, BridgePaste::Code { .. }) {
            return Err(bridge::problem_note(&LinkedProblem::NotACode, None).into());
        }
        let ask = LinkedAsk::Add {
            pairing: self.paste.read(cx).value().to_string(),
            trust: self.trusted.last().cloned(),
        };
        if let Some(asked) = PageServer::ask(ask, cx) {
            return Ok(Task::ready((Ok(Found::OnServer(asked)), Unkept::default())));
        }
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
            let answer = bridge_hello(&machine, token.clone()).await.map(|daemon| {
                Found::Here(Candidate {
                    verified: Verified {
                        machine,
                        daemon,
                        token: Some(token),
                    },
                    join,
                })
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
        _ => {}
    }
    if let Some(rho) = &targets.rho {
        match action {
            Action::Install => rho.install().await,
            Action::Restart => rho.restart_daemon().await,
            Action::Update => rho
                .update(futures::channel::mpsc::unbounded().0)
                .await
                .map(|_| ()),
            _ => Ok(()),
        }
        .map_err(|error| Note::says(error.to_string()))?;
    }
    hello(targets.daemon).await.map_err(|error| {
        let circumstances = rho_ui_core::Circumstances {
            restarted_older: matches!(action, Action::Restart),
            ..Default::default()
        };
        match SshFailure::of(host, &error, circumstances) {
            SshFailure::Restart => {
                let cost = match rho_ui_core::ConnectionFailure::of(&error, circumstances) {
                    rho_ui_core::ConnectionFailure::OlderDaemon { cost } => cost,
                    _ => None,
                };
                Problem::Restart(cost)
            }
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
    let crate::machines::Reach::Bridge { address, trusted } = &machine.reach else {
        return Err(Note::says("Not a bridge.").into());
    };
    let route = rho_ui_core::BridgeRoute::new(address.clone()).trusting(trusted.clone());
    let target = rho_ui_core::BridgeTarget::with_token(route, token);
    hello(DaemonTarget::Bridge(target))
        .await
        .map_err(|error| bridge::unpaired(&error.into()).into())
}

#[cfg(target_family = "wasm")]
fn bridge_hello(
    _: &RemoteMachine,
    _: BridgeToken,
) -> std::future::Ready<Result<Option<DaemonId>, Problem>> {
    std::future::ready(Err(Note::says("This page has no server.").into()))
}
