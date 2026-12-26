//! A plain launch, as a page's always is, may select one session: a page as
//! its original connection opens, the desktop app on that connection's first
//! listing. Never resolve it through a sidebar alias.

use std::path::PathBuf;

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
    /// Where it works, for a view before the list. Only a page keeps it: the
    /// desktop app only observes, and unless its jobs come before the replay
    /// ends, a turn the replay shows stays Done.
    cwd: Option<PathBuf>,
}

pub(super) struct Pending {
    pub(super) window: AnyWindowHandle,
    key: SessionKey,
    daemon: DaemonId,
    epoch: u64,
    cwd: Option<PathBuf>,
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
            cwd: saved.cwd,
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
        let (id, old) = (old.id.clone(), old.view.clone());
        self.save_unsent(cx);
        let family: Vec<_> = self
            .sessions
            .iter()
            .filter(|open| open.view == old || open.view.read(cx).descends_from(&old, cx))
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
            self.unsent.kept.remove_message(typed_in);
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
            cwd: (self.launch.tab.is_some()).then(|| view.cwd().path.clone()),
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

    /// Takes the session waiting for `machine`, if it is still on the
    /// connection the app began with, to the daemon that had it.
    fn take_restore(&mut self, machine: &MachineId) -> Option<Pending> {
        let pending = self
            .restore
            .take_if(|pending| pending.key.machine == *machine)?;
        let connection = self.connection(machine)?;
        let identity = connection.daemon.as_ref()?.info().identity()?;
        (pending.epoch == connection.epoch
            && pending.daemon == identity.id
            && connection.redial.is_none())
        .then_some(pending)
    }

    pub(super) fn listed_for_restore(
        &mut self,
        machine: &MachineId,
        list: Option<&SessionListing>,
    ) -> Option<Pending> {
        self.take_restore(machine).filter(|pending| {
            list.is_some_and(|list| list.sessions.iter().any(|row| row.id() == &pending.key.id))
        })
    }

    /// Whether nothing else was opened, or has the keyboard.
    fn has_room_to_reopen(&self, window: &Window) -> bool {
        matches!(self.pane, Pane::Empty)
            && self.limits.is_none()
            && self.focus_handle.is_focused(window)
    }

    /// Opens a page's session as `machine` connects: a big store's list
    /// takes seconds. The daemon's answer has its title and agent, or
    /// refuses it ([`Self::reopen_refused`]).
    pub(super) fn reopen_unlisted(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(cwd) = (self.restore.as_ref()).and_then(|pending| pending.cwd.clone()) else {
            return;
        };
        let Some(pending) = self.take_restore(machine) else {
            return;
        };
        if self.has_room_to_reopen(window) {
            let unknown = (None, super::Kind::Session);
            let selection = super::Selection::Rejoin;
            self.select_saved(pending.key, cwd, unknown, selection, window, cx);
        }
    }

    /// Closes the session [`Self::reopen_unlisted`] opened, as its daemon
    /// refused it with `error`. Unless it is deleted, the next list decides
    /// as for the desktop app: a session it leaves out, as one whose folder
    /// is gone, stays closed, and any other opens and says why it can't.
    pub(super) fn reopen_refused(
        &mut self,
        attempt: &super::FollowAttempt,
        daemon: &super::Daemon,
        error: &super::DaemonError,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let key = attempt.id.clone();
        let shown = matches!(&self.pane, Pane::Session(view) if view.read(cx).key() == key);
        self.forget_session(&key, window, cx);
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.remove(&key, cx));
        let machine = key.machine.clone();
        if let Some(identity) = daemon
            .info()
            .identity()
            .filter(|_| shown && !matches!(error, super::DaemonError::SessionMissing(_)))
        {
            self.restore = Some(Pending {
                window: window.window_handle(),
                key,
                daemon: identity.id.clone(),
                epoch: attempt.epoch,
                cwd: None,
            });
        }
        self.refresh_sessions(&machine, cx);
    }

    pub(super) fn reopen(
        &mut self,
        pending: Pending,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.has_room_to_reopen(window) {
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
        let in_channel = self.sidebar.read(cx).list().bot_channel(&id).is_some();
        self.select_saved(
            id,
            row.cwd.clone(),
            (row.title.as_ref().map(super::SharedString::from), row.kind),
            // A tab goes on in it, as after a lost connection, even one the
            // browser dropped and opened again. The desktop app starts
            // nothing by itself, but a bot answers in its channel anyway, and
            // no message sent here would join it.
            if self.launch.tab.is_some() || in_channel {
                super::Selection::Join
            } else {
                super::Selection::Replay
            },
            window,
            cx,
        );
    }
}
