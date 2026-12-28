//! Join-once pairing: adding the machines a vouching machine is linked with,
//! without a pairing code for each one.
//!
//! One [`rho_ui_core::Join`] per vouching machine lives here, keyed by that
//! machine's [`crate::Machine::id`]. `rho-ui-core`'s [`rho_ui_core::Join`]
//! decides which linked machines are due (`Join::due`) and how each attempt
//! finished (`Join::finish`, `Join::try_again`). This module drives
//! [`rho_ui_core::add_through`] one due machine at a time, polls the vouching
//! machine's links when rows wait on link changes, and holds newly added
//! machines privately until the app takes them to keep in its store and
//! Keychain (`Client::take_joined_machines`). No token, pairing code or secret
//! ever goes into an event or log.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use rho_ui_core::{add_through, DaemonId, DeviceClientId, Join, MachineLink};
use tokio::{sync::Notify, task::JoinHandle};

use crate::{
    client::{Client, Inner},
    event::{ClientError, ClientEvent},
    lock,
    pairing::PairedMachine,
};

/// How often an active join polls the vouching machine's links while any row
/// waits for a link change (`Asleep`, `NeedsUpdate`, `VouchBlocked`,
/// `StaleAcceptance`, or `Pending`).
pub(crate) const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// One linked machine of a join through a vouching machine.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct JoinRow {
    /// The linked machine's daemon ID.
    pub id: String,
    /// The linked machine's name, as the vouching machine calls it.
    pub name: String,
    /// Where adding it stands.
    pub step: JoinStep,
}

/// Where one machine of a join stands.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum JoinStep {
    /// Not tried yet.
    Pending,
    /// Being added now.
    Adding,
    /// Added.
    Added,
    /// Not added, as `reason` says.
    NotAdded {
        /// Why it wasn't added.
        reason: NotAdded,
    },
}

/// Why a linked machine wasn't added through the vouching machine.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum NotAdded {
    /// Asleep, unreachable from the vouching machine, or not connected to it yet.
    Asleep,
    /// Its rho is too old to accept a vouch.
    NeedsUpdate,
    /// The link reports that it won't accept a vouch.
    VouchBlocked,
    /// A policy refusal contradicted the last acceptance report.
    StaleAcceptance,
    /// A vouch was refused for this device; pair with it directly.
    PairDirectly,
    /// Its bridge couldn't be reached from this device.
    Unreachable {
        /// Its bridge's address.
        address: String,
        /// Why, for display.
        reason: String,
    },
    /// Its one-time codes expired before they were redeemed.
    Expired,
    /// Anything else.
    Failed {
        /// Why, for display.
        reason: String,
    },
}

/// A linked machine added through a vouching machine, ready for the app to
/// store as any paired machine. `Debug` omits the token through
/// [`PairedMachine`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct JoinedMachine {
    /// The added machine's daemon ID, matching [`JoinRow::id`].
    pub id: String,
    /// The machine's name, bridge address, and redeemed token.
    pub machine: PairedMachine,
}

impl From<&rho_ui_core::JoinRow> for JoinRow {
    fn from(row: &rho_ui_core::JoinRow) -> Self {
        Self {
            id: row.machine.id.as_str().to_owned(),
            name: row.machine.name.clone(),
            step: JoinStep::from(&row.step),
        }
    }
}

impl From<&rho_ui_core::JoinStep> for JoinStep {
    fn from(step: &rho_ui_core::JoinStep) -> Self {
        match step {
            rho_ui_core::JoinStep::Pending => Self::Pending,
            rho_ui_core::JoinStep::Adding => Self::Adding,
            rho_ui_core::JoinStep::Added => Self::Added,
            rho_ui_core::JoinStep::NotAdded(reason) => Self::NotAdded {
                reason: NotAdded::from(reason),
            },
        }
    }
}

impl From<&rho_ui_core::NotAdded> for NotAdded {
    fn from(reason: &rho_ui_core::NotAdded) -> Self {
        match reason {
            rho_ui_core::NotAdded::Asleep => Self::Asleep,
            rho_ui_core::NotAdded::NeedsUpdate => Self::NeedsUpdate,
            rho_ui_core::NotAdded::VouchBlocked => Self::VouchBlocked,
            rho_ui_core::NotAdded::StaleAcceptance => Self::StaleAcceptance,
            rho_ui_core::NotAdded::PairDirectly => Self::PairDirectly,
            rho_ui_core::NotAdded::Unreachable { address, why } => Self::Unreachable {
                address: address.to_string(),
                reason: why.clone(),
            },
            rho_ui_core::NotAdded::Expired => Self::Expired,
            rho_ui_core::NotAdded::Failed(why) => Self::Failed {
                reason: why.clone(),
            },
        }
    }
}

/// Active joins, at most one per vouching machine ID.
#[derive(Default)]
pub(crate) struct Joins {
    entries: BTreeMap<String, JoinEntry>,
    next_run: u64,
}

struct JoinEntry {
    run: u64,
    join: Join,
    added_daemons: BTreeSet<DaemonId>,
    ready: Vec<JoinedMachine>,
    notify: Arc<Notify>,
    task: Option<JoinHandle<()>>,
}

impl JoinEntry {
    fn rows(&self) -> Vec<JoinRow> {
        self.join.rows().iter().map(JoinRow::from).collect()
    }

    /// Whether any row can become due when the vouching machine's links change.
    fn waits_for_links(&self) -> bool {
        self.join.rows().iter().any(|row| {
            matches!(
                row.step,
                rho_ui_core::JoinStep::Pending
                    | rho_ui_core::JoinStep::NotAdded(
                        rho_ui_core::NotAdded::Asleep
                            | rho_ui_core::NotAdded::NeedsUpdate
                            | rho_ui_core::NotAdded::VouchBlocked
                            | rho_ui_core::NotAdded::StaleAcceptance
                    )
            )
        })
    }
}

impl Drop for JoinEntry {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Joins {
    pub(crate) fn rows(&self, machine: &str) -> Vec<JoinRow> {
        self.entries
            .get(machine)
            .map_or_else(Vec::new, JoinEntry::rows)
    }

    pub(crate) fn dismiss(&mut self, machine: &str) -> bool {
        self.entries.remove(machine).is_some()
    }

    pub(crate) fn take_ready(&mut self, machine: &str) -> Vec<JoinedMachine> {
        self.entries
            .get_mut(machine)
            .map_or_else(Vec::new, |entry| std::mem::take(&mut entry.ready))
    }

    pub(crate) fn notify_all(&self) {
        for entry in self.entries.values() {
            entry.notify.notify_one();
        }
    }

    fn start(&mut self, machine: &str, join: Join) -> (u64, Arc<Notify>, &mut JoinEntry) {
        self.next_run += 1;
        let run = self.next_run;
        let notify = Arc::new(Notify::new());
        let entry = JoinEntry {
            run,
            join,
            added_daemons: BTreeSet::new(),
            ready: Vec::new(),
            notify: Arc::clone(&notify),
            task: None,
        };
        // Replacing any existing entry drops and aborts its old driver task.
        self.entries.insert(machine.to_owned(), entry);
        let stored = self.entries.get_mut(machine).expect("just inserted");
        (run, notify, stored)
    }

    fn is_current(&self, machine: &str, run: u64) -> bool {
        self.entries
            .get(machine)
            .is_some_and(|entry| entry.run == run)
    }
}

#[uniffi::export]
impl Client {
    /// Whether connected machine `machine`'s daemon links with other machines
    /// (`mesh`, rho 3.16 on). Disconnected or unknown machines read as false.
    pub fn links_machines(&self, machine: &str) -> bool {
        self.daemon(machine)
            .is_ok_and(|daemon| daemon.info().links_machines())
    }

    /// The daemon ID of `machine`, if it has connected or its persisted ID was
    /// registered via [`Self::remember_daemon_id`].
    pub fn machine_daemon_id(&self, machine: &str) -> Option<String> {
        if let Ok(daemon) = self.daemon(machine) {
            if let Some(identity) = daemon.info().identity() {
                return Some(identity.id.as_str().to_owned());
            }
        }
        lock(&self.inner.machines)
            .known_daemons
            .get(machine)
            .map(|id| id.as_str().to_owned())
    }

    /// Registers a persisted daemon ID for a paired machine `machine`, so
    /// linked-machine joins skip it even before it connects in this process
    /// (including when it is offline or its connection fails).
    pub fn remember_daemon_id(&self, machine: &str, daemon_id: &str) {
        let Ok(id) = DaemonId::new(daemon_id) else {
            return;
        };
        let mut machines = lock(&self.inner.machines);
        machines.known_daemons.insert(machine.to_owned(), id);
        machines.joins.notify_all();
    }

    /// The current linked-machine join rows for vouching machine `machine`, or
    /// empty when no join is active.
    pub fn join_rows(&self, machine: &str) -> Vec<JoinRow> {
        lock(&self.inner.machines).joins.rows(machine)
    }

    /// Starts joining the machines that vouching machine `machine` is linked
    /// with, skipping machines already paired. Each due machine is added
    /// through `machine` one at a time, and newly added machines are queued
    /// for [`Self::take_joined_machines`].
    ///
    /// # Errors
    ///
    /// If `client_id` is invalid, `machine` isn't connected, or reading its
    /// links fails.
    pub async fn start_join(
        &self,
        machine: &str,
        device_name: &str,
        client_id: &str,
    ) -> Result<Vec<JoinRow>, ClientError> {
        let client_id = DeviceClientId::new(client_id).map_err(|_| ClientError::InvalidAnswer {
            message: "Invalid device identifier".to_owned(),
        })?;
        let (pairing, daemon) = self.daemon_with_pairing(machine)?;
        let links = daemon.links().await?;
        let (rows, spawn) = {
            let mut machines = lock(&self.inner.machines);
            if !machines.has_pairing(machine, pairing) {
                return Err(ClientError::UnknownMachine {
                    machine: machine.to_owned(),
                });
            }
            let mut known = machines.known_daemon_ids();
            if let Some(identity) = daemon.info().identity() {
                if !known.contains(&identity.id) {
                    known.push(identity.id.clone());
                }
            }
            let join = Join::new(&links, &known);
            if join.rows().is_empty() {
                machines.joins.dismiss(machine);
                machines.events.send(ClientEvent::JoinChanged {
                    machine: machine.to_owned(),
                    rows: Vec::new(),
                });
                return Ok(Vec::new());
            }
            let (run, notify, entry) = machines.joins.start(machine, join);
            let initial_due = entry.join.due(&links, &known);
            let rows = entry.rows();
            machines.events.send(ClientEvent::JoinChanged {
                machine: machine.to_owned(),
                rows: rows.clone(),
            });
            (rows, (run, notify, initial_due))
        };
        let (run, notify, initial_due) = spawn;
        let task = self.inner.spawn(drive_join(
            Arc::clone(&self.inner),
            machine.to_owned(),
            run,
            pairing,
            client_id,
            device_name.to_owned(),
            notify,
            initial_due,
        ));
        let mut machines = lock(&self.inner.machines);
        if let Some(entry) = machines
            .joins
            .entries
            .get_mut(machine)
            .filter(|entry| entry.run == run)
        {
            entry.task = Some(task);
        } else {
            task.abort();
        }
        Ok(rows)
    }

    /// Asks to try `linked_machine` again in the join through vouching machine
    /// `machine`, delegating to [`rho_ui_core::Join::try_again`].
    ///
    /// # Errors
    ///
    /// If `linked_machine` is not a valid daemon ID or `machine` is unknown.
    pub fn retry_join(&self, machine: &str, linked_machine: &str) -> Result<(), ClientError> {
        let id = DaemonId::new(linked_machine).map_err(|_| ClientError::InvalidAnswer {
            message: "Invalid machine identifier".to_owned(),
        })?;
        let mut machines = lock(&self.inner.machines);
        if !machines.contains(machine) {
            return Err(ClientError::UnknownMachine {
                machine: machine.to_owned(),
            });
        }
        let Some(entry) = machines.joins.entries.get_mut(machine) else {
            return Ok(());
        };
        let before = entry.rows();
        entry.join.try_again(&id);
        let after = entry.rows();
        entry.notify.notify_one();
        if after != before {
            machines.events.send(ClientEvent::JoinChanged {
                machine: machine.to_owned(),
                rows: after,
            });
        }
        Ok(())
    }

    /// Dismisses the join for vouching machine `machine`, stopping any
    /// background attempts and clearing its rows.
    pub fn dismiss_join(&self, machine: &str) {
        let mut machines = lock(&self.inner.machines);
        let had = machines.joins.dismiss(machine);
        if had {
            machines.events.send(ClientEvent::JoinChanged {
                machine: machine.to_owned(),
                rows: Vec::new(),
            });
        }
    }

    /// Drains newly added machines from the join through `machine` so the app
    /// can store their addresses and tokens the same way an ordinary pairing is
    /// stored, and connect to them.
    pub fn take_joined_machines(&self, machine: &str) -> Vec<JoinedMachine> {
        lock(&self.inner.machines).joins.take_ready(machine)
    }

    /// Records that storing a joined machine failed in the app (for example,
    /// Keychain or file persistence failed), marking its row failed through
    /// [`rho_ui_core::Join::finish`].
    pub fn report_join_save_failed(&self, machine: &str, linked_machine: &str, reason: &str) {
        let Ok(id) = DaemonId::new(linked_machine) else {
            return;
        };
        let mut machines = lock(&self.inner.machines);
        let Some(entry) = machines.joins.entries.get_mut(machine) else {
            return;
        };
        entry.added_daemons.remove(&id);
        entry
            .join
            .finish(&id, Err(rho_ui_core::NotAdded::Failed(reason.to_owned())));
        let rows = entry.rows();
        machines.events.send(ClientEvent::JoinChanged {
            machine: machine.to_owned(),
            rows,
        });
    }
}

/// Drives a join through `via`: runs [`add_through`] one due machine at a time,
/// calls [`Join::finish`] with each outcome, and polls `via`'s links to feed
/// changes to [`Join::due`].
#[expect(
    clippy::too_many_arguments,
    reason = "self-contained background task parameters"
)]
async fn drive_join(
    inner: Arc<Inner>,
    via: String,
    run: u64,
    pairing: u64,
    client_id: DeviceClientId,
    device_name: String,
    notify: Arc<Notify>,
    mut initial_due: Vec<MachineLink>,
) {
    loop {
        let Some(daemon) = active_daemon(&inner, &via, run, pairing) else {
            if !is_active(&inner, &via, run, pairing) {
                return;
            }
            wait_for_poll(&inner, &notify).await;
            continue;
        };

        let due = if initial_due.is_empty() {
            match poll_due_links(&inner, &daemon, &via, run, pairing).await {
                PollStep::Due(due) => due,
                PollStep::RetryLater => {
                    wait_for_poll(&inner, &notify).await;
                    continue;
                }
                PollStep::Stop => return,
            }
        } else {
            std::mem::take(&mut initial_due)
        };

        for link in due {
            if !lock(&inner.machines).joins.is_current(&via, run) {
                return;
            }
            let result = add_through(&daemon, &link, &client_id, &device_name, &[]).await;
            if !record_join_outcome(&inner, &via, run, &link.machine, result) {
                return;
            }
        }

        let Some(waits) = waits_for_links(&inner, &via, run) else {
            return;
        };
        if waits {
            wait_for_poll(&inner, &notify).await;
        } else {
            notify.notified().await;
        }
    }
}

enum PollStep {
    Due(Vec<MachineLink>),
    RetryLater,
    Stop,
}

fn is_active(inner: &Inner, via: &str, run: u64, pairing: u64) -> bool {
    let machines = lock(&inner.machines);
    machines.joins.is_current(via, run) && machines.has_pairing(via, pairing)
}

fn active_daemon(inner: &Inner, via: &str, run: u64, pairing: u64) -> Option<rho_ui_core::Daemon> {
    let machines = lock(&inner.machines);
    if !machines.joins.is_current(via, run) || !machines.has_pairing(via, pairing) {
        return None;
    }
    machines.connected_daemon(via)
}

async fn poll_due_links(
    inner: &Inner,
    daemon: &rho_ui_core::Daemon,
    via: &str,
    run: u64,
    pairing: u64,
) -> PollStep {
    let Ok(links) = daemon.links().await else {
        return PollStep::RetryLater;
    };
    let mut machines = lock(&inner.machines);
    if !machines.joins.is_current(via, run) || !machines.has_pairing(via, pairing) {
        return PollStep::Stop;
    }
    let mut known = machines.known_daemon_ids();
    let Some(entry) = machines.joins.entries.get_mut(via) else {
        return PollStep::Stop;
    };
    for id in &entry.added_daemons {
        if !known.contains(id) {
            known.push(id.clone());
        }
    }
    let before = entry.rows();
    let due = entry.join.due(&links, &known);
    let after = entry.rows();
    if entry.join.rows().is_empty() {
        machines.joins.dismiss(via);
        machines.events.send(ClientEvent::JoinChanged {
            machine: via.to_owned(),
            rows: Vec::new(),
        });
        return PollStep::Stop;
    }
    if after != before {
        machines.events.send(ClientEvent::JoinChanged {
            machine: via.to_owned(),
            rows: after,
        });
    }
    PollStep::Due(due)
}

fn record_join_outcome(
    inner: &Inner,
    via: &str,
    run: u64,
    linked_id: &DaemonId,
    result: Result<rho_ui_core::Added, rho_ui_core::NotAdded>,
) -> bool {
    let mut machines = lock(&inner.machines);
    if !machines.joins.is_current(via, run) {
        return false;
    }
    let Some(entry) = machines.joins.entries.get_mut(via) else {
        return false;
    };
    match result {
        Ok(added) => {
            let id = added.machine.id.clone();
            entry.added_daemons.insert(id.clone());
            let name = if added.machine.name.is_empty() {
                added.address.host()
            } else {
                added.machine.name
            };
            entry.ready.push(JoinedMachine {
                id: id.as_str().to_owned(),
                machine: PairedMachine {
                    name,
                    address: added.address.to_string(),
                    token: added.token.secret().to_owned(),
                    redeemed: true,
                },
            });
            entry.join.finish(linked_id, Ok(()));
        }
        Err(why) => {
            entry.join.finish(linked_id, Err(why));
        }
    }
    let rows = entry.rows();
    machines.events.send(ClientEvent::JoinChanged {
        machine: via.to_owned(),
        rows,
    });
    true
}

fn waits_for_links(inner: &Inner, via: &str, run: u64) -> Option<bool> {
    let machines = lock(&inner.machines);
    machines
        .joins
        .entries
        .get(via)
        .filter(|entry| entry.run == run)
        .map(JoinEntry::waits_for_links)
}

async fn wait_for_poll(inner: &Inner, notify: &Notify) {
    let poll = inner.join_poll_interval();
    tokio::select! {
        () = notify.notified() => {}
        () = tokio::time::sleep(poll) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joined_machine_debug_redacts_token() {
        let secret = "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let joined = JoinedMachine {
            id: "00000000-0000-4000-8000-000000000001".to_owned(),
            machine: PairedMachine {
                name: "mac".to_owned(),
                address: "wss://mac.tailnet.ts.net/ws".to_owned(),
                token: secret.to_owned(),
                redeemed: true,
            },
        };
        let debug = format!("{joined:?}");
        assert!(
            !debug.contains(secret),
            "JoinedMachine Debug must not expose token: {debug}"
        );
        assert!(
            debug.contains("mac"),
            "JoinedMachine Debug should keep machine name: {debug}"
        );
    }
}
