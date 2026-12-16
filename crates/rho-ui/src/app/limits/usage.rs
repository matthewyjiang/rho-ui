//! Historical reads belong to one open tab and one completed UTC grid.
//! Changing metric or filter is local; switching tabs drops the cohort.

mod chart;
mod view;

use std::{collections::HashMap, rc::Rc};

use chrono::{DateTime, Utc};
use gpui_kit::{App, Context, SharedString};
use rho_ui_core::{
    usage::{Grid, Metric, Range, Report},
    DaemonId, LimitsError,
};

use super::{Binding, MachineId, Reading, RhoApp};
use crate::machines::Machines;

#[derive(Default)]
pub(super) struct Usage {
    range: Range,
    metric: Metric,
    machine: Option<MachineId>,
    provider: Option<&'static str>,
    batch: Option<Batch>,
    now: Option<DateTime<Utc>>,
}

struct Batch {
    grid: Grid,
    routes: HashMap<DaemonId, MachineId>,
    reads: HashMap<MachineId, Read>,
}

struct Read {
    binding: Rc<Binding>,
    ticket: Rc<()>,
    result: Option<Result<Report, LimitsError>>,
}

impl Usage {
    fn open(&mut self, range: Range) {
        self.range = range;
        self.batch = Some(Batch {
            grid: range.ending_at(self.now.unwrap_or_else(Utc::now)),
            routes: HashMap::new(),
            reads: HashMap::new(),
        });
    }

    pub(super) fn sync(&mut self, bindings: &HashMap<MachineId, Reading>, machines: &Machines) {
        let Some(batch) = &mut self.batch else {
            return;
        };
        batch.reads.retain(|id, read| {
            bindings
                .get(id)
                .is_some_and(|r| Rc::ptr_eq(&r.binding, &read.binding))
                && machines.get(id).is_some()
        });
        for machine in machines.iter() {
            let id = &machine.id;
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
                batch.reads.entry(id.clone()).or_insert_with(|| Read {
                    binding: Rc::clone(&reading.binding),
                    ticket: Rc::new(()),
                    result: None,
                });
            }
        }
    }
}

struct Overview {
    report: Report,
    notices: Vec<String>,
    received: usize,
    missing: bool,
}

impl Batch {
    // The pinned machine may have reconnected to a different home. Its old
    // reservation still prevents fallback but no longer implies coverage.
    fn represented(&self, daemon: &rho_ui_core::Daemon, app: &RhoApp, cx: &App) -> bool {
        let Some(home) = daemon.info().identity() else {
            return false;
        };
        self.routes
            .get(&home.id)
            .and_then(|id| self.reads.get(id))
            .is_some_and(|read| {
                app.current_binding(&read.binding, cx)
                    && read
                        .binding
                        .daemon
                        .info()
                        .identity()
                        .is_some_and(|current| current.id == home.id)
            })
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
            let status = match self
                .reads
                .get(id)
                .filter(|read| app.current_binding(&read.binding, cx))
            {
                None => match app.limits_connection(id, cx) {
                    None => "Offline",
                    Some((daemon, _)) if daemon.info().identity().is_none() => {
                        "Identity unavailable"
                    }
                    Some((daemon, _)) if self.represented(&daemon, app, cx) => {
                        notices.push(format!("{label}: Duplicate connection"));
                        continue;
                    }
                    Some(_) => "Original connection unavailable",
                },
                Some(read) => match &read.result {
                    None => "Loading…",
                    Some(Err(LimitsError::Denied)) => "Access denied",
                    Some(Err(LimitsError::Unsupported)) => "Usage not supported",
                    Some(Err(LimitsError::Unavailable)) => "Usage unavailable",
                    Some(Ok(home)) if !report.include(home) => "Different UTC range",
                    Some(Ok(_)) => {
                        received += 1;
                        continue;
                    }
                },
            };
            missing = true;
            notices.push(format!("{label}: {status}"));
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
            visit.usage.sync(&visit.readings, self.machines.read(cx));
            cx.notify();
        }
    }

    pub(crate) fn usage_clock(&mut self, now: DateTime<Utc>) {
        self.limits.as_mut().expect("Limits open").usage.now = Some(now);
    }

    pub(crate) fn usage_request(&self, id: &MachineId) -> Option<Rc<()>> {
        let read = self.limits.as_ref()?.usage.batch.as_ref()?.reads.get(id)?;
        read.result.is_none().then(|| Rc::clone(&read.ticket))
    }

    pub(crate) fn usage_reply(
        &mut self,
        ticket: &Rc<()>,
        result: Result<Report, LimitsError>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(batch) = self
            .limits
            .as_ref()
            .and_then(|visit| visit.usage.batch.as_ref())
        else {
            return;
        };
        let Some(read) = batch
            .reads
            .values()
            .find(|read| Rc::ptr_eq(ticket, &read.ticket))
        else {
            return;
        };
        if read.result.is_some() || !self.current_binding(&read.binding, cx) {
            return;
        }
        self.change_usage(cx, |usage| {
            if let Some(batch) = &mut usage.batch {
                if let Some(read) = batch
                    .reads
                    .values_mut()
                    .find(|read| Rc::ptr_eq(ticket, &read.ticket))
                {
                    read.result = Some(result);
                }
            }
        });
    }
}
