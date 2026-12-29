//! What a machine offers a new session or lead ([`StartChoices`]): the
//! projects it may work in, the most recently used first, as rho-ui's
//! project picker orders them, and the runtimes that may run it, each with
//! its models.

use std::{
    cmp::Reverse,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use rho_ui_core::{
    Daemon, Host, Kind, ModelChoice, PermissionMode, ReasoningLevel, Runtime, RuntimeModels,
    SessionSummary,
};

use super::{host_error, path_text, subfolders};
use crate::{client::icons::Icons, event::ClientError};

/// What a new session or lead on a machine may start with.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StartChoices {
    /// The projects a session may start in and a lead may work in, the
    /// most recently used first, then those found in the rho home's
    /// `projects`, by name.
    pub projects: Vec<Project>,
    /// What may run a new session, rho's own loop first.
    pub runtimes: Vec<RuntimeChoice>,
    /// The mode new sessions inherit when supported by their runtime.
    pub mode: Option<PermissionMode>,
    /// The machine's home folder, which `~` names and browsing its folders
    /// starts from; `None` from a rho before 3.11, which reads no folders
    /// for the app and makes no lead's.
    pub home: Option<String>,
}

/// A project of a machine: a folder, and for a git repository, its main
/// checkout, which a session in one of its worktrees counts for.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Project {
    /// Its folder.
    pub path: String,
    /// Its folder's name.
    pub name: String,
    /// Whether it is a git repository, so a session may start in a new
    /// worktree of it. Unknown, and so offered, on a rho before 3.11.
    pub git: bool,
    /// When a session last worked in it, in Unix seconds; `None` for one
    /// no session worked in yet.
    pub used: Option<i64>,
}

/// A runtime a new session may run on.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RuntimeChoice {
    /// Which it is.
    pub runtime: Runtime,
    /// Its name, as rho-ui names it: "Rho", "Claude Code", "Antigravity".
    pub label: String,
    /// Why the machine can't run a session on it, in its daemon's words;
    /// `None` when it can.
    pub unavailable: Option<String>,
    /// The models a session on it may switch to before its first prompt,
    /// as far as the daemon knows them; a session on it opens on its
    /// default without one.
    pub models: Vec<ModelPick>,
    /// The modes the daemon offers, in picker order. Empty on older daemons.
    pub modes: Vec<PermissionMode>,
    /// The label of the default when it is among the offered models.
    pub default_model: Option<String>,
}

/// A model a session may run on.
#[derive(Clone, Debug, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ModelPick {
    /// Its provider, such as `anthropic`.
    pub provider: String,
    /// Its ID with the provider.
    pub model: String,
    /// What a picker shows, unique among its runtime's.
    pub label: String,
    /// The levels this model takes, when the daemon lists them.
    pub levels: Vec<ReasoningLevel>,
}

/// Reads what `daemon`'s machine offers.
pub(super) async fn read(daemon: &Daemon, icons: &Icons) -> Result<StartChoices, ClientError> {
    let saved = async { Ok::<_, ClientError>(daemon.list_sessions().await?.sessions) };
    let runtimes = async {
        let (models, default, mode) = match daemon.agent_settings().await {
            Ok(settings) => (
                settings.model_choices(),
                settings.conversation_model(),
                settings.permission_mode(),
            ),
            Err(_) => (daemon.list_models().await.unwrap_or_default(), None, None),
        };
        let mut choices = runtimes(daemon, &models).await?;
        if let Some(rho) = choices.iter_mut().find(|r| r.runtime == Runtime::Rho) {
            rho.default_model = models
                .iter()
                .find(|m| Some(m.model()) == default.as_ref())
                .map(|m| m.label().to_owned());
        }
        Ok::<_, ClientError>((choices, mode))
    };
    let (saved, (runtimes, mode)) = futures::future::try_join(saved, runtimes).await?;
    let Some(host) = daemon.host() else {
        return Ok(StartChoices {
            projects: folders_of(&saved, None),
            runtimes,
            mode,
            home: None,
        });
    };
    let info = host.info().await.map_err(host_error)?;
    let rho_home = Path::new(info.rho_home.as_str());
    // Folders the daemon won't read as repositories still offer
    // themselves; a connection gone fails it all, to be read again.
    let projects = match projects(host, icons, rho_home, &saved).await {
        Err(ClientError::Daemon { .. }) => folders_of(&saved, Some(rho_home)),
        read => read?,
    };
    Ok(StartChoices {
        projects,
        runtimes,
        mode,
        home: Some(info.home.as_str().to_owned()),
    })
}

/// The runtimes a new session may run on, rho's own first, each with its
/// models, as rho-ui's model picker offers them; rho's own alone on a
/// daemon before rho 3.10. `models` are those rho's own loop runs.
pub(crate) async fn runtimes(
    daemon: &Daemon,
    models: &[ModelChoice],
) -> Result<Vec<RuntimeChoice>, ClientError> {
    let Some(listed) = daemon.list_runtimes().await? else {
        return Ok(vec![rho(models)]);
    };
    let mut runtimes = Vec::with_capacity(listed.len());
    for info in listed {
        let runtime = info.runtime();
        let label = if info.preview() {
            format!("{} preview", runtime.name())
        } else {
            runtime.name().to_owned()
        };
        let unavailable = info.unavailable().map(str::to_owned);
        let permissions = PermissionMode::ALL
            .into_iter()
            .filter(|m| info.permission_modes().is_some_and(|list| list.contains(m)))
            .collect();
        let choice = match info.models() {
            RuntimeModels::Session => RuntimeChoice {
                label,
                unavailable,
                modes: permissions,
                ..rho(models)
            },
            RuntimeModels::Listed { models, default } => RuntimeChoice {
                runtime,
                label,
                unavailable,
                modes: permissions,
                default_model: models
                    .iter()
                    .find(|choice| choice.model() == default)
                    .map(|choice| choice.label().to_owned()),
                models: models.iter().map(pick).collect(),
            },
            RuntimeModels::Unlisted => RuntimeChoice {
                runtime,
                label,
                unavailable,
                modes: permissions,
                models: Vec::new(),
                default_model: None,
            },
        };
        runtimes.push(choice);
    }
    Ok(runtimes)
}

/// rho's own loop, with the models a session on it may switch to, the
/// person's favorites first.
fn rho(models: &[ModelChoice]) -> RuntimeChoice {
    RuntimeChoice {
        runtime: Runtime::Rho,
        label: Runtime::Rho.name().to_owned(),
        unavailable: None,
        modes: Vec::new(),
        models: models.iter().map(pick).collect(),
        default_model: None,
    }
}

pub(crate) fn pick(choice: &ModelChoice) -> ModelPick {
    ModelPick {
        provider: choice.model().provider().to_owned(),
        model: choice.model().model().to_owned(),
        label: choice.label().to_owned(),
        levels: choice.reasoning().unwrap_or_default().to_vec(),
    }
}

/// The projects on the machine `host` reaches, whose rho home is
/// `rho_home` and whose saved sessions are `saved`: the folders those work
/// in, each a git repository's main checkout for one in it or a worktree
/// of it, dated by its newest session; then those in the rho home's `projects`, rho-ui's clone
/// folder unless set otherwise. A lead's or a scratch session's folder is
/// in no project, and one under the rho home, as a worktree since
/// removed, names none.
// rho-ui-core: rho-ui lists the person's projects, kept in its own state
// database (`projects.rs`), which the phone can't read; it dates them by
// the saved sessions (`workspaces.rs`, `last_used_in`). The phone takes
// the projects its machines' sessions worked in instead.
async fn projects(
    host: &Host,
    icons: &Icons,
    rho_home: &Path,
    saved: &[SessionSummary],
) -> Result<Vec<Project>, ClientError> {
    let clones = rho_home.join("projects");
    let used = last_used(saved);
    let found = found_in(host, &clones).await;
    // The newest, so a long history doesn't run git that many times.
    let mut recent: Vec<(&PathBuf, &i64)> = used.iter().collect();
    recent.sort_by_key(|(_, at)| Reverse(**at));
    let mut folders: Vec<PathBuf> = recent
        .into_iter()
        .take(MOST_FOLDERS)
        .map(|(folder, _)| folder.clone())
        .collect();
    let found: Vec<PathBuf> = found
        .into_iter()
        .filter(|folder| !folders.contains(folder))
        .collect();
    folders.extend(found);
    let read = icons.repos(host, &folders).await.map_err(host_error)?;
    let mut projects: BTreeMap<PathBuf, Project> = BTreeMap::new();
    for (folder, read) in folders.iter().zip(read) {
        let path = PathBuf::from(read.project.as_str());
        if !offered(&path, rho_home) {
            continue;
        }
        let project = projects.entry(path).or_insert_with_key(|path| Project {
            path: path_text(path),
            name: folder_name(path),
            git: false,
            used: None,
        });
        project.git |= read.repo.is_some();
        project.used = project.used.max(used.get(folder).copied());
    }
    Ok(ordered(projects.into_values().collect()))
}

/// The most folders [`projects`] reads as repositories, the newest: a few
/// weeks of a busy person's sessions, worktrees included.
const MOST_FOLDERS: usize = 100;

/// The folders in `clones`, the clone folder, but hidden ones: projects
/// for as long as they are there. None if it can't be read.
// rho-ui-core: rho-ui finds them so (`cloning::find_projects`); restated
// here.
async fn found_in(host: &Host, clones: &Path) -> Vec<PathBuf> {
    let Ok(look) = host.look(None, Some(clones)).await else {
        return Vec::new();
    };
    let Ok((real, listed)) = subfolders(look, clones) else {
        return Vec::new();
    };
    listed
        .into_iter()
        .map(|subfolder| real.join(subfolder.name))
        .collect()
}

/// Whether `project` is one to offer: none the rho home keeps for itself
/// (worktrees, leads' folders, scratch), but its clone folder's.
fn offered(project: &Path, rho_home: &Path) -> bool {
    !project.starts_with(rho_home) || project.starts_with(rho_home.join("projects"))
}

/// The project choosing `folder` starts in, as rho-ui adds a folder: for
/// one in a git repository, its main checkout; the folder itself where it
/// can't be read as one.
pub(super) async fn project_of(host: &Host, icons: &Icons, folder: &Path) -> Project {
    let read = icons
        .repos(host, &[folder.to_path_buf()])
        .await
        .unwrap_or_default();
    let (path, git) = read.into_iter().next().map_or_else(
        || (folder.to_path_buf(), false),
        |read| (PathBuf::from(read.project.as_str()), read.repo.is_some()),
    );
    Project {
        name: folder_name(&path),
        path: path_text(&path),
        git,
        used: None,
    }
}

/// When a session last worked in each folder `saved` work in, in Unix
/// seconds; a lead's own folder is in no project.
fn last_used(saved: &[SessionSummary]) -> BTreeMap<PathBuf, i64> {
    let mut used: BTreeMap<PathBuf, i64> = BTreeMap::new();
    for session in saved {
        if session.agent().map(Kind::of) == Some(Kind::Lead) {
            continue;
        }
        let at = i64::try_from(session.updated_at()).unwrap_or(i64::MAX);
        let newest = used.entry(session.cwd().to_path_buf()).or_insert(at);
        *newest = (*newest).max(at);
    }
    used
}

/// The folders `saved` work in, where they can't be read as repositories,
/// as on a daemon before rho 3.11, but those `rho_home` keeps for itself:
/// each its own project, which may be a git repository, so a new worktree
/// is offered and its daemon says if not.
fn folders_of(saved: &[SessionSummary], rho_home: Option<&Path>) -> Vec<Project> {
    let projects = last_used(saved)
        .into_iter()
        .filter(|(path, _)| rho_home.is_none_or(|rho_home| offered(path, rho_home)))
        .map(|(path, at)| Project {
            path: path_text(&path),
            name: folder_name(&path),
            git: true,
            used: Some(at),
        })
        .collect();
    ordered(projects)
}

/// `projects`, the most recently used first, then those never used, by
/// name.
fn ordered(mut projects: Vec<Project>) -> Vec<Project> {
    projects.sort_by(|a, b| {
        b.used
            .cmp(&a.used)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.path.cmp(&b.path))
    });
    projects
}

fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path_text(path),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str, used: Option<i64>) -> Project {
        Project {
            path: format!("/home/m/{name}"),
            name: name.to_owned(),
            git: true,
            used,
        }
    }

    /// Newest first, then the ones never used, by name whatever its case.
    #[test]
    fn recent_projects_come_first() {
        let listed = ordered(vec![
            project("zeta", None),
            project("old", Some(10)),
            project("Alpha", None),
            project("new", Some(20)),
        ]);
        let names: Vec<&str> = listed.iter().map(|project| project.name.as_str()).collect();
        assert_eq!(names, ["new", "old", "Alpha", "zeta"]);
    }
}
