//! The fake daemon's global instructions, `~/.rho/AGENTS.md`, global prompt
//! templates, `~/.rho/prompts/`, and per-model prompts ([`models`]), kept in
//! memory: `rho/instructions/file/*`, `rho/prompt_templates/*` and
//! `rho/model_prompts/*`, shaped and refused as rho's are.
//!
//! With [`GlobalFiles::Seeded`] the user has instructions of three lines and
//! the templates `compare.md`, `release.md`, `review.md` and `my notes.md`,
//! whose name rho skips, and `config.toml` defines `standup`. Every project
//! has a `release` of its own, which overrides the user's there. As in rho,
//! `config.toml` beats the project, which beats the folder, and of two files
//! of a name the last in path order wins.

mod models;

use std::{
    collections::{BTreeMap, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
};

use rho_protocol::{
    ConfigRevision, ErrorCode, InstructionsFileGetResponse, InstructionsFileSetParams,
    InstructionsFileSetResponse, PromptTemplate, PromptTemplateOverride, PromptTemplateSource,
    PromptTemplateStatus, PromptTemplatesFileDeleteParams, PromptTemplatesFileDeleteResponse,
    PromptTemplatesFileSetParams, PromptTemplatesFileSetResponse, PromptTemplatesListParams,
    PromptTemplatesListResponse, RpcError,
};

use super::{
    configured::{in_workspace, rho_home},
    hold::released,
    Answers, FakeDaemon, Script,
};

/// Which global instructions, prompt templates and per-model prompts the fake
/// daemon's user starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlobalFiles {
    /// Those the module says.
    #[default]
    Seeded,
    /// None, as on a machine that never had any.
    Empty,
    /// Those the module says, but as a daemon from before per-model prompts:
    /// their methods answer `MethodNotFound`.
    WithoutModels,
    /// As a daemon from before them: each method answers `MethodNotFound`.
    Unserved,
}

/// The project's template that overrides the user's.
const PROJECT_TEMPLATE: &str = "release";

/// The fake's files.
#[derive(Debug)]
pub(super) struct FakeGlobalFiles {
    served: bool,
    instructions: Option<Vec<u8>>,
    /// The folder's files, by name.
    templates: BTreeMap<String, Vec<u8>>,
    /// The per-model prompts' files, by name; `None` on a daemon from before
    /// them.
    models: Option<BTreeMap<String, Vec<u8>>>,
    /// `config.toml`'s `[prompt_templates]`.
    configured: BTreeMap<String, String>,
    /// Listed after the rest, as a newer rho might list them.
    others: Vec<PromptTemplate>,
    /// Whether another rho holds the locks a write takes.
    locked: bool,
}

/// The revision of a file's bytes; an absent one has its own.
fn revision(bytes: Option<&[u8]>) -> ConfigRevision {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    ConfigRevision::new(format!("{:x}", hasher.finish()))
}

fn conflict(message: &str) -> RpcError {
    RpcError::new(ErrorCode::ConfigConflict, message)
}

fn invalid(message: String) -> RpcError {
    RpcError::new(ErrorCode::InvalidParams, message)
}

/// The name file `file` gives its template.
fn template_name(file: &str) -> &str {
    file.rsplit_once('.').map_or(file, |(name, _)| name)
}

/// Why rho skips a template of `name` and `text`, if it does.
fn refusal(name: &str, text: &str) -> Option<String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    if name.is_empty() || !name.chars().all(plain) {
        return Some(format!(
            "invalid prompt template name '{name}': use only letters, numbers, '-' and '_'"
        ));
    }
    if name.eq_ignore_ascii_case("compact") {
        return Some(format!(
            "prompt template '/{name}' conflicts with a built-in command"
        ));
    }
    text.trim()
        .is_empty()
        .then(|| format!("prompt template '/{name}' cannot be empty"))
}

impl FakeGlobalFiles {
    pub(super) fn new(script: &Script) -> Self {
        let mut files = Self {
            served: script.global_files != GlobalFiles::Unserved,
            instructions: None,
            templates: BTreeMap::new(),
            models: match script.global_files {
                GlobalFiles::Seeded => Some(models::seeded()),
                GlobalFiles::Empty => Some(BTreeMap::new()),
                GlobalFiles::WithoutModels | GlobalFiles::Unserved => None,
            },
            configured: BTreeMap::new(),
            others: Vec::new(),
            locked: false,
        };
        if matches!(
            script.global_files,
            GlobalFiles::Seeded | GlobalFiles::WithoutModels
        ) {
            files.instructions = Some(
                b"Keep explanations concise.\nSay what changed and why.\n\
                  Run the tests before you finish.\n"
                    .to_vec(),
            );
            files.templates = [
                ("compare.md", "Compare $1 with $2. Focus on: $ARGUMENTS\n"),
                ("my notes.md", "Summarize my notes.\n"),
                ("release.md", "Draft release notes since the last tag.\n"),
                (
                    "review.md",
                    "Review this code for correctness, security, and maintainability.\n",
                ),
            ]
            .map(|(file, text)| (file.to_owned(), text.as_bytes().to_vec()))
            .into();
            files.configured = [(
                "standup".to_owned(),
                "Summarize what I did today.".to_owned(),
            )]
            .into();
        }
        files
    }

    /// Refuses `method` as a daemon from before the files would.
    fn served(&self, method: &str) -> Result<(), RpcError> {
        if self.served {
            return Ok(());
        }
        Err(RpcError::new(
            ErrorCode::MethodNotFound,
            format!("unknown method {method}"),
        ))
    }

    fn unlocked(&self) -> Result<(), RpcError> {
        if self.locked {
            return Err(conflict("the file is being edited; read it again"));
        }
        Ok(())
    }

    /// Answers `rho/instructions/file/get`.
    pub(super) fn get_instructions(&self) -> Result<InstructionsFileGetResponse, RpcError> {
        self.served(rho_protocol::INSTRUCTIONS_FILE_GET)?;
        let path = rho_home().join("AGENTS.md");
        let text = self
            .instructions
            .clone()
            .map(String::from_utf8)
            .transpose()
            .map_err(|_| {
                RpcError::new(
                    ErrorCode::ConfigInvalid,
                    format!("{} is not UTF-8 text", path.display()),
                )
            })?;
        let revision = revision(self.instructions.as_deref());
        Ok(InstructionsFileGetResponse::new(path, revision, text))
    }

    /// Handles `rho/instructions/file/set`.
    pub(super) fn set_instructions(
        &mut self,
        params: InstructionsFileSetParams,
    ) -> Result<InstructionsFileSetResponse, RpcError> {
        self.served(rho_protocol::INSTRUCTIONS_FILE_SET)?;
        self.unlocked()?;
        if params.revision != revision(self.instructions.as_deref()) {
            return Err(conflict(
                "the file changed since it was read; read it again",
            ));
        }
        self.instructions = params.text.map(String::into_bytes);
        let revision = revision(self.instructions.as_deref());
        Ok(InstructionsFileSetResponse::new(revision))
    }

    /// Answers `rho/prompt_templates/list`.
    pub(super) fn list_templates(
        &self,
        params: &PromptTemplatesListParams,
    ) -> Result<PromptTemplatesListResponse, RpcError> {
        self.served(rho_protocol::PROMPT_TEMPLATES_LIST)?;
        let folder = rho_home().join("prompts");
        let files = self.templates.iter().map(|(file, bytes)| {
            let name = template_name(file);
            let text = String::from_utf8(bytes.clone()).ok();
            let refused = match &text {
                Some(text) => refusal(name, text),
                None => Some("the file is not UTF-8 text".to_owned()),
            };
            let status = match refused {
                Some(message) => PromptTemplateStatus::Skipped { message },
                None => match self.winner(name, file, params.workspace.as_deref()) {
                    Some(by) => PromptTemplateStatus::Overridden { by },
                    None => PromptTemplateStatus::Used,
                },
            };
            let source = PromptTemplateSource::File {
                file: file.clone(),
                path: folder.join(file),
                revision: revision(Some(bytes)),
            };
            PromptTemplate::new(name.to_owned(), text, source, status)
        });
        let configured = self.configured.iter().map(|(name, text)| {
            PromptTemplate::new(
                name.clone(),
                Some(text.clone()),
                PromptTemplateSource::Config,
                PromptTemplateStatus::Used,
            )
        });
        let templates = files
            .chain(configured)
            .chain(self.others.iter().cloned())
            .collect();
        Ok(PromptTemplatesListResponse::new(folder, templates))
    }

    /// What wins over `file`, of template `name`, for a session in
    /// `workspace`, if anything does.
    fn winner(
        &self,
        name: &str,
        file: &str,
        workspace: Option<&Path>,
    ) -> Option<PromptTemplateOverride> {
        if self
            .configured
            .keys()
            .any(|it| it.eq_ignore_ascii_case(name))
        {
            return Some(PromptTemplateOverride::Config);
        }
        if let Some(workspace) = workspace.filter(|_| name.eq_ignore_ascii_case(PROJECT_TEMPLATE)) {
            let path = in_workspace(workspace, ".rho/prompts/release.md");
            return Some(PromptTemplateOverride::Project { path });
        }
        self.templates
            .iter()
            .rfind(|(other, bytes)| {
                let other = template_name(other);
                other.eq_ignore_ascii_case(name)
                    && std::str::from_utf8(bytes).is_ok_and(|text| refusal(other, text).is_none())
            })
            .filter(|(other, _)| *other != file)
            .map(|(other, _)| PromptTemplateOverride::File {
                file: other.clone(),
            })
    }

    /// Refuses a change to `file` unless it is there at `expected`.
    fn at(&self, file: &str, expected: &ConfigRevision) -> Result<(), RpcError> {
        match self.templates.get(file) {
            Some(bytes) if revision(Some(bytes)) == *expected => Ok(()),
            _ => Err(conflict(
                "the file changed since it was read; read it again",
            )),
        }
    }

    /// Handles `rho/prompt_templates/file/set`.
    pub(super) fn set_template(
        &mut self,
        params: PromptTemplatesFileSetParams,
    ) -> Result<PromptTemplatesFileSetResponse, RpcError> {
        self.served(rho_protocol::PROMPT_TEMPLATES_FILE_SET)?;
        let PromptTemplatesFileSetParams {
            replaces,
            name,
            text,
            ..
        } = params;
        if let Some(why) = refusal(&name, &text) {
            return Err(invalid(why));
        }
        self.unlocked()?;
        let replaced = match replaces {
            Some(replaces) => {
                self.at(&replaces.file, &replaces.revision)?;
                Some(replaces.file)
            }
            None => None,
        };
        let extension = replaced
            .as_deref()
            .and_then(|file| file.rsplit_once('.'))
            .map_or("md", |(_, extension)| extension);
        let file = format!("{name}.{extension}");
        if replaced.as_ref() != Some(&file) {
            let taken = self.templates.keys().find(|other| {
                Some(*other) != replaced.as_ref()
                    && template_name(other).eq_ignore_ascii_case(&name)
            });
            if let Some(taken) = taken {
                let path = rho_home().join("prompts").join(taken);
                return Err(invalid(format!(
                    "prompt template '{name}' already exists, in {}",
                    path.display()
                )));
            }
        }
        if let Some(replaced) = replaced {
            self.templates.remove(&replaced);
        }
        let bytes = text.into_bytes();
        let revision = revision(Some(&bytes));
        self.templates.insert(file.clone(), bytes);
        Ok(PromptTemplatesFileSetResponse::new(file, revision))
    }

    /// Handles `rho/prompt_templates/file/delete`.
    pub(super) fn delete_template(
        &mut self,
        params: &PromptTemplatesFileDeleteParams,
    ) -> Result<PromptTemplatesFileDeleteResponse, RpcError> {
        self.served(rho_protocol::PROMPT_TEMPLATES_FILE_DELETE)?;
        self.unlocked()?;
        self.at(&params.file, &params.revision)?;
        self.templates.remove(&params.file);
        Ok(PromptTemplatesFileDeleteResponse::new())
    }
}

/// Whether another rho is editing the global files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherWriter {
    /// No one does: a write goes through.
    None,
    /// Another rho does: every write is refused as a conflict.
    Editing,
}

impl super::service::Fake {
    /// Waits while a test holds the writes of these files.
    pub(super) async fn global_file_write(&self) -> Result<(), RpcError> {
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::GlobalFileWrites)
            .arrive();
        released(wait).await
    }
}

impl FakeDaemon {
    /// The global instructions' bytes now; `None` when there is no file.
    pub fn instructions_file(&self) -> Option<Vec<u8>> {
        self.service.lock().global_files.instructions.clone()
    }

    /// Replaces the global instructions, or deletes them when `None`, as a
    /// hand edit does.
    pub fn edit_instructions_file(&self, bytes: Option<&[u8]>) {
        self.service.lock().global_files.instructions = bytes.map(<[u8]>::to_vec);
    }

    /// The global prompt templates' files now: each one's bytes, by name.
    pub fn prompt_files(&self) -> HashMap<String, Vec<u8>> {
        let files = self.service.lock().global_files.templates.clone();
        files.into_iter().collect()
    }

    /// Writes global prompt template `file`, or deletes it when `None`, as
    /// a hand edit does.
    pub fn edit_prompt_file(&self, file: &str, bytes: Option<&[u8]>) {
        let templates = &mut self.service.lock().global_files.templates;
        match bytes {
            Some(bytes) => templates.insert(file.to_owned(), bytes.to_vec()),
            None => templates.remove(file),
        };
    }

    /// Lists `template` too, as a newer rho might list one.
    pub fn list_prompt_template(&self, template: PromptTemplate) {
        self.service.lock().global_files.others.push(template);
    }

    /// Whether another rho holds the locks a write of these files takes,
    /// which refuses it as a changed file does.
    pub fn set_other_writer(&self, writer: OtherWriter) {
        self.service.lock().global_files.locked = writer == OtherWriter::Editing;
    }
}
