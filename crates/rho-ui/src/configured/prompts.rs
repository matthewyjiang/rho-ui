//! The user's global instructions, prompt templates and per-model prompts on
//! a machine, for Settings → Prompts: reading and writing each file whole, for its dialog,
//! and deleting one, kept as [`super::changes`] keeps each kind's change.

use gpui_kit::{Context, Task};
use rho_ui_core::{
    agent_settings::ConfigRevision, Daemon, DaemonError, InstructionsFileGetResponse, ModelPrompt,
    ModelPromptFile, ModelPromptMode, ModelPromptStatus, ModelRef, PromptTemplate,
    PromptTemplateFile, PromptTemplateSource,
};

use super::{ChangeState, Changes, Configured, MachineConfig, Outcome, Unsaved};
use crate::machines::MachineId;

/// One of the user's global files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GlobalFile {
    /// `~/.rho/AGENTS.md`.
    Instructions,
    /// A file of `~/.rho/prompts/`, by its name there.
    Template(String),
    /// A file of `~/.rho/model-prompts/`, by its name there.
    ModelPrompt(String),
}

/// What a write of a per-model prompt puts in its file.
#[derive(Clone, Debug)]
pub(crate) struct ModelPromptDraft {
    pub(crate) model: ModelRef,
    pub(crate) mode: ModelPromptMode,
    pub(crate) text: String,
}

/// The model `prompt`'s file names. One that names none stops no session.
pub(crate) fn named_model(prompt: &ModelPrompt) -> Option<ModelRef> {
    Some(ModelRef::new(
        prompt.provider.clone()?,
        prompt.model.clone()?,
    ))
}

impl Configured {
    /// Reads `machine`'s global instructions, for their dialog.
    pub(crate) fn read_instructions(
        &self,
        machine: &MachineId,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<InstructionsFileGetResponse, DaemonError>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        Some(cx.spawn(async move |_, _| {
            let read = daemon.instructions_file().await?;
            read.ok_or_else(too_old)
        }))
    }

    /// Writes `text` over `machine`'s global instructions at `revision`
    /// ([`Configured::save_file`]).
    pub(crate) fn save_instructions(
        &mut self,
        machine: &MachineId,
        revision: ConfigRevision,
        text: String,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<(), Unsaved>>> {
        let entry = self.entry_mut(machine)?;
        entry
            .deletions
            .forget(|file| *file == GlobalFile::Instructions);
        let daemon = entry.daemon.clone();
        let saved = async move { daemon.set_instructions_file(revision, Some(text)).await };
        Some(Self::save_file(machine, None, saved, cx))
    }

    /// Reads prompt template `file` on `machine`, for its dialog; `None`
    /// when it isn't there any more, and then reads it all again, as the
    /// page still lists it.
    pub(crate) fn read_template(
        &self,
        machine: &MachineId,
        file: String,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<Option<PromptTemplate>, DaemonError>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        let machine = machine.clone();
        Some(cx.spawn(async move |this, cx| {
            let listed = daemon.prompt_templates(None).await?.ok_or_else(too_old)?;
            let found = listed.templates.into_iter().find(|template| {
                matches!(&template.source, PromptTemplateSource::File { file: it, .. } if *it == file)
            });
            if found.is_none() {
                let _ = this.update(cx, |this, cx| this.read_again(&machine, None, cx));
            }
            Ok(found)
        }))
    }

    /// Writes `text` as prompt template `name` on `machine`, over the file
    /// `replaces` or as a new one ([`Configured::save_file`]). One the
    /// daemon refuses since an earlier write of it landed, whose answer was
    /// lost with its connection, is saved.
    pub(crate) fn save_template(
        &mut self,
        machine: &MachineId,
        replaces: Option<PromptTemplateFile>,
        (name, text): (String, String),
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<(), Unsaved>>> {
        let entry = self.entry_mut(machine)?;
        // The file it replaces, and one of its name deleted elsewhere.
        entry.deletions.forget(|deleted| match deleted {
            GlobalFile::Template(file) => {
                replaces.as_ref().is_some_and(|it| it.file == *file)
                    || file.rsplit_once('.').is_some_and(|(it, _)| it == name)
            }
            GlobalFile::Instructions | GlobalFile::ModelPrompt(_) => false,
        });
        let daemon = entry.daemon.clone();
        let saved = async move {
            let old = replaces.as_ref().map(|it| it.file.clone());
            let written = daemon.set_prompt_template(replaces, name.clone(), text.clone());
            let Err(error) = written.await else {
                return Ok(());
            };
            match daemon.prompt_templates(None).await {
                Ok(Some(listed)) if holds(&listed.templates, old.as_deref(), &name, &text) => {
                    Ok(())
                }
                _ => Err(error),
            }
        };
        Some(Self::save_file(machine, None, saved, cx))
    }

    /// Reads the per-model prompts of `machine`, for the dialog of `file`,
    /// or of a new one. When `file` isn't there any more, reads it all again,
    /// as [`Self::read_template`].
    pub(crate) fn read_model_prompts(
        &self,
        machine: &MachineId,
        file: Option<String>,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<Vec<ModelPrompt>, DaemonError>>> {
        let daemon = self.entry(machine)?.daemon.clone();
        let machine = machine.clone();
        Some(cx.spawn(async move |this, cx| {
            let prompts = daemon.model_prompts().await?.ok_or_else(too_old)?.prompts;
            if file.is_some_and(|file| prompts.iter().all(|it| it.file != file)) {
                let _ = this.update(cx, |this, cx| this.read_again(&machine, None, cx));
            }
            Ok(prompts)
        }))
    }

    /// Writes `draft` as a per-model prompt on `machine`, over the file
    /// `replaces` or as a new one ([`Configured::save_file`]). As with
    /// [`Self::save_template`], one refused since it landed before is saved.
    pub(crate) fn save_model_prompt(
        &mut self,
        machine: &MachineId,
        replaces: Option<ModelPromptFile>,
        draft: ModelPromptDraft,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<(), Unsaved>>> {
        let entry = self.entry_mut(machine)?;
        // The file it replaces, or any, as the daemon names a new one.
        entry.deletions.forget(|deleted| match deleted {
            GlobalFile::ModelPrompt(file) => replaces.as_ref().is_none_or(|it| it.file == *file),
            GlobalFile::Instructions | GlobalFile::Template(_) => false,
        });
        let daemon = entry.daemon.clone();
        let saved = async move {
            let old = replaces.as_ref().map(|it| it.file.clone());
            let ModelPromptDraft { model, mode, text } = draft;
            let written = daemon.set_model_prompt(replaces, &model, mode, text.clone());
            let Err(error) = written.await else {
                return Ok(());
            };
            // A broken file may say all of it and still need the write.
            let landed = |prompt: &ModelPrompt| {
                matches!(prompt.status, ModelPromptStatus::Used)
                    && old.as_ref().is_none_or(|old| prompt.file == *old)
                    && named_model(prompt).as_ref() == Some(&model)
                    && prompt.mode == Some(mode)
                    && prompt.text.as_ref() == Some(&text)
            };
            match daemon.model_prompts().await {
                Ok(Some(listed)) if listed.prompts.iter().any(landed) => Ok(()),
                _ => Err(error),
            }
        };
        Some(Self::save_file(machine, None, saved, cx))
    }

    /// Where the latest deletion of `file` stands, if any.
    pub(crate) fn deletion_state(
        &self,
        machine: &MachineId,
        file: &GlobalFile,
    ) -> Option<ChangeState<()>> {
        let entry = self.entry(machine)?;
        entry.deletions.state(file, entry.latest())
    }

    /// Deletes `file` on `machine`, still at `revision`; once the user
    /// confirmed.
    pub(crate) fn delete_global_file(
        &mut self,
        machine: &MachineId,
        file: GlobalFile,
        revision: ConfigRevision,
        cx: &mut Context<'_, Self>,
    ) {
        fn deletions(entry: &mut MachineConfig) -> &mut Changes<GlobalFile, ()> {
            &mut entry.deletions
        }
        let asked = file.clone();
        let run = async move |daemon: Daemon| {
            let deleted = match asked {
                GlobalFile::Instructions => daemon.set_instructions_file(revision, None).await,
                GlobalFile::Template(file) => {
                    let file = PromptTemplateFile::new(file, revision);
                    daemon.delete_prompt_template(file).await
                }
                GlobalFile::ModelPrompt(file) => {
                    let file = ModelPromptFile::new(file, revision);
                    daemon.delete_model_prompt(file).await
                }
            };
            match deleted.map_err(Unsaved::from) {
                Ok(()) => Outcome::Done(None),
                Err(Unsaved::Changed) => Outcome::Failed(
                    "Not deleted: the file changed since, or another Rho is editing it.".into(),
                ),
                Err(Unsaved::Refused(why)) => Outcome::Failed(format!("Not deleted: {why}").into()),
            }
        };
        if let Some(task) = self.track(machine, deletions, (file, (), None), cx, run) {
            task.detach();
        }
    }
}

/// Whether the user's files among `templates` are as writing `text` as
/// template `name` over the file `replaced`, if any, leaves them.
fn holds(templates: &[PromptTemplate], replaced: Option<&str>, name: &str, text: &str) -> bool {
    let files = || {
        templates
            .iter()
            .filter_map(|template| match &template.source {
                PromptTemplateSource::File { file, .. } => Some((template, file.as_str())),
                _ => None,
            })
    };
    files().any(|(template, file)| {
        template.name == name
            && template.text.as_deref() == Some(text)
            && replaced.is_none_or(|old| old == file || files().all(|(_, other)| other != old))
    })
}

/// Only a machine whose Rho was replaced by an older one since the page read
/// it gets here.
fn too_old() -> DaemonError {
    DaemonError::Refused("Rho there is too old for this.".to_owned())
}
