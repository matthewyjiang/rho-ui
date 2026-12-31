//! One visit to Limits. The session or draft remains alive behind it, but is
//! not on screen for marking messages seen. The visit owns all reads.

mod subscriptions;
mod usage;
mod view;

use std::{collections::HashMap, rc::Rc};

use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Context, FocusHandle, Subscription, Task, Window};
use rho_ui_core::{Daemon, LimitsError, ProviderLimit};

use super::{MachineId, Pane, RhoApp};
use crate::keys;

pub(super) struct Limits {
    usage: usage::Usage,
    filter: Option<MachineId>,
    previous_focus: Option<FocusHandle>,
    /// Whether what the user typed as it opened went in a message.
    on_message: bool,
    readings: HashMap<MachineId, Reading>,
    _subscriptions: [Subscription; 2],
}

struct Reading {
    binding: Rc<Binding>,
    state: State,
}

// A new snapshot gets a fresh binding even when revisiting the same connection.
struct Binding {
    machine: MachineId,
    daemon: Daemon,
    epoch: u64,
    credentials: Option<u64>,
}

enum State {
    Loading { _task: Task<()> },
    Failed(LimitsError),
    Ready(Vec<Source>),
}

struct Source {
    subscriptions: Option<subscriptions::Summary>,
    instance: u64,
    row: Rc<ProviderLimit>,
    refresh: Option<Task<()>>,
}

impl Source {
    fn new(row: ProviderLimit) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        // Kit holds a press by element ID. Even a replacement at the same
        // index must not inherit a click begun on an older reading.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            subscriptions: row
                .sample()
                .and_then(|sample| subscriptions::Summary::new(&sample.windows)),
            instance: NEXT.fetch_add(1, Ordering::Relaxed),
            row: Rc::new(row),
            refresh: None,
        }
    }
}

impl Limits {
    fn includes(&self, machine: &MachineId) -> bool {
        self.filter.as_ref().is_none_or(|id| id == machine)
    }
}

impl RhoApp {
    pub(super) fn open_limits(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.uncover(window, cx);
        self.opening_bot = None;
        if self.limits.is_some() {
            return;
        }
        self.leave_session(cx);
        let on_message = match &self.pane {
            Pane::Session(view) => view.read(cx).on_message(window, cx),
            Pane::Draft(view) => view.read(cx).on_message(window, cx),
            Pane::Empty => false,
        };
        self.limits = Some(Limits {
            usage: usage::Usage::default(),
            filter: None,
            previous_focus: window.focused(cx),
            on_message,
            readings: HashMap::new(),
            _subscriptions: [
                cx.observe(&self.machines, |this, _, cx| this.sync_limits(cx)),
                cx.observe(&self.auths, |this, _, cx| this.sync_limits(cx)),
            ],
        });
        self.sidebar.update(cx, super::SidebarView::show_limits);
        window.focus(&self.focus_handle, cx);
        self.sync_limits(cx);
    }

    pub(super) fn close_limits(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(visit) = self.limits.take() else {
            return;
        };
        let active = match &self.pane {
            Pane::Session(view) => view.read(cx).visible_root(cx),
            Pane::Empty | Pane::Draft(_) => None,
        };
        self.sidebar.update(cx, |sidebar, cx| {
            sidebar.set_visible(active.as_ref(), cx);
        });
        if let Some(previous) = visit
            .previous_focus
            .filter(|_| !window.has_active_dialog(cx) && !keys::raises_keyboard(window, cx))
        {
            // The returning pane's fields rejoin the focus tree on the next draw.
            window.focus(&previous, cx);
        } else if keys::raises_keyboard(window, cx) && !visit.on_message {
            // It may have been a key, whose rest must reach nothing.
            self.focus_pane_view(window, cx);
        } else {
            self.focus_pane(window, cx);
        }
        cx.notify();
    }

    pub(super) fn invalidate_limits(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if let Some(limits) = &mut self.limits {
            limits.readings.remove(machine);
            self.sync_limits(cx);
        }
    }

    fn limits_connection(&self, machine: &MachineId, cx: &App) -> Option<(Daemon, u64)> {
        if self.machines.read(cx).outage(machine).is_some()
            || self.auths.read(cx).changing_credentials(machine)
        {
            return None;
        }
        self.ready(machine)
    }

    fn sync_limits(&mut self, cx: &mut Context<'_, Self>) {
        let Some(mut limits) = self.limits.take() else {
            return;
        };
        let machines = self.machines.read(cx);
        if limits
            .filter
            .as_ref()
            .is_some_and(|id| machines.get(id).is_none())
        {
            limits.filter = None;
        }
        limits
            .readings
            .retain(|_, reading| self.current_binding(&reading.binding, cx));
        for connection in &self.connections {
            let id = &connection.machine;
            if limits.readings.contains_key(id) {
                continue;
            }
            let Some((daemon, epoch)) = self.limits_connection(id, cx) else {
                continue;
            };
            let binding = Rc::new(Binding {
                machine: id.clone(),
                daemon,
                epoch,
                credentials: self.auths.read(cx).credential_revision(id),
            });
            let request = Rc::clone(&binding);
            let task = cx.spawn(async move |this, cx| {
                let result = request.daemon.provider_limits().await;
                let _ = this.update(cx, |this, cx| {
                    let Some(state) = this.current_reading(&request, cx) else {
                        return;
                    };
                    // What was last read shows at once; opening the page asks
                    // each provider for what is left now.
                    *state = match result {
                        Ok(rows) => State::Ready(
                            rows.into_iter()
                                .map(|row| {
                                    let mut source = Source::new(row);
                                    if source.row.can_refresh() {
                                        source.start_refresh(&request, cx);
                                    }
                                    source
                                })
                                .collect(),
                        ),
                        Err(error) => State::Failed(error),
                    };
                    cx.notify();
                });
            });
            limits.readings.insert(
                id.clone(),
                Reading {
                    binding,
                    state: State::Loading { _task: task },
                },
            );
        }
        limits.usage.sync(&limits.readings, &self.machines, cx);
        self.limits = Some(limits);
        cx.notify();
    }

    fn current_binding(&self, binding: &Binding, cx: &App) -> bool {
        self.limits_connection(&binding.machine, cx)
            .is_some_and(|(daemon, epoch)| {
                epoch == binding.epoch
                    && daemon.is_same_connection(&binding.daemon)
                    && self.auths.read(cx).credential_revision(&binding.machine)
                        == binding.credentials
            })
    }

    fn current_reading(&mut self, binding: &Rc<Binding>, cx: &App) -> Option<&mut State> {
        if !self.current_binding(binding, cx) {
            return None;
        }
        let reading = self.limits.as_mut()?.readings.get_mut(&binding.machine)?;
        Rc::ptr_eq(binding, &reading.binding).then_some(&mut reading.state)
    }

    // None while a machine of the current filter is busy.
    fn refresh_targets(&self, visit: &Limits, cx: &App) -> Option<Vec<u64>> {
        let mut targets = Vec::new();
        for machine in self.machines.read(cx).iter() {
            if !visit.includes(&machine.id) {
                continue;
            }
            let Some(reading) = visit.readings.get(&machine.id) else {
                continue;
            };
            let State::Ready(sources) = &reading.state else {
                continue;
            };
            if sources.iter().any(|s| s.refresh.is_some()) {
                return None;
            }
            if self.current_binding(&reading.binding, cx) {
                targets.extend(
                    sources
                        .iter()
                        .filter(|s| s.row.can_refresh())
                        .map(|s| s.instance),
                );
            }
        }
        Some(targets)
    }

    fn refresh_limits(&mut self, pressed: &[u64], cx: &mut Context<'_, Self>) {
        let Some(visit) = &self.limits else { return };
        if pressed.is_empty() || self.refresh_targets(visit, cx).as_deref() != Some(pressed) {
            return;
        }
        let Some(visit) = &mut self.limits else {
            return;
        };
        for reading in visit.readings.values_mut() {
            let State::Ready(sources) = &mut reading.state else {
                continue;
            };
            for source in sources.iter_mut().filter(|s| pressed.contains(&s.instance)) {
                source.start_refresh(&reading.binding, cx);
            }
        }
        cx.notify();
    }
}

impl Source {
    fn start_refresh(&mut self, binding: &Rc<Binding>, cx: &mut Context<'_, RhoApp>) {
        let binding = Rc::clone(binding);
        let row = Rc::clone(&self.row);
        self.refresh = Some(cx.spawn(async move |this, cx| {
            let answer = row.refresh().await;
            let _ = this.update(cx, |this, cx| {
                let Some(state) = this.current_reading(&binding, cx) else {
                    return;
                };
                let State::Ready(sources) = state else {
                    return;
                };
                let Some(index) = sources.iter().position(|s| Rc::ptr_eq(&s.row, &row)) else {
                    return;
                };
                match answer {
                    Ok(Some(next)) => sources[index] = Source::new(next),
                    Ok(None) => {
                        sources.remove(index);
                    }
                    // One provider's trouble says nothing of the others.
                    Err(LimitsError::Unavailable) => {
                        sources[index] = Source::new(row.unavailable());
                    }
                    Err(error @ (LimitsError::Unsupported | LimitsError::Denied)) => {
                        *state = State::Failed(error);
                    }
                }
                cx.notify();
            });
        }));
    }
}
