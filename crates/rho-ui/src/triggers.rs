//! Each connected machine's triggers, kept as its daemon pushes them, for
//! the title bar of the session one runs in ([`menu`]) and Settings →
//! Triggers, and what the user asks of one. [`words`] says how they stand.
//!
//! Agents and `rho triggers` add triggers; Rho UI has no form to.

mod menu;
mod words;

use std::{collections::HashSet, fmt};

use gpui_kit::{Context, SharedString, Window};
use rho_ui_core::{Daemon, DaemonError, ListedTrigger, TriggerRunAnswer, TriggerTarget};

use crate::{
    failure,
    machines::{MachineId, SessionKey},
    pull_requests,
};
pub(crate) use menu::{ask_to_delete, title_button};
pub(crate) use words::{last_ran, next_runs, when, Standing};

/// What is known of one connected machine's triggers.
pub(crate) enum Listing {
    /// Its daemon is from before triggers.
    TooOld,
    Reading,
    /// Why they couldn't be read.
    Failed(SharedString),
    /// Every trigger, by name.
    Listed(Vec<ListedTrigger>),
}

/// What the user asks of a trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    Run,
    Pause,
    Resume,
    Delete,
}

impl fmt::Display for Ask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Run => "run",
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Delete => "delete",
        })
    }
}

struct MachineTriggers {
    id: MachineId,
    daemon: Daemon,
    listing: Listing,
    /// What was asked and has no answer yet, by trigger.
    asked: Vec<(String, Ask)>,
}

/// Every connected machine's triggers.
#[derive(Default)]
pub(crate) struct Triggers {
    machines: Vec<MachineTriggers>,
}

impl Triggers {
    fn entry(&self, machine: &MachineId) -> Option<&MachineTriggers> {
        self.machines.iter().find(|entry| entry.id == *machine)
    }

    fn entry_mut(&mut self, machine: &MachineId) -> Option<&mut MachineTriggers> {
        self.machines.iter_mut().find(|entry| entry.id == *machine)
    }

    /// `machine`'s triggers, while it is connected.
    pub(crate) fn listing(&self, machine: &MachineId) -> Option<&Listing> {
        self.entry(machine).map(|entry| &entry.listing)
    }

    fn listed(&self, machine: &MachineId) -> &[ListedTrigger] {
        match self.listing(machine) {
            Some(Listing::Listed(triggers)) => triggers,
            _ => &[],
        }
    }

    /// `machine`'s trigger `name`.
    fn get(&self, machine: &MachineId, name: &str) -> Option<&ListedTrigger> {
        let mut listed = self.listed(machine).iter();
        listed.find(|listed| listed.trigger.name == name)
    }

    /// The triggers that run in `session`, by name.
    fn in_session<'a>(
        &'a self,
        session: &'a SessionKey,
    ) -> impl Iterator<Item = &'a ListedTrigger> {
        let listed = self.listed(&session.machine).iter();
        listed.filter(|listed| match &listed.trigger.target {
            TriggerTarget::Session { session: to } => to.as_str() == session.id.as_str(),
            _ => false,
        })
    }

    /// The sessions that added each machine's triggers or that these run in,
    /// for the machines whose triggers are known.
    pub(crate) fn sessions(&self) -> impl Iterator<Item = (&MachineId, HashSet<SessionKey>)> {
        self.machines.iter().filter_map(|entry| {
            let Listing::Listed(triggers) = &entry.listing else {
                return None;
            };
            let sessions = triggers.iter().flat_map(|listed| {
                let runs_in = match &listed.trigger.target {
                    TriggerTarget::Session { session } => Some(session),
                    _ => None,
                };
                runs_in.into_iter().chain(&listed.added_by)
            });
            let keys = sessions.map(|id| SessionKey::new(entry.id.clone(), id.as_str().into()));
            Some((&entry.id, keys.collect()))
        })
    }

    /// Whether `ask` was asked of `machine`'s trigger `name` and has no
    /// answer yet: a run's comes only once its check is over.
    pub(crate) fn asked(&self, machine: &MachineId, name: &str, ask: Ask) -> bool {
        let asked = self.entry(machine).map_or(&[][..], |entry| &entry.asked);
        asked.iter().any(|(of, asked)| of == name && *asked == ask)
    }

    /// `machine` connected to `daemon`: follows its triggers.
    pub(crate) fn connected(
        &mut self,
        machine: &MachineId,
        daemon: Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        self.forget(machine, cx);
        let keeps = daemon.info().keeps_triggers();
        self.machines.push(MachineTriggers {
            id: machine.clone(),
            daemon: daemon.clone(),
            listing: if keeps {
                Listing::Reading
            } else {
                Listing::TooOld
            },
            asked: Vec::new(),
        });
        if keeps {
            let machine = machine.clone();
            cx.spawn(async move |this, cx| {
                let read = daemon.triggers().await;
                let _ = this.update(cx, |this, cx| this.read(&machine, &daemon, read, cx));
            })
            .detach();
        }
        cx.notify();
    }

    /// `daemon` answered with `machine`'s triggers, unless a change, which
    /// is newer, came first.
    fn read(
        &mut self,
        machine: &MachineId,
        daemon: &Daemon,
        read: Result<Vec<ListedTrigger>, DaemonError>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        if !entry.daemon.is_same_connection(daemon) || !matches!(entry.listing, Listing::Reading) {
            return;
        }
        entry.listing = match read {
            Ok(triggers) => Listing::Listed(triggers),
            Err(error) => Listing::Failed(error.to_string().into()),
        };
        cx.notify();
    }

    /// `machine`'s daemon pushed its triggers.
    pub(crate) fn changed(
        &mut self,
        machine: &MachineId,
        triggers: Vec<ListedTrigger>,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(entry) = self.entry_mut(machine) {
            entry.listing = Listing::Listed(triggers);
            cx.notify();
        }
    }

    /// `machine`'s connection is gone.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.machines.retain(|entry| entry.id != *machine);
        cx.notify();
    }

    /// Asks `ask` of `machine`'s trigger `name`, unless just that is on its
    /// way. What it changes comes with the list; a failure, or a check that
    /// found nothing new, is told.
    pub(crate) fn ask(
        &mut self,
        machine: &MachineId,
        name: &str,
        ask: Ask,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.asked(machine, name, ask) {
            return;
        }
        let title = format!("Couldn't {ask} {name}");
        let Some(entry) = self.entry_mut(machine) else {
            // It went while a menu or the question before a delete was open.
            let why = format!("Rho on {} isn't connected.", pull_requests::on(machine));
            failure::tell(title, why, window, cx);
            return;
        };
        entry.asked.push((name.to_owned(), ask));
        let daemon = entry.daemon.clone();
        let (machine, name) = (machine.clone(), name.to_owned());
        cx.spawn_in(window, async move |this, cx| {
            let answer = match ask {
                Ask::Run => daemon.run_trigger(&name).await.map(Some),
                Ask::Pause => daemon.pause_trigger(&name).await.map(|()| None),
                Ask::Resume => daemon.resume_trigger(&name).await.map(|()| None),
                Ask::Delete => daemon.delete_trigger(&name).await.map(|()| None),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let mut deleted = false;
                if let Some(entry) = this.entry_mut(&machine) {
                    if entry.daemon.is_same_connection(&daemon) {
                        deleted = matches!(&entry.listing, Listing::Listed(triggers)
                            if triggers.iter().all(|listed| listed.trigger.name != name));
                        entry
                            .asked
                            .retain(|(of, asked)| *of != name || *asked != ask);
                    }
                }
                match answer {
                    Ok(Some(TriggerRunAnswer::NothingNew)) => {
                        failure::tell_done(format!("{name} found nothing new"), window, cx);
                    }
                    Ok(_) => {}
                    // Deleted while its check ran.
                    Err(_) if ask == Ask::Run && deleted => {}
                    Err(error) => failure::tell(title, error.to_string(), window, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
