use super::{Delivery, Failure, Goal, Permission, apple, goal};
use crate::{
    live::Live,
    machines::{STORE, SavedMachine},
    phone::{
        self, Receipt,
        keep::{self, Change},
        keychain::Device,
    },
};
use nsh_core::{platform::Lifecycle, prelude::*};
use nsh_extra::push::{self, PushEvent};
use rho_mobile_core::{ClientError, ConnectionState};
use std::{collections::HashMap, time::Duration};

#[derive(Clone, Copy)]
pub(crate) struct Registration {
    pub(super) permission: Signal<Permission>,
    pub(super) asking: Signal<bool>,
    token: Signal<Option<String>>,
    owner: Owner,
    deliveries: Stored<HashMap<u64, Delivery>>,
    wake: Signal<u64>,
}

impl Registration {
    pub(crate) fn new() -> Self {
        Self {
            permission: signal(Permission::Unknown),
            asking: signal(false),
            token: signal(None),
            owner: Owner::current(),
            deliveries: stored(HashMap::new()),
            wake: signal(0),
        }
    }

    pub(crate) fn listen(self, live: Live) {
        let (changed, events) = async_channel::bounded(1);
        push::on_event(move |event| {
            if matches!(event, PushEvent::Token(_)) {
                let _ = changed.try_send(());
            }
        });
        spawn(async move {
            while events.recv().await.is_ok() {
                self.token.set(push::token().map(|t| t.as_str().to_owned()));
            }
        });
        effect(move || {
            if lifecycle() == Lifecycle::Active && !self.asking.get() {
                self.permission.set(Permission::Unknown);
                spawn(async move {
                    if let Some(status) = apple::permission(false).await {
                        self.permission.set(status);
                    }
                });
            }
        });
        effect(move || {
            if lifecycle() == Lifecycle::Active
                && self.permission.get() == Permission::Granted
                && live
                    .machines()
                    .with(|rows| rows.iter().any(|m| m.saved.push_on))
                && self.token.get().is_none()
            {
                spawn(async move {
                    while push::register().await.is_err() {
                        timer(Duration::from_secs(30)).await;
                    }
                });
            }
        });
        effect(move || {
            self.wake.get();
            let rows = live.machines().get();
            let client = live.client.get();
            let active = lifecycle() == Lifecycle::Active;
            let permission = self.permission.get();
            let token = self.token.get();
            self.deliveries.with(|all| {
                all.retain(|pairing, _| {
                    rows.iter()
                        .any(|m| client.machine_pairing(&m.saved.id) == Some(*pairing))
                })
            });
            for row in rows {
                let id = &row.saved.id;
                let Some(pairing) = client.machine_pairing(id) else {
                    continue;
                };
                let next =
                    if active && row.state == ConnectionState::Connected && client.sends_push(id) {
                        goal(row.saved.push_on, permission, token.as_deref())
                    } else {
                        Goal::Wait
                    };
                if let Some(attempt) = self
                    .deliveries
                    .with(|all| all.entry(pairing).or_default().start(&next))
                {
                    self.owner.run(|| {
                        spawn(async move {
                            let result = write(live, &row.saved, pairing, &next).await;
                            self.deliveries.with(|all| {
                                if let Some(delivery) = all.get_mut(&pairing) {
                                    delivery.finish(result);
                                }
                            });
                            self.wake.update(|n| *n += 1);
                            if result == Err(Failure::Retry) {
                                set_timeout(Duration::from_secs(30), move || {
                                    self.deliveries.with(|all| {
                                        if let Some(delivery) = all.get_mut(&pairing) {
                                            delivery.retry(attempt);
                                        }
                                    });
                                    self.wake.update(|n| *n += 1);
                                });
                            }
                        })
                    });
                }
            }
        });
    }

    pub(crate) fn problem(
        self,
        live: Live,
        machine: &crate::live::LiveMachine,
    ) -> Option<&'static str> {
        let pairing = live.client.get().machine_pairing(&machine.saved.id)?;
        self.wake.get();
        let current = goal(
            machine.saved.push_on,
            self.permission.get(),
            self.token.get().as_deref(),
        );
        self.deliveries.with(|all| {
            let delivery = all.get(&pairing)?;
            (delivery.refused && delivery.sent.as_ref() == Some(&current))
                .then_some("Couldn’t turn on notifications.")
        })
    }

    pub(super) fn toggle(
        self,
        live: Live,
        machine: SavedMachine,
        pairing: u64,
        enabled: bool,
        problem: Signal<Option<&'static str>>,
    ) {
        problem.set(None);
        let ask = enabled && self.permission.get() == Permission::Unknown;
        if ask {
            self.asking.set(true);
        }
        self.owner.run(|| {
            spawn(async move {
                let permission = if ask {
                    let answer = apple::permission(true).await;
                    self.asking.set(false);
                    answer
                } else {
                    Some(self.permission.get())
                };
                if live.client.get().machine_pairing(&machine.id) != Some(pairing) {
                    return;
                }
                if permission.is_none_or(|p| ask && p == Permission::Unknown) {
                    problem.set(Some("Couldn’t request notifications. Try again."));
                    return;
                }
                if save(&machine, Change::Enable(enabled)).is_err() {
                    problem.set(Some("Couldn’t save notifications."));
                    return;
                }
                live.machines().update(|rows| {
                    if let Some(row) = rows.iter_mut().find(|m| m.saved.id == machine.id) {
                        row.saved.push_on = enabled;
                    }
                });
            })
        });
    }
}

fn save(machine: &SavedMachine, change: Change) -> Result<(), Failure> {
    let _guard = STORE.lock().map_err(|_| Failure::Retry)?;
    keep::change(
        &phone::machines_path(),
        &Device,
        &machine.id,
        &machine.credential,
        change,
    )
    .map_err(|_| Failure::Retry)
}

async fn write(
    live: Live,
    machine: &SavedMachine,
    pairing: u64,
    goal: &Goal,
) -> Result<(), Failure> {
    let client = live.client.get_untracked();
    let id = &machine.id;
    if client.machine_pairing(id) != Some(pairing) {
        return Ok(());
    }
    let receipt = match goal {
        Goal::Wait => return Ok(()),
        Goal::Stop => client
            .unregister_push(id, pairing)
            .await
            .map(|_| Receipt::Idle),
        Goal::Send(token) => {
            let environment = apple::environment().ok_or(Failure::Refused)?;
            let key = {
                let _guard = STORE.lock().map_err(|_| Failure::Retry)?;
                keep::public_key(&phone::machines_path(), &Device, id, &machine.credential)
                    .map_err(|_| Failure::Retry)?
            };
            client
                .register_push(id, pairing, token, environment, &key)
                .await
                .map(|_| Receipt::Registered)
        }
    }
    .map_err(|error| match error {
        ClientError::Daemon { .. } => Failure::Refused,
        _ => Failure::Retry,
    })?;
    save(machine, Change::Receipt(receipt))
}
