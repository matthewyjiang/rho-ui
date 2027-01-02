//! The Prompts page's per-model prompts, `~/.rho/model-prompts/`: a row for
//! each file, and the dialog that adds, edits or repairs one ([`dialog`]).
//!
//! A file that is broken stops the sessions of the model it names, and rho
//! ignores one that names none, so a broken file's row says which.

mod dialog;

use std::rc::Rc;

use gpui_kit::component::{button::Button, setting::SettingItem};
use gpui_kit::{App, Window};
use rho_ui_core::{ModelPrompt, ModelPromptMode, ModelPromptStatus, ModelPromptsListResponse};

use super::{delete::Deletion, Rows};
use crate::{
    configured::{named_model, GlobalFile},
    settings_view::{
        controls::{Controls, Open, Opens},
        detailed::DetailedRow,
        navigation::add_button,
        nothing, Mark,
    },
    workspaces::tilde,
};

impl Rows<'_> {
    /// The per-model prompts.
    pub(super) fn model_prompts(&self, listed: &ModelPromptsListResponse) -> Vec<SettingItem> {
        if listed.prompts.is_empty() {
            return vec![nothing("No prompts")];
        }
        let prompts = listed.prompts.iter();
        prompts.map(|prompt| self.model_prompt(prompt)).collect()
    }

    /// What adds a per-model prompt.
    pub(super) fn add_model_prompt(&self) -> impl Fn(&Window, &App) -> Button + 'static {
        let open = self.opens_model_prompt(None);
        move |window, cx| {
            let open = Rc::clone(&open);
            add_button("model-prompt-add", "Add prompt…", window, cx)
                .on_click(move |_, window, cx| open(window, cx))
        }
    }

    fn opens_model_prompt(&self, prompt: Option<&ModelPrompt>) -> Open {
        dialog::model_prompt(
            self.machine(),
            prompt.cloned(),
            self.entity,
            self.rho_settings,
            self.auths,
        )
    }

    /// `prompt`'s row: what it does to rho's instructions, or why rho can't
    /// use it and which sessions that stops.
    fn model_prompt(&self, prompt: &ModelPrompt) -> SettingItem {
        let path = tilde(&prompt.path, self.shown.home);
        let model = named_model(prompt);
        let broken = match &prompt.status {
            ModelPromptStatus::Invalid { message } => {
                let effect = match &model {
                    Some(model) => format!("Sessions on {model} can't start until it's fixed."),
                    None => "Rho ignores it.".to_owned(),
                };
                // On one line, so that a long reason leaves room for the effect.
                let why = message.lines().map(str::trim).collect::<Vec<_>>().join(" ");
                Some([why, effect])
            }
            _ => None,
        };
        // Two broken files can name one model: only their paths tell them
        // apart.
        let title = match model {
            Some(model) if broken.is_none() => model.to_string(),
            _ => path.clone(),
        };
        let mode = match prompt.mode {
            Some(ModelPromptMode::Append) => Some("Added to Rho's instructions"),
            Some(ModelPromptMode::Replace) => Some("Replaces Rho's instructions"),
            _ => None,
        };
        let mode = mode.filter(|_| broken.is_none()).map(str::to_owned);
        let file = GlobalFile::ModelPrompt(prompt.file.clone());
        let (deleting, failed) = self.deletion(&file);
        let ids = format!("model-prompt/{}", prompt.file);
        let details = format!("{ids}/details");
        let controls = Controls {
            ids: ids.into(),
            name: title.clone(),
            status: broken.as_ref().map(|_| (Mark::Bad, "Invalid")),
            opens: prompt.text.is_some().then(|| Opens {
                label: "Edit…",
                open: self.opens_model_prompt(Some(prompt)),
            }),
            deletion: Some(
                Deletion {
                    title: format!("Delete {title}?"),
                    effect: format!("Rho deletes {path} on {}.", self.shown.place()),
                    machine: self.machine().clone(),
                    file,
                    revision: prompt.revision.clone(),
                    configured: self.entity.clone(),
                }
                .asks(),
            ),
            deleting,
        };
        let warnings = failed.into_iter().chain(broken.into_iter().flatten());
        DetailedRow::new(
            details,
            title,
            warnings,
            mode,
            move |options, window, cx| controls.render(options, window, cx),
        )
        .keyword("Per-model prompt")
        // What a broken file does ends its line, so a cut would hide it.
        .wrap_warnings()
        .item()
    }
}
