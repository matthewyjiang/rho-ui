//! A plain launch, as a page's always is, may select one session, on the
//! first listing of its original connection, or before it on the remembered
//! one, whose daemon then says if the session is gone. Never resolve it
//! through a sidebar alias.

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
    pub(super) fn load(app: &RhoApp, window: &Window, cx: &mut App) -> Option<Self> {
        if !app.launch.plain {
            return None;
        }
        let saved: Saved = serde_json::from_str(&app.own.get(Key::LastSession)?).ok()?;
        let machine = MachineId::from(saved.machine.as_str());
        let epoch = app.connection(&machine)?.epoch;
        let key = SessionKey::new(machine, SessionId::from(saved.session.as_str()));
        app.sidebar
            .update(cx, |sidebar, _| sidebar.watch_completion(key.clone()));
        Some(Self {
            window: window.window_handle(),
            key,
            daemon: saved.daemon,
            epoch,
        })
    }
}

impl RhoApp {
    /// The address changed, or now serves another home. Recover exactly
    /// the family that forgetting the restored session will drop.
    pub(super) fn retire_restored(
        &mut self,
        machine: &MachineId,
        replacement: Option<&super::Daemon>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(old) = self.sessions.iter().find(|open| {
            open.id.machine == *machine
                && open.restored_from.is_some()
                && replacement.is_none_or(|daemon| !open.accepts(daemon))
        }) else {
            return;
        };
        let id = old.id.clone();
        let family: Vec<_> = self
            .sessions
            .iter()
            .filter(|open| open.view == old.view || open.view.read(cx).descends_from(&old.view, cx))
            .map(|open| open.view.clone())
            .collect();
        // Return unsent side questions before taking their parent's composer.
        for view in family.iter().rev() {
            view.update(cx, |view, cx| view.retire(window, cx));
        }
        let mut shown = None;
        let mut moved = Vec::new();
        for view in &family {
            let Some(composer) = view.update(cx, |view, cx| view.recover_composer(window, cx))
            else {
                continue;
            };
            moved.push(view.read(cx).key());
            let draft = self.recover_upload(
                composer,
                super::Pick::NoProject(MachineId::local()),
                window,
                cx,
            );
            if matches!(&self.pane, Pane::Session(active) if active == view) {
                shown = Some((draft, view.read(cx).on_message(window, cx)));
            }
        }
        self.forget_session(&id, window, cx);
        // Once dropped: a save while a session is open keeps its message.
        for typed_in in &moved {
            self.forget_unsent(typed_in);
        }
        self.panel.update(cx, |panel, _| panel.retire(&family));
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.forget_live(&id, cx));
        match shown {
            Some((draft, true)) => self.replace_pane(Pane::Draft(draft), window, cx),
            Some((draft, false)) => self.replace_pane_quietly(Pane::Draft(draft), window, cx),
            None => {}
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
            self.own.remove(Key::LastSession);
            return;
        };
        let id = view.key();
        let saved = Saved {
            machine: id.machine.to_string(),
            daemon: identity.id.clone(),
            session: id.id.to_string(),
        };
        if let Ok(json) = serde_json::to_string(&saved) {
            self.own.set(Key::LastSession, &json);
        }
    }

    /// Has the draft on screen come back there when the page reloads. The
    /// desktop app only lists it in the sidebar.
    pub(super) fn remember_draft(&self) {
        if self.launch.tab.is_none() {
            return;
        }
        let shown = match &self.pane {
            Pane::Draft(view) => self.drafts.iter().find(|open| open.view == *view),
            Pane::Empty | Pane::Session(_) => None,
        };
        match shown {
            Some(open) => self.own.set(Key::LastDraft, open.id.as_str()),
            None => self.own.remove(Key::LastDraft),
        }
    }

    /// Shows the draft that was on screen when the page reloaded, if it had
    /// a message. Says whether it does.
    pub(super) fn reopen_draft(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        if self.launch.tab.is_none() {
            return false;
        }
        let last = self.own.get(Key::LastDraft);
        let shown = (self.drafts.iter())
            .find(|open| last.as_deref() == Some(open.id.as_str()))
            .map(|open| open.view.entity_id());
        if let Some(id) = shown {
            // Once the window has the app in it, for the dialogs and notices.
            cx.defer_in(window, move |this, window, cx| {
                this.open_draft(id, window, cx);
            });
        }
        shown.is_some()
    }

    /// Whether `list` has the session of `machine` waiting to reopen.
    pub(super) fn restores_from(&self, machine: &MachineId, list: &SessionListing) -> bool {
        self.restore.as_ref().is_some_and(|pending| {
            pending.key.machine == *machine
                && list.sessions.iter().any(|row| row.id() == &pending.key.id)
        })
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
        let key = id.clone();
        self.select_saved(
            id,
            row.cwd.clone(),
            (row.title.as_ref().map(super::SharedString::from), row.kind),
            // A tab goes on in it, as after a lost connection, even one the
            // browser dropped and opened again. The desktop app starts
            // nothing by itself.
            match self.launch.tab {
                Some(_) => super::Selection::Join,
                None => super::Selection::Replay,
            },
            window,
            cx,
        );
        if let Some(open) = self.sessions.iter_mut().find(|open| open.id == key) {
            open.reopened = true;
        }
    }
}
