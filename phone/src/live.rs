use crate::{
    machines::{SavedMachine, Token},
    session::Open,
};
use nsh_core::{platform::Lifecycle, prelude::*};
use rho_mobile_core::{
    BridgeRefusal, Client, ClientError, ClientEvent, ConnectionFailure, ConnectionState, Focus,
    Machine, SessionListing,
};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, PartialEq)]
pub(crate) struct LiveMachine {
    pub saved: SavedMachine,
    pub state: ConnectionState,
}

#[derive(Clone, Copy)]
pub(crate) struct Live {
    #[cfg(target_os = "ios")]
    pub registration: crate::registration::Registration,
    pub client: Signal<Arc<Client>>,
    machines: Signal<Vec<LiveMachine>>,
    pub sessions: Signal<SessionListing>,
    pub unreadable_bots: Signal<Vec<String>>,
    /// Changes with any machine's bots: read `Client::machine_bots` again.
    pub bots: Signal<()>,
    retiring: Stored<HashMap<String, usize>>,
    pub open: Signal<Option<Open>>,
}

impl Live {
    pub(crate) fn start(saved: Vec<(SavedMachine, Token)>) -> Self {
        let client = Arc::new(Client::new());
        let live = Self {
            #[cfg(target_os = "ios")]
            registration: crate::registration::Registration::new(),
            client: signal_with(client.clone(), SignalEquals::Never),
            machines: signal(Vec::new()),
            sessions: signal_with(SessionListing::default(), SignalEquals::Never),
            unreadable_bots: signal(Vec::new()),
            bots: signal_with((), SignalEquals::Never),
            retiring: stored(HashMap::new()),
            open: signal(None),
        };
        for (machine, token) in saved {
            match token {
                Token::Kept(value) => live.add(machine, value),
                Token::Refused(reason) => live.set(
                    machine,
                    ConnectionState::Failed {
                        failure: ConnectionFailure::Refused(reason),
                    },
                ),
            }
        }
        spawn(async move {
            loop {
                live.event(client.next_event().await);
            }
        });
        #[cfg(target_os = "ios")]
        live.registration.listen(live);
        let owner = Owner::current();
        let away = stored(None::<Spawned<()>>);
        let previous = stored(None);
        #[cfg(target_os = "ios")]
        let hold = stored(None);
        effect(move || {
            let state = lifecycle();
            let online = network().online();
            let last = previous.with(|slot| slot.replace((state, online)));
            let client = live.client.get();
            client.set_focus(if state == Lifecycle::Active {
                Focus::Focused
            } else {
                Focus::Unfocused
            });
            away.with(|away| match state {
                Lifecycle::Background if away.is_none() => {
                    client.begin_suspend();
                    #[cfg(target_os = "ios")]
                    hold.with(|slot| *slot = Some(background::hold(client.clone())));
                    *away = Some(owner.run(|| {
                        spawn(async move {
                            client.suspend().await;
                            #[cfg(target_os = "ios")]
                            if let Some(task) = hold.with(Option::take) {
                                background::finish(task);
                            }
                        })
                    }));
                }
                Lifecycle::Active if away.is_some() => {
                    away.take().unwrap().cancel();
                    #[cfg(target_os = "ios")]
                    if let Some(task) = hold.with(Option::take) {
                        background::finish(task);
                    }
                    client.resume_now();
                    client.retry_waiting();
                }
                Lifecycle::Active
                    if last.is_some_and(|(prior, was_online)| {
                        prior != Lifecycle::Active || (online && !was_online)
                    }) =>
                {
                    client.retry_waiting()
                }
                _ => (),
            });
        });
        live
    }
    pub(crate) fn machines(self) -> Signal<Vec<LiveMachine>> {
        self.machines
    }
    pub(crate) fn add(self, machine: SavedMachine, token: String) {
        let client = self.client.get();
        let replacing = client.machine_pairing(&machine.id).is_some();
        #[cfg(target_os = "ios")]
        let ownership = machine.ownership;
        #[cfg(not(target_os = "ios"))]
        let ownership = Default::default();
        let state = match client.connect_with_push(
            &Machine {
                id: machine.id.clone(),
                address: machine.address.clone(),
                token,
            },
            ownership,
        ) {
            Ok(()) => {
                if replacing {
                    self.retiring
                        .with(|counts| *counts.entry(machine.id.clone()).or_default() += 1);
                    self.sessions.set(client.sessions());
                }
                ConnectionState::Connecting
            }
            Err(ClientError::InvalidToken) => ConnectionState::Failed {
                failure: ConnectionFailure::Refused(BridgeRefusal::Token),
            },
            Err(_) => ConnectionState::Failed {
                failure: ConnectionFailure::Failed("Invalid address".into()),
            },
        };
        self.set(machine, state);
    }
    pub fn forget(self, id: &str, pairing: Option<u64>) -> Result<(), ()> {
        let client = self.client.get();
        if client.machine_pairing(id) != pairing {
            return Err(());
        }
        crate::machines::forget(id)?;
        if let Some(pairing) = pairing {
            client.remove_unregistering_push(id, pairing);
            self.retiring
                .with(|counts| *counts.entry(id.to_owned()).or_default() += 1);
        }
        self.machines
            .update(|rows| rows.retain(|row| row.saved.id != id));
        self.unreadable_bots.update(|rows| rows.retain(|m| m != id));
        self.sessions.set(client.sessions());
        Ok(())
    }
    pub fn retry(self) {
        let client = self.client.get();
        client.resume_now();
        let Ok(machines) = crate::machines::load() else {
            return;
        };
        for (saved, token) in machines {
            if client.machine_pairing(&saved.id).is_none()
                && let Token::Kept(value) = token
            {
                self.add(saved, value);
            }
        }
    }
    fn set(self, saved: SavedMachine, state: ConnectionState) {
        self.machines.update(|rows| {
            rows.retain(|row| row.saved.id != saved.id);
            rows.push(LiveMachine { saved, state });
        });
    }
    fn event(self, event: ClientEvent) {
        use ClientEvent::*;
        if matches!(
            event,
            Connection { .. }
                | BotsChanged { .. }
                | SessionsChanged { .. }
                | SessionListState { .. }
        ) && let Some(open) = self.open.get()
        {
            open.refresh_settings();
        }
        match event {
            Connection {
                machine,
                pairing,
                state,
            } if self.client.get().machine_pairing(&machine) == Some(pairing) => {
                self.machines.update(|rows| {
                    if let Some(row) = rows.iter_mut().find(|row| row.saved.id == machine) {
                        row.state = state;
                    }
                })
            }
            MachineRemoved { machine } => {
                self.retiring.with(|counts| {
                    if let Some(left) = counts.get_mut(&machine) {
                        *left -= 1;
                        if *left == 0 {
                            counts.remove(&machine);
                        }
                    }
                });
                if self.client.get().machine_pairing(&machine).is_none() {
                    self.machines
                        .update(|rows| rows.retain(|row| row.saved.id != machine));
                }
            }
            BotsChanged { bots } => {
                self.unreadable_bots.set(
                    bots.into_iter()
                        .filter(|entry| {
                            matches!(entry.listing, rho_mobile_core::BotListing::Failed { .. })
                        })
                        .map(|entry| entry.machine)
                        .collect(),
                );
                self.bots.set(());
            }
            SessionsChanged { list } => {
                self.sessions
                    .set(if self.retiring.with(|counts| counts.is_empty()) {
                        list
                    } else {
                        self.client.get().sessions()
                    })
            }
            TimelineReplaced {
                ref machine,
                ref session,
                ..
            }
            | TimelineChanged {
                ref machine,
                ref session,
                ..
            }
            | TimelinePrepended {
                ref machine,
                ref session,
                ..
            }
            | TurnChanged {
                ref machine,
                ref session,
                ..
            }
            | ComposingChanged {
                ref machine,
                ref session,
                ..
            }
            | SurfaceChanged {
                ref machine,
                ref session,
                ..
            }
            | InputAsked {
                ref machine,
                ref session,
                ..
            }
            | InputResolved {
                ref machine,
                ref session,
                ..
            }
            | SessionDetached {
                ref machine,
                ref session,
                ..
            } => {
                if let Some(open) = self.open.get()
                    && open.matches(machine, session)
                    && !self.retiring.with(|counts| counts.contains_key(machine))
                {
                    open.apply(event);
                }
            }
            _ => (),
        }
    }
}

#[cfg(target_os = "ios")]
mod background {
    use block2::RcBlock;
    use dispatch2::DispatchQueue;
    use objc2::MainThreadMarker;
    use objc2_ui_kit::UIApplication;
    use rho_mobile_core::Client;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    pub(super) enum State {
        #[default]
        Starting,
        Running(usize),
        Ended,
    }
    type Hold = Arc<Mutex<State>>;
    pub(super) fn hold(client: Arc<Client>) -> Hold {
        let task = Hold::default();
        let started = task.clone();
        DispatchQueue::main().exec_async(move || {
            let mut state = started.lock().unwrap();
            if matches!(*state, State::Ended) {
                return;
            }
            let app = UIApplication::sharedApplication(MainThreadMarker::new().unwrap());
            let expire = RcBlock::new({
                let task = started.clone();
                move || {
                    let mut state = task.lock().unwrap();
                    if let State::Running(id) = *state {
                        *state = State::Ended;
                        client.suspend_now();
                        UIApplication::sharedApplication(MainThreadMarker::new().unwrap())
                            .endBackgroundTask(id);
                    }
                }
            });
            let id = app.beginBackgroundTaskWithExpirationHandler(Some(&expire));
            *state = State::Running(id);
        });
        task
    }
    pub(super) fn finish(task: Hold) {
        if let State::Running(id) = std::mem::replace(&mut *task.lock().unwrap(), State::Ended) {
            DispatchQueue::main().exec_async(move || {
                UIApplication::sharedApplication(MainThreadMarker::new().unwrap())
                    .endBackgroundTask(id);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::FakeMachine;

    #[component]
    fn Replaced() -> impl IntoElement {
        let live = Live::start(Vec::new());
        let first = FakeMachine::start();
        let next = FakeMachine::start();
        next.save_session("atlas", "New routes");
        let connect = |server: &FakeMachine| {
            let machine = server.machine("desk".into());
            live.add(
                SavedMachine {
                    id: machine.id,
                    label: "Desk".into(),
                    address: machine.address,
                },
                machine.token,
            );
        };
        connect(&first);
        let old = live.client.get().machine_pairing("desk").unwrap();
        connect(&next);
        live.event(ClientEvent::Connection {
            machine: "desk".into(),
            pairing: old,
            state: ConnectionState::Failed {
                failure: ConnectionFailure::Stopped,
            },
        });
        assert_eq!(live.machines().get()[0].state, ConnectionState::Connecting);
        stored((first, next));
        text(move || {
            live.sessions.with(|list| {
                list.rows
                    .iter()
                    .find(|r| r.id == "atlas")
                    .map(|r| r.title.clone())
                    .unwrap_or_default()
            })
        })
    }

    #[test]
    fn a_replacement_ignores_the_previous_connections_failure() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Replaced>())).unwrap();
        app.wait_for("text:New routes")
    }
}
