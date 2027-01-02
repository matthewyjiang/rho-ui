//! The fake daemon's hooks files, as text: the user's `~/.rho/hooks.toml`
//! and each project's `.rho/hooks.toml`. `rho/hooks/file/*` (the user's),
//! `rho/hooks/config/*` and `rho/hooks/list` all read the same text, so
//! the two method families give one file one revision, as rho's one store
//! does. A put or remove rewrites the file whole (rho keeps its comments;
//! the fake needn't).
//!
//! Each file starts as a seed: the user's runs `notify` when a run ends; a
//! project's runs `./scripts/fmt.sh` before an edit, but
//! [`super::INVALID_HOOKS_WORKSPACE`]'s doesn't parse. Projects are
//! trusted as a session the client opens, but for that one, which always is.
//! A wrong entry, or a broken file, costs a session only itself.

mod check;
mod list;

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

use rho_protocol::{
    ConfigRevision, ErrorCode, HookConfigChange, HookConfigEntry, HooksConfigGetResponse,
    HooksConfigScope, HooksConfigSetParams, HooksFileGetResponse, HooksFileSetParams,
    HooksProjectTrust, RpcError, SessionId,
};
use serde_json::{Map, Value};

use super::configured::{in_workspace, rho_home};
use super::INVALID_HOOKS_WORKSPACE;
use crate::HookTrust;

const USER_SEED: &str = "version = 1\n\n[[hook]]\nid = \"notify\"\non = \"run_completed\"\n\
command = [\"notify-send\", \"rho: turn done\"]\ntimeout = \"5s\"\n";

const PROJECT_SEED: &str = "version = 1\n\n[[hook]]\nid = \"fmt\"\non = \"before_tool_use\"\n\
tools = [\"edit\", \"write\"]\ncommand = [\"./scripts/fmt.sh\", \"--check\"]\ntimeout = \"30s\"\n\
env = [\"RHO_TOOL_NAME\"]\n";

const BROKEN_SEED: &str = "version = 1\n\n[[hook]]\nid\n";

/// The revision of a file's text: equal text, equal revision.
fn revision(text: Option<&str>) -> ConfigRevision {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    ConfigRevision::new(format!("{:x}", hasher.finish()))
}

fn invalid_params(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::InvalidParams, message.into())
}

/// Whether an observe says what the session runs without.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Observers {
    Untold,
    Told,
}

/// The hooks files, by whose they are.
#[derive(Debug)]
pub(super) struct FakeHooksFiles {
    pub(super) observers: Observers,
    user: Option<String>,
    /// Each project's that was read or written, by its workspace; one not
    /// here is its seed.
    projects: HashMap<PathBuf, Option<String>>,
    programs: Programs,
    pub(super) open_sessions: TakesHooks,
}

/// What the sessions open make of saved hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TakesHooks {
    /// Each takes them.
    All,
    /// This one started without such a hook.
    NotS1,
    /// Rho is from before saves reached open sessions.
    Unserved,
}

impl TakesHooks {
    /// Those a save names as keeping the hooks they run.
    pub(super) fn needs_reopen(self) -> Option<Vec<SessionId>> {
        match self {
            Self::All => Some(Vec::new()),
            Self::NotS1 => Some(vec![SessionId::new("s1")]),
            Self::Unserved => None,
        }
    }
}

/// Whether the programs under `/nonexistent/` are there, which rho refuses
/// a hook naming while they aren't.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Programs {
    Missing,
    /// There after all, from [`FakeHooksFiles::add_programs`].
    Present,
}

impl Default for FakeHooksFiles {
    fn default() -> Self {
        Self {
            observers: Observers::Untold,
            user: Some(USER_SEED.to_owned()),
            projects: HashMap::new(),
            programs: Programs::Missing,
            open_sessions: TakesHooks::All,
        }
    }
}

/// Whose file, and where its project is.
#[derive(Clone, Copy)]
pub(super) enum Whose<'a> {
    User,
    Project(&'a Path),
}

impl FakeHooksFiles {
    /// The text of `whose` file; `None` when there is none.
    pub(super) fn text(&mut self, whose: Whose<'_>) -> &mut Option<String> {
        match whose {
            Whose::User => &mut self.user,
            Whose::Project(workspace) => self
                .projects
                .entry(workspace.to_path_buf())
                .or_insert_with(|| {
                    let seed = if workspace == Path::new(INVALID_HOOKS_WORKSPACE) {
                        BROKEN_SEED
                    } else {
                        PROJECT_SEED
                    };
                    Some(seed.to_owned())
                }),
        }
    }

    /// Where `whose` file is.
    pub(super) fn path(whose: Whose<'_>) -> PathBuf {
        match whose {
            Whose::User => rho_home().join("hooks.toml"),
            Whose::Project(workspace) => in_workspace(workspace, ".rho/hooks.toml"),
        }
    }

    /// How a client that says `client` trusts `workspace`'s project hooks.
    pub(super) fn trust(workspace: &Path, client: HookTrust) -> HooksProjectTrust {
        if client == HookTrust::Trusted || workspace == Path::new(INVALID_HOOKS_WORKSPACE) {
            HooksProjectTrust::Trusted
        } else {
            HooksProjectTrust::Untrusted
        }
    }

    /// Answers `rho/hooks/file/get`.
    pub(super) fn get_user_file(&self) -> HooksFileGetResponse {
        HooksFileGetResponse::new(
            Self::path(Whose::User),
            revision(self.user.as_deref()),
            self.user.clone(),
        )
    }

    /// Answers `rho/hooks/file/set`. A hook whose program is under
    /// `/nonexistent/` is missing here, until [`Self::add_programs`], so
    /// the file is refused, as rho refuses a program named by a path the
    /// machine lacks. The revision is checked first, as rho checks it.
    pub(super) fn set_user_file(
        &mut self,
        params: HooksFileSetParams,
    ) -> Result<ConfigRevision, RpcError> {
        if params.revision != revision(self.user.as_deref()) {
            return Err(RpcError::new(
                ErrorCode::ConfigConflict,
                "the hooks file changed since it was read",
            ));
        }
        if let Some(text) = params.text.as_deref() {
            let loads = check::loads(text, Whose::User, self.programs).map_err(invalid_params)?;
            if let Some(wrong) = loads.wrong.into_iter().next() {
                return Err(invalid_params(wrong.error));
            }
        }
        self.user = params.text;
        Ok(revision(self.user.as_deref()))
    }

    /// Replaces the user's file with `text`, or deletes it, as a hand edit
    /// does.
    pub(super) fn edit_user(&mut self, text: Option<String>) {
        self.user = text;
    }

    /// The user's file's text.
    pub(super) fn user(&self) -> Option<String> {
        self.user.clone()
    }

    /// The project's file in `workspace`, as a read of it finds it.
    pub(super) fn project(&mut self, workspace: &Path) -> Option<String> {
        self.text(Whose::Project(workspace)).clone()
    }

    /// Puts the programs under `/nonexistent/` in place.
    pub(super) fn add_programs(&mut self) {
        self.programs = Programs::Present;
    }

    /// Answers `rho/hooks/config/get`.
    pub(super) fn get_config(
        &mut self,
        scope: &HooksConfigScope,
    ) -> Result<HooksConfigGetResponse, RpcError> {
        let whose = whose(scope);
        let text = self.text(whose).clone();
        let hooks = check::entries(text.as_deref())
            .map_err(|error| RpcError::new(ErrorCode::ConfigInvalid, error))?;
        Ok(HooksConfigGetResponse::new(
            Self::path(whose),
            revision(text.as_deref()),
            hooks,
        ))
    }

    /// Answers `rho/hooks/config/set`: every change, or none. As rho from
    /// 3.36, it takes a file whose other wrong entries stay as they were.
    pub(super) fn set_config(
        &mut self,
        params: &HooksConfigSetParams,
    ) -> Result<ConfigRevision, RpcError> {
        let whose = whose(&params.scope);
        let programs = self.programs;
        let text = self.text(whose);
        if params.revision != revision(text.as_deref()) {
            return Err(RpcError::new(
                ErrorCode::ConfigConflict,
                "the hooks file changed since it was read",
            ));
        }
        let mut hooks = check::entries(text.as_deref())
            .map_err(|error| RpcError::new(ErrorCode::ConfigInvalid, error))?;
        let before = hooks.clone();
        for change in &params.changes {
            apply(&mut hooks, change)?;
        }
        let written = |id: &str| {
            (params.changes.iter())
                .any(|it| matches!(it, HookConfigChange::Put { id: put, .. } if put == id))
        };
        let stays = |hook: &HookConfigEntry| before.contains(hook) && !written(&hook.id);
        check::file(&hooks, stays, whose, programs).map_err(invalid_params)?;
        *text = Some(check::render(&hooks));
        Ok(revision(text.as_deref()))
    }
}

fn whose(scope: &HooksConfigScope) -> Whose<'_> {
    match scope {
        HooksConfigScope::User => Whose::User,
        HooksConfigScope::Project { workspace } => Whose::Project(workspace),
    }
}

/// Applies one put or remove, as rho does: a put keeps the hook's place,
/// or goes last; `enabled = true`, the default, isn't written.
fn apply(hooks: &mut Vec<HookConfigEntry>, change: &HookConfigChange) -> Result<(), RpcError> {
    match change {
        HookConfigChange::Put { id, value } => {
            let Value::Object(fields) = value else {
                return Err(invalid_params(format!("hook '{id}' is not a table")));
            };
            if fields.contains_key("id") {
                return Err(invalid_params(format!("hook '{id}': value holds `id`")));
            }
            let fields: Map<String, Value> = fields
                .iter()
                .filter(|(key, value)| !(*key == "enabled" && **value == Value::Bool(true)))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            let hook = HookConfigEntry::new(id.clone(), Value::Object(fields));
            match hooks.iter_mut().find(|it| it.id == *id) {
                Some(it) => *it = hook,
                None => hooks.push(hook),
            }
        }
        HookConfigChange::Remove { id } => {
            let before = hooks.len();
            hooks.retain(|it| it.id != *id);
            if hooks.len() == before {
                return Err(invalid_params(format!("no hook '{id}' to remove")));
            }
        }
    }
    Ok(())
}
