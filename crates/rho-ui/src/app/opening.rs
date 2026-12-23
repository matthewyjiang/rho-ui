//! How a draft's session opens: a plain session, in the draft's directory
//! or a new worktree of it, or a session in no project, a lead or a
//! scratch session, in a folder made for it (see [`crate::no_project`]).
//! Each opens on the runtime its draft picked, with what the draft asks of
//! it ([`DraftView::open_with`]).
//! Each machine's scratch root, which tells the sessions in it, is learned
//! as a connection starts, if it is there, and whenever a scratch session
//! opens.

use std::path::{Path, PathBuf};

use gpui_kit::{App, Context};
use rho_ui_core::{Checkout, Daemon, OpenWith, Prompt, SessionSetup};

use super::RhoApp;
use crate::{
    draft::{DraftView, OpenFailed},
    machines::{MachineId, Place},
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
