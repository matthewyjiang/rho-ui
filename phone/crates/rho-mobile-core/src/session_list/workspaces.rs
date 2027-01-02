//! The folders sessions work in, and the projects they name, as rho-ui's
//! desktop has them (`workspaces.rs`): each named by its folder until its
//! daemon read which repository it is in ([`Workspaces::take_unasked`]), then
//! by that repository, so a linked worktree lists under its project.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use rho_ui_core::{
    folders::{without_owner, FolderProject, PathStyle},
    session_list::Named,
    GitFolder, Kind, MachineId,
};

/// The folders sessions work in, each with an index the list keys by, as
/// rho-ui's `Workspaces` gives them.
#[derive(Debug, Default)]
pub(super) struct Workspaces {
    list: Vec<Workspace>,
    /// Where each machine keeps the folders of sessions in no project, once
    /// found.
    scratch_roots: HashMap<MachineId, PathBuf>,
}

#[derive(Debug)]
struct Workspace {
    machine: MachineId,
    path: PathBuf,
    /// Until its daemon read its repository, its folder.
    project: FolderProject,
    /// Whether its daemon is to be asked which repository it is in.
    ask: Ask,
}

/// Whether a folder's daemon is to be asked which repository it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    /// At the next read.
    Due,
    /// On this connection.
    Asked,
    /// Never: a path that isn't UTF-8 can't be sent.
    Never,
}

impl Workspaces {
    /// The index of folder `path` on `machine`, added if new.
    pub(super) fn index(&mut self, machine: &MachineId, path: &Path) -> usize {
        let known = |workspace: &Workspace| workspace.machine == *machine && workspace.path == path;
        if let Some(ix) = self.list.iter().position(known) {
            return ix;
        }
        self.list.push(Workspace {
            machine: machine.clone(),
            path: path.to_path_buf(),
            project: FolderProject::own(path),
            ask: if path.to_str().is_some() {
                Ask::Due
            } else {
                Ask::Never
            },
        });
        self.list.len() - 1
    }

    /// The folders of `machine` its daemon wasn't asked about yet, which
    /// are asked now: once a connection, whatever the answer.
    pub(super) fn take_unasked(&mut self, machine: &MachineId) -> Vec<PathBuf> {
        (self.list.iter_mut())
            .filter(|workspace| workspace.machine == *machine && workspace.ask == Ask::Due)
            .map(|workspace| {
                workspace.ask = Ask::Asked;
                workspace.path.clone()
            })
            .collect()
    }

    /// Asks about `machine`'s folders again, as on each connection.
    pub(super) fn ask_anew(&mut self, machine: &MachineId) {
        for workspace in &mut self.list {
            if workspace.machine == *machine && workspace.ask == Ask::Asked {
                workspace.ask = Ask::Due;
            }
        }
    }

    /// Names folder `path` on `machine` by its project, as its daemon read
    /// its repository (`read`).
    pub(super) fn learn(&mut self, machine: &MachineId, path: &Path, read: &GitFolder) {
        let ix = self.index(machine, path);
        self.list[ix].project = FolderProject::of(path, read);
    }

    /// Takes where `machine` keeps the folders of sessions in no project.
    pub(super) fn set_scratch_root(&mut self, machine: &MachineId, root: PathBuf) {
        self.scratch_roots.insert(machine.clone(), root);
    }

    fn is_scratch(&self, workspace: &Workspace) -> bool {
        self.scratch_roots
            .get(&workspace.machine)
            .is_some_and(|root| PathStyle::of(root).under(&workspace.path, root))
    }

    // rho-ui-core: the workspaces and the projects they name are rho-ui's
    // (`workspaces.rs`, `project_stack::session_workspaces`, `distinct`).
    /// The names and folders of the projects a session of a kind works in,
    /// by its own folder and its added directories, as rho-ui's
    /// `project_stack::session_workspaces` finds them: a lead's own folder
    /// is in no project, nor is a scratch session's, and a lead's projects
    /// are its added directories.
    // rho-ui-core: a plain session's added directories name its projects
    // only where they are the person's own (rho-ui's `Projects`), which
    // the phone doesn't know, so they name none here.
    pub(super) fn named<'a>(
        &'a self,
    ) -> impl Fn(Kind, Option<usize>, &[usize]) -> Named<'a> + Copy + 'a {
        move |kind: Kind, own: Option<usize>, added: &[usize]| {
            let own = own.filter(|_| kind != Kind::Lead);
            let added = if kind == Kind::Lead { added } else { &[] };
            own.into_iter()
                .chain(added.iter().copied())
                .filter_map(|ix| self.list.get(ix))
                .filter(|workspace| kind == Kind::Lead || !self.is_scratch(workspace))
                .map(|Workspace { project, .. }| {
                    (without_owner(&project.name), project.root.as_path())
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{GitRepo, HostPath};

    use super::*;

    /// A lead's own folder names no project; its added directories do. A
    /// plain session is named by its own folder alone.
    #[test]
    fn a_lead_is_named_by_its_projects() {
        let mut workspaces = Workspaces::default();
        let machine = MachineId::from("devbox");
        let home = workspaces.index(&machine, Path::new("/home/m/.rho/leads/ship"));
        let ui = workspaces.index(&machine, Path::new("/home/m/rho-ui"));
        let core = workspaces.index(&machine, Path::new("/home/m/rho"));
        assert_eq!(workspaces.index(&machine, Path::new("/home/m/rho-ui")), ui);
        let naming = workspaces.named();
        let names = |kind: Kind, own: Option<usize>, added: &[usize]| {
            naming(kind, own, added)
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(Kind::Lead, Some(home), &[ui, core]),
            ["rho-ui", "rho"]
        );
        assert_eq!(names(Kind::Session, Some(ui), &[core]), ["rho-ui"]);
    }

    /// Once its daemon read the repositories, a linked worktree is named as
    /// its repository is, by its origin remote, else by its main checkout's
    /// folder; a folder in none keeps its own name.
    #[test]
    fn a_worktree_is_named_by_its_repository() {
        let mut workspaces = Workspaces::default();
        let machine = MachineId::from("devbox");
        let read = |origin: Option<&str>, project: &str| {
            let repo = GitRepo::new(None, origin.map(str::to_owned));
            GitFolder::new(Some(repo), HostPath::new(project), None)
        };
        let worktree = Path::new("/home/m/.rho/worktrees/rho-mobile-483fd74f");
        let ix = workspaces.index(&machine, worktree);
        let names = |workspaces: &Workspaces| {
            (workspaces.named())(Kind::Session, Some(ix), &[])
                .into_iter()
                .map(|(name, root)| (name.to_owned(), root.to_path_buf()))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&workspaces)[0].0, "rho-mobile-483fd74f", "unread");
        workspaces.learn(&machine, worktree, &read(None, "/home/m/rho-mobile"));
        assert_eq!(
            names(&workspaces),
            [("rho-mobile".to_owned(), PathBuf::from("/home/m/rho-mobile"))]
        );
        let origin = "git@github.com:matthewyjiang/rho-mobile.git";
        workspaces.learn(
            &machine,
            worktree,
            &read(Some(origin), "/home/m/src/mobile"),
        );
        assert_eq!(names(&workspaces)[0].0, "rho-mobile", "by its origin");
        let notes = Path::new("/srv/notes");
        workspaces.learn(
            &machine,
            notes,
            &GitFolder::new(None, HostPath::new("/srv/notes"), None),
        );
        let ix = workspaces.index(&machine, notes);
        assert_eq!(
            (workspaces.named())(Kind::Session, Some(ix), &[])[0].0,
            "notes"
        );
    }

    /// A session started in no project names none, once its machine's
    /// scratch root is known, by that machine's path rules.
    #[test]
    fn a_scratch_folder_is_in_no_project() {
        let mut workspaces = Workspaces::default();
        let machine = MachineId::from("windows");
        let folder = Path::new(r"C:\Users\m\.rho\scratch\plan-a-trip");
        let ix = workspaces.index(&machine, folder);
        workspaces.set_scratch_root(&machine, PathBuf::from(r"C:\Users\m\.rho\scratch"));
        assert_eq!((workspaces.named())(Kind::Session, Some(ix), &[]), []);
    }

    /// A folder's daemon is asked once a connection which repository it is
    /// in, and again on the next, whatever path rules its machine has.
    #[test]
    fn a_folder_is_asked_about_once_a_connection() {
        let mut workspaces = Workspaces::default();
        let machine = MachineId::from("devbox");
        workspaces.index(&machine, Path::new(r"C:\Users\m\rho"));
        workspaces.index(&MachineId::from("laptop"), Path::new("/home/m/ui"));
        let asked = [PathBuf::from(r"C:\Users\m\rho")];
        assert_eq!(workspaces.take_unasked(&machine), asked);
        assert!(workspaces.take_unasked(&machine).is_empty(), "asked");
        workspaces.ask_anew(&machine);
        assert_eq!(workspaces.take_unasked(&machine), asked, "connected again");
    }
}
