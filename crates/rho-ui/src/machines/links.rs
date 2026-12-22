//! What each machine's daemon lists of the machines linked with it
//! (`rho/mesh/list`), read into [`Machines`] for every view, and the grant
//! changes asked of it. A change names only the parts of a grant it sets
//! and shows at once, over what the last read found; changes to one
//! machine go one at a time, those asked of a link meanwhile next, as one,
//! and outlive the page that asked them. A read begun
//! before a change, or before one landed, is dropped, as it would show
//! the links from before; one asked while another runs follows it.

use std::collections::HashMap;
use std::fmt;

use futures::channel::oneshot;
use gpui_kit::{Context, SharedString};
use rho_ui_core::{Daemon, DaemonError, DaemonId, Grant, GrantChange, MachineLink, PendingRemoval};

use super::{MachineId, Machines};

/// The work on one machine's links: the read running, if one is, and the
/// grant changes asked of it, by the machine each lets do things there.
/// It holds the machine's daemon only while work is on its way.
#[derive(Default)]
pub(super) struct LinkWork {
    /// Bumped by each change asked, each one landing, and each link,
    /// unlink or rename: a read begun before is dropped.
    generation: u64,
    reading: Option<Reading>,
    /// The grant changes asked and not landed, shown over the last read.
    writing: Option<Writing>,
    /// Why the last change of each link, or its unlinking, failed, until
    /// changes that set again every part those that failed named land.
    failures: HashMap<DaemonId, Failure>,
}

/// Why a change to a link failed, and the parts of its grant the changes
/// that failed named and none has set since; none for an unlink.
#[derive(Debug)]
struct Failure {
    why: SharedString,
    parts: GrantChange,
}

/// A read running, and the daemon of the one asked meanwhile, which
/// follows it.
struct Reading {
    again: Option<Daemon>,
}

/// A grant change on its way, the daemon the next goes through, and the
/// changes to send once it lands, in order, one for each link.
struct Writing {
    through: Daemon,
    sending: (DaemonId, GrantChange),
    queued: Vec<(DaemonId, GrantChange)>,
}

impl Writing {
    /// What the grant `peer` was last read with shows as: with the change
    /// on its way, then the one queued, made.
    fn shown(&self, peer: &DaemonId, read: &Grant) -> Grant {
        [&self.sending]
            .into_iter()
            .chain(&self.queued)
            .filter(|(changed, _)| changed == peer)
            .fold(read.clone(), |grant, (_, change)| change.applied_to(&grant))
    }
}

impl fmt::Debug for LinkWork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkWork")
            .field("generation", &self.generation)
            .field("reading", &self.reading.is_some())
            .field(
                "writing",
                &self
                    .writing
                    .as_ref()
                    .map(|writing| (&writing.sending, &writing.queued)),
            )
            .field("failures", &self.failures)
            .finish()
    }
}

impl Machines {
    /// Whether `machine` accepts devices its linked machines vouch for, as
    /// its daemon last said; `None` from a Rho before 3.19, or unread.
    pub(crate) fn vouch_accepted(&self, machine: &MachineId) -> Option<bool> {
        self.mesh.get(machine)?.vouch_accepted
    }

    /// Where others reach `machine`'s bridge, as set up there, whether or
    /// not it runs now; `None` without one, or unread.
    pub(crate) fn bridge_url(&self, machine: &MachineId) -> Option<&str> {
        self.mesh.get(machine)?.url.as_deref()
    }

    /// The machines `machine` removed everywhere that some machines linked
    /// with it have yet to unlink, as its daemon last listed them.
    pub(crate) fn removals(&self, machine: &MachineId) -> &[PendingRemoval] {
        self.mesh
            .get(machine)
            .map_or(&[], |mesh| mesh.removals.as_slice())
    }

    /// Each machine that has yet to unlink a machine another removed
    /// everywhere.
    pub(crate) fn owing_removals(&self) -> Vec<DaemonId> {
        self.mesh
            .values()
            .flat_map(|mesh| &mesh.removals)
            .flat_map(|removal| removal.pending_on.iter().cloned())
            .collect()
    }

    /// The machines `reporter`'s daemon says are linked with it now, not
    /// those it shows unlinked: those a revoke, a removal or a join
    /// reaches. Empty before a read lands.
    pub(crate) fn live_links(&self, reporter: &MachineId) -> Vec<MachineLink> {
        let links = self.mesh.get(reporter).map(|mesh| mesh.links.iter());
        links
            .into_iter()
            .flatten()
            .filter(|link| !matches!(link.state, rho_ui_core::LinkState::Unlinked { .. }))
            .cloned()
            .collect()
    }

    /// What machine `reporter`'s daemon says of the machines linked with
    /// it, with the grant changes asked of it since; `None` before a read
    /// lands.
    pub(crate) fn links_of(&self, reporter: &MachineId) -> Option<Vec<MachineLink>> {
        let mut links = self.mesh.get(reporter)?.links.clone();
        if let Some(writing) = self
            .work
            .get(reporter)
            .and_then(|work| work.writing.as_ref())
        {
            for link in &mut links {
                link.may_here = writing.shown(&link.machine, &link.may_here);
            }
        }
        Some(links)
    }

    /// Why the last change to what `keeper` lets `peer` do failed.
    pub(crate) fn link_failure(
        &self,
        keeper: &MachineId,
        peer: &DaemonId,
    ) -> Option<&SharedString> {
        Some(&self.work.get(keeper)?.failures.get(peer)?.why)
    }

    /// Says why unlinking `peer` from `keeper` failed.
    pub(crate) fn set_link_failure(
        &mut self,
        keeper: &MachineId,
        peer: &DaemonId,
        failure: SharedString,
        cx: &mut Context<'_, Self>,
    ) {
        let work = self.work.entry(keeper.clone()).or_default();
        let parts = GrantChange::default();
        let failure = Failure {
            why: failure,
            parts,
        };
        work.failures.insert(peer.clone(), failure);
        cx.notify();
    }

    /// Forgets why changes to the links `halves` name failed, each by its
    /// keeper and the machine at its other end: they were unlinked, or
    /// linked again.
    pub(crate) fn clear_link_failures(
        &mut self,
        halves: &[(MachineId, DaemonId)],
        cx: &mut Context<'_, Self>,
    ) {
        for (keeper, peer) in halves {
            if let Some(work) = self.work.get_mut(keeper) {
                work.failures.remove(peer);
            }
        }
        cx.notify();
    }

    /// Links changed, as by a link, unlink or rename: each read running
    /// now is dropped. Read them again after.
    pub(crate) fn links_changed(&mut self) {
        for work in self.work.values_mut() {
            if work.reading.is_some() {
                work.generation += 1;
            }
        }
    }

    /// Reads `machine`'s links through its `daemon`; while one runs,
    /// another follows it. Answers how the read went, or nothing for one
    /// that follows.
    pub(crate) fn read_links(
        &mut self,
        machine: &MachineId,
        daemon: &Daemon,
        cx: &mut Context<'_, Self>,
    ) -> oneshot::Receiver<Result<(), DaemonError>> {
        let (answer, answered) = oneshot::channel();
        let work = self.work.entry(machine.clone()).or_default();
        if let Some(reading) = &mut work.reading {
            reading.again = Some(daemon.clone());
            return answered;
        }
        work.reading = Some(Reading { again: None });
        let generation = work.generation;
        let (machine, daemon) = (machine.clone(), daemon.clone());
        cx.spawn(async move |this, cx| {
            let read = daemon.mesh().await;
            let _ = this.update(cx, |this, cx| {
                let Some(work) = this.work.get_mut(&machine) else {
                    return;
                };
                let again = work.reading.take().and_then(|reading| reading.again);
                let current = work.generation == generation;
                if let (Ok(mesh), true) = (&read, current) {
                    if this.set_mesh(&machine, mesh.clone()) {
                        cx.notify();
                    }
                    this.drive_join(&machine, &daemon, cx);
                    this.drive_link_all(&machine, cx);
                }
                if let Some(daemon) = again {
                    drop(this.read_links(&machine, &daemon, cx));
                }
            });
            let _ = answer.send(read.map(drop));
        })
        .detach();
        answered
    }

    /// Makes `change` to what `peer` may do on `keeper`, through
    /// `keeper`'s `daemon`. It shows at once; it is sent once the changes
    /// asked of `keeper` before it land, with any other asked of `peer`'s
    /// grant meanwhile.
    pub(crate) fn change_grant(
        &mut self,
        keeper: &MachineId,
        daemon: &Daemon,
        peer: DaemonId,
        change: GrantChange,
        cx: &mut Context<'_, Self>,
    ) {
        let work = self.work.entry(keeper.clone()).or_default();
        work.generation += 1;
        if let Some(writing) = &mut work.writing {
            writing.through = daemon.clone();
            match writing
                .queued
                .iter_mut()
                .find(|(queued, _)| *queued == peer)
            {
                Some((_, queued)) => *queued = std::mem::take(queued).then(change),
                None => writing.queued.push((peer, change)),
            }
        } else {
            work.writing = Some(Writing {
                through: daemon.clone(),
                sending: (peer.clone(), change.clone()),
                queued: Vec::new(),
            });
            self.write_grant(keeper, daemon, peer, change, cx);
        }
        cx.notify();
    }

    /// Sends `keeper` the `change` to what `peer` may do; with `peer` gone
    /// from its links, the next change goes instead.
    fn write_grant(
        &mut self,
        keeper: &MachineId,
        daemon: &Daemon,
        peer: DaemonId,
        change: GrantChange,
        cx: &mut Context<'_, Self>,
    ) {
        let link = self
            .mesh
            .get(keeper)
            .and_then(|mesh| mesh.links.iter().find(|link| link.machine == peer))
            .cloned();
        let Some(link) = link else {
            self.grant_written(keeper, peer, Err("no longer linked".into()), cx);
            return;
        };
        let (keeper, daemon) = (keeper.clone(), daemon.clone());
        cx.spawn(async move |this, cx| {
            let kept = daemon
                .change_grant(&link, &change)
                .await
                .map_err(|error| error.to_string().into());
            let _ = this.update(cx, |this, cx| {
                this.grant_written(&keeper, peer, kept, cx);
            });
        })
        .detach();
    }

    /// The change on its way to what `peer` may do on `keeper` landed as
    /// `kept` says: the next queued goes, or, with none, `keeper`'s links
    /// are read again.
    fn grant_written(
        &mut self,
        keeper: &MachineId,
        peer: DaemonId,
        kept: Result<Grant, SharedString>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(work) = self.work.get_mut(keeper) else {
            return;
        };
        work.generation += 1;
        let sent = work
            .writing
            .as_ref()
            .map_or_else(GrantChange::default, |writing| writing.sending.1.clone());
        match kept {
            Ok(grant) => {
                // It stands while a part that failed hasn't landed since.
                if let Some(failure) = work.failures.get_mut(&peer) {
                    failure.parts = std::mem::take(&mut failure.parts).without(&sent);
                    if failure.parts == GrantChange::default() {
                        work.failures.remove(&peer);
                    }
                }
                let link = self
                    .mesh
                    .get_mut(keeper)
                    .and_then(|mesh| mesh.links.iter_mut().find(|link| link.machine == peer));
                if let Some(link) = link {
                    link.may_here = grant;
                }
            }
            Err(error) => {
                let why = format!("Couldn't change it: {error}").into();
                let parts = match work.failures.remove(&peer) {
                    Some(earlier) => earlier.parts.then(sent),
                    None => sent,
                };
                work.failures.insert(peer, Failure { why, parts });
            }
        }
        match work.writing.take() {
            Some(mut writing) if !writing.queued.is_empty() => {
                let (peer, change) = writing.queued.remove(0);
                let daemon = writing.through.clone();
                writing.sending = (peer.clone(), change.clone());
                work.writing = Some(writing);
                self.write_grant(keeper, &daemon, peer, change, cx);
            }
            Some(writing) => drop(self.read_links(keeper, &writing.through, cx)),
            None => {}
        }
        cx.notify();
    }
}
