//! Workspace directories, each on one machine, and what their git
//! repositories say: one table shared by the sidebar rows and the session
//! header, so both show the same workspace and branch. Each machine's
//! daemon reads them (`rho/git/repos`) once it connects, then every
//! [`REREAD`] to pick up branch switches; they show their folder's name
//! until then, and with a rho too old to read them. A machine whose
//! repositories can't be read says why at the foot of the sidebar until a
//! read succeeds. The saved sessions say how recently each was used, which
//! dates the projects in the new-session picker. Each read also finds the
//! project's own icon ([`rho_ui_core::project_icon`]), whose bytes are read
//! again only when it changed.
//!
//! The repositories that a folder in none holds are here too, for the title
//! bar's card, which names them as it does projects, with the same reads.
//! Only those of the session on screen are read ([`Workspaces::show`]), as
//! it comes there and as its turn ends: each takes the daemon a `git` or
//! two, and a folder may hold a hundred. So one that only its folder names
//! ([`Workspace::only_held`]) is in no timed read.

use std::{
    cmp::Reverse,
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::{App, Context, Entity, EventEmitter, SharedString, Task};
use rho_ui_core::{
    folders::PathStyle,
    platform,
    project_icon::{self, ProjectIcon, Spotted},
    Daemon, GitFolderRepo, Host, Shells,
};

use crate::{
    badge::Mark,
    folders::{NoHost, FORGES_RHO, HOST_RHO, SHELL_RHO, WRITE_RHO},
    machines::{MachineId, Place},
    repo::{self, Head, Repo},
    sidebar::Extent,
};

/// How often branches are re-read. A branch switch shows within this long,
/// and one by a turn of the session on screen as the turn ends.
const REREAD: Duration = Duration::from_secs(30);

/// One workspace directory, with its display strings made once.
pub(crate) struct Workspace {
    place: Place,
    repo: Repo,
    pub(crate) name: SharedString,
    /// The name without its owner, as the title bar shows the project;
    /// see [`Self::project_key`].
    pub(crate) short_name: SharedString,
    pub(crate) initials: SharedString,
    /// The project's own icon, which its badge shows in place of the
    /// initials, once read.
    pub(crate) icon: Option<ProjectIcon>,
    pub(crate) branch: Option<SharedString>,
    /// The directory, with its machine's home directory shown as `~`.
    pub(crate) path: SharedString,
    /// Unix seconds of its newest saved session; 0 with none.
    pub(crate) last_used: i64,
    /// Whether it is its machine's scratch root or a folder in it, once
    /// [`Workspaces::set_scratch_root`] says where that is.
    scratch: bool,
    /// Whether it is in a linked git worktree; see [`Self::in_worktree`].
    worktree: bool,
    /// The repositories its folder holds, by their index into the table, the
    /// last used first, as last read; see [`Workspaces::held`].
    held: Vec<usize>,
    /// Whether it is here only as one of a folder's repositories.
    only_held: bool,
}

impl Workspace {
    /// What its badge shows.
    pub(crate) fn mark(&self) -> Mark {
        Mark {
            initials: self.initials.clone(),
            icon: self.icon.clone(),
        }
    }

    fn new(place: Place, repo: Repo, home: Option<&Path>) -> Self {
        Self {
            path: tilde(&place.path, home).into(),
            place,
            name: repo.name.clone().into(),
            short_name: repo.short_name().to_owned().into(),
            initials: repo.initials().into(),
            icon: None,
            branch: repo.head.as_ref().map(|head| head.name().to_owned().into()),
            repo,
            last_used: 0,
            scratch: false,
            worktree: false,
            held: Vec::new(),
            only_held: false,
        }
    }

    pub(crate) fn cwd(&self) -> &Path {
        &self.place.path
    }

    pub(crate) fn machine(&self) -> &MachineId {
        &self.place.machine
    }

    pub(crate) fn place(&self) -> &Place {
        &self.place
    }

    /// Whether it is in its machine's scratch root, where sessions started
    /// in no project work (see [`crate::no_project`]).
    pub(crate) fn is_scratch(&self) -> bool {
        self.scratch
    }

    /// What its checkout has checked out: a branch, or a commit.
    pub(crate) fn head(&self) -> Option<&Head> {
        self.repo.head.as_ref()
    }

    /// Whether it is in a linked worktree outside its repository's main
    /// checkout. One made inside that checkout reads as a folder of it: the
    /// daemon names only the main checkout, not the worktree.
    pub(crate) fn in_worktree(&self) -> bool {
        self.worktree
    }

    pub(crate) fn is_repository(&self) -> bool {
        self.repo.is_repository()
    }

    /// Its repository's origin remote URL, which clones it elsewhere.
    pub(crate) fn origin(&self) -> Option<&str> {
        self.repo.origin.as_deref()
    }

    /// Why its machine's daemon couldn't look at its folder; see
    /// [`Repo::unread`].
    pub(crate) fn unread(&self) -> Option<&str> {
        self.repo.unread.as_deref()
    }

    /// The folder of the project it belongs to, on its machine; see
    /// [`Self::root`].
    pub(crate) fn root_path(&self) -> &Path {
        &self.repo.root
    }

    /// The project it belongs to; see [`Repo::root`]. Its own directory
    /// until its repository has been read.
    pub(crate) fn root(&self) -> Place {
        Place::new(self.place.machine.clone(), self.repo.root.clone())
    }

    /// What makes two checkouts, on any machines, the same project: the
    /// repository's name without its owner, or outside git the folder's
    /// name. Not the owner, as a checkout shows only its folder's name
    /// until its machine's daemon reads its repository; so forks of a
    /// repository, and same-named folders, count as one project.
    pub(crate) fn project_key(&self) -> &str {
        &self.short_name
    }

    /// Takes what a fresh read of its repository says.
    fn set_repo(&mut self, repo: Repo, style: PathStyle) {
        self.worktree = !style.under(&self.place.path, &repo.root);
        self.name = repo.name.clone().into();
        self.short_name = repo.short_name().to_owned().into();
        self.initials = repo.initials().into();
        self.branch = repo.head.as_ref().map(|head| head.name().to_owned().into());
        self.repo = repo;
    }
}

/// For tests: a workspace at `path` on this machine, read as a folder of
/// the project at `root` named `name`.
#[cfg(test)]
impl Workspace {
    pub(crate) fn local(path: &str, name: &str, root: &str) -> Self {
        let repo = Repo {
            name: name.to_owned(),
            origin: None,
            head: None,
            root: root.into(),
            unread: None,
        };
        Self::new(Place::local(path), repo, None)
    }

    /// The same workspace, in its machine's scratch root.
    pub(crate) fn scratch(mut self) -> Self {
        self.scratch = true;
        self
    }
}

/// `cwd` with a leading `home` written as `~`, as a shell shows it, and
/// `~` joined to the rest with the separator `cwd` uses there: `~\.rho` on
/// Windows, `~/.rho` for another machine's Unix path. A Windows verbatim
/// path, which rho's daemon gives for a few, shows without its `\\?\`
/// where it names the same file without.
pub(crate) fn tilde(cwd: &Path, home: Option<&Path>) -> String {
    let cwd = dunce::simplified(cwd);
    let home = home.map(dunce::simplified);
    let Some((home, rest)) = home.and_then(|home| Some((home, cwd.strip_prefix(home).ok()?)))
    else {
        return cwd.display().to_string();
    };
    if rest.as_os_str().is_empty() {
        return "~".to_owned();
    }
    // The first separator from home's last character on: the one home
    // ends with, else the one after it.
    let separator = cwd
        .to_string_lossy()
        .get(home.as_os_str().len().saturating_sub(1)..)
        .and_then(|after| after.chars().find(|c| matches!(c, '/' | '\\')))
        .unwrap_or(std::path::MAIN_SEPARATOR);
    format!("~{separator}{}", rest.display())
}

/// One workspace in a shared [`Workspaces`] table, for a view that shows it.
#[derive(Clone)]
pub(crate) struct WorkspaceRef {
    workspaces: Entity<Workspaces>,
    ix: usize,
}

impl WorkspaceRef {
    /// The workspace for `cwd`, adding it to `workspaces` if new.
    pub(crate) fn new(workspaces: &Entity<Workspaces>, cwd: &Place, cx: &mut App) -> Self {
        let ix = workspaces.update(cx, |workspaces, cx| workspaces.index(cwd, cx));
        Self {
            workspaces: workspaces.clone(),
            ix,
        }
    }

    pub(crate) fn read<'a>(&self, cx: &'a App) -> &'a Workspace {
        self.workspaces.read(cx).get(self.ix)
    }

    /// Its index into the table.
    pub(crate) fn index(&self) -> usize {
        self.ix
    }

    /// The table, to observe for changes.
    pub(crate) fn table(&self) -> &Entity<Workspaces> {
        &self.workspaces
    }
}

/// A machine whose daemon answered through a link: a remote one, or in a
/// browser, this one.
struct Remote {
    machine: MachineId,
    style: PathStyle,
    /// Its home directory, as its daemon said.
    home: Option<PathBuf>,
}

/// Whether `machine` is this machine, reached without a link, where
/// rho-ui runs programs itself, such as a terminal's shell and `rho`: not
/// in a browser, which reaches even this machine only through its link. A
/// file attached here is there too, for its agent to read by its path.
pub(crate) fn reads_here(machine: &MachineId) -> bool {
    machine.is_local() && cfg!(not(target_family = "wasm"))
}

/// A connected machine's host calls, or why it has none: its rho is older.
struct Hosted {
    epoch: u64,
    machine: MachineId,
    /// For its forges' entries in `config.toml`.
    daemon: Daemon,
    /// For its files, folders, git and pictures.
    host: Result<Host, NoHost>,
    /// For its terminals, which a rho that serves the rest may not run.
    shells: Result<Shells, NoHost>,
    /// For its forges, which a rho that serves the rest may not choose.
    forges: Result<Host, NoHost>,
    /// To save files, which a rho that serves the rest may not do.
    saves_files: Result<Host, NoHost>,
}

/// Whether a read of folders goes on to the repositories they hold.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    /// To those of the session on screen.
    OnScreen,
    Unread,
}

/// Every workspace seen so far. Only ever appended to, so callers hold
/// indices instead of paths.
pub(crate) struct Workspaces {
    list: Vec<Workspace>,
    /// Where each folder is in `list`.
    by_place: HashMap<Place, usize>,
    remotes: Vec<Remote>,
    /// Each connected machine's host calls.
    hosts: Vec<Hosted>,
    /// Why each machine's repositories couldn't be read, until a read
    /// succeeds or its connection goes.
    repos_unread: Vec<(MachineId, SharedString)>,
    /// Each machine's scratch root, resolved, once found.
    scratch_roots: Vec<Place>,
    /// Workspaces [`Self::index`] added this effect cycle, read together
    /// at its end: a session list names many at once, which one call to
    /// their machine's daemon reads.
    pending: Vec<usize>,
    /// Those the later pages of a list added, read once it is whole.
    unread: Vec<usize>,
    /// The folder of the session on screen, whose repositories are read.
    shown: Option<usize>,
    _reread: Task<()>,
}

/// A machine's daemon connected, for the first time or again.
pub(crate) struct HostConnected(pub(crate) MachineId);

impl EventEmitter<HostConnected> for Workspaces {}

impl Workspaces {
    pub(crate) fn new(cx: &mut Context<'_, Self>) -> Self {
        let reread = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(REREAD).await;
            let all = this.update(cx, |this, cx| {
                this.read_folders(&this.listed(), Held::Unread, cx);
            });
            if all.is_err() {
                break;
            }
        });
        Self {
            list: Vec::new(),
            by_place: HashMap::new(),
            remotes: Vec::new(),
            hosts: Vec::new(),
            repos_unread: Vec::new(),
            scratch_roots: Vec::new(),
            pending: Vec::new(),
            unread: Vec::new(),
            shown: None,
            _reread: reread,
        }
    }

    pub(crate) fn path_style(&self, machine: &MachineId) -> PathStyle {
        if reads_here(machine) {
            PathStyle::Native
        } else {
            self.remote(machine)
                .map_or(PathStyle::Posix, |remote| remote.style)
        }
    }

    /// The home directory of `machine`, which its paths show as `~`.
    pub(crate) fn home(&self, machine: &MachineId) -> Option<PathBuf> {
        match self.remote(machine) {
            Some(linked) => linked.home.clone(),
            None if reads_here(machine) => platform::home_dir(),
            None => None,
        }
    }

    /// How to read and make files and folders, and read git, on `machine`:
    /// through its daemon's host calls, while it is connected and serves
    /// them.
    ///
    /// # Errors
    ///
    /// Why it can't be: its daemon isn't connected, or its rho is from
    /// before host calls.
    pub(crate) fn host(&self, machine: &MachineId) -> Result<Host, NoHost> {
        self.hosted(machine)
            .map_or(Err(NoHost::Unconnected), |hosted| hosted.host.clone())
    }

    /// How to run a terminal's shell on `machine`: through its daemon,
    /// while it is connected and runs them.
    ///
    /// # Errors
    ///
    /// Why it can't be: its daemon isn't connected, or its rho is from
    /// before it ran a terminal's shell.
    pub(crate) fn shells(&self, machine: &MachineId) -> Result<Shells, NoHost> {
        self.hosted(machine)
            .map_or(Err(NoHost::Unconnected), |hosted| hosted.shells.clone())
    }

    /// How to list `machine`'s forges and act on a pull request through
    /// them: through its daemon, while it is connected and chooses them.
    ///
    /// # Errors
    ///
    /// Why it can't be: its daemon isn't connected, or its rho is from
    /// before it chose the forge itself.
    pub(crate) fn forges(&self, machine: &MachineId) -> Result<Host, NoHost> {
        self.hosted(machine)
            .map_or(Err(NoHost::Unconnected), |hosted| hosted.forges.clone())
    }

    /// How to save files on `machine`: through its daemon, while it is
    /// connected and does that.
    ///
    /// # Errors
    ///
    /// Why it can't be: its daemon isn't connected, or its rho is from
    /// before it saved files.
    pub(crate) fn saves_files(&self, machine: &MachineId) -> Result<Host, NoHost> {
        self.hosted(machine)
            .map_or(Err(NoHost::Unconnected), |hosted| {
                hosted.saves_files.clone()
            })
    }

    /// `machine`'s daemon, while it is connected.
    pub(crate) fn daemon(&self, machine: &MachineId) -> Option<&Daemon> {
        self.hosted(machine).map(|hosted| &hosted.daemon)
    }

    /// Why `machine` can't run another terminal now: it runs as many as
    /// rho-ui allows ([`Shells::refusal`]). `None` while it can, or while it
    /// runs none at all, as the terminal's pane says itself.
    pub(crate) fn terminal_refusal(&self, machine: &MachineId) -> Option<SharedString> {
        let shells = self.shells(machine).ok()?;
        shells.refusal().map(SharedString::from)
    }

    pub(crate) fn epoch(&self, machine: &MachineId) -> Option<u64> {
        self.hosted(machine).map(|hosted| hosted.epoch)
    }

    fn hosted(&self, machine: &MachineId) -> Option<&Hosted> {
        self.hosts.iter().find(|hosted| hosted.machine == *machine)
    }

    /// Takes `machine`'s newly connected `daemon`'s host calls, if it
    /// serves them, and reads its workspaces' repositories through them;
    /// `label` names the machine for a rho too old to serve them.
    pub(crate) fn set_host(
        &mut self,
        machine: &MachineId,
        label: &SharedString,
        epoch: u64,
        daemon: &Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        let version = SharedString::from(daemon.info().version().to_owned());
        let older = |needs| NoHost::Older {
            machine: label.clone(),
            version: version.clone(),
            needs,
        };
        let chooses_forges = daemon.info().chooses_forges();
        let forges = daemon.host().filter(|_| chooses_forges);
        let writes_files = daemon.info().writes_files();
        let saves_files = daemon.host().filter(|_| writes_files);
        let hosted = Hosted {
            epoch,
            machine: machine.clone(),
            daemon: daemon.clone(),
            host: daemon.host().cloned().ok_or_else(|| older(HOST_RHO)),
            shells: daemon.shells().cloned().ok_or_else(|| older(SHELL_RHO)),
            forges: forges.cloned().ok_or_else(|| older(FORGES_RHO)),
            saves_files: saves_files.cloned().ok_or_else(|| older(WRITE_RHO)),
        };
        self.hosts.retain(|known| known.machine != *machine);
        self.hosts.push(hosted);
        cx.emit(HostConnected(machine.clone()));
        let mut theirs = self.listed();
        theirs.retain(|&ix| self.list[ix].machine() == machine);
        self.read(&theirs, cx);
    }

    fn remote(&self, machine: &MachineId) -> Option<&Remote> {
        self.remotes
            .iter()
            .find(|remote| remote.machine == *machine)
    }

    /// Why `machine`'s repositories couldn't be read, until a read
    /// succeeds or its connection goes.
    pub(crate) fn repos_error(&self, machine: &MachineId) -> Option<&SharedString> {
        self.repos_unread
            .iter()
            .find_map(|(known, why)| (known == machine).then_some(why))
    }

    /// Takes what remote `machine`'s newly connected `daemon` says: shows
    /// its workspaces' paths from its home directory, and keeps the link
    /// that reaches it.
    pub(crate) fn connected(
        &mut self,
        machine: &MachineId,
        daemon: &Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        let home = daemon.info().home().map(Path::to_path_buf);
        if home.is_some() && self.home(machine) != home {
            for workspace in &mut self.list {
                if workspace.machine() == machine {
                    workspace.path = tilde(workspace.cwd(), home.as_deref()).into();
                }
            }
            cx.notify();
        }
        self.remotes.retain(|remote| remote.machine != *machine);
        self.remotes.push(Remote {
            style: PathStyle::remote(daemon.info().paths()),
            machine: machine.clone(),
            home,
        });
    }

    /// Unlike a disconnect, removal also invalidates the machine's home and path style.
    pub(crate) fn forget(&mut self, machine: &MachineId) {
        self.disconnected(machine);
        self.scratch_roots.retain(|root| root.machine != *machine);
        for workspace in &mut self.list {
            if workspace.machine() == machine {
                workspace.scratch = false;
            }
        }
        self.remotes.retain(|remote| remote.machine != *machine);
    }

    /// Forgets `machine`'s daemon, as its connection is gone, so its files
    /// and repositories can't be read until it connects again: the sidebar
    /// says it is gone instead of why they couldn't be read. Its
    /// workspaces keep what was last read.
    pub(crate) fn disconnected(&mut self, machine: &MachineId) {
        self.hosts.retain(|known| known.machine != *machine);
        self.repos_unread.retain(|(known, _)| known != machine);
    }

    /// The index for `cwd`. A new one shows its folder name until its
    /// repository has been read in the background, with the others new
    /// this effect cycle.
    pub(crate) fn index(&mut self, cwd: &Place, cx: &mut Context<'_, Self>) -> usize {
        let ix = match self.find(&[cwd]) {
            Some(ix) if !self.list[ix].only_held => return ix,
            // Nothing has kept it current: it is read as a new one is.
            Some(ix) => {
                self.list[ix].only_held = false;
                ix
            }
            None => self.add(cwd),
        };
        self.read_soon(ix, cx);
        ix
    }

    /// The clone proves this is a Git checkout before its first metadata
    /// read. A queued send must already honor New worktree at this point.
    pub(crate) fn cloned(&mut self, place: &Place, origin: &str, cx: &mut Context<'_, Self>) {
        let ix = self.index(place, cx);
        self.list[ix]
            .repo
            .origin
            .get_or_insert_with(|| origin.to_owned());
        cx.notify();
    }

    /// Reads the repository of the folder at `ix` once this effect cycle
    /// ends, with the others that wait for it.
    fn read_soon(&mut self, ix: usize, cx: &mut Context<'_, Self>) {
        if self.pending.is_empty() {
            let this = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| {
                    let pending = std::mem::take(&mut this.pending);
                    this.read(&pending, cx);
                });
            });
        }
        self.pending.push(ix);
    }

    /// Adds `cwd`, by its folder's name.
    fn add(&mut self, cwd: &Place) -> usize {
        let home = self.home(&cwd.machine);
        let mut workspace = Workspace::new(cwd.clone(), repo::folder(&cwd.path), home.as_deref());
        workspace.scratch = self.under_scratch_root(cwd);
        let ix = self.list.len();
        self.list.push(workspace);
        self.by_place.insert(cwd.clone(), ix);
        ix
    }

    /// Those named for themselves, not only as a folder's repositories.
    fn listed(&self) -> Vec<usize> {
        let all = 0..self.list.len();
        all.filter(|&ix| !self.list[ix].only_held).collect()
    }

    /// Reads the repositories in the folder at `ix`, that of the session
    /// that came on screen, unless it is known to be in one itself, or is
    /// about to be read; from then on [`Self::read`] reads them with it.
    /// `None` once no session shows.
    pub(crate) fn show(&mut self, ix: Option<usize>, cx: &mut Context<'_, Self>) {
        self.shown = ix;
        if let Some(ix) = ix {
            if !self.list[ix].repo.is_repository() && !self.pending.contains(&ix) {
                self.read(&[ix], cx);
            }
        }
    }

    /// The repositories that the folder at `ix` held as last read for a
    /// session on screen, the last used first; none once it is in one itself.
    pub(crate) fn held(&self, ix: usize) -> Vec<&Workspace> {
        let folder = &self.list[ix];
        let held = folder.held.iter().filter(|_| !folder.repo.is_repository());
        held.map(|&ix| self.get(ix)).collect()
    }

    /// Takes the `repos` that the folder at `ix` holds, and reads each.
    fn set_held(&mut self, ix: usize, repos: &[GitFolderRepo], cx: &mut Context<'_, Self>) {
        let machine = self.list[ix].machine().clone();
        let held: Vec<usize> = repos
            .iter()
            .map(|repo| {
                let place = Place::new(machine.clone(), repo.folder.as_str());
                self.find(&[&place]).unwrap_or_else(|| {
                    let ix = self.add(&place);
                    self.list[ix].only_held = true;
                    ix
                })
            })
            .collect();
        self.read_folders(&held, Held::Unread, cx);
        if self.list[ix].held != held {
            self.list[ix].held = held;
            cx.notify();
        }
    }

    /// Takes `root` as its machine's scratch root, resolved, and marks the
    /// workspaces in it there ([`Workspace::is_scratch`]).
    pub(crate) fn set_scratch_root(&mut self, root: Place, cx: &mut Context<'_, Self>) {
        if self.scratch_root(&root.machine) == Some(root.path.as_path()) {
            return;
        }
        let style = self.path_style(&root.machine);
        let mut changed = false;
        let theirs = self
            .list
            .iter_mut()
            .filter(|workspace| workspace.place.machine == root.machine);
        for workspace in theirs {
            let scratch = style.under(&workspace.place.path, &root.path);
            changed |= workspace.scratch != scratch;
            workspace.scratch = scratch;
        }
        self.scratch_roots
            .retain(|known| known.machine != root.machine);
        self.scratch_roots.push(root);
        if changed {
            cx.notify();
        }
    }

    /// The scratch root of `machine`, once found.
    pub(crate) fn scratch_root(&self, machine: &MachineId) -> Option<&Path> {
        self.scratch_roots
            .iter()
            .find(|root| root.machine == *machine)
            .map(|root| root.path.as_path())
    }

    /// Whether `place` is its machine's scratch root or in it.
    fn under_scratch_root(&self, place: &Place) -> bool {
        self.scratch_root(&place.machine)
            .is_some_and(|root| self.path_style(&place.machine).under(&place.path, root))
    }

    /// The indices for `dirs`, on `machine`, each as [`Self::index`] finds
    /// it.
    pub(crate) fn index_all(
        &mut self,
        machine: &MachineId,
        dirs: &[PathBuf],
        cx: &mut Context<'_, Self>,
    ) -> Vec<usize> {
        dirs.iter()
            .map(|dir| self.index(&Place::new(machine.clone(), dir.clone()), cx))
            .collect()
    }

    /// The workspace at `ix`, from [`Self::index`].
    pub(crate) fn get(&self, ix: usize) -> &Workspace {
        &self.list[ix]
    }

    /// Unix seconds of the newest saved session in project `root`, in any
    /// of its folders or worktrees; 0 with none.
    pub(crate) fn last_used_in(&self, root: &Place) -> i64 {
        self.list
            .iter()
            .filter(|workspace| workspace.root() == *root)
            .map(|workspace| workspace.last_used)
            .max()
            .unwrap_or(0)
    }

    /// Orders the workspaces at `ixs` as projects are listed: most recently
    /// used first ([`Self::last_used_in`]), then by name, then by path.
    pub(crate) fn sort_by_use(&self, ixs: &mut [usize]) {
        ixs.sort_by_cached_key(|&ix| {
            let workspace = self.get(ix);
            (
                Reverse(self.last_used_in(workspace.place())),
                workspace.name.clone(),
                workspace.cwd().to_path_buf(),
            )
        });
    }

    /// The workspace whose directory is one of `places`, if any.
    pub(crate) fn find(&self, places: &[&Place]) -> Option<usize> {
        let known = places.iter().filter_map(|place| self.by_place.get(*place));
        known.min().copied()
    }

    /// Dates each of `machine`'s workspaces by its newest saved session,
    /// given as `(workspace, updated)`, and notifies if that changed any.
    /// Other machines' workspaces keep their dates. After a later page of a
    /// list it does nothing, and the folders new on it wait to be read: both
    /// come once, with the whole list.
    pub(crate) fn set_history(
        &mut self,
        machine: &MachineId,
        extent: Extent,
        sessions: impl IntoIterator<Item = (usize, i64)>,
        cx: &mut Context<'_, Self>,
    ) {
        if matches!(extent, Extent::LaterPage) {
            self.unread.append(&mut self.pending);
            return;
        }
        let theirs = |ix: &mut usize| self.list[*ix].machine() == machine;
        let theirs: Vec<_> = self.unread.extract_if(.., theirs).collect();
        for ix in theirs {
            self.read_soon(ix, cx);
        }
        let mut newest = vec![0_i64; self.list.len()];
        for (ix, updated) in sessions {
            newest[ix] = newest[ix].max(updated);
        }
        let mut changed = false;
        let theirs = self
            .list
            .iter_mut()
            .zip(newest)
            .filter(|(workspace, _)| workspace.machine() == machine);
        for (workspace, last_used) in theirs {
            if workspace.last_used != last_used {
                workspace.last_used = last_used;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Reads the repositories of `indices` in the background, with one
    /// call to each connected machine's daemon. A machine not connected
    /// waits for [`Self::set_host`]; one whose rho is too old keeps its
    /// folder names. With the folder of the session on screen, it reads the
    /// repositories that holds.
    pub(crate) fn read(&self, indices: &[usize], cx: &mut Context<'_, Self>) {
        self.read_folders(indices, Held::OnScreen, cx);
    }

    fn read_folders(&self, indices: &[usize], held: Held, cx: &mut Context<'_, Self>) {
        let by_machine = self
            .hosts
            .iter()
            .filter_map(|Hosted { machine, host, .. }| {
                let host = host.as_ref().ok()?;
                let theirs: Vec<usize> = indices
                    .iter()
                    .copied()
                    .filter(|&ix| self.list[ix].machine() == machine)
                    // A path travels as UTF-8; one other fails the whole call.
                    // Whether it is absolute is the daemon's to say, by its
                    // machine's rules, not this one's: on Windows, or in a
                    // browser, no Unix path is. Most are absolute, as
                    // daemons report them and typed paths are refused
                    // otherwise, but a project saved on another system may
                    // not be: rho answers it with why
                    // ([`Workspace::unread`]). A rho before 3.28 fails every
                    // read of its machine for it, which the sidebar then says.
                    .filter(|&ix| self.list[ix].cwd().to_str().is_some())
                    .collect();
                (!theirs.is_empty()).then(|| (machine.clone(), host.clone(), theirs))
            });
        let by_machine: Vec<_> = by_machine.collect();
        for (machine, host, indices) in by_machine {
            let dirs = self.dirs(&indices);
            let candidates = project_icon::CANDIDATES
                .iter()
                .map(|file| (*file).to_owned())
                .collect();
            cx.spawn(async move |this, cx| {
                let read = host.repos(&dirs, candidates).await;
                let _ = this.update(cx, |this, cx| match read {
                    // Its connection went while it read: the sidebar says so.
                    Err(_) if this.host(&machine).is_err() => {}
                    Ok(folders) => {
                        this.set_unread(&machine, None, cx);
                        let (repos, spotted): (Vec<_>, Vec<_>) = dirs
                            .iter()
                            .zip(&folders)
                            .map(|(dir, folder)| {
                                let spotted = folder.icon.as_ref().and_then(Spotted::from_git);
                                (Repo::from_git(dir, folder), spotted)
                            })
                            .unzip();
                        this.set_repos(&indices, repos, cx);
                        this.spotted(&host, &indices, spotted, cx);
                        let shown = this.shown.filter(|_| held == Held::OnScreen);
                        let shown = indices
                            .iter()
                            .zip(&folders)
                            .find(|(&ix, _)| Some(ix) == shown);
                        // One it couldn't look at keeps those it had.
                        let shown = shown.filter(|(_, folder)| folder.error.is_none());
                        if let Some((&ix, folder)) = shown {
                            this.set_held(ix, &folder.repos, cx);
                        }
                    }
                    Err(why) => this.set_unread(&machine, Some(why.to_string()), cx),
                });
            })
            .detach();
        }
    }

    /// Takes the icons a read spotted for `indices`: keeps each that hasn't
    /// changed, and reads the bytes of the rest through `host`. A read that
    /// fails leaves them as they were, for the next to read again.
    fn spotted(
        &mut self,
        host: &Host,
        indices: &[usize],
        spotted: Vec<Option<Spotted>>,
        cx: &mut Context<'_, Self>,
    ) {
        let mut settled = Vec::new();
        // Each file to read once, for every workspace of its project.
        let mut fetch: Vec<(Vec<usize>, PathBuf, Spotted)> = Vec::new();
        for (&ix, spotted) in indices.iter().zip(spotted) {
            let Some(spotted) = spotted else {
                settled.push((ix, None));
                continue;
            };
            let root = self.list[ix].root();
            let known = self
                .list
                .iter()
                .filter(|workspace| workspace.root() == root)
                .find_map(|workspace| ProjectIcon::settle(workspace.icon.as_ref(), &spotted));
            if let Some(icon) = known {
                settled.push((ix, Some(icon)));
                continue;
            }
            match fetch
                .iter_mut()
                .find(|(_, known, theirs)| *known == root.path && theirs.file() == spotted.file())
            {
                Some((theirs, _, _)) => theirs.push(ix),
                None => fetch.push((vec![ix], root.path.clone(), spotted)),
            }
        }
        self.set_icons(settled, cx);
        for (indices, root, spotted) in fetch {
            let host = host.clone();
            // Hashing the bytes takes milliseconds at the cap: off the UI thread.
            let read = cx
                .background_executor()
                .spawn(async move { project_icon::read(&host, &root, spotted).await });
            cx.spawn(async move |this, cx| {
                let Ok(icon) = read.await else {
                    return;
                };
                let icons = indices.into_iter().map(|ix| (ix, icon.clone()));
                let _ = this.update(cx, |this, cx| this.set_icons(icons, cx));
            })
            .detach();
        }
    }

    /// Takes each icon read for the workspace at its index, and notifies
    /// only if one changed.
    fn set_icons(
        &mut self,
        icons: impl IntoIterator<Item = (usize, Option<ProjectIcon>)>,
        cx: &mut Context<'_, Self>,
    ) {
        let mut changed = false;
        for (ix, icon) in icons {
            let workspace = &mut self.list[ix];
            if workspace.icon != icon {
                workspace.icon = icon;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn dirs(&self, indices: &[usize]) -> Vec<PathBuf> {
        indices
            .iter()
            .map(|&ix| self.list[ix].cwd().to_path_buf())
            .collect()
    }

    /// Records why `machine`'s repositories couldn't be read, or with
    /// `None` that they were. Each [`REREAD`] tries again, so stderr hears
    /// of a failure only when it changes.
    fn set_unread(&mut self, machine: &MachineId, why: Option<String>, cx: &mut Context<'_, Self>) {
        if self.repos_error(machine).map(SharedString::as_ref) == why.as_deref() {
            return;
        }
        self.repos_unread.retain(|(known, _)| known != machine);
        if let Some(why) = why {
            say_unread(machine, &why);
            self.repos_unread.push((machine.clone(), why.into()));
        }
        cx.notify();
    }

    /// Takes the repositories read for `indices`, and notifies only if one
    /// changed.
    fn set_repos(&mut self, indices: &[usize], repos: Vec<Repo>, cx: &mut Context<'_, Self>) {
        let mut changed = false;
        for (&ix, repo) in indices.iter().zip(repos) {
            let style = self.path_style(self.list[ix].machine());
            let workspace = &mut self.list[ix];
            if workspace.repo != repo {
                workspace.set_repo(repo, style);
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }
}

#[expect(
    clippy::print_stderr,
    reason = "rho-ui has no log; stderr reaches the terminal or the journal"
)]
fn say_unread(machine: &MachineId, why: &str) {
    eprintln!("rho-ui couldn't read the repositories on {machine}: {why}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_shows_as_tilde() {
        let home = Path::new("/home/me");
        assert_eq!(
            tilde(Path::new("/home/me/code/rho"), Some(home)),
            "~/code/rho"
        );
        assert_eq!(tilde(home, Some(home)), "~");
        assert_eq!(tilde(Path::new("/home/meg"), Some(home)), "/home/meg");
        assert_eq!(tilde(Path::new("/srv/x"), None), "/srv/x");
    }

    /// A Windows path under home reads `~\…`, not `~/…\…`, even as the
    /// verbatim path rho's daemon gives for the user's hooks file; another
    /// machine's Unix path keeps its `/`.
    #[cfg(windows)]
    #[test]
    fn windows_home_shows_as_tilde_with_its_separator() {
        let home = Path::new(r"C:\Users\me");
        let cases = [
            (r"C:\Users\me\.rho\config.toml", r"~\.rho\config.toml"),
            (r"\\?\C:\Users\me\.rho\hooks.toml", r"~\.rho\hooks.toml"),
            (r"\\?\C:\Users\me", "~"),
            (r"\\?\D:\code\rho", r"D:\code\rho"),
        ];
        for (path, shown) in cases {
            assert_eq!(tilde(Path::new(path), Some(home)), shown, "{path}");
        }
        let unix = Path::new("/home/me");
        assert_eq!(
            tilde(Path::new("/home/me/.rho/config.toml"), Some(unix)),
            "~/.rho/config.toml"
        );
    }
}
