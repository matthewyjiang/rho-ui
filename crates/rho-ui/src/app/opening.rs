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

use gpui_kit::{App, Context, Entity, WeakEntity, Window};
use rho_ui_core::{
    folders::{Folder, FolderMaker, PathStyle, Root},
    Attached, Checkout, Daemon, DaemonError, HookTrust, OpenWith, Prompt, Session, SessionId,
    SessionUpdate,
};

use super::{Connection, RhoApp};
use crate::{
    draft::{DraftSettings, DraftView, Kept, OpenFailed},
    folders::{NoHost, ReadError},
    machines::{MachineId, MachineStatus, Place, SessionKey},
    workspaces::Workspaces,
};

/// How [`Opening::open`] opens a session.
enum Opening {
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
        maker: Result<FolderMaker, NoHost>,
        folder: Folder,
        with: OpenWith,
        added_dirs: Vec<PathBuf>,
    },
    /// A plain session in no project, in the checkout of the folder `maker`
    /// makes in the scratch root, opened `with` as [`Self::Plain`] is.
    Scratch {
        maker: Result<FolderMaker, NoHost>,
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
    async fn open(&self, daemon: &Daemon, cwd: &Path) -> Result<(Session, PathBuf), OpenFailed> {
        let (dir, opened) = match self {
            Opening::Plain {
                checkout,
                with,
                added_dirs,
            } => {
                return daemon
                    .new_session(cwd, added_dirs, *checkout, with.clone())
                    .await
                    .map(|setup| (Session::from_setup(setup), cwd.to_path_buf()))
                    .map_err(OpenFailed::from);
            }
            Opening::Lead {
                maker,
                folder,
                with,
                added_dirs,
            } => {
                let dir = make(maker, folder).await?;
                let opened = daemon.new_lead(&dir, added_dirs, with.clone()).await;
                (dir, opened)
            }
            Opening::Scratch {
                maker,
                folder,
                with,
            } => {
                let dir = make(maker, folder).await?;
                let opened = daemon
                    .new_session(&dir, &[], Checkout::Local, with.clone())
                    .await;
                (dir, opened)
            }
        };
        match opened {
            Ok(setup) => Ok((Session::from_setup(setup), dir)),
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
    async fn unmake(&self, dir: &Path) {
        match self {
            Opening::Lead {
                maker: Ok(maker),
                folder: Folder::Named(_),
                ..
            }
            | Opening::Scratch {
                maker: Ok(maker),
                folder: Folder::Named(_),
                ..
            } => maker.unmake(dir).await,
            Opening::Plain { .. } | Opening::Lead { .. } | Opening::Scratch { .. } => {}
        }
    }

    /// Takes the scratch root the opening shows in `dir`, the directory it
    /// opened a session in on `machine`, so that session is in no project
    /// even if [`RhoApp::find_scratch_root`] didn't find the root.
    fn remember(
        &self,
        workspaces: &Entity<Workspaces>,
        machine: &MachineId,
        dir: &Path,
        cx: &mut App,
    ) {
        let style = workspaces.read(cx).path_style(machine);
        if let Some(root) = self.scratch_root(dir, style) {
            let root = Place::new(machine.clone(), root);
            workspaces.update(cx, |workspaces, cx| workspaces.set_scratch_root(root, cx));
        }
    }

    /// The scratch root, resolved, when [`Self::open`] opened a scratch
    /// session in `dir`: `dir` itself for a draft's, else its parent.
    fn scratch_root(&self, dir: &Path, style: PathStyle) -> Option<PathBuf> {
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

/// Makes `folder` with `maker`, or says why its machine can't.
async fn make(maker: &Result<FolderMaker, NoHost>, folder: &Folder) -> Result<PathBuf, ReadError> {
    let maker = maker.as_ref().map_err(Clone::clone)?;
    Ok(maker.make(folder).await?)
}

impl RhoApp {
    /// How `draft`'s session opens: with no `first` message, the session
    /// the draft holds, in its directory or, in no project, its root; with
    /// one, a session of its own, in a new worktree or, in no project, a
    /// folder named from it, or for a lead that continues another, that
    /// lead's.
    fn opening(&self, draft: &DraftView, first: Option<&Prompt>, cx: &App) -> Opening {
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
        let Ok(maker) = self.folder_maker(Root::Scratch, machine, cx) else {
            return;
        };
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

    /// `machine`'s `root`, to make folders in, or why it can't be reached.
    fn folder_maker(
        &self,
        root: Root,
        machine: &MachineId,
        cx: &App,
    ) -> Result<FolderMaker, NoHost> {
        let workspaces = self.workspaces.read(cx);
        let style = workspaces.path_style(machine);
        Ok(FolderMaker::new(root, workspaces.host(machine)?, style))
    }
}

/// The connection receives replay events before the first attach answers.
/// Only the attempt that asked for the attach can take its session out.
#[derive(Default)]
pub(super) struct Starting(Vec<Session>);

impl Starting {
    fn held(&mut self, id: &SessionId) -> Option<&mut Session> {
        self.0.iter_mut().find(|held| held.id() == id)
    }

    pub(super) fn apply(&mut self, id: &SessionId, update: SessionUpdate) {
        if let Some(held) = self.held(id) {
            held.apply(update);
        }
    }

    pub(super) fn detached(&mut self, id: &SessionId) {
        if let Some(held) = self.held(id) {
            held.detached();
        }
    }

    fn take(&mut self, id: &SessionId) -> Option<Session> {
        let at = self.0.iter().position(|held| held.id() == id)?;
        Some(self.0.swap_remove(at))
    }
}

/// A draft can move, disappear, or reconnect while either its settings or
/// its new session are on the way.
struct DraftRequest {
    draft: WeakEntity<DraftView>,
    request: u64,
    epoch: u64,
}

impl DraftRequest {
    fn waiting(&self, connection: Option<&Connection>, cx: &App) -> Option<Entity<DraftView>> {
        let draft = self.draft.upgrade()?;
        (connection?.epoch == self.epoch && draft.read(cx).awaits(self.request)).then_some(draft)
    }
}

/// Inputs fixed before asking the daemon. A change in hook trust while the
/// request is out will make the draft open another session.
struct DraftOpen {
    pending: DraftRequest,
    cwd: Place,
    daemon: Daemon,
    opening: Opening,
    restored: Option<Kept>,
    hook_trust: Option<HookTrust>,
}

impl DraftOpen {
    async fn open(&self) -> Result<(Session, PathBuf), OpenFailed> {
        let (mut session, dir) = self.opening.open(&self.daemon, &self.cwd.path).await?;
        if let Some(settings) = &self.restored {
            settings.give(&self.daemon, &mut session).await;
        }
        Ok((session, dir))
    }

    /// Install before attaching, so even a replay that beats the answer
    /// reaches the draft. A stale session is left unfollowed and unsaved.
    fn install(
        &self,
        opened: Result<(Session, PathBuf), OpenFailed>,
        connection: Option<&Connection>,
        workspaces: &Entity<Workspaces>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<SessionKey> {
        let draft = self.pending.waiting(connection, cx)?;
        match opened {
            Ok((session, dir)) => {
                self.opening
                    .remember(workspaces, &self.cwd.machine, &dir, cx);
                let id = SessionKey::new(self.cwd.machine.clone(), session.id().clone());
                let opened = (session, self.hook_trust);
                draft.update(cx, |draft, cx| {
                    draft.open(self.daemon.clone(), opened, dir, window, cx);
                });
                Some(id)
            }
            Err(error) => {
                draft.update(cx, |draft, cx| draft.refuse(error, window, cx));
                None
            }
        }
    }
}

/// A first message that needs a fresh worktree or folder. Unlike a draft's
/// own session, this one must attach before it replaces the draft.
struct StartAttempt {
    draft: WeakEntity<DraftView>,
    settings: Rc<DraftSettings>,
    prompt: Prompt,
    cwd: Place,
    opening: Opening,
    daemon: Daemon,
    epoch: u64,
}

/// Even a refused attach leaves an open session to detach and, possibly,
/// an empty folder to remove.
struct Opened {
    id: SessionId,
    dir: PathBuf,
    attached: Result<Attached, DaemonError>,
}

struct Started {
    draft: Entity<DraftView>,
    session: Session,
    cwd: Place,
}

enum NotStarted {
    Refused,
    Abandoned(PathBuf),
}

impl StartAttempt {
    async fn open(&self, hold: impl FnOnce(Session) -> bool) -> Result<Opened, OpenFailed> {
        let (mut session, dir) = self.opening.open(&self.daemon, &self.cwd.path).await?;
        let id = session.id().clone();
        // Nothing follows the session yet. The answers carry the settings.
        let attached = match self.settings.give(&self.daemon, &mut session).await {
            Ok(()) if hold(session) => self.daemon.attach(&id, None).await,
            Ok(()) => Err(DaemonError::Closed),
            Err(error) => Err(error),
        };
        Ok(Opened { id, dir, attached })
    }

    fn hold(&self, connection: Option<&mut Connection>, session: Session) -> bool {
        let Some(connection) = connection.filter(|c| c.epoch == self.epoch) else {
            return false;
        };
        connection.starting.0.push(session);
        true
    }

    fn wanted(
        &self,
        connection: Option<&Connection>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<DraftView>> {
        let draft = self.draft.upgrade()?;
        if connection?.epoch != self.epoch || !draft.read(cx).launching(&self.settings) {
            return None;
        }
        draft
            .update(cx, |draft, cx| draft.keep_launch(&self.prompt, window, cx))
            .then_some(draft)
    }

    /// A failed open already removed its folder. A session opened but not
    /// adopted must be detached and its folder returned for cleanup.
    fn finish(
        &self,
        opened: Result<Opened, OpenFailed>,
        connection: Option<&mut Connection>,
        workspaces: &Entity<Workspaces>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Started, NotStarted> {
        let draft = self.wanted(connection.as_deref(), window, cx);
        let Opened { id, dir, attached } = match opened {
            Ok(opened) => opened,
            Err(error) => {
                if let Some(draft) = draft {
                    draft.update(cx, |draft, cx| draft.launch_failed(error, window, cx));
                }
                return Err(NotStarted::Refused);
            }
        };
        let held = connection.and_then(|c| c.starting.take(&id));
        match (held, attached, draft) {
            (Some(mut session), Ok(attached), Some(draft)) => {
                self.opening
                    .remember(workspaces, &self.cwd.machine, &dir, cx);
                let cwd = Place::new(self.cwd.machine.clone(), attached.workspace());
                session.attached(attached);
                Ok(Started {
                    draft,
                    session,
                    cwd,
                })
            }
            (_, attached, draft) => {
                let daemon = self.daemon.clone();
                cx.spawn(async move |_| {
                    let _ = daemon.detach(&id).await;
                })
                .detach();
                if let (Err(error), Some(draft)) = (attached, draft) {
                    draft.update(cx, |draft, cx| draft.launch_failed(error, window, cx));
                }
                Err(NotStarted::Abandoned(dir))
            }
        }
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
        let pending = DraftRequest {
            draft: draft.downgrade(),
            request,
            epoch,
        };
        let reading = self
            .rho_settings
            .update(cx, |settings, _| settings.reading(&machine));
        if let Some(read) = reading {
            cx.spawn_in(window, async move |this, cx| {
                let _ = read.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(draft) = pending.waiting(this.connection(&machine), cx) {
                        this.open_draft_session(&draft, window, cx);
                    }
                });
            })
            .detach();
            return;
        }
        draft.update(cx, |draft, cx| draft.settle_runtime(window, cx));
        let request = DraftOpen {
            pending,
            cwd,
            daemon,
            opening: self.opening(draft.read(cx), None, cx),
            restored: draft.read(cx).restored_settings(),
            hook_trust: self.rho_settings.read(cx).hook_switch(&machine).trust(),
        };
        cx.spawn_in(window, async move |this, cx| {
            let opened = request.open().await;
            let opened = this.update_in(cx, |this, window, cx| {
                request.install(
                    opened,
                    this.connection(&machine),
                    &this.workspaces,
                    window,
                    cx,
                )
            });
            let Ok(Some(id)) = opened else {
                return;
            };
            let attached = request.daemon.attach(&id.id, None).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.attached(&request.daemon, epoch, &id, attached, window, cx);
            });
        })
        .detach();
    }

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
        let attempt = StartAttempt {
            draft: draft.downgrade(),
            settings,
            prompt,
            cwd,
            opening,
            daemon,
            epoch,
        };
        cx.spawn_in(window, async move |this, cx| {
            let opened = attempt
                .open(|session| {
                    this.update(cx, |this, _| {
                        attempt.hold(this.connection_mut(&machine), session)
                    })
                    .unwrap_or(false)
                })
                .await;
            let abandoned = this.update_in(cx, |this, window, cx| {
                let workspaces = this.workspaces.clone();
                match attempt.finish(
                    opened,
                    this.connection_mut(&machine),
                    &workspaces,
                    window,
                    cx,
                ) {
                    Ok(Started {
                        draft,
                        session,
                        cwd,
                    }) => {
                        this.start_session(&draft, session, &cwd, attempt.prompt, window, cx);
                        None
                    }
                    Err(NotStarted::Abandoned(dir)) => Some((attempt.opening, dir)),
                    Err(NotStarted::Refused) => None,
                }
            });
            if let Ok(Some((opening, dir))) = abandoned {
                opening.unmake(&dir).await;
            }
        })
        .detach();
    }
}
