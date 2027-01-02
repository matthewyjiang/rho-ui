//! Setting up `CLIProxyAPI`'s quota monitoring, from its row: a conversation
//! in the page, one step at a time. The page supplies the user's choices;
//! only the connection it began on can supply the next confirmation.

mod session;
mod steps;
mod view;
use session::Session;

use std::rc::Rc;

use futures::channel::oneshot::{channel, Sender};
use gpui_kit::{AppContext as _, AsyncWindowContext, Task};
use rho_ui_core::Daemon;

use super::*;

pub(crate) use steps::{Association, Availability, Coverage, Diagnosis, Inspection};
use view::{Form, Prompt};

/// Actions, not RPCs. A visit's adapter retains the opaque confirmations;
/// neither a credential nor a receipt belongs in the Settings model.
pub(crate) enum Intent {
    Inspect(Sender<Availability>),
    Destination(String, Sender<Result<(Inspection, String), Diagnosis>>),
    Test(String, Sender<Result<Coverage, Diagnosis>>),
    Enable(Sender<Result<bool, &'static str>>),
    #[cfg(test)]
    Discard,
}

/// Answers a visit's actions in place of the daemon.
#[cfg(test)]
pub(crate) type Dispatch = Rc<dyn Fn(Intent)>;
#[cfg(test)]
pub(crate) struct Mount(pub Dispatch);
#[cfg(test)]
impl gpui_kit::Global for Mount {}

/// The setup under way, for the models at `base`.
pub(super) struct Monitor {
    machine: MachineId,
    send: Rc<Session>,
    form: Option<Form>,
    _running: Task<()>,
}

#[derive(Clone)]
struct Visit {
    view: WeakEntity<SettingsView>,
    machine: MachineId,
    send: Rc<Session>,
}

impl SettingsView {
    /// Drops a setup whose page, machine or connection is gone.
    pub(super) fn sync_monitor(&mut self, machine: &MachineId, cx: &App) {
        let daemon = self.providers_daemon(machine, cx);
        let goes_on = |monitor: &mut Monitor| {
            monitor.machine == *machine
                && daemon.is_some_and(|daemon| daemon.is_same_connection(&monitor.send.daemon))
        };
        self.providers.monitor.take_if(|monitor| !goes_on(monitor));
    }

    /// Starts setting up the quotas of the models at `base`, unless that is
    /// under way.
    pub(super) fn set_up_monitor(
        &mut self,
        machine: &MachineId,
        base: String,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(daemon) = self.providers_daemon(machine, cx) else {
            return;
        };
        if self.providers.monitor.is_some() {
            return;
        }
        let visit = Visit {
            view: cx.entity().downgrade(),
            machine: machine.clone(),
            send: Rc::new(Session::new(daemon, cx)),
        };
        let send = Rc::clone(&visit.send);
        let running = cx.spawn_in(window, async move |this, cx| {
            visit.monitor(base, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.providers.monitor = None;
                cx.notify();
            });
        });
        self.providers.monitor = Some(Monitor {
            machine: machine.clone(),
            send,
            form: None,
            _running: running,
        });
        self.panel
            .update(cx, |panel, cx| panel.set_query("", window, cx));
        cx.notify();
    }
}

impl Visit {
    fn current<'a>(&self, this: &'a mut SettingsView, cx: &App) -> Option<&'a mut Monitor> {
        let daemon = this.providers_daemon(&self.machine, cx)?;
        if !daemon.is_same_connection(&self.send.daemon) {
            return None;
        }
        this.providers
            .monitor
            .as_mut()
            .filter(|monitor| Rc::ptr_eq(&monitor.send, &self.send))
    }

    // Navigation cancels the visit. An unanswered request on the current
    // connection instead supplies the step's explicit failure outcome.
    async fn request<T: 'static>(
        &self,
        cx: &mut AsyncWindowContext,
        label: &'static str,
        lost: T,
        request: impl FnOnce(Sender<T>) -> Intent,
    ) -> Option<T> {
        let (tx, rx) = channel();
        self.show(cx, |_, _| Form::busy(label))?;
        self.send.run(request(tx)).await;
        let result = rx.await.unwrap_or(lost);
        self.view
            .update(cx, |this, cx| self.current(this, cx).is_some())
            .ok()?
            .then_some(result)
    }

    /// Shows the step `form` makes, unless the visit is over.
    fn show(
        &self,
        cx: &mut AsyncWindowContext,
        form: impl FnOnce(&mut Window, &mut Context<'_, SettingsView>) -> Form,
    ) -> Option<()> {
        self.view
            .update_in(cx, |this, window, cx| {
                self.current(this, cx)?;
                this.panel
                    .update(cx, |panel, cx| panel.set_query("", window, cx));
                let form = form(window, cx);
                self.current(this, cx)?.form = Some(form);
                cx.notify();
                Some(())
            })
            .ok()
            .flatten()
    }

    async fn ask(&self, cx: &mut AsyncWindowContext, prompt: Prompt) -> Option<ChoiceMade> {
        let (tx, rx) = channel();
        self.show(cx, |window, cx| Form::new(prompt, tx, window, cx))?;
        let answer = rx.await.ok()?;
        if matches!(answer, ChoiceMade::Text(_)) {
            let _ = cx.update(|_, cx| crate::view_focus::secret_over(cx));
        }
        Some(answer)
    }

    async fn message(&self, cx: &mut AsyncWindowContext, text: &str) {
        self.ask(cx, Prompt::message(text)).await;
    }
}

enum ChoiceMade {
    Text(String),
    Next,
    Back,
}
