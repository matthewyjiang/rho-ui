//! `rho/hooks/list` from the hooks files' text: each file's status, and
//! the hooks it defines as a session would see them.

use std::path::{Path, PathBuf};

use rho_protocol::{
    HookConfigEntry, HookContract, HookStatus, HookTools, HookWarning, HooksFile, HooksFileScope,
    HooksFileStatus, HooksListResponse, HooksProjectTrust,
};
use serde_json::Value;

use super::check::{self, event, strings};
use super::{FakeHooksFiles, Whose};
use crate::fake_daemon::configured::{in_workspace, rho_home};
use crate::hook_draft::timeout_millis;
use crate::HookTrust;

/// The edit tools a session may register, one of which it does.
const EDIT_TOOLS: [&str; 3] = ["edit", "write", "apply_patch"];

/// One file as read: its hooks, or why it doesn't load.
struct Read {
    path: PathBuf,
    scope: HooksFileScope,
    status: HooksFileStatus,
    hooks: Vec<HookConfigEntry>,
    /// A project's: whether the client trusts it, file or not.
    trust: Option<HooksProjectTrust>,
}

impl FakeHooksFiles {
    /// The user's file, then `workspace`'s project's, as `rho/hooks/list`
    /// lists them to a client that trusts projects as `client` says.
    pub(in crate::fake_daemon) fn list(
        &mut self,
        workspace: Option<&Path>,
        client: HookTrust,
    ) -> HooksListResponse {
        let mut files = vec![self.read(Whose::User, client)];
        if let Some(workspace) = workspace {
            files.push(self.read(Whose::Project(workspace), client));
        }
        // A file a session would load that doesn't stops every hook.
        let broken = files.iter().find_map(|file| match &file.status {
            HooksFileStatus::Invalid { .. } => Some(file.path.clone()),
            _ => None,
        });
        if let Some(by) = broken {
            for file in &mut files {
                if file.status == HooksFileStatus::Loaded {
                    file.status = HooksFileStatus::Disabled { by: by.clone() };
                }
            }
        }
        let files = files
            .into_iter()
            .map(|file| {
                let hooks = contracts(&file, workspace);
                let listed = HooksFile::new(file.path, file.scope, file.status, hooks);
                match file.trust {
                    Some(trust) => listed.with_trust(trust),
                    None => listed,
                }
            })
            .collect();
        HooksListResponse::new(files)
    }

    fn read(&mut self, whose: Whose<'_>, client: HookTrust) -> Read {
        let programs = self.programs;
        let text = self.text(whose).clone();
        let path = Self::path(whose);
        // rho says whether it trusts a project's file, file or not; the
        // user's always loads.
        let (scope, trust) = match whose {
            Whose::User => (HooksFileScope::User, None),
            Whose::Project(workspace) => (
                HooksFileScope::Project,
                Some(Self::trust(workspace, client)),
            ),
        };
        let trusted = trust != Some(HooksProjectTrust::Untrusted);
        let parsed = text
            .as_deref()
            .map_or(Ok(Vec::new()), |text| check::loads(text, whose, programs));
        let (status, hooks) = match (text, parsed) {
            (None, _) => (HooksFileStatus::Absent, Vec::new()),
            (Some(_), Ok(hooks)) if trusted => (HooksFileStatus::Loaded, hooks),
            (Some(_), Ok(hooks)) => (HooksFileStatus::Untrusted { error: None }, hooks),
            (Some(_), Err(error)) if trusted => (HooksFileStatus::Invalid { error }, Vec::new()),
            (Some(_), Err(error)) => (
                HooksFileStatus::Untrusted { error: Some(error) },
                Vec::new(),
            ),
        };
        Read {
            path,
            scope,
            status,
            hooks,
            trust,
        }
    }
}

/// `file`'s hooks, those its file turns off last.
fn contracts(file: &Read, workspace: Option<&Path>) -> Vec<HookContract> {
    let (prefix, root) = match file.scope {
        HooksFileScope::Project => ("project", workspace.map(Path::to_path_buf)),
        _ => ("user", None),
    };
    let status = |hook: &HookConfigEntry| match &file.status {
        HooksFileStatus::Untrusted { .. } => HookStatus::Untrusted,
        HooksFileStatus::Disabled { .. } => HookStatus::Disabled,
        _ if hook.value.get("enabled") == Some(&Value::Bool(false)) => HookStatus::Off,
        _ => HookStatus::Active,
    };
    let mut hooks: Vec<HookContract> = file
        .hooks
        .iter()
        .map(|hook| contract(hook, prefix, root.as_deref(), status(hook)))
        .collect();
    hooks.sort_by_key(|hook| hook.status == HookStatus::Off);
    hooks
}

fn contract(
    hook: &HookConfigEntry,
    prefix: &str,
    root: Option<&Path>,
    status: HookStatus,
) -> HookContract {
    let value = &hook.value;
    let patterns: Vec<String> = strings(value.get("tools"))
        .into_iter()
        .map(str::to_owned)
        .collect();
    let named: Vec<&str> = EDIT_TOOLS
        .into_iter()
        .filter(|tool| patterns.iter().any(|it| it == tool))
        .collect();
    let warnings = if named.is_empty() || named.len() == EDIT_TOOLS.len() {
        Vec::new()
    } else {
        let missing = EDIT_TOOLS
            .into_iter()
            .filter(|tool| !named.contains(tool))
            .map(str::to_owned)
            .collect();
        vec![HookWarning::MissingEditTools { tools: missing }]
    };
    let mut command: Vec<String> = strings(value.get("command"))
        .into_iter()
        .map(str::to_owned)
        .collect();
    if let (Some(root), Some(program)) = (root, command.first_mut()) {
        if let Some(relative) = program.strip_prefix("./") {
            *program = in_workspace(root, relative).display().to_string();
        }
    }
    let mut environment: Vec<String> = strings(value.get("env"))
        .into_iter()
        .map(str::to_owned)
        .collect();
    environment.sort_unstable();
    let timeout = value.get("timeout").and_then(Value::as_str).unwrap_or("");
    HookContract {
        id: format!("{prefix}:{}", hook.id),
        status,
        event: event(value),
        tools: if patterns.is_empty() {
            HookTools::All
        } else {
            HookTools::Matching { patterns }
        },
        command,
        working_directory: root.map_or_else(rho_home, Path::to_path_buf),
        timeout_ms: timeout_millis(timeout).unwrap_or_default(),
        environment,
        warnings,
    }
}
