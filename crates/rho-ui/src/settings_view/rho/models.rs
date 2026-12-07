//! The pickers of the rho page's model settings ([`ModelPicker`]): the
//! models the machine's daemon lists, as far as each setting's runtimes
//! allow, kept current as the daemon's list and the setting's value change.

use gpui_kit::{Context, Window};
use rho_ui_core::{
    agent_settings::{ListedModels, ModelSelection, SettingKey, SettingKind, SettingValue},
    AgentSettings,
};

use super::{SettingRef, SettingsView};
use crate::settings_view::model_picker::{model_items, Listing, ModelSelect, Wanted};
use crate::{machines::MachineId, rho_settings::Loaded};

/// Its rows' element IDs: `setting-model-{model}`.
const IDS: &str = "setting-model-";

impl SettingsView {
    /// Gives each model setting of `machine` a picker of the models its
    /// daemon lists, showing the setting's value, and drops the pickers of
    /// settings that are gone. None while the daemon can't list the models.
    pub(super) fn sync_model_pickers(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let wanted = match self.rho.settings.read(cx).loaded(machine) {
            Some(Loaded::Ready(settings)) => model_settings(settings),
            _ => Vec::new(),
        };
        let (settings, machine) = (self.rho.settings.clone(), machine.clone());
        let pick = |key: &SettingKey| {
            let setting = SettingRef {
                settings: settings.clone(),
                machine: machine.clone(),
                key: key.clone(),
            };
            move |model: Option<ModelSelection>, cx: &mut gpui_kit::App| {
                if let Some(model) = model {
                    setting.set(SettingValue::Model(model), cx);
                }
            }
        };
        self.rho.models.sync(wanted, pick, window, cx);
    }

    /// The picker of model setting `key`, once [`Self::sync_model_pickers`]
    /// made it.
    pub(super) fn model_picker_for(&self, key: &SettingKey) -> Option<ModelSelect> {
        self.rho.models.get(key)
    }
}

/// The model settings of `settings`, each with the models its picker
/// lists and the value it holds. None when the daemon can't list the
/// models.
fn model_settings(settings: &AgentSettings) -> Vec<Wanted<SettingKey>> {
    let ListedModels::Listed(models) = settings.models() else {
        return Vec::new();
    };
    settings
        .categories()
        .iter()
        .flat_map(|category| settings.settings(&category.id))
        .filter_map(|spec| {
            let SettingKind::Model { runtimes } = &spec.kind else {
                return None;
            };
            let current = match settings.value(&spec.key) {
                Some(SettingValue::Model(model)) => Some(model.clone()),
                _ => None,
            };
            let listing = Listing {
                ids: IDS,
                runtimes,
                clear: None,
            };
            let items = model_items(&listing, models, current.as_ref());
            Some(Wanted {
                key: spec.key.clone(),
                items,
                current,
                held: false,
            })
        })
        .collect()
}
