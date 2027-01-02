//! The rho page's model settings: the models the machine's daemon lists, as
//! far as each setting's runtimes allow.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::{
    div, rems, App, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _,
};
use rho_ui_core::{
    agent_settings::{selection_name, ListedModels, ModelRuntime, ModelSelection, SettingValue},
    shared_setup::plain,
};

use super::{model_name, Control, SettingRef};
use crate::{
    auths::Auths,
    machines::MachineId,
    rho_settings::PERMISSION_CLASSIFIER,
    session_settings::{model_field, Availability, PickModel, Setting, SettingModels},
    settings_view::CONTROL_REMS,
    shared_changes::Scope,
};
use gpui_kit::component::ActiveTheme as _;

/// The control of model setting `setting`: its field, or from a daemon that
/// can't list the models, the model alone. `auths` names the providers of
/// `machine`.
pub(super) fn control(
    setting: SettingRef,
    runtimes: &[ModelRuntime],
    (id, label): (SharedString, SharedString),
    unset: &'static str,
    (auths, machine): (Entity<Auths>, MachineId),
    cx: &App,
) -> Control {
    let width = rems(CONTROL_REMS);
    let Some(models) = models(&setting, runtimes, cx) else {
        return Box::new(move |_, _, cx| {
            div()
                .id(id.clone())
                .test_support()
                .w(width)
                .max_w_full()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(model_name(setting.value(cx).as_ref(), unset))
                .into_any_element()
        });
    };
    let pick: PickModel = Rc::new(move |model: Option<ModelSelection>, cx: &mut App| {
        if let Some(model) = model {
            setting.set(SettingValue::Model(model), cx);
        }
    });
    Box::new(move |options, window, cx| {
        let setting = Setting {
            id: id.clone(),
            label: label.clone(),
            unset,
            size: options.size(),
            availability: Availability::Enabled,
            models: models.clone(),
            pick: Rc::clone(&pick),
            focus: None,
        };
        let field = model_field(&setting, &auths, &machine, window, cx);
        div().w(width).max_w_full().child(field).into_any_element()
    })
}

/// What `setting` lists, and the value it holds. `None` when its daemon
/// can't list the models.
fn models(setting: &SettingRef, runtimes: &[ModelRuntime], cx: &App) -> Option<SettingModels> {
    let ListedModels::Listed(models) = setting.agent_settings(cx)?.models() else {
        return None;
    };
    let current = match setting.value(cx) {
        Some(SettingValue::Model(model)) => Some(model),
        _ => None,
    };
    let mut models = SettingModels::listed(models, runtimes, None, current);
    // Picking it for all is what other machines take as a person's yes to it.
    if setting.scope == Scope::All && setting.key.as_str().starts_with(PERMISSION_CLASSIFIER) {
        for (label, value) in &mut models.models {
            *label = plain(&selection_name(value)).into();
        }
    }
    Some(models)
}
