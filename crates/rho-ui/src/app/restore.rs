//! A plain desktop launch may select one session, on the first listing of
//! its original connection. Never resolve it through a sidebar alias.

use gpui_kit::{AnyWindowHandle, App, Context, InteractiveElement, Window};
use rho_ui_core::{DaemonId, SessionListing};
use serde::{Deserialize, Serialize};

use super::{MachineId, Pane, RhoApp, SessionId, SessionKey};
use crate::store::Key;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    machine: String,
    daemon: DaemonId,
    session: String,
}

pub(super) struct Pending {
    pub(super) window: AnyWindowHandle,
    key: SessionKey,
    daemon: DaemonId,
    epoch: u64,
}

impl Pending {
    pub(super) fn load(app: &RhoApp, window: &Window) -> Option<Self> {
        if !app.launch.plain {
            return None;
        }
        let saved: Saved = serde_json::from_str(&app.db.get(Key::LastSession)?).ok()?;
        let machine = MachineId::from(saved.machine.as_str());
        let epoch = app.connection(&machine)?.epoch;
        Some(Self {
            window: window.window_handle(),
            key: SessionKey::new(machine, SessionId::from(saved.session.as_str())),
            daemon: saved.daemon,
            epoch,
        })
    }
}

impl RhoApp {
    /// The same address now serves another home. Free the row for an
    /// explicit open, without taking any of the user's input there.
    pub(super) fn retire_replaced_session(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(daemon) = self.daemon(machine) else {
            return;
        };
        let Some(old) = self
            .sessions
            .iter()
            .find(|open| open.id.machine == *machine && !open.accepts(daemon))
        else {
            return;
        };
        let id = old.id.clone();
        let shown = matches!(&self.pane, Pane::Session(view) if *view == old.view);
        let composer = old
            .view
            .update(cx, |view, cx| view.recover_composer(window, cx));
        self.forget_session(&id, window, cx);
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.forget_live(&id, cx));
        if let Some(composer) = composer {
            let draft = self.recover_upload(
                composer,
                super::Pick::NoProject(MachineId::local()),
                window,
                cx,
            );
            if shown {
                self.replace_pane(Pane::Draft(draft), window, cx);
            }
        }
    }

    pub(super) fn cancel_restore_on_input<E: InteractiveElement>(
        &self,
        root: E,
        cx: &Context<'_, Self>,
    ) -> E {
        if self.restore.is_none() {
            return root;
        }
        root.capture_any_mouse_down(cx.listener(|this, _, _, _| this.restore = None))
            .capture_key_down(cx.listener(|this, _, _, _| this.restore = None))
    }

    pub(super) fn remember_session(&self, cx: &App) {
        let Pane::Session(view) = &self.pane else {
            return;
        };
        let view = view.read(cx);
        if !view.can_remember() {
            return;
        }
        let Some(identity) = view.daemon().info().identity() else {
            self.db.remove(Key::LastSession);
            return;
        };
        let id = view.key();
        let saved = Saved {
            machine: id.machine.to_string(),
            daemon: identity.id.clone(),
            session: id.id.to_string(),
        };
        if let Ok(json) = serde_json::to_string(&saved) {
            self.db.set(Key::LastSession, &json);
        }
    }

    pub(super) fn listed_for_restore(
        &mut self,
        machine: &MachineId,
        list: Option<&SessionListing>,
    ) -> Option<Pending> {
        let pending = self
            .restore
            .take_if(|pending| pending.key.machine == *machine)?;
        let connection = self.connection(machine)?;
        let identity = connection.daemon.as_ref()?.info().identity()?;
        (pending.epoch == connection.epoch
            && pending.daemon == identity.id
            && connection.redial.is_none()
            && list?.sessions.iter().any(|row| row.id() == &pending.key.id))
        .then_some(pending)
    }

    pub(super) fn reopen(
        &mut self,
        pending: Pending,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !matches!(self.pane, Pane::Empty)
            || self.limits.is_some()
            || !self.focus_handle.is_focused(window)
        {
            return;
        }
        let id = pending.key;
        let Some(row) = self
            .sidebar
            .read(cx)
            .row(&id)
            .filter(|row| row.listed() && !row.only_heard() && row.subagent_of().is_none())
        else {
            return;
        };
        self.select_saved(
            id,
            row.cwd.clone(),
            (row.title.as_ref().map(super::SharedString::from), row.kind),
            super::Selection::Restore,
            window,
            cx,
        );
    }
}
