//! The folders sessions work in, and the projects they name, as rho-ui's
//! desktop has them (`workspaces.rs`): each named by its folder until its
//! daemon read which repository it is in ([`Workspaces::take_unasked`]), then
//! by that repository, so a linked worktree lists under its project.

use std::path::{Path, PathBuf};

use rho_ui_core::{session_list::Named, GitFolder, Kind, MachineId};

/// The folders sessions work in, each with an index the list keys by, as
/// rho-ui's `Workspaces` gives them.
#[derive(Debug, Default)]
pub(super) struct Workspaces(Vec<Workspace>);

#[derive(Debug)]
struct Workspace {
    machine: MachineId,
    path: PathBuf,
    /// The name of its project: until its daemon read its repository, its
    /// folder's.
    name: String,
    /// Its project's folder: a linked worktree's is its repository's main
    /// checkout, so the two are one project.
    root: PathBuf,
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
    /// Never: the daemon reads absolute, UTF-8 paths, and one other fails
    /// the whole call.
    Never,
}

impl Workspaces {
    /// The index of folder `path` on `machine`, added if new.
    pub(super) fn index(&mut self, machine: &MachineId, path: &Path) -> usize {
        let known = |workspace: &Workspace| workspace.machine == *machine && workspace.path == path;
        if let Some(ix) = self.0.iter().position(known) {
            return ix;
        }
        self.0.push(Workspace {
            machine: machine.clone(),
            path: path.to_path_buf(),
            name: folder_name(path),
            root: path.to_path_buf(),
            ask: if path.is_absolute() && path.to_str().is_some() {
                Ask::Due
            } else {
                Ask::Never
            },
        });
        self.0.len() - 1
    }

    /// The folders of `machine` its daemon wasn't asked about yet, which
    /// are asked now: once a connection, whatever the answer.
    pub(super) fn take_unasked(&mut self, machine: &MachineId) -> Vec<PathBuf> {
        (self.0.iter_mut())
            .filter(|workspace| workspace.machine == *machine && workspace.ask == Ask::Due)
            .map(|workspace| {
                workspace.ask = Ask::Asked;
                workspace.path.clone()
            })
            .collect()
    }

    /// Asks about `machine`'s folders again, as on each connection.
    pub(super) fn ask_anew(&mut self, machine: &MachineId) {
        for workspace in &mut self.0 {
            if workspace.machine == *machine && workspace.ask == Ask::Asked {
                workspace.ask = Ask::Due;
            }
        }
    }

    /// Names folder `path` on `machine` by its project, as its daemon read
    /// its repository (`read`).
    pub(super) fn learn(&mut self, machine: &MachineId, path: &Path, read: &GitFolder) {
        let ix = self.index(machine, path);
        let (name, root) = project(path, read);
        let workspace = &mut self.0[ix];
        workspace.name = name;
        workspace.root = root;
    }

    // rho-ui-core: the workspaces and the projects they name are rho-ui's
    // (`workspaces.rs`, `project_stack::session_workspaces`, `distinct`):
    // there a scratch folder names no project, which the phone doesn't
    // tell apart.
    /// The names and folders of the projects a session of a kind works in,
    /// by its own folder and its added directories, as rho-ui's
    /// `project_stack::session_workspaces` finds them: a lead's own folder
    /// is in no project, and its projects are its added directories.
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
                .filter_map(|ix| self.0.get(ix))
                .map(|workspace| (workspace.name.as_str(), workspace.root.as_path()))
                .collect()
        }
    }
}

// rho-ui-core: naming a folder's project from what its daemon read is
// rho-ui's (`repo.rs`, `Repo::from_git`, `url_name`, `without_owner`),
// restated here.
/// The name and the folder of the project `folder` is in, as its daemon
/// read it: the repository's name, from its origin remote, else its main
/// checkout's folder, so a linked worktree is named as its repository is,
/// not after its own folder. Outside a repository, the folder itself.
fn project(folder: &Path, read: &GitFolder) -> (String, PathBuf) {
    let Some(repo) = &read.repo else {
        return (folder_name(folder), folder.to_path_buf());
    };
    let root = PathBuf::from(read.project.as_str());
    let name = (repo.origin_url.as_deref())
        .and_then(origin_name)
        .unwrap_or_else(|| folder_name(&root));
    (name, root)
}

/// The repository's name in a remote's URL, without its owner or `.git`:
/// `git@github.com:owner/name.git` and `https://host/owner/name` both
/// give `name`.
fn origin_name(url: &str) -> Option<String> {
    let path = url.trim_end_matches('/').trim_end_matches(".git");
    let name = path
        .rsplit(['/', ':'])
        .find(|segment| !segment.is_empty())?;
    Some(name.to_owned())
}

/// The last part of `path`, or all of it when it has none.
fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.to_string_lossy().into_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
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
        let scratch = Path::new("/tmp/scratch");
        workspaces.learn(
            &machine,
            scratch,
            &GitFolder::new(None, HostPath::new("/tmp/scratch"), None),
        );
        let ix = workspaces.index(&machine, scratch);
        assert_eq!(
            (workspaces.named())(Kind::Session, Some(ix), &[])[0].0,
            "scratch"
        );
    }

    /// A folder's daemon is asked once a connection which repository it is
    /// in, and again on the next; a path it can't read, never.
    #[test]
    fn a_folder_is_asked_about_once_a_connection() {
        let mut workspaces = Workspaces::default();
        let machine = MachineId::from("devbox");
        workspaces.index(&machine, Path::new("/home/m/rho"));
        workspaces.index(&machine, Path::new("relative"));
        workspaces.index(&MachineId::from("laptop"), Path::new("/home/m/ui"));
        let asked = [PathBuf::from("/home/m/rho")];
        assert_eq!(workspaces.take_unasked(&machine), asked);
        assert!(workspaces.take_unasked(&machine).is_empty(), "asked");
        workspaces.ask_anew(&machine);
        assert_eq!(workspaces.take_unasked(&machine), asked, "connected again");
    }

    #[test]
    fn an_origin_names_its_repository() {
        for url in [
            "git@github.com:owner/name.git",
            "https://github.com/owner/name",
            "https://github.com/owner/name.git/",
            "ssh://git@host:22/owner/name",
            "/srv/git/name.git",
        ] {
            assert_eq!(origin_name(url).as_deref(), Some("name"), "{url}");
        }
    }
}
