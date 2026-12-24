//! The pickers of the rho page's model settings ([`ModelPicker`]): the
//! models the machine's daemon lists, as far as each setting's runtimes
//! allow, kept current as the daemon's list and the setting's value change.

use gpui_kit::{App, Context, Window};
use rho_ui_core::agent_settings::{
    ListedModels, ModelSelection, SettingKey, SettingKind, SettingSpec, SettingValue,
};

use super::{SettingRef, SettingsView};
use crate::rho_settings::PERMISSION_CLASSIFIER;
use crate::settings_view::model_picker::{model_items, Listing, ModelItem, ModelSelect, Wanted};
use crate::shared_changes::Scope;

/// Its rows' element IDs: `setting-model-{model}`.
const IDS: &str = "setting-model-";

impl SettingsView {
    /// Gives each model setting of the page of `scope` a picker of the
    /// models its daemon lists, showing the setting's value, and drops the
    /// pickers of settings that are gone. None while the daemon can't list
    /// the models.
    pub(super) fn sync_model_pickers(
        &mut self,
        scope: &Scope,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let controls = self.controls(scope, cx).into_iter();
        let wanted = controls
            .filter_map(|(setting, spec)| picker(&setting, spec, cx))
            .collect();
        let (settings, shared) = (self.rho.settings.clone(), self.rho.shared.clone());
        let pick = |(scope, key): &(Scope, SettingKey)| {
            let setting = SettingRef {
                settings: settings.clone(),
                shared: shared.clone(),
                scope: scope.clone(),
                key: key.clone(),
            };
            move |model: Option<ModelSelection>, cx: &mut App| {
                if let Some(model) = model {
                    setting.set(SettingValue::Model(model), cx);
                }
            }
        };
        self.rho.models.sync(wanted, pick, window, cx);
    }

    /// The picker of model setting `setting`, once
    /// [`Self::sync_model_pickers`] made it.
    pub(super) fn model_picker_for(&self, setting: &SettingRef) -> Option<ModelSelect> {
        let at = (setting.scope.clone(), setting.key.clone());
        self.rho.models.get(&at)
    }
}

/// What the picker of `setting` lists, and the value it holds. `None` for
/// one that isn't a model, or when its daemon can't list the models.
fn picker(
    setting: &SettingRef,
    spec: &SettingSpec,
    cx: &App,
) -> Option<Wanted<(Scope, SettingKey)>> {
    let SettingKind::Model { runtimes } = &spec.kind else {
        return None;
    };
    let ListedModels::Listed(models) = setting.agent_settings(cx)?.models() else {
        return None;
    };
    let current = match setting.value(cx) {
        Some(SettingValue::Model(model)) => Some(model),
        _ => None,
    };
    let listing = Listing {
        ids: IDS,
        runtimes,
        clear: None,
    };
    let mut items = model_items(&listing, models, current.as_ref());
    // Picking it for all is what other machines take as a person's yes to it.
    if setting.scope == Scope::All && setting.key.as_str().starts_with(PERMISSION_CLASSIFIER) {
        items = items.into_iter().map(ModelItem::in_full).collect();
    }
    Some(Wanted {
        key: (setting.scope.clone(), setting.key.clone()),
        items,
        current,
        held: false,
    })
}
