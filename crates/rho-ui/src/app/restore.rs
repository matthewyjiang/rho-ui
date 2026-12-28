//! A plain launch, as a page's always is, may select one session: a page as
//! its original connection opens, the desktop app on that connection's first
//! listing. Never resolve it through a sidebar alias.
//!
//! A page's address may ask for another one, as it loads or later.

use std::path::PathBuf;

use gpui_kit::{
    canvas, AnyWindowHandle, App, Context, DispatchPhase, InteractiveElement, KeyDownEvent,
    MouseDownEvent, ParentElement, Styled as _, Window,
};
use rho_ui_core::{DaemonId, SessionListing};
use serde::{Deserialize, Serialize};

use super::{
    MachineId, MachineStatus, Pane, RhoApp, SessionId, SessionKey, SessionLink, SessionsRead,
};
use crate::{failure, machines::KnownDaemons, store::Key, window_fit::Room};

const NOT_OPENED: &str = "Couldn't open the session";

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
    from: Source,
    cwd: Option<PathBuf>,
    /// Whether a press or a key drops it, so that it takes neither the page
    /// nor the keyboard from someone who went on meanwhile.
    yields: bool,
    /// The custom panel that asked for it and is to show there too.
    panel: Option<String>,
}

enum Source {
    /// It was on screen as the page went: it reopens on the daemon that had
    /// it, on this connection.
    LastRun(DaemonId, u64),
    /// The page's address asks for it: the next whole list opens it, or
    /// says that it isn't there.
    Link(SessionLink),
}

impl Saved {
    fn load(app: &RhoApp) -> Option<Self> {
        serde_json::from_str(&app.own.get(Key::LastSession)?).ok()
    }

    fn key(&self) -> SessionKey {
        let machine = MachineId::from(self.machine.as_str());
        SessionKey::new(machine, SessionId::from(self.session.as_str()))
    }
}

impl Pending {
    fn is_link(&self) -> bool {
        matches!(self.from, Source::Link(_))
    }

    fn is_in(&self, list: &SessionListing) -> bool {
        list.sessions.iter().any(|row| row.id() == &self.key.id)
    }

    pub(super) fn load(app: &RhoApp, window: &Window, cx: &mut App) -> Option<Self> {
        if !app.launch.plain {
            return None;
        }
        let saved = Saved::load(app)?;
        let key = saved.key();
        let epoch = app.connection(&key.machine)?.epoch;
        app.sidebar
            .update(cx, |sidebar, _| sidebar.watch_completion(key.clone()));
        Some(Self {
            window: window.window_handle(),
            key,
            from: Source::LastRun(saved.daemon, epoch),
            cwd: saved.cwd,
            yields: true,
            panel: None,
        })
    }
}

impl RhoApp {
    /// The session `link` names, on the machine rho-ui knows its daemon as.
    fn linked_session(link: &SessionLink, cx: &App) -> SessionKey {
        let machine = link.machine.as_deref().map_or_else(MachineId::local, |id| {
            let Ok(daemon) = DaemonId::new(id) else {
                return MachineId::from(id);
            };
            let known = KnownDaemons::all(cx)
                .into_iter()
                .find(|(_, known)| *known == daemon);
            known.map_or_else(|| MachineId::linked(&daemon), |(machine, _)| machine)
        });
        SessionKey::new(machine, link.session.clone())
    }

    /// Whether `link` names the last session on screen when the page went.
    pub(super) fn was_last(&self, link: &SessionLink, cx: &App) -> bool {
        Saved::load(self).is_some_and(|saved| saved.key() == Self::linked_session(link, cx))
    }

    /// Opens the session that the page's address names now, as its row
    /// does. One that isn't listed, as one just started, waits for its
    /// machine's next list, unless the user opens something else first.
    pub(crate) fn open_link(
        &mut self,
        link: Option<SessionLink>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(link) = link {
            let id = Self::linked_session(&link, cx);
            let listed = self.lists(&id, cx);
            let status = self.machines.read(cx).status(&id.machine).cloned();
            match status {
                Some(MachineStatus::Connecting | MachineStatus::Ready { .. }) if !listed => {
                    let machine = id.machine.clone();
                    self.restore = Some(Pending {
                        window: window.window_handle(),
                        key: id,
                        from: Source::Link(link),
                        cwd: None,
                        yields: false,
                        panel: None,
                    });
                    self.refresh_sessions(&machine, cx);
                    return;
                }
                Some(_) if !listed => {
                    self.not_connected(&id.machine, NOT_OPENED, window, cx);
                }
                Some(_) => self.go_to_session(Some(&id), window, cx),
                None => {
                    let why = "Rho UI doesn't have its machine: it may have been removed.";
                    failure::tell(NOT_OPENED, why, window, cx);
                }
            }
        }
        self.put_address_back(cx);
    }

    /// Whether the sidebar lists session `id` as its machine does.
    fn lists(&self, id: &SessionKey, cx: &App) -> bool {
        let row = self.sidebar.read(cx).row(id);
        row.is_some_and(|row| row.listed() && !row.only_heard())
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
                failure::tell(NOT_OPENED, why, window, cx);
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
        let key = SessionKey::new(id.clone(), session.clone());
        if !ready && !self.lists(&key, cx) {
            self.not_connected(&id, NOT_OPENED, window, cx);
            return;
        }
        let link = SessionLink {
            session: session.clone(),
            machine: (!id.is_local()).then(|| id.to_string()),
        };
        // What still opens after this is what this asked for.
        self.opening_bot = None;
        self.open_link(Some(link), window, cx);
        let waits = self.restore.as_mut();
        if let Some(waits) = waits.filter(|it| it.is_link() && it.key == key) {
            waits.yields = true;
            waits.panel = panel;
            cx.notify();
        } else {
            Self::bring_panel(key, panel, window, cx);
        }
    }

    /// Shows the custom `panel` beside session `key` once that is on screen,
    /// which a bot's is only later, where there is room for both.
    pub(super) fn bring_panel(
        key: SessionKey,
        panel: Option<String>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(panel) = panel.filter(|_| Room::of(window) == Room::Sides) else {
            return;
        };
        // After the sidebar's event, which opens it.
        cx.defer_in(window, move |this, window, cx| {
            if matches!(&this.pane, Pane::Session(view) if view.read(cx).key() == key) {
                this.panel
                    .update(cx, |tabs, cx| tabs.pick_panel(&panel, window, cx));
            } else if let Some(opening) = &mut this.opening_bot {
                opening.panel = Some(panel);
            }
        });
    }

    /// Opens the session a link waits for if the first `page` of `machine`'s
    /// list has it: the rest of a long list can take a minute.
    pub(super) fn open_link_on(
        &mut self,
        machine: &MachineId,
        page: &SessionListing,
        cx: &mut Context<'_, Self>,
    ) {
        let found = self
            .restore
            .take_if(|it| it.is_link() && it.key.machine == *machine && it.is_in(page));
        if let Some(pending) = found {
            let app = cx.entity();
            cx.defer(move |cx| {
                let _ = pending.window.update(cx, |_, window, cx| {
                    app.update(cx, |app, cx| app.reopen(pending, window, cx));
                });
            });
        }
    }

    /// `machine` couldn't be reached: a link that waits for its list says
    /// so, and no longer waits.
    pub(super) fn link_failed(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let waited = self
            .restore
            .take_if(|it| it.is_link() && it.key.machine == *machine);
        if waited.is_some() {
            self.not_connected(machine, NOT_OPENED, window, cx);
            self.put_address_back(cx);
        }
    }

    /// Has the address name what is on screen after a link. With nothing
    /// there it keeps the link, for a reload to try again.
    fn put_address_back(&self, cx: &App) {
        if !matches!(self.pane, Pane::Empty) {
            self.show_address(cx);
        }
    }

    /// Has the page's address name the session on screen: for a subagent's,
    /// the one it is nested in, as the list holds no subagent.
    pub(super) fn show_address(&self, cx: &App) {
        let Some(tab) = &self.launch.tab else {
            return;
        };
        let shown = match &self.pane {
            Pane::Session(view) => {
                let SessionKey { machine, id } = view.read(cx).root_id(cx);
                let daemon = || KnownDaemons::of(&machine, cx).map(|daemon| daemon.to_string());
                Some(SessionLink {
                    session: id,
                    machine: (!machine.is_local())
                        .then(|| daemon().unwrap_or_else(|| machine.to_string())),
                })
            }
            Pane::Empty | Pane::Draft(_) => None,
        };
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
        let Some(waits) = self.restore.as_ref().filter(|it| it.yields) else {
            return root;
        };
        // A second click, or a key held down, belongs to the first, which may
        // have asked for it.
        let pressed = cx.listener(|this, press: &MouseDownEvent, _, _| {
            if press.click_count < 2 {
                this.drop_restore();
            }
        });
        let root = if waits.is_link() {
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
        root.capture_key_down(cx.listener(|this, key: &KeyDownEvent, _, _| {
            if !key.is_held {
                this.drop_restore();
            }
        }))
    }

    /// The user goes on: what waits to open no longer does, but for what a
    /// page's address asks for.
    pub(super) fn drop_restore(&mut self) {
        self.restore.take_if(|it| it.yields);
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
        let Source::LastRun(daemon, epoch) = &pending.from else {
            return None;
        };
        (*epoch == connection.epoch && *daemon == identity.id && connection.redial.is_none())
            .then_some(pending)
    }

    pub(super) fn listed_for_restore(
        &mut self,
        machine: &MachineId,
        list: Option<&SessionListing>,
    ) -> Option<Pending> {
        let lists = |pending: &Pending| list.is_some_and(|list| pending.is_in(list));
        if self.restore.as_ref().is_some_and(Pending::is_link) {
            // A list from before it was asked for may lack it.
            let outdated = self
                .connection(machine)
                .is_some_and(|it| it.sessions_read == SessionsRead::Outdated);
            return self.restore.take_if(|pending| {
                pending.key.machine == *machine && (lists(pending) || list.is_some() && !outdated)
            });
        }
        self.take_restore(machine).filter(lists)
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
                from: Source::LastRun(identity.id.clone(), attempt.epoch),
                cwd: None,
                yields: true,
                panel: None,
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
        if let Source::Link(link) = &pending.from {
            // Another daemon may answer there now than the link names.
            if Self::linked_session(link, cx) == pending.key {
                self.go_to_session(Some(&pending.key), window, cx);
                self.put_address_back(cx);
                Self::bring_panel(pending.key, pending.panel, window, cx);
            } else {
                self.open_link(Some(link.clone()), window, cx);
            }
            return;
        }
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
