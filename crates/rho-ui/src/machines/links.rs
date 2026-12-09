//! What each machine's daemon lists of the machines linked with it
//! (`rho/mesh/list`), read into [`Machines`] for every view, and the grant
//! changes asked of it. A change shows at once, over what the last read
//! found; changes to one machine go one at a time, the latest asked for
//! each link next, and outlive the page that asked them. A read begun
//! before a change, or before one landed, is dropped, as it would show
//! the links from before; one asked while another runs follows it.

use std::collections::HashMap;
use std::fmt;

use futures::channel::oneshot;
use gpui_kit::{Context, SharedString};
use rho_ui_core::{Daemon, DaemonError, DaemonId, Grant, MachineLink};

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
    writing: Option<Writing>,
    /// Each change asked and not landed, shown over the last read.
    asked: HashMap<DaemonId, Grant>,
    /// Why the last change of each link, or its unlinking, failed, until
    /// one lands.
    failures: HashMap<DaemonId, SharedString>,
}

/// A read running, and the daemon of the one asked meanwhile, which
/// follows it.
struct Reading {
    again: Option<Daemon>,
}

/// A grant change on its way, the daemon the next goes through, and the
/// changes to send once it lands, in order.
struct Writing {
    through: Daemon,
    queued: Vec<(DaemonId, Grant)>,
}

impl fmt::Debug for LinkWork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkWork")
            .field("generation", &self.generation)
            .field("reading", &self.reading.is_some())
            .field(
                "writing",
                &self.writing.as_ref().map(|writing| &writing.queued),
            )
            .field("asked", &self.asked)
            .field("failures", &self.failures)
            .finish()
    }
}

impl Machines {
    /// What machine `reporter`'s daemon says of the machines linked with
    /// it, with the grant changes asked of it since; `None` before a read
    /// lands.
    pub(crate) fn links_of(&self, reporter: &MachineId) -> Option<Vec<MachineLink>> {
        let mut links = self.links.get(reporter)?.clone();
        if let Some(work) = self.work.get(reporter) {
            for link in &mut links {
                if let Some(grant) = work.asked.get(&link.machine) {
                    link.may_here = grant.clone();
                }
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
        self.work.get(keeper)?.failures.get(peer)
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
            let read = daemon.links().await;
            let _ = this.update(cx, |this, cx| {
                let Some(work) = this.work.get_mut(&machine) else {
                    return;
                };
                let again = work.reading.take().and_then(|reading| reading.again);
                let current = work.generation == generation;
                if let (Ok(links), true) = (&read, current) {
                    if this.set_links(&machine, links.clone()) {
                        cx.notify();
                    }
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

    /// Lets `peer` do `grant` on `keeper`, through `keeper`'s `daemon`. It
    /// shows at once; it is sent once the changes asked of `keeper` before
    /// it land.
    pub(crate) fn set_grant(
        &mut self,
        keeper: &MachineId,
        daemon: &Daemon,
        peer: DaemonId,
        grant: Grant,
        cx: &mut Context<'_, Self>,
    ) {
        let work = self.work.entry(keeper.clone()).or_default();
        work.generation += 1;
        work.asked.insert(peer.clone(), grant.clone());
        if let Some(writing) = &mut work.writing {
            writing.through = daemon.clone();
            writing.queued.retain(|(queued, _)| *queued != peer);
            writing.queued.push((peer, grant));
        } else {
            work.writing = Some(Writing {
                through: daemon.clone(),
                queued: Vec::new(),
            });
            self.write_grant(keeper, daemon, peer, grant, cx);
        }
        cx.notify();
    }

    /// Sends `keeper` what it lets `peer` do, by the name it calls `peer`;
    /// with `peer` gone from its links, the next change goes instead.
    fn write_grant(
        &mut self,
        keeper: &MachineId,
        daemon: &Daemon,
        peer: DaemonId,
        grant: Grant,
        cx: &mut Context<'_, Self>,
    ) {
        let name = self
            .links
            .get(keeper)
            .and_then(|links| links.iter().find(|link| link.machine == peer))
            .map(|link| link.name.clone());
        let Some(name) = name else {
            self.grant_written(keeper, (peer, grant), Err("no longer linked".into()), cx);
            return;
        };
        let (keeper, daemon) = (keeper.clone(), daemon.clone());
        cx.spawn(async move |this, cx| {
            let set = daemon
                .set_grant(&name, &grant)
                .await
                .map_err(|error| error.to_string().into());
            let _ = this.update(cx, |this, cx| {
                this.grant_written(&keeper, (peer, grant), set, cx);
            });
        })
        .detach();
    }

    /// The change `asked` landed on `keeper` as `set` says: the next queued
    /// goes, or, with none, `keeper`'s links are read again.
    fn grant_written(
        &mut self,
        keeper: &MachineId,
        (peer, asked): (DaemonId, Grant),
        set: Result<Grant, SharedString>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(work) = self.work.get_mut(keeper) else {
            return;
        };
        work.generation += 1;
        if work.asked.get(&peer) == Some(&asked) {
            work.asked.remove(&peer);
        }
        match set {
            Ok(grant) => {
                work.failures.remove(&peer);
                let kept = self
                    .links
                    .get_mut(keeper)
                    .and_then(|links| links.iter_mut().find(|link| link.machine == peer));
                if let Some(link) = kept {
                    link.may_here = grant;
                }
            }
            Err(error) => {
                let failure = format!("Couldn't change it: {error}").into();
                work.failures.insert(peer, failure);
            }
        }
        match work.writing.take() {
            Some(mut writing) if !writing.queued.is_empty() => {
                let (peer, grant) = writing.queued.remove(0);
                let daemon = writing.through.clone();
                work.writing = Some(writing);
                self.write_grant(keeper, &daemon, peer, grant, cx);
            }
            Some(writing) => drop(self.read_links(keeper, &writing.through, cx)),
            None => {}
        }
        cx.notify();
    }
}
