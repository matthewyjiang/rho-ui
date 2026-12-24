//! The changes Settings asks of a machine's plugins, MCP servers and
//! hooks, each kind kept the same way: the latest change to each plugin,
//! server or hook ([`Changes`]), busy until a read sent after the daemon
//! answered answers in turn, so its row never shows it as it was; then
//! what it said stays until its next change.
//!
//! A machine's MCP servers take one change at a time, and so do its hooks
//! (see [`super::mcp`], [`super::hooks`]); its plugins take theirs at once,
//! as each names its own plugin.

use std::{borrow::Borrow, future::Future, path::PathBuf};

use gpui_kit::{Context, SharedString, Task};
use rho_ui_core::{Daemon, DaemonError};

use super::{Configured, MachineConfig};
use crate::machines::MachineId;

/// What a change came to, once its read is in.
#[derive(Clone, Debug)]
pub(crate) enum Outcome {
    /// It landed; with what to say of it, such as what it couldn't finish
    /// or what an update fetched.
    Done(Option<SharedString>),
    /// It didn't, and why.
    Failed(SharedString),
}

impl From<Result<(), DaemonError>> for Outcome {
    fn from(answer: Result<(), DaemonError>) -> Self {
        match answer {
            Ok(()) => Self::Done(None),
            Err(error) => Self::Failed(error.to_string().into()),
        }
    }
}

/// Where the latest change `C` to one thing stands, for its row.
#[derive(Clone, Debug)]
pub(crate) enum ChangeState<C> {
    Busy(C),
    Settled(C, Outcome),
}

/// What a change, or Update all, came to.
#[derive(Clone, Debug)]
pub(super) enum Stage<T> {
    /// The daemon hasn't answered yet.
    Asked,
    /// It answered; read number `read` shows its effect. What it said
    /// shows once that read is in; `None` when it has nothing to say.
    Answered { read: u64, said: Option<T> },
}

impl<T: Clone> Stage<T> {
    /// What it said, once read number `latest` is the read after it or a
    /// later one; `Err` while busy.
    pub(super) fn settled(&self, latest: Option<u64>) -> Result<Option<T>, ()> {
        match self {
            Self::Answered { read, said } if latest.is_some_and(|it| it >= *read) => {
                Ok(said.clone())
            }
            _ => Err(()),
        }
    }
}

/// One thing's latest change.
struct Tracked<K, C> {
    /// Tells it from a later change; one Update all gives its plugins one.
    id: u64,
    key: K,
    change: C,
    stage: Stage<Outcome>,
}

/// The latest change to each thing, keyed by `K`, of one kind on a
/// machine.
pub(super) struct Changes<K, C>(Vec<Tracked<K, C>>);

impl<K, C> Default for Changes<K, C> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: PartialEq, C: Copy> Changes<K, C> {
    /// Whether one is on its way, with read number `latest` in.
    pub(super) fn busy(&self, latest: Option<u64>) -> bool {
        self.0.iter().any(|it| it.stage.settled(latest).is_err())
    }

    /// Where `key`'s latest change stands, if it has one with anything to
    /// say.
    pub(super) fn state<Q>(&self, key: &Q, latest: Option<u64>) -> Option<ChangeState<C>>
    where
        K: Borrow<Q>,
        Q: PartialEq + ?Sized,
    {
        let tracked = self.0.iter().find(|it| it.key.borrow() == key)?;
        Some(match tracked.stage.settled(latest) {
            Ok(said) => ChangeState::Settled(tracked.change, said?),
            Err(()) => ChangeState::Busy(tracked.change),
        })
    }

    /// The changes that settled with something to say, with read number
    /// `latest` in: each one's id, key, change and outcome.
    pub(super) fn settled(
        &self,
        latest: Option<u64>,
    ) -> impl Iterator<Item = (u64, &K, C, Outcome)> {
        self.0.iter().filter_map(move |it| {
            let said = it.stage.settled(latest).ok()??;
            Some((it.id, &it.key, it.change, said))
        })
    }

    /// The keys whose change the daemon hasn't answered.
    pub(super) fn asked(&self) -> impl Iterator<Item = &K> {
        self.0
            .iter()
            .filter(|it| matches!(it.stage, Stage::Asked))
            .map(|it| &it.key)
    }

    /// Change `id` to `key` was asked, in place of its last.
    pub(super) fn start(&mut self, id: u64, key: K, change: C) {
        self.0.retain(|it| it.key != key);
        self.0.push(Tracked {
            id,
            key,
            change,
            stage: Stage::Asked,
        });
    }

    /// Drops what the last change said to each key that `outdated` picks,
    /// once something else outdates it.
    pub(super) fn forget(&mut self, outdated: impl Fn(&K) -> bool) {
        self.0
            .retain(|it| matches!(it.stage, Stage::Asked) || !outdated(&it.key));
    }

    /// The daemon answered change `id`, which read number `read` shows;
    /// `said` says what it came to, for each thing it changed.
    pub(super) fn answer(&mut self, id: u64, read: u64, said: impl Fn(&K) -> Outcome) {
        for it in self.0.iter_mut().filter(|it| it.id == id) {
            it.stage = Stage::Answered {
                read,
                said: Some(said(&it.key)),
            };
        }
    }
}

impl Configured {
    /// Runs `run` on `machine`'s daemon for `change` to `key`, one of the
    /// things `changes` keeps, in place of what its last change said; then
    /// reads it all again, for the project the page shows, or `workspace`,
    /// the one the change was asked for, if it shows none. `None`, sending
    /// nothing, once the machine is gone.
    pub(super) fn track<K, C, F, O>(
        &mut self,
        machine: &MachineId,
        changes: fn(&mut MachineConfig) -> &mut Changes<K, C>,
        (key, change, workspace): (K, C, Option<PathBuf>),
        cx: &mut Context<'_, Self>,
        run: impl FnOnce(Daemon) -> F + 'static,
    ) -> Option<Task<O>>
    where
        K: PartialEq + 'static,
        C: Copy + 'static,
        F: Future<Output = O> + 'static,
        O: Clone + Into<Outcome> + 'static,
    {
        self.entry(machine)?;
        self.asks += 1;
        let id = self.asks;
        let entry = self.entry_mut(machine)?;
        let daemon = entry.daemon.clone();
        changes(entry).start(id, key, change);
        cx.notify();
        let machine = machine.clone();
        Some(cx.spawn(async move |this, cx| {
            let outcome = run(daemon).await;
            let _ = this.update(cx, |this, cx| {
                let Some(read) = this.read_again(&machine, workspace, cx) else {
                    return;
                };
                if let Some(entry) = this.entry_mut(&machine) {
                    changes(entry).answer(id, read, |_| outcome.clone().into());
                }
                cx.notify();
            });
            outcome
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{ChangeState, Changes, Outcome};

    /// A change holds the next back until the read sent after its answer
    /// is in, and only then says what it came to.
    #[test]
    fn a_change_is_busy_until_the_read_after_its_answer() {
        let mut changes: Changes<&str, ()> = Changes::default();
        changes.start(1, "a", ());
        assert!(changes.busy(Some(0)), "asked");
        changes.answer(1, 2, |_| Outcome::Failed("no".into()));
        assert!(changes.busy(Some(1)), "answered, its read not in");
        assert!(matches!(
            changes.state("a", Some(1)),
            Some(ChangeState::Busy(()))
        ));
        assert!(!changes.busy(Some(2)), "its read is in");
        assert!(matches!(
            changes.state("a", Some(2)),
            Some(ChangeState::Settled((), Outcome::Failed(_)))
        ));
    }

    /// The late answer to a change a newer one replaced says nothing of
    /// the newer one, as a plugin's changes go at once.
    #[test]
    fn a_late_answer_leaves_a_newer_change_busy() {
        let mut changes: Changes<&str, u8> = Changes::default();
        changes.start(1, "a", 1);
        changes.start(2, "a", 2);
        changes.answer(1, 3, |_| Outcome::Done(None));
        assert!(matches!(
            changes.state("a", Some(3)),
            Some(ChangeState::Busy(2))
        ));
    }
}
