//! The fake daemon's per-model prompts, `~/.rho/model-prompts/`:
//! `rho/model_prompts/*`. As in rho, a file is for the model its frontmatter
//! names, whatever its own name; two files for one model are both invalid.
//!
//! [`seeded`] has one prompt that replaces rho's instructions, one added to
//! them, and two rho can't use: `google_gemini-3-pro.md`, which names its
//! model but no mode rho knows, and `old.md`, which names none.

use std::{collections::BTreeMap, path::PathBuf};

use rho_protocol::{
    ModelPrompt, ModelPromptMode, ModelPromptStatus, ModelPromptsFileDeleteParams,
    ModelPromptsFileDeleteResponse, ModelPromptsFileSetParams, ModelPromptsFileSetResponse,
    ModelPromptsListResponse, RpcError,
};

use super::{conflict, invalid, revision, FakeGlobalFiles};
use crate::fake_daemon::{configured::rho_home, FakeDaemon};

pub(super) fn seeded() -> BTreeMap<String, Vec<u8>> {
    [
        (
            "anthropic_claude-opus-4-8.md",
            "---\nprovider: anthropic\nmodel: claude-opus-4-8\nmode: replace\n---\n\
             You are a careful engineer.\n",
        ),
        (
            "google_gemini-3-pro.md",
            "---\nprovider: google\nmodel: gemini-3-pro\nmode: prepend\n---\nBe brief.\n",
        ),
        ("old.md", "Prefer small diffs.\n"),
        (
            "openai_gpt-5.6-sol.md",
            "---\nprovider: openai\nmodel: gpt-5.6-sol\nmode: append\n---\n\
             Keep explanations concise.\nSay what changed and why.\n",
        ),
    ]
    .map(|(file, text)| (file.to_owned(), text.as_bytes().to_vec()))
    .into()
}

/// A model, by its provider and id.
type Names = (String, String);

/// A file as rho reads it.
struct Parsed {
    names: Option<Names>,
    mode: Option<ModelPromptMode>,
    text: Option<String>,
    /// Why it is broken by itself.
    problem: Option<String>,
}

impl Parsed {
    fn of(bytes: &[u8]) -> Self {
        let broken = |text: Option<&str>, problem: &str| Self {
            names: None,
            mode: None,
            text: text.map(str::to_owned),
            problem: Some(problem.to_owned()),
        };
        let Ok(source) = std::str::from_utf8(bytes) else {
            return broken(None, "the file is not UTF-8");
        };
        let Some(rest) = source.strip_prefix("---\n") else {
            let why = "required YAML frontmatter must begin with --- on the first line";
            return broken(Some(source), why);
        };
        let Some((yaml, body)) = rest.split_once("\n---\n") else {
            return broken(Some(source), "missing closing YAML frontmatter delimiter");
        };
        let field = |name: &str| {
            yaml.lines()
                .filter_map(|line| line.split_once(": "))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_owned())
        };
        let names = field("provider").zip(field("model"));
        let mode = match field("mode").as_deref() {
            None | Some("append") => Ok(ModelPromptMode::Append),
            Some("replace") => Ok(ModelPromptMode::Replace),
            Some(other) => Err(format!(
                "invalid YAML frontmatter: mode: unknown variant `{other}`, expected `append` \
                 or `replace`"
            )),
        };
        let unknown = yaml
            .lines()
            .filter_map(|line| line.split_once(": "))
            .map(|(key, _)| key)
            .find(|key| !matches!(*key, "provider" | "model" | "mode"));
        let problem = if names.is_none() {
            Some("invalid YAML frontmatter: missing field `model`".to_owned())
        } else if let Err(why) = &mode {
            Some(why.clone())
        } else if let Some(unknown) = unknown {
            Some(format!(
                "invalid YAML frontmatter: unknown field `{unknown}`"
            ))
        } else {
            body.trim()
                .is_empty()
                .then(|| "model prompt body must not be empty".to_owned())
        };
        Self {
            names,
            mode: mode.ok(),
            text: Some(body.to_owned()),
            problem,
        }
    }
}

fn folder() -> PathBuf {
    rho_home().join("model-prompts")
}

impl FakeGlobalFiles {
    /// The files, unless the daemon is from before `method`.
    fn served_models(&self, method: &str) -> Result<&BTreeMap<String, Vec<u8>>, RpcError> {
        self.models.as_ref().ok_or_else(|| {
            RpcError::new(
                rho_protocol::ErrorCode::MethodNotFound,
                format!("unknown method {method}"),
            )
        })
    }

    /// The file for model `names`, other than `file`.
    fn other_for(&self, names: &Names, file: Option<&str>) -> Option<&String> {
        self.models
            .iter()
            .flatten()
            .find(|(other, bytes)| {
                Some(other.as_str()) != file && Parsed::of(bytes).names.as_ref() == Some(names)
            })
            .map(|(other, _)| other)
    }

    /// Why no session uses `file`, if none does.
    fn unusable(&self, file: &str, parsed: &Parsed) -> Option<String> {
        let other = parsed
            .names
            .as_ref()
            .and_then(|names| Some((names, self.other_for(names, Some(file))?)));
        let Some(((provider, model), other)) = other else {
            return parsed.problem.clone();
        };
        Some(format!(
            "duplicate model prompt for {provider}/{model} in {} and {}",
            folder().join(file).display(),
            folder().join(other).display()
        ))
    }

    /// Answers `rho/model_prompts/list`.
    pub(in crate::fake_daemon) fn list_model_prompts(
        &self,
    ) -> Result<ModelPromptsListResponse, RpcError> {
        let files = self.served_models(rho_protocol::MODEL_PROMPTS_LIST)?;
        let prompts = files.iter().map(|(file, bytes)| {
            let parsed = Parsed::of(bytes);
            let status = match self.unusable(file, &parsed) {
                Some(message) => ModelPromptStatus::Invalid { message },
                None => ModelPromptStatus::Used,
            };
            let path = folder().join(file);
            let mut prompt = ModelPrompt::new(file.clone(), path, revision(Some(bytes)), status);
            (prompt.provider, prompt.model) = parsed.names.unzip();
            prompt.mode = parsed.mode;
            prompt.text = parsed.text;
            prompt
        });
        Ok(ModelPromptsListResponse::new(folder(), prompts.collect()))
    }

    /// `file` as it is, refused as changed unless it is there at `expected`.
    fn model_at(
        &self,
        file: &str,
        expected: &rho_protocol::ConfigRevision,
    ) -> Result<Parsed, RpcError> {
        match self.models.iter().flatten().find(|(it, _)| *it == file) {
            Some((_, bytes)) if revision(Some(bytes)) == *expected => Ok(Parsed::of(bytes)),
            _ => Err(conflict(
                "the file changed since it was read; read it again",
            )),
        }
    }

    /// Handles `rho/model_prompts/file/set`.
    pub(in crate::fake_daemon) fn set_model_prompt(
        &mut self,
        params: ModelPromptsFileSetParams,
    ) -> Result<ModelPromptsFileSetResponse, RpcError> {
        self.served_models(rho_protocol::MODEL_PROMPTS_FILE_SET)?;
        let mode = match params.mode {
            ModelPromptMode::Append => "append",
            ModelPromptMode::Replace => "replace",
            _ => return Err(invalid("unknown mode".to_owned())),
        };
        if params.text.trim().is_empty() {
            return Err(invalid("model prompt body must not be empty".to_owned()));
        }
        self.unlocked()?;
        let names = (params.provider, params.model);
        let replaced = match params.replaces {
            Some(replaces) => {
                let now = self.model_at(&replaces.file, &replaces.revision)?;
                let valid = self.unusable(&replaces.file, &now).is_none();
                if valid && now.names.as_ref() != Some(&names) {
                    return Err(invalid(format!("{} is for another model", replaces.file)));
                }
                Some(replaces.file)
            }
            None => None,
        };
        let (provider, model) = &names;
        if let Some(other) = self.other_for(&names, replaced.as_deref()) {
            return Err(invalid(format!(
                "{provider}/{model} already has a prompt, in {}",
                folder().join(other).display()
            )));
        }
        let file = replaced.unwrap_or_else(|| format!("{provider}_{}.md", model.replace('/', "-")));
        let bytes = format!(
            "---\nprovider: {provider}\nmodel: {model}\nmode: {mode}\n---\n{}",
            params.text
        )
        .into_bytes();
        let revision = revision(Some(&bytes));
        self.models
            .get_or_insert_default()
            .insert(file.clone(), bytes);
        Ok(ModelPromptsFileSetResponse::new(file, revision))
    }

    /// Handles `rho/model_prompts/file/delete`.
    pub(in crate::fake_daemon) fn delete_model_prompt(
        &mut self,
        params: &ModelPromptsFileDeleteParams,
    ) -> Result<ModelPromptsFileDeleteResponse, RpcError> {
        self.served_models(rho_protocol::MODEL_PROMPTS_FILE_DELETE)?;
        self.unlocked()?;
        self.model_at(&params.file, &params.revision)?;
        self.models.get_or_insert_default().remove(&params.file);
        Ok(ModelPromptsFileDeleteResponse::new())
    }
}

impl FakeDaemon {
    /// Per-model prompt `file` now, frontmatter included; `None` when there
    /// is none.
    ///
    /// # Panics
    ///
    /// If it isn't UTF-8.
    pub fn model_prompt_file(&self, file: &str) -> Option<String> {
        let state = self.service.lock();
        let bytes = state.global_files.models.as_ref()?.get(file)?.clone();
        Some(String::from_utf8(bytes).expect("a prompt file in UTF-8"))
    }

    /// Writes per-model prompt `file`, or deletes it when `None`, as a hand
    /// edit does.
    pub fn edit_model_prompt_file(&self, file: &str, bytes: Option<&[u8]>) {
        let mut state = self.service.lock();
        let models = state.global_files.models.get_or_insert_default();
        match bytes {
            Some(bytes) => models.insert(file.to_owned(), bytes.to_vec()),
            None => models.remove(file),
        };
    }
}
