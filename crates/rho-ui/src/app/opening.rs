//! How a draft's session opens: a plain session, in the draft's directory
//! or a new worktree of it, or a session in no project, a lead or a
//! scratch session, in a folder made for it (see [`crate::no_project`]).
//! Each opens on the runtime its draft picked, with what the draft asks of
//! it ([`DraftView::open_with`]).
//! Each machine's scratch root, which tells the sessions in it, is learned
//! as a connection starts, if it is there, and whenever a scratch session
//! opens.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::{App, Context, Entity, Window};
use rho_ui_core::{
    Checkout, Daemon, DaemonError, OpenWith, Prompt, Session, SessionId, SessionSetup,
};

use super::{Connection, RhoApp};
use crate::{
    draft::{DraftSettings, DraftView, OpenFailed},
    machines::{MachineId, MachineStatus, Place, SessionKey},
    no_project::{Folder, FolderMaker, Root},
};

/// How [`Opening::open`] opens a session.
pub(super) enum Opening {
    /// A plain session, in the draft's directory checked out so, opened
    /// `with` its runtime and what the draft asks, whose tools reach
    /// `added_dirs` too: the other projects its draft picked.
    Plain {
        checkout: Checkout,
        with: OpenWith,
        added_dirs: Vec<PathBuf>,
    },
    /// A lead, in the folder `maker` makes in the leads root, or the one it
    /// continues, opened `with` as [`Self::Plain`] is, whose tools
    /// reach `added_dirs` too: the projects its draft picked.
    Lead {
        maker: FolderMaker,
        folder: Folder,
        with: OpenWith,
        added_dirs: Vec<PathBuf>,
    },
    /// A plain session in no project, in the checkout of the folder `maker`
    /// makes in the scratch root, opened `with` as [`Self::Plain`] is.
    Scratch {
        maker: FolderMaker,
        folder: Folder,
        with: OpenWith,
    },
}

impl Opening {
    /// Opens a session on `daemon` for a draft that works in `cwd`, and
    /// returns it with the directory it was opened in: `cwd` for a plain
    /// session, whose worktree its attach says, or the folder made for it.
    /// A folder its session didn't open in goes again.
    ///
    /// # Errors
    ///
    /// Says why, in the file system's, ssh's or the daemon's words, if the
    /// machine isn't connected, a folder can't be made, or the daemon won't
    /// open the session, as a rho without the lead agent won't open a lead,
    /// or one with a directory that no longer exists.
    pub(super) async fn open(
        &self,
        daemon: &Daemon,
        cwd: &Path,
    ) -> Result<(SessionSetup, PathBuf), OpenFailed> {
        let (dir, opened) = match self {
            Opening::Plain {
                checkout,
                with,
                added_dirs,
            } => {
                return daemon
                    .new_session(cwd, added_dirs, *checkout, with.clone())
                    .await
                    .map(|setup| (setup, cwd.to_path_buf()))
                    .map_err(OpenFailed::from);
            }
            Opening::Lead {
                maker,
                folder,
                with,
                added_dirs,
            } => {
                let dir = maker.make(folder).await?;
                let opened = daemon.new_lead(&dir, added_dirs, with.clone()).await;
                (dir, opened)
            }
            Opening::Scratch {
                maker,
                folder,
                with,
            } => {
                let dir = maker.make(folder).await?;
                let opened = daemon
                    .new_session(&dir, &[], Checkout::Local, with.clone())
                    .await;
                (dir, opened)
            }
        };
        match opened {
            Ok(setup) => Ok((setup, dir)),
            Err(error) => {
                self.unmake(&dir).await;
                Err(error.into())
            }
        }
    }

    /// Removes `dir`, the directory [`Self::open`] opened a session in, if
    /// that was a folder made for the session and it is still empty, as
    /// when its session didn't start, so a retry takes its name again. A
    /// root, a folder that was there and a plain session's directory stay.
    pub(super) async fn unmake(&self, dir: &Path) {
        match self {
            Opening::Lead {
                maker,
                folder: Folder::Named(_),
                ..
            }
            | Opening::Scratch {
                maker,
                folder: Folder::Named(_),
                ..
            } => maker.unmake(dir).await,
            Opening::Plain { .. } | Opening::Lead { .. } | Opening::Scratch { .. } => {}
        }
    }

    /// The scratch root, resolved, when [`Self::open`] opened a scratch
    /// session in `dir`: `dir` itself for a draft's, else its parent.
    fn scratch_root(&self, dir: &Path, style: crate::folders::PathStyle) -> Option<PathBuf> {
        match self {
            Opening::Scratch {
                folder: Folder::Root,
                ..
            } => Some(dir.to_owned()),
            Opening::Scratch { .. } => style.parent(dir),
            Opening::Plain { .. } | Opening::Lead { .. } => None,
        }
    }
}

impl RhoApp {
    /// How `draft`'s session opens: with no `first` message, the session
    /// the draft holds, in its directory or, in no project, its root; with
    /// one, a session of its own, in a new worktree or, in no project, a
    /// folder named from it, or for a lead that continues another, that
    /// lead's.
    pub(super) fn opening(&self, draft: &DraftView, first: Option<&Prompt>, cx: &App) -> Opening {
        let with = draft.open_with(cx);
        let Some(root) = draft.no_project_root(cx) else {
            return Opening::Plain {
                checkout: match first {
                    None => Checkout::Local,
                    Some(_) => Checkout::NewWorktree,
                },
                with,
                added_dirs: draft.added_dirs(cx),
            };
        };
        let maker = self.folder_maker(root, &draft.cwd().machine, cx);
        let folder = first.map_or(Folder::Root, |first| match draft.continued_folder() {
            Some(folder) => Folder::Existing(folder.to_owned()),
            None => Folder::named_from(root, first.text()),
        });
        match root {
            // The lead takes its picks with its open, so its first turn
            // knows them; the draft's own session needs none.
            Root::Leads => Opening::Lead {
                maker,
                folder,
                with,
                added_dirs: first.map_or_default(|_| draft.added_dirs(cx)),
            },
            Root::Scratch => Opening::Scratch {
                maker,
                folder,
                with,
            },
        }
    }

    /// Takes the scratch root `opening` shows in `dir`, the directory it
    /// opened a session in on `machine`, so that session is in no project
    /// even if [`Self::find_scratch_root`] didn't find the root.
    pub(super) fn opened_in(
        &self,
        opening: &Opening,
        machine: &MachineId,
        dir: &Path,
        cx: &mut App,
    ) {
        let style = self.workspaces.read(cx).path_style(machine);
        if let Some(root) = opening.scratch_root(dir, style) {
            let root = Place::new(machine.clone(), root);
            self.workspaces
                .update(cx, |workspaces, cx| workspaces.set_scratch_root(root, cx));
        }
    }

    /// Finds `machine`'s scratch root and tells the workspaces where it
    /// is, so the sessions in it, from earlier runs, are in no project.
    /// It makes nothing: connecting writes nothing to the machine, and a
    /// root that isn't there holds no session. Best effort: until a scratch
    /// session opens there, a root that can't be read leaves them in their
    /// folders' projects.
    pub(super) fn find_scratch_root(&self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(epoch) = self.workspaces.read(cx).epoch(machine) else {
            return;
        };
        let maker = self.folder_maker(Root::Scratch, machine, cx);
        let (workspaces, machine) = (self.workspaces.clone(), machine.clone());
        cx.spawn(async move |_, cx| {
            let Ok(Some(root)) = maker.find_root().await else {
                return;
            };
            workspaces.update(cx, |workspaces, cx| {
                if workspaces.epoch(&machine) == Some(epoch) {
                    workspaces.set_scratch_root(Place::new(machine, root), cx);
                }
            });
        })
        .detach();
    }

    /// `machine`'s `root`, to make folders in.
    fn folder_maker(&self, root: Root, machine: &MachineId, cx: &App) -> FolderMaker {
        let host = self.workspaces.read(cx).host(machine);
        FolderMaker::new(root, host, self.workspaces.read(cx).path_style(machine))
    }
}

impl Connection {
    /// Session `id` in [`Self::starting`], if held there.
    pub(super) fn starting_mut(&mut self, id: &SessionId) -> Option<&mut Session> {
        self.starting.iter_mut().find(|held| held.id() == id)
    }

    /// Takes session `id` from [`Self::starting`], if held there.
    fn take_starting(&mut self, id: &SessionId) -> Option<Session> {
        let at = self.starting.iter().position(|held| held.id() == id)?;
        Some(self.starting.swap_remove(at))
    }
}

impl RhoApp {
    /// Opens the session for `draft` and follows it. The draft takes the
    /// session before the attach is sent, so the events that follow the
    /// attach always have somewhere to go. While its machine connects, the
    /// draft waits, and [`Self::connected`] opens it. While rho's settings
    /// are read there, it waits too: they say whether the session trusts its
    /// project's hooks, and whether it starts on an agent remembered there. A
    /// draft asleep needs none until it is shown ([`DraftView::wake`]).
    pub(super) fn open_draft_session(
        &mut self,
        draft: &Entity<DraftView>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if draft.read(cx).asleep() {
            return;
        }
        let (cwd, request) = draft.read(cx).request();
        let machine = cwd.machine.clone();
        let Some((daemon, epoch)) = self.ready(&machine) else {
            let machines = self.machines.read(cx);
            if machines.status(&machine) == Some(&MachineStatus::Connecting) {
                return;
            }
            let label = machines.label(&machine);
            draft.update(cx, |draft, cx| {
                draft.fail(format!("Not connected to {label}"), cx);
            });
            return;
        };
        let reading = self
            .rho_settings
            .update(cx, |settings, _| settings.reading(&machine));
        if let Some(read) = reading {
            let draft = draft.downgrade();
            cx.spawn_in(window, async move |this, cx| {
                let _ = read.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let waiting = draft.upgrade().filter(|draft| {
                        this.is_current(&machine, epoch) && draft.read(cx).awaits(request)
                    });
                    if let Some(draft) = waiting {
                        this.open_draft_session(&draft, window, cx);
                    }
                });
            })
            .detach();
            return;
        }
        draft.update(cx, |draft, cx| draft.settle_runtime(window, cx));
        let opening = self.opening(draft.read(cx), /*first*/ None, cx);
        let restored = draft.read(cx).restored_settings();
        let draft = draft.downgrade();
        // Read before the request goes: a change on its way reads as
        // outdated, and the draft opens another.
        let hook_trust = self.rho_settings.read(cx).hook_switch(&machine).trust();
        cx.spawn_in(window, async move |this, cx| {
            let opened = match opening.open(&daemon, &cwd.path).await {
                Ok((setup, dir)) => {
                    let mut session = Session::from_setup(setup);
                    if let Some(settings) = restored {
                        settings.give(&daemon, &mut session).await;
                    }
                    Ok((session, dir))
                }
                Err(error) => Err(error),
            };
            let opened = this.update_in(cx, |this, window, cx| {
                // A draft dropped meanwhile, or moved to another project,
                // leaves the session unfollowed, and the daemon discards one
                // that saved nothing.
                let draft = draft.upgrade().filter(|draft| {
                    this.is_current(&machine, epoch) && draft.read(cx).awaits(request)
                })?;
                match opened {
                    Ok((session, dir)) => {
                        this.opened_in(&opening, &machine, &dir, cx);
                        let id = SessionKey::new(machine.clone(), session.id().clone());
                        let daemon = daemon.clone();
                        let opened = (session, hook_trust);
                        draft.update(cx, |draft, cx| draft.open(daemon, opened, dir, window, cx));
                        Some(id)
                    }
                    Err(error) => {
                        draft.update(cx, |draft, cx| draft.refuse(error, window, cx));
                        None
                    }
                }
            });
            let Ok(Some(id)) = opened else {
                return;
            };
            let attached = daemon.attach(&id.id, None).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.attached(&daemon, epoch, &id, attached, window, cx);
            });
        })
        .detach();
    }

    /// Starts `draft`'s first message, `prompt`, in a session of its own,
    /// as [`Self::opening`] says: for a session's draft, in a new worktree
    /// of its directory, or in no project, in a scratch folder named from
    /// `prompt`; for a lead's, as a lead in a folder named so, reaching the
    /// projects its draft picked. Opens it, gives it `settings`, the draft
    /// session's own and its choice for the sessions it starts, follows it,
    /// then shows it and sends `prompt`. Until then the draft stays, with
    /// its own session, so a failure leaves it as it was: only a session
    /// that starts keeps its worktree, and a folder made for it goes again
    /// while it is empty.
    pub(super) fn start_in(
        &mut self,
        draft: &Entity<DraftView>,
        settings: Rc<DraftSettings>,
        prompt: Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let cwd = draft.read(cx).cwd().clone();
        let machine = cwd.machine.clone();
        let opening = self.opening(draft.read(cx), Some(&prompt), cx);
        let Some((daemon, epoch)) = self.ready(&machine) else {
            draft.update(cx, |draft, cx| {
                draft.launch_failed("Reconnect and send again.".to_owned(), window, cx);
            });
            return;
        };
        let draft = draft.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let opened = async {
                let (setup, dir) = opening.open(&daemon, &cwd.path).await?;
                let mut session = Session::from_setup(setup);
                let id = session.id().clone();
                // Nothing follows the session yet, so its events about these
                // changes go nowhere; the answers carry the settings.
                let attached = match settings.give(&daemon, &mut session).await {
                    Ok(()) => {
                        // Held first: the replay may beat the attach's answer.
                        // With no connection to hold it, there is none to use.
                        let held = this.update(cx, |this, _| {
                            if !this.is_current(&machine, epoch) {
                                return None;
                            }
                            let connection = this.connection_mut(&machine)?;
                            connection.starting.push(session);
                            Some(())
                        });
                        match held {
                            Ok(Some(())) => daemon.attach(&id, None).await,
                            Ok(None) | Err(_) => Err(DaemonError::Closed),
                        }
                    }
                    Err(error) => Err(error),
                };
                Ok::<_, OpenFailed>((id, dir, attached))
            }
            .await;
            let abandoned = this.update_in(cx, |this, window, cx| {
                let draft = draft
                    .upgrade()
                    .filter(|draft| {
                        this.is_current(&machine, epoch) && draft.read(cx).launching(&settings)
                    })
                    .filter(|draft| {
                        draft.update(cx, |draft, cx| draft.keep_launch(&prompt, window, cx))
                    });
                let opened = opened.map(|(id, dir, attached)| {
                    let held = this
                        .connection_mut(&machine)
                        .and_then(|connection| connection.take_starting(&id));
                    (held, id, dir, attached)
                });
                match (opened, draft) {
                    (Ok((Some(mut session), _, dir, Ok(attached))), Some(draft)) => {
                        this.opened_in(&opening, &machine, &dir, cx);
                        let cwd = Place::new(machine.clone(), attached.workspace());
                        session.attached(attached);
                        this.start_session(&draft, session, &cwd, prompt, window, cx);
                        None
                    }
                    (Ok((_, id, dir, attached)), draft) => {
                        // Not wanted, or not set up: unfollowed and unsaved,
                        // the daemon discards it, and its clean worktree.
                        let daemon = daemon.clone();
                        cx.spawn(async move |_, _| {
                            let _ = daemon.detach(&id).await;
                        })
                        .detach();
                        if let (Err(error), Some(draft)) = (attached, draft) {
                            draft.update(cx, |draft, cx| draft.launch_failed(error, window, cx));
                        }
                        Some(dir)
                    }
                    (Err(error), Some(draft)) => {
                        draft.update(cx, |draft, cx| draft.launch_failed(error, window, cx));
                        None
                    }
                    (Err(_), None) => None,
                }
            });
            // A folder made for a session that won't use it goes while it
            // is empty.
            if let Ok(Some(dir)) = abandoned {
                opening.unmake(&dir).await;
            }
        })
        .detach();
    }
}
