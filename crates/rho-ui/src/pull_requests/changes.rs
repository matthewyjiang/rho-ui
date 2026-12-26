//! What a pull request changes, read through its machine's daemon
//! ([`PullRequests::read_changes`]).
//!
//! The forge's program runs to its end once it is asked, whoever waits, so
//! a read under way is held here until it answers: what asks for the same
//! pull request meanwhile takes it up. From then on only those that wait for
//! it hold it, and once none is left, the patch's stream closes unread.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use futures::{
    channel::oneshot,
    future::{select, Either, LocalBoxFuture, Shared, WeakShared},
    FutureExt as _,
};
use gpui_kit::{Context, SharedString};
use rho_ui_core::{Host, HostError, PrKey, PullRequestChanges, PullRequestId};

use super::{not_connected, MachinePrs, PullRequests};
use crate::machines::MachineId;

/// A read of what a pull request changes: `None` from a forge whose adapter
/// can't read that, and else why it failed, as people read it.
pub(crate) type ChangesRead = Shared<Reading>;
type Reading = LocalBoxFuture<'static, Result<Option<Arc<PullRequestChanges>>, SharedString>>;

/// Whether a machine reads what a forge's pull requests change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OffersChanges {
    Yes,
    /// Its forge's adapter said that it can't.
    Unsupported,
    /// Its rho is from before it could.
    No,
}

/// One connection's reads.
#[derive(Default)]
pub(super) struct Reads {
    /// The last of each pull request up to each limit, while something waits
    /// for it.
    last: HashMap<(PrKey, u64), WeakShared<Reading>>,
    /// The hosts whose adapter can't read them.
    unsupported: HashSet<String>,
}

impl Reads {
    /// The read of `key` that has yet to end.
    fn under_way(&self, key: &(PrKey, u64)) -> Option<ChangesRead> {
        let read = self.last.get(key)?.upgrade()?;
        read.peek().is_none().then_some(read)
    }

    fn note(&mut self, key: (PrKey, u64), read: &ChangesRead) {
        self.last.retain(|_, read| read.upgrade().is_some());
        self.last.extend(read.downgrade().map(|read| (key, read)));
    }
}

impl MachinePrs {
    fn offers_changes(&self, host: &str) -> OffersChanges {
        if !self.daemon.info().reads_changes() || self.daemon.host().is_none() {
            OffersChanges::No
        } else if (self.changes.unsupported).contains(&host.to_ascii_lowercase()) {
            OffersChanges::Unsupported
        } else {
            OffersChanges::Yes
        }
    }
}

impl PullRequests {
    /// Whether `machine` reads what the pull requests on `host` change;
    /// `None` while it isn't connected.
    pub(crate) fn offers_changes(&self, machine: &MachineId, host: &str) -> Option<OffersChanges> {
        Some(self.machines.get(machine)?.offers_changes(host))
    }

    /// Which of `machine`'s connections it has now.
    pub(crate) fn connection(&self, machine: &MachineId) -> Option<u64> {
        Some(self.machines.get(machine)?.connection)
    }

    /// Reads what pull request `id` changes through `machine`, up to `limit`
    /// bytes of patch, or takes up a read of it under way. Dropping it stops
    /// waiting.
    ///
    /// # Errors
    ///
    /// Says so if `machine` isn't connected.
    pub(crate) fn read_changes(
        &mut self,
        machine: &MachineId,
        id: &PullRequestId,
        limit: u64,
        cx: &Context<'_, Self>,
    ) -> Result<ChangesRead, SharedString> {
        let entry = self
            .machines
            .get_mut(machine)
            .ok_or_else(|| not_connected(machine))?;
        let key = (PrKey::of(id), limit);
        if let Some(read) = entry.changes.under_way(&key) {
            return Ok(read);
        }
        let host = entry.daemon.host().cloned();
        let host = host.ok_or_else(|| not_connected(machine))?;
        let (answered, answer) = oneshot::channel();
        let read = read(host, id.clone(), limit, answered)
            .boxed_local()
            .shared();
        entry.changes.note(key, &read);
        let asked = entry.asked();
        let (machine, site) = (machine.clone(), id.host.to_ascii_lowercase());
        let held = read.clone();
        cx.spawn(async move |this, cx| {
            let supported = match select(held, answer).await {
                Either::Left((_, answer)) => answer.await,
                Either::Right((answer, _)) => answer,
            };
            if supported == Ok(Supported::No) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(entry) = this.current(&machine, asked) {
                        entry.changes.unsupported.insert(site);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        Ok(read)
    }
}

/// Whether a forge's adapter reads what its pull requests change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Supported {
    Yes,
    No,
}

/// Reads what `id` changes through `host`, and says when it `answered`.
async fn read(
    host: Host,
    id: PullRequestId,
    limit: u64,
    answered: oneshot::Sender<Supported>,
) -> Result<Option<Arc<PullRequestChanges>>, SharedString> {
    let words = |error: HostError| SharedString::from(error.to_string());
    let opened = host.pull_request_changes(id, limit).await;
    let supported = if matches!(opened, Ok(None)) {
        Supported::No
    } else {
        Supported::Yes
    };
    let _ = answered.send(supported);
    let Some(opened) = opened.map_err(words)? else {
        return Ok(None);
    };
    let changes = opened.read().await.map_err(words)?;
    Ok(Some(Arc::new(changes)))
}
