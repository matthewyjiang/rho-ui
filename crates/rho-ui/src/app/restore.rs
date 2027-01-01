//! A plain launch, as a page's always is, may select one session: a page as
//! its original connection opens, the desktop app on that connection's first
//! listing. Never resolve it through a sidebar alias.

use std::path::PathBuf;

use gpui_kit::{
    canvas, AnyWindowHandle, App, Context, DispatchPhase, InteractiveElement, KeyDownEvent,
    MouseDownEvent, ParentElement, Styled as _, Window,
};
use rho_ui_core::{DaemonId, SessionListing};
use serde::{Deserialize, Serialize};

use super::{MachineId, MachineStatus, Pane, RhoApp, SessionId, SessionKey, SessionsRead};
use crate::{failure, machines::KnownDaemons, store::Key, window_fit::Room};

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

/// What is to open once it can, until something else opens, or the user goes
/// on ([`RhoApp::drop_restore`]).
#[derive(Default)]
pub(super) struct Waits {
    /// The session last on screen, which a press or a key drops.
    pub(super) last: Option<Pending>,
    link: Option<Asked>,
}

/// A session asked for by a link, which its machine's list may still lack.
struct Asked {
    /// As the link names it: one of another machine may be on
    /// [`MachineId::linked`].
    link: SessionKey,
    /// The window and the custom panel that asked, rather than the page's
    /// address. The panel, if named, is to show there too.
    panel: Option<(AnyWindowHandle, Option<String>)>,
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

/// The session `link` names, on the machine that runs its daemon now.
fn linked(link: &SessionKey, cx: &App) -> SessionKey {
    let mut id = link.clone();
    if let Some(daemon) = link.machine.linked_daemon() {
        let mut known = KnownDaemons::all(cx).into_iter();
        if let Some((machine, _)) = known.find(|(_, known)| *known == daemon) {
            id.machine = machine;
        }
    }
    id
}

impl RhoApp {
    /// Opens session `link`, which the page's address names, once its
    /// machine's list has it, or says why not. The one that is to reopen as
    /// it was does so. An address without one drops the link before it.
    pub(crate) fn open_link(&mut self, link: Option<SessionKey>, cx: &mut Context<'_, Self>) {
        if let Some(link) = link {
            self.ask(Asked { link, panel: None }, cx);
        } else {
            self.restore.link = None;
            self.show_address(cx);
        }
    }

    fn ask(&mut self, asked: Asked, cx: &mut Context<'_, Self>) {
        let id = linked(&asked.link, cx);
        self.restore.last.take_if(|last| last.key != id);
        if self.restore.last.is_some() {
            return;
        }
        if !self.lists(&id, cx) {
            self.refresh_sessions(&id.machine, cx);
        }
        self.restore.link = Some(asked);
        self.open_asked(cx);
        // For [`Self::cancel_restore_on_input`].
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn pending_link(&self) -> Option<&SessionKey> {
        self.restore.link.as_ref().map(|asked| &asked.link)
    }

    /// Whether the sidebar lists session `id` as its machine does.
    fn lists(&self, id: &SessionKey, cx: &App) -> bool {
        let row = self.sidebar.read(cx).row(id);
        row.is_some_and(|row| row.listed() && !row.only_heard())
    }

    /// Opens the session asked for if it is listed, or says why not if no
    /// list of its machine is on its way.
    pub(super) fn open_asked(&mut self, cx: &mut Context<'_, Self>) {
        let Some(asked) = &self.restore.link else {
            return;
        };
        let id = linked(&asked.link, cx);
        let waits = match self.machines.read(cx).status(&id.machine) {
            Some(MachineStatus::Connecting) => true,
            // One follows a change being saved, and one refused.
            Some(MachineStatus::Ready { .. }) => {
                self.machines.read(cx).sessions_refused(&id.machine)
                    || self
                        .connection(&id.machine)
                        .is_some_and(|it| it.sessions_read != SessionsRead::Idle || it.saving > 0)
            }
            _ => false,
        };
        if waits && !self.lists(&id, cx) {
            return;
        }
        let Some(Asked { panel, .. }) = self.restore.link.take() else {
            return;
        };
        self.go_to_session(Some(&id), cx);
        if let Some((window, panel)) = panel {
            Self::bring_panel(id, panel, window, cx);
        }
        // With nothing on screen the link stays, for a reload.
        if !matches!(self.pane, Pane::Empty) {
            self.show_address(cx);
        }
    }

    /// Opens `session` of the machine Rho UI calls `machine`, or of this one,
    /// as [`Self::open_link`] does. It waits for a list only from a machine
    /// that is connected, and only until the user does something else.
    pub(super) fn open_named(
        &mut self,
        session: &SessionId,
        machine: Option<&str>,
        panel: Option<String>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let id = if let Some(name) = machine {
            let machines = self.machines.read(cx).iter();
            let called = machines.filter(|it| it.label == name);
            let called: Vec<_> = called.map(|it| it.id.clone()).collect();
            let [id] = called.as_slice() else {
                let why = if called.is_empty() {
                    format!("“{name}” isn't one of your machines in Rho UI.")
                } else {
                    format!("More than one of your machines is called “{name}”.")
                };
                failure::tell("Couldn't open the session", why, window, cx);
                return;
            };
            id.clone()
        } else {
            MachineId::local()
        };
        let ready = matches!(
            self.machines.read(cx).status(&id),
            Some(MachineStatus::Ready { .. })
        );
        let key = SessionKey::new(id, session.clone());
        if !ready && !self.lists(&key, cx) {
            self.go_to_session(Some(&key), cx);
            return;
        }
        // What still opens after this is what this asked for.
        self.opening_bot = None;
        let panel = Some((window.window_handle(), panel));
        self.ask(Asked { link: key, panel }, cx);
    }

    /// Shows the custom `panel` beside session `key` once that is on screen,
    /// which a bot's is only later, where there is room for both.
    pub(super) fn bring_panel(
        key: SessionKey,
        panel: Option<String>,
        window: AnyWindowHandle,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(panel) = panel else {
            return;
        };
        let app = cx.entity();
        // After the sidebar's event, which opens it.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                if Room::of(window) != Room::Sides {
                    return;
                }
                app.update(cx, |this, cx| {
                    if matches!(&this.pane, Pane::Session(view) if view.read(cx).key() == key) {
                        this.panel
                            .update(cx, |tabs, cx| tabs.pick_panel(&panel, window, cx));
                    } else if let Some(opening) = &mut this.opening_bot {
                        opening.panel = Some(panel);
                    }
                });
            });
        });
    }

    /// Has the page's address name the session on screen: for a subagent's,
    /// the one it is nested in, as the list may hold no subagent.
    pub(super) fn show_address(&self, cx: &App) {
        let Some(tab) = &self.launch.tab else {
            return;
        };
        let mut shown = match &self.pane {
            Pane::Session(view) => Some(view.read(cx).root_id(cx)),
            Pane::Empty | Pane::Draft(_) => None,
        };
        if let Some(id) = shown.as_mut().filter(|id| !id.machine.is_local()) {
            if let Some(daemon) = KnownDaemons::of(&id.machine, cx) {
                id.machine = MachineId::linked(&daemon);
            }
        }
        (tab.show)(shown);
    }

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

    pub(super) fn cancel_restore_on_input<E: InteractiveElement + ParentElement>(
        &self,
        root: E,
        cx: &Context<'_, Self>,
    ) -> E {
        let link = self.restore.link.is_some();
        if !link && self.restore.last.is_none() {
            return root;
        }
        // A second click, or a key held down, belongs to the first, which may
        // have asked for it.
        let pressed = cx.listener(|this, press: &MouseDownEvent, window, cx| {
            if press.click_count < 2 {
                this.drop_restore(window, cx);
                // The press may go into a field, once it gets there.
                if this.restore.link.is_some() {
                    cx.defer_in(window, |this, window, cx| this.drop_restore(window, cx));
                }
            }
        });
        let root = if link {
            // The root hears no press on what lies over it, such as a phone's
            // right panel or a custom panel's view, which may have asked.
            let hook = canvas(
                |_, _, _| (),
                |_, (), window, _| {
                    window.on_mouse_event(move |press, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            pressed(press, window, cx);
                        }
                    });
                },
            );
            root.child(hook.absolute().size_0())
        } else {
            root.capture_any_mouse_down(pressed)
        };
        root.capture_key_down(cx.listener(|this, key: &KeyDownEvent, window, cx| {
            if !key.is_held {
                this.drop_restore(window, cx);
            }
        }))
    }

    /// The user goes on: what waits to open no longer does, so that it takes
    /// neither the page nor the keyboard from them. A link stays while there
    /// is nothing to go on with, as in a page that loads by its address.
    pub(crate) fn drop_restore(&mut self, window: &Window, cx: &App) {
        self.restore.last = None;
        if self.has_room_to_reopen(window) || self.restore.link.take().is_none() {
            return;
        }
        // With nothing on screen the address keeps it, for a reload.
        if !matches!(self.pane, Pane::Empty) {
            self.show_address(cx);
        }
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
            .last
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
            && (self.focus_handle.is_focused(window) || self.over_focus.is_focused(window))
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
        let Some(cwd) = (self.restore.last.as_ref()).and_then(|pending| pending.cwd.clone()) else {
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
            self.restore.last = Some(Pending {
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
    }
}
