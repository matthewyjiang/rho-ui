//! The models of a setting, as the list shows them ([`super::Target::Setting`]).

use gpui_kit::SharedString;
use rho_ui_core::{
    agent_settings::{selection_name, ModelList, ModelRuntime, ModelSelection},
    shared_setup::plain,
    ModelRef, Runtime,
};

use super::{by_provider, Heading, HeadingState, Pick, ProviderNames, Row, Section};

/// What a model setting holds and may take.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SettingModels {
    /// The label of the first row, which clears what is set, if it may be.
    pub(crate) clear: Option<SharedString>,
    /// The models by their labels, in the daemon's order.
    pub(crate) models: Vec<(SharedString, ModelSelection)>,
    pub(crate) current: Option<ModelSelection>,
    pub(crate) takes: Takes,
}

/// Which models a setting takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Takes {
    Listed,
    /// Any other too, typed as `provider/model` in the search.
    Typed,
}

impl SettingModels {
    /// What a setting that may run on `runtimes` lists of `models`, the
    /// daemon's. The `current` model comes last when they lack it, as one
    /// of a provider since signed out of.
    pub(crate) fn listed(
        models: &ModelList,
        runtimes: &[ModelRuntime],
        clear: Option<&str>,
        current: Option<ModelSelection>,
    ) -> Self {
        // The labels may be another machine's.
        let label = |label: &str| SharedString::from(plain(label));
        let mut listed = Vec::new();
        if runtimes.contains(&ModelRuntime::Rho) {
            listed.extend(models.models.iter().map(|choice| {
                let value = ModelSelection::Rho {
                    provider: choice.model.provider.clone(),
                    model: choice.model.model.clone(),
                };
                (label(&choice.label), value)
            }));
        }
        if runtimes.contains(&ModelRuntime::ClaudeCli) {
            listed.extend(models.claude_cli.iter().map(|model| {
                let value = ModelSelection::ClaudeCli {
                    model: model.model.clone(),
                };
                (label(&model.label), value)
            }));
        }
        let mut models = Self {
            clear: clear.map(label),
            models: listed,
            current: current.clone(),
            takes: Takes::Listed,
        };
        models.keep(current);
        models
    }

    /// Lists `model` too, if it isn't.
    pub(crate) fn keep(&mut self, model: Option<ModelSelection>) {
        if let Some(model) = model {
            if self.models.iter().all(|(_, listed)| *listed != model) {
                let name = plain(&selection_name(&model));
                self.models.push((name.into(), model));
            }
        }
    }

    /// What the current model is called: as the list does, or by its whole
    /// name where another has the same label.
    pub(in crate::session_settings) fn name(&self) -> Option<SharedString> {
        let Some(current) = &self.current else {
            return self.clear.clone();
        };
        let (label, _) = self.models.iter().find(|(_, value)| value == current)?;
        let same = self.models.iter().filter(|(other, _)| other == label);
        Some(if same.count() == 1 {
            label.clone()
        } else {
            plain(&selection_name(current)).into()
        })
    }

    /// Claude Code's models have a heading, and rho's then too.
    pub(super) fn sections(&self, providers: &ProviderNames) -> Vec<Section> {
        let of = |runtime: Runtime| {
            let models = self.models.iter();
            models.filter(move |(_, value)| selected_runtime(value) == runtime)
        };
        let row = |(label, value): &(SharedString, ModelSelection)| setting_row(label, value);
        let heading = |runtime| Heading {
            runtime,
            state: HeadingState::Open,
        };
        let claude: Vec<Row> = of(Runtime::ClaudeCode).map(row).collect();
        let rho = of(Runtime::Rho).map(|model| (model_ref(&model.1), row(model)));
        let clear = self.clear.clone().map(|label| Section {
            heading: None,
            rows: vec![Row::Default {
                label,
                resolves_to: None,
                pick: Pick::Setting(None),
            }],
            groups: Vec::new(),
        });
        let rho = Section {
            heading: (!claude.is_empty()).then(|| heading(Runtime::Rho)),
            rows: Vec::new(),
            groups: by_provider(rho, providers),
        };
        let claude = (!claude.is_empty()).then(|| Section {
            heading: Some(heading(Runtime::ClaudeCode)),
            rows: claude,
            groups: Vec::new(),
        });
        clear.into_iter().chain([rho]).chain(claude).collect()
    }

    /// The model `query` names as `provider/model`, if it isn't listed and
    /// the setting takes it all the same.
    pub(super) fn typed(&self, query: &str) -> Option<Section> {
        if self.takes == Takes::Listed {
            return None;
        }
        let (provider, model) = query.trim().split_once('/')?;
        let named = |part: &str| !part.is_empty() && !part.contains(char::is_whitespace);
        let value = ModelSelection::Rho {
            provider: provider.to_owned(),
            model: model.to_owned(),
        };
        let listed = self.models.iter().any(|(_, listed)| *listed == value);
        (named(provider) && named(model) && !listed).then(|| Section {
            heading: None,
            rows: vec![setting_row(&query.trim().to_owned().into(), &value)],
            groups: Vec::new(),
        })
    }
}

fn selected_runtime(value: &ModelSelection) -> Runtime {
    match value {
        ModelSelection::Rho { .. } => Runtime::Rho,
        ModelSelection::ClaudeCli { .. } => Runtime::ClaudeCode,
    }
}

/// `value` as its name has it ([`selection_name`]).
pub(in crate::session_settings) fn model_ref(value: &ModelSelection) -> ModelRef {
    match value {
        ModelSelection::Rho { provider, model } => ModelRef::new(provider, model),
        ModelSelection::ClaudeCli { model } => {
            ModelRef::new("claude-code", model.as_deref().unwrap_or("default"))
        }
    }
}

fn setting_row(label: &SharedString, value: &ModelSelection) -> Row {
    Row::Model {
        label: label.clone(),
        model: Some(model_ref(value)),
        pick: Some(Pick::Setting(Some(value.clone()))),
    }
}
