//! The daemon user's global instructions, `~/.rho/AGENTS.md`, global prompt
//! templates, `~/.rho/prompts/`, which each session's `/prompt:<name>`
//! expands, and per-model prompts, `~/.rho/model-prompts/`, which add to or
//! replace rho's own instructions in one model's sessions: read and written
//! whole through the daemon (`rho/instructions/file/*`,
//! `rho/prompt_templates/*`, `rho/model_prompts/*`). All are under the
//! daemon user's home whatever `RHO_HOME` says. A write sends back the
//! revision it read, and a stale one is refused as
//! [`DaemonError::Conflict`], as is one while another rho holds the lock.

use std::path::Path;

use rho_protocol::{
    methods, ConfigRevision, ErrorCode, InstructionsFileGetParams, InstructionsFileGetResponse,
    InstructionsFileSetParams, ModelPromptFile, ModelPromptMode, ModelPromptsFileDeleteParams,
    ModelPromptsFileSetParams, ModelPromptsListParams, ModelPromptsListResponse,
    PromptTemplateFile, PromptTemplatesFileDeleteParams, PromptTemplatesFileSetParams,
    PromptTemplatesListParams, PromptTemplatesListResponse,
};

use super::{Daemon, DaemonError};
use crate::ModelRef;

impl Daemon {
    /// The global instructions, whose text is absent when there is no file.
    /// `None` from a daemon that predates reading them.
    ///
    /// # Errors
    ///
    /// Fails if the file isn't UTF-8 text or can't be read, or the
    /// connection is gone.
    pub async fn instructions_file(
        &self,
    ) -> Result<Option<InstructionsFileGetResponse>, DaemonError> {
        let params = InstructionsFileGetParams::new();
        let read = self
            .client
            .request::<methods::InstructionsFileGet>(&params)
            .await;
        match read {
            Ok(read) => Ok(Some(read)),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Replaces the global instructions with `text`, or deletes the file
    /// when `None`, against `revision`.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if the file changed since `revision`, or
    /// another rho is editing it. Also fails if it can't be written, or the
    /// connection is gone, which leaves unknown whether it was.
    pub async fn set_instructions_file(
        &self,
        revision: ConfigRevision,
        text: Option<String>,
    ) -> Result<(), DaemonError> {
        let params = InstructionsFileSetParams::new(revision, text);
        self.client
            .request::<methods::InstructionsFileSet>(&params)
            .await?;
        Ok(())
    }

    /// The global prompt templates, files and `config.toml`'s, those rho
    /// skips included, each with whether a new session in `workspace`, or in
    /// no project, uses it. `None` from a daemon that predates the listing.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses `workspace` or can't read the folder, or
    /// the connection is gone.
    pub async fn prompt_templates(
        &self,
        workspace: Option<&Path>,
    ) -> Result<Option<PromptTemplatesListResponse>, DaemonError> {
        let params = PromptTemplatesListParams::new(workspace.map(Path::to_path_buf));
        let listed = self
            .client
            .request::<methods::PromptTemplatesList>(&params)
            .await;
        match listed {
            Ok(listed) => Ok(Some(listed)),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Writes `text` as the global prompt template `name`: over the file
    /// `replaces`, renamed when `name` isn't its name, or as a new file
    /// `<name>.md`.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if the file `replaces` changed or is gone,
    /// or another rho is editing the templates. Also fails if `name` isn't
    /// one a template may have or another file has it, `text` is blank, or
    /// the connection is gone, which leaves unknown whether it was written.
    pub async fn set_prompt_template(
        &self,
        replaces: Option<PromptTemplateFile>,
        name: String,
        text: String,
    ) -> Result<(), DaemonError> {
        let params = PromptTemplatesFileSetParams::new(replaces, name, text);
        self.client
            .request::<methods::PromptTemplatesFileSet>(&params)
            .await?;
        Ok(())
    }

    /// Deletes the global prompt template `file`. The request is the
    /// confirmation: ask the user first.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if the file changed or is gone, or another
    /// rho is editing the templates; else if it can't be deleted, or the
    /// connection is gone.
    pub async fn delete_prompt_template(
        &self,
        file: PromptTemplateFile,
    ) -> Result<(), DaemonError> {
        let params = PromptTemplatesFileDeleteParams::new(file.file, file.revision);
        self.client
            .request::<methods::PromptTemplatesFileDelete>(&params)
            .await?;
        Ok(())
    }

    /// The per-model prompts, those rho can't use included, each with
    /// whether its model's sessions use it. `None` from a daemon that
    /// predates the listing.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't read the folder, or the connection is gone.
    pub async fn model_prompts(&self) -> Result<Option<ModelPromptsListResponse>, DaemonError> {
        let params = ModelPromptsListParams::new();
        let listed = self
            .client
            .request::<methods::ModelPromptsList>(&params)
            .await;
        match listed {
            Ok(listed) => Ok(Some(listed)),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Writes `text` as `model`'s prompt, joined to rho's own as `mode`
    /// says: over the file `replaces`, or as a new file. The daemon writes
    /// the frontmatter.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if the file `replaces` changed or is gone,
    /// or another rho is editing the prompts. Also fails if another file is
    /// for `model`, the file `replaces` is valid and for another model,
    /// `text` is blank, or the connection is gone, which leaves unknown
    /// whether it was written.
    pub async fn set_model_prompt(
        &self,
        replaces: Option<ModelPromptFile>,
        model: &ModelRef,
        mode: ModelPromptMode,
        text: String,
    ) -> Result<(), DaemonError> {
        let (provider, model) = (model.provider().to_owned(), model.model().to_owned());
        let params = ModelPromptsFileSetParams::new(replaces, provider, model, mode, text);
        self.client
            .request::<methods::ModelPromptsFileSet>(&params)
            .await?;
        Ok(())
    }

    /// Deletes the per-model prompt `file`. The request is the
    /// confirmation: ask the user first.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if the file changed or is gone, or another
    /// rho is editing the prompts; else if it can't be deleted, or the
    /// connection is gone.
    pub async fn delete_model_prompt(&self, file: ModelPromptFile) -> Result<(), DaemonError> {
        let params = ModelPromptsFileDeleteParams::new(file.file, file.revision);
        self.client
            .request::<methods::ModelPromptsFileDelete>(&params)
            .await?;
        Ok(())
    }
}
