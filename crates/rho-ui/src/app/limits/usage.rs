//! Historical reads belong to one open tab and one completed UTC grid.
//! Changing metric or filter is local; switching tabs drops the cohort.

mod chart;
mod view;

use std::{collections::HashMap, rc::Rc};

use chrono::Utc;
use gpui_kit::{App, Context, SharedString};
use rho_ui_core::{
    usage::{Grid, Metric, Range, Report, UsageError},
    DaemonId,
};

use super::{Binding, MachineId, Reading, RhoApp};
use crate::machines::Machines;

#[derive(Default)]
pub(super) struct Usage {
    range: Range,
    metric: Metric,
    machine: Option<MachineId>,
    provider: Option<rho_ui_core::usage::Provider>,
    batch: Option<Batch>,
    #[cfg(test)]
    now: Option<chrono::DateTime<Utc>>,
}

struct Batch {
    generation: Rc<()>,
    grid: Grid,
    routes: HashMap<DaemonId, MachineId>,
    reads: HashMap<MachineId, Read>,
}

struct Read {
    binding: Rc<Binding>,
    _task: gpui_kit::Task<()>,
    result: Option<Result<Report, UsageError>>,
}

impl Usage {
    fn open(&mut self, range: Range) {
        self.range = range;
        let now = Utc::now();
        #[cfg(test)]
        let now = self.now.unwrap_or(now);
        self.batch = Some(Batch {
            generation: Rc::new(()),
            grid: range.ending_at(now),
            routes: HashMap::new(),
            reads: HashMap::new(),
        });
    }

    pub(super) fn sync(
        &mut self,
        bindings: &HashMap<MachineId, Reading>,
        machines: &gpui_kit::Entity<Machines>,
        cx: &mut Context<'_, RhoApp>,
    ) {
        let Some(batch) = &mut self.batch else {
            return;
        };
        let machines = machines.read(cx);
        batch.reads.retain(|id, read| {
            bindings
                .get(id)
                .is_some_and(|r| Rc::ptr_eq(&r.binding, &read.binding))
                && machines.get(id).is_some()
        });
        // A new period keeps the chosen route, even if an earlier machine
        // in the list reconnected to the same home in the meantime.
        let mut ids: Vec<_> = machines.iter().map(|m| m.id.clone()).collect();
        if let Some(selected) = &self.machine {
            ids.sort_by_key(|id| id != selected);
        }
        for id in &ids {
            if id.linked_daemon().is_some() {
                continue;
            }
            let Some(reading) = bindings.get(id) else {
                continue;
            };
            let Some(identity) = reading.binding.daemon.info().identity() else {
                continue;
            };
            // A denial or outage on the chosen route never triggers a read on
            // another connection to that home.
            let route = batch
                .routes
                .entry(identity.id.clone())
                .or_insert_with(|| id.clone());
            if route == id && self.machine.as_ref().is_none_or(|selected| selected == id) {
                batch.reads.entry(id.clone()).or_insert_with(|| {
                    Read::start(&reading.binding, &batch.generation, self.range, cx)
                });
            }
        }
    }
}

struct Overview {
    report: Report,
    notices: Vec<(String, String)>,
    received: usize,
    missing: bool,
}

impl Batch {
    fn alias_of(&self, id: &MachineId, app: &RhoApp, cx: &App) -> Option<&MachineId> {
        let (daemon, _) = app.limits_connection(id, cx)?;
        self.routes
            .get(&daemon.info().identity()?.id)
            .filter(|route| *route != id)
    }

    // Keep a reservation after replacement to prevent fallback, but only
    // describe it as a duplicate when the same home is still represented.
    fn duplicate<'a>(
        &self,
        id: &MachineId,
        machines: &'a [(MachineId, SharedString)],
        app: &RhoApp,
        cx: &App,
    ) -> Option<&'a SharedString> {
        let route = self.alias_of(id, app, cx)?;
        let (original, _) = app.limits_connection(route, cx)?;
        let (daemon, _) = app.limits_connection(id, cx)?;
        if original.info().identity()?.id != daemon.info().identity()?.id {
            return None;
        }
        machines
            .iter()
            .find(|(key, _)| key == route)
            .map(|(_, name)| name)
    }

    fn overview(
        &self,
        app: &RhoApp,
        machines: &[(MachineId, SharedString)],
        choice: Option<&MachineId>,
        cx: &App,
    ) -> Overview {
        let mut report = Report::empty(self.grid.clone());
        let mut notices = Vec::new();
        let mut received = 0;
        let mut missing = false;
        for (id, label) in machines
            .iter()
            .filter(|(id, _)| choice.is_none_or(|selected| selected == id))
        {
            let (kind, status) = match self
                .reads
                .get(id)
                .filter(|read| app.current_binding(&read.binding, cx))
            {
                None => match app.limits_connection(id, cx) {
                    None => ("offline", "Offline"),
                    Some((daemon, _)) if daemon.info().identity().is_none() => {
                        ("identity", "Identity unavailable")
                    }
                    Some(_) => {
                        if let Some(original) = self.duplicate(id, machines, app, cx) {
                            notices.push((
                                format!("usage-alias-{id}"),
                                format!("{label}: Same home as {original}"),
                            ));
                            continue;
                        }
                        ("unavailable", "Original connection unavailable")
                    }
                },
                Some(read) => match &read.result {
                    None => ("loading", "Loading…"),
                    Some(Err(UsageError::Denied)) => ("denied", "Access denied"),
                    Some(Err(UsageError::Unsupported)) => ("unsupported", "Usage not supported"),
                    Some(Err(UsageError::Unavailable)) => ("unavailable", "Usage unavailable"),
                    Some(Ok(home)) if !report.include(home) => ("drift", "Different UTC range"),
                    Some(Ok(_)) => {
                        received += 1;
                        continue;
                    }
                },
            };
            missing = true;
            notices.push((format!("usage-{kind}-{id}"), format!("{label}: {status}")));
        }
        Overview {
            report,
            notices,
            received,
            missing,
        }
    }
}

impl RhoApp {
    fn change_usage(&mut self, cx: &mut Context<'_, Self>, change: impl FnOnce(&mut Usage)) {
        if let Some(visit) = &mut self.limits {
            change(&mut visit.usage);
            visit.usage.sync(&visit.readings, &self.machines, cx);
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(crate) fn usage_clock(&mut self, now: chrono::DateTime<Utc>) {
        self.limits.as_mut().expect("Limits open").usage.now = Some(now);
    }
}

impl Read {
    fn start(
        binding: &Rc<Binding>,
        generation: &Rc<()>,
        range: Range,
        cx: &mut Context<'_, RhoApp>,
    ) -> Self {
        let request = Rc::clone(binding);
        let generation = Rc::clone(generation);
        let task = cx.spawn(async move |app, cx| {
            let result = request.daemon.usage_history(range).await;
            let _ = app.update(cx, |app, cx| {
                if !app.current_binding(&request, cx) {
                    return;
                }
                let Some(batch) = app
                    .limits
                    .as_mut()
                    .and_then(|visit| visit.usage.batch.as_mut())
                else {
                    return;
                };
                if !Rc::ptr_eq(&generation, &batch.generation) {
                    return;
                }
                if let Some(read) = batch
                    .reads
                    .get_mut(&request.machine)
                    .filter(|read| Rc::ptr_eq(&request, &read.binding))
                {
                    read.result = Some(result);
                    cx.notify();
                }
            });
        });
        Self {
            binding: Rc::clone(binding),
            _task: task,
            result: None,
        }
    }
}
