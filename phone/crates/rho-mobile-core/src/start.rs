//! Starting a session or a lead from the app, as rho-ui's desktop starts
//! one from its draft (rho-ui's `draft.rs` and `app/opening.rs`): what a
//! machine offers to start with ([`Client::start_choices`], and its
//! folders, [`Client::folders`]), then opening the session
//! ([`Client::open_session`], [`Client::open_lead`]), which the app follows
//! with [`Client::attach`] and runs with its first [`Client::prompt`], as
//! rho-ui-core's `Daemon::new_session` asks.
//!
//! Until its first prompt a session is saved nowhere, and its daemon
//! discards it once nothing follows it, with a worktree made for it while
//! that is still clean: a start that fails, or that the app gives up on,
//! leaves nothing behind once the app lets the session go
//! ([`Client::detach`]).

use std::path::{Path, PathBuf};

use rho_ui_core::{
    folders::{self, Folder, FolderMaker, PathStyle, Root},
    session_list::{NEW_LEAD, NEW_SESSION},
    Checkout, Daemon, Host, HostError, Kind, ModelRef, OpenWith, OptionChange, PermissionMode,
    ReasoningLevel, Runtime, Session, SessionSetup,
};

use crate::{client::Client, event::ClientError};

mod choices;

pub(crate) use choices::{pick, runtimes};
pub use choices::{ModelPick, Project, RuntimeChoice, StartChoices};

// rho-ui-core's own, restated for UniFFI as `event.rs` restates its
// connection failure: the docs are rho-ui-core's, word for word.

/// What runs a session's turns.
#[uniffi::remote(Enum)]
pub enum Runtime {
    /// rho's own loop, on any model the session's auth reaches.
    Rho,
    /// Claude Code, running rho's built-in session agent for it.
    ClaudeCode,
    /// Antigravity, running rho's built-in session agent for it.
    Antigravity,
    /// Devin, in Devin Cloud, running rho's built-in session agent for it
    /// (rho 3.18).
    Devin,
    /// Kiro, through its CLI, running rho's built-in session agent for it.
    Kiro,
}

/// Whether a session is a lead: one opened as rho's [`LEAD_AGENT`], which
/// runs a goal through sessions it starts. A lead works in a folder of its
/// own, in no project.
///
/// [`LEAD_AGENT`]: rho_ui_core::LEAD_AGENT
#[uniffi::remote(Enum)]
pub enum Kind {
    /// A plain session.
    Session,
    /// A lead.
    Lead,
}

/// Where a new session works.
#[uniffi::remote(Enum)]
pub enum Checkout {
    /// In its workspace, as it is.
    Local,
    /// In a git worktree the daemon adds for it, on a new branch from the
    /// repository's `HEAD`, so sessions in one repository never write the
    /// same files. The daemon removes the worktree once it is clean and
    /// merged, and keeps the branch.
    NewWorktree,
}

/// A new session, as the app's sheet sets it up.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct NewSession {
    /// The folder it works in, a [`Project::path`] or one browsed to.
    pub folder: String,
    /// In the folder itself, or in a new worktree of its repository.
    pub checkout: Checkout,
    /// One of the runtime choices the machine offers.
    pub runtime: Runtime,
    /// Settings for this runtime.
    pub settings: StartSettings,
}

/// Settings chosen before opening a session or a lead. An unset choice
/// leaves the daemon's default alone.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct StartSettings {
    /// A model on this runtime.
    pub model: Option<ModelPick>,
    /// The permission mode to open in.
    pub mode: Option<PermissionMode>,
    /// A level the chosen model supports.
    pub reasoning: Option<ReasoningLevel>,
}

impl StartSettings {
    fn open_with(&self, runtime: Runtime) -> OpenWith {
        OpenWith {
            mode: self.mode,
            model: self
                .model
                .as_ref()
                .map(|m| ModelRef::new(&m.provider, &m.model)),
            ..OpenWith::on(runtime)
        }
    }

    async fn finish(self, daemon: &Daemon, setup: SessionSetup) -> Result<String, ClientError> {
        let session = Session::from_setup(setup);
        let id = session.id();
        // Older daemons ignore settings at open. Set the model first:
        // switching can change the available reasoning levels.
        let options = session.options();
        let changes = [
            self.model
                .map(ModelPick::into_ref)
                .filter(|model| Some(model) != options.map(|o| o.model().current()))
                .map(OptionChange::Model),
            self.mode
                .filter(|mode| {
                    Some(*mode)
                        != options
                            .and_then(|o| o.permission_mode())
                            .map(rho_ui_core::Choices::current)
                })
                .map(OptionChange::PermissionMode),
            self.reasoning.map(OptionChange::Reasoning),
        ];
        for change in changes.into_iter().flatten() {
            if let Err(error) = daemon.set_option(id, change).await {
                let _ = daemon.detach(id).await;
                return Err(error.into());
            }
        }
        Ok(id.as_str().to_owned())
    }
}

/// A folder of a machine and its subfolders, as [`Client::folders`] reads
/// them.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Folders {
    /// The folder, its symlinks resolved.
    pub path: String,
    /// The project choosing it starts in, as rho-ui adds a folder: for one
    /// in a git repository, a worktree of it included, its main checkout.
    pub project: Project,
    /// Its subfolders but hidden ones, by name.
    pub subfolders: Vec<Subfolder>,
}

/// One of [`Folders::subfolders`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Subfolder {
    /// Its name.
    pub name: String,
    /// Its path.
    pub path: String,
    /// Whether it is the top of a git checkout.
    pub git: bool,
}

/// A session [`Client::open_session`] or [`Client::open_lead`] opened,
/// which saved nothing yet: follow it and send its first prompt, or give it
/// up with [`Client::let_go`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Opened {
    /// Its ID.
    pub session: String,
    /// The folder made for it, a lead's; `None` for a session in a folder
    /// that was there.
    pub folder: Option<String>,
}

/// What the sheet starting a session of `kind` is titled, in rho-ui's
/// words: "New session", "New lead".
#[uniffi::export]
pub fn start_title(kind: Kind) -> String {
    match kind {
        Kind::Session => NEW_SESSION,
        Kind::Lead => NEW_LEAD,
    }
    .to_owned()
}

/// What a new session of `kind`, on `runtime`, asks of its empty
/// composer, in rho-ui's words: "Ask Rho to do something", "Ask Claude
/// Code to do something", or for a lead, "What should this lead get done?".
#[uniffi::export]
pub fn prompt_hint(kind: Kind, runtime: Runtime) -> String {
    kind.placeholder_on(runtime.external())
}

#[uniffi::export]
impl Client {
    /// What a new session or lead on `machine` may start with: the
    /// projects it may work in, the most recently used first, and what may
    /// run it.
    ///
    /// # Errors
    ///
    /// If the machine isn't connected, or its daemon doesn't answer.
    pub async fn start_choices(&self, machine: &str) -> Result<StartChoices, ClientError> {
        let (daemon, icons) = self.project_host(machine)?;
        choices::read(&daemon, &icons).await
    }

    /// `folder` of `machine` and its subfolders, or with `None`, the
    /// machine's home folder: for browsing to a folder no session worked
    /// in yet.
    ///
    /// # Errors
    ///
    /// If the machine isn't connected, or the folder can't be read.
    pub async fn folders(
        &self,
        machine: &str,
        folder: Option<String>,
    ) -> Result<Folders, ClientError> {
        let (daemon, icons) = self.project_host(machine)?;
        let (host, style) = host_of(&daemon)?;
        let folder = match folder {
            Some(folder) => PathBuf::from(folder),
            None => PathBuf::from(host.info().await.map_err(host_error)?.home.as_str()),
        };
        let listing = folders::listing(host, &folder)
            .await
            .map_err(host_error)?
            .map_err(|why| ClientError::Daemon {
                message: format!("Can't read {}: {why}", folder.display()),
            })?;
        let real = listing.real.as_deref().unwrap_or(&folder);
        let subfolders = listing
            .visible()
            .map(|subfolder| Subfolder {
                path: path_text(&style.join(real, subfolder.name.as_ref())),
                git: subfolder.git.is_some(),
                name: subfolder.name.clone(),
            })
            .collect();
        Ok(Folders {
            path: path_text(real),
            project: choices::project_of(host, style, &icons, real).await,
            subfolders,
        })
    }

    /// Opens a new session on `machine` as `new` sets it up. Nothing
    /// follows it yet: [`Self::attach`] it, then send its first
    /// [`Self::prompt`], which saves it; or give it up with
    /// [`Self::let_go`].
    ///
    /// # Errors
    ///
    /// If the machine isn't connected, or its daemon can't open the
    /// session: a folder in no git repository for a new worktree, a
    /// runtime the machine can't run, or a model it refuses, which leaves
    /// no session behind.
    pub async fn open_session(
        &self,
        machine: &str,
        new: NewSession,
    ) -> Result<Opened, ClientError> {
        let (daemon, _write) = self.daemon_for_write(machine)?;
        let setup = daemon
            .new_session(
                Path::new(&new.folder),
                &[],
                new.checkout,
                new.settings.open_with(new.runtime),
            )
            .await?;
        Ok(Opened {
            session: new.settings.finish(&daemon, setup).await?,
            folder: None,
        })
    }

    /// Opens a new lead on `machine`, as rho-ui's desktop does: in a folder
    /// of its own in the rho home's `leads`, named from `first_prompt`,
    /// whose tools reach `projects` too. Follow it and send `first_prompt`
    /// as [`Self::open_session`] says.
    ///
    /// # Errors
    ///
    /// If the machine isn't connected, its rho has no lead agent, or a project
    /// isn't a folder there. The folder made for it goes again.
    pub async fn open_lead(
        &self,
        machine: &str,
        projects: Vec<String>,
        first_prompt: &str,
        settings: StartSettings,
    ) -> Result<Opened, ClientError> {
        let (daemon, _write) = self.daemon_for_write(machine)?;
        let (host, style) = host_of(&daemon)?;
        let maker = FolderMaker::new(Root::Leads, host.clone(), style);
        let folder = Folder::named_from(Root::Leads, first_prompt);
        let dir = maker.make(&folder).await.map_err(host_error)?;
        let projects: Vec<PathBuf> = projects.into_iter().map(PathBuf::from).collect();
        let opened = match daemon
            .new_lead(&dir, &projects, settings.open_with(Runtime::Rho))
            .await
        {
            Ok(setup) => settings.finish(&daemon, setup).await,
            Err(error) => Err(error.into()),
        };
        match opened {
            Ok(session) => Ok(Opened {
                session,
                folder: Some(path_text(&dir)),
            }),
            Err(error) => {
                maker.unmake(&dir).await;
                Err(error)
            }
        }
    }

    /// Gives up `opened` on `machine` before its first prompt went: stops
    /// following it, so its daemon discards it, unsaved, with a worktree
    /// made for it while still clean, and removes the folder made for it
    /// while that is empty, so a try again takes its name, as rho-ui's
    /// desktop gives up a start. Best effort: a machine gone meanwhile
    /// discards it itself.
    pub async fn let_go(&self, machine: &str, opened: Opened) {
        let _ = self.detach(machine, &opened.session).await;
        let (Ok(daemon), Some(folder)) = (self.daemon(machine), opened.folder) else {
            return;
        };
        if let Some(host) = daemon.host() {
            let _ = host.remove_empty_folder(Path::new(&folder)).await;
        }
    }
}

/// The host calls of `daemon`'s machine, and the rules its paths follow.
fn host_of(daemon: &Daemon) -> Result<(&Host, PathStyle), ClientError> {
    let host = daemon.host().ok_or_else(|| ClientError::Daemon {
        message: "rho there is too old for this; update it".to_owned(),
    })?;
    Ok((host, PathStyle::remote(daemon.info().paths())))
}

/// Why a host call failed, as the app tells it.
fn host_error(error: HostError) -> ClientError {
    match error {
        HostError::Daemon(error) => error.into(),
        HostError::Unknown => ClientError::Daemon {
            message: "rho there answered in a way this app doesn't know; update the app".to_owned(),
        },
        other @ (HostError::Unnamable(_) | HostError::TooLong { .. }) => ClientError::Daemon {
            message: other.to_string(),
        },
    }
}

/// `path` as the app shows it and sends it back. A host path is UTF-8:
/// no host call names one that isn't.
fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl ModelPick {
    fn into_ref(self) -> ModelRef {
        ModelRef::new(self.provider, self.model)
    }
}
