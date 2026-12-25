//! The rho settings group: one row per setting whose value differs, read
//! through `rho/config/schema` and `rho/config/get`, written through
//! `rho/config/set`.

use rho_protocol::ConfigRevision;
use serde::{Deserialize, Serialize};

use super::{Action, Change, Copy, GroupKind, Planned, RevertRow, Row, RowKey, Side};
use crate::agent_settings::{
    no_cap, selection_name, unit_label, Applies, ModelRuntime, ModelSelection, SettingChange,
    SettingKey, SettingKind, SettingSpec, SettingValue,
};
use crate::{shared_setup::NOT_SET, Daemon, DaemonError, HookTrust, PermissionMode};

/// A setting's value on one machine, and whether its file sets it, so a
/// write can put it back as it was: set to the value, or left to its
/// default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Held {
    value: Option<SettingValue>,
    set: bool,
}

impl Held {
    /// Whether the machine's file sets it.
    pub(super) fn is_set(&self) -> bool {
        self.set
    }

    /// Its value, or its default; `None` where it has neither.
    pub(super) fn value(&self) -> Option<&SettingValue> {
        self.value.as_ref()
    }

    /// Its value, for a setting that takes text.
    fn text(&self) -> Option<&str> {
        match &self.value {
            Some(SettingValue::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// The write that makes `key` hold this.
    pub(super) fn write(&self, key: &SettingKey) -> SettingChange {
        match (&self.value, self.set) {
            (Some(value), true) => SettingChange::Set {
                key: key.clone(),
                value: value.clone(),
            },
            _ => SettingChange::Reset { key: key.clone() },
        }
    }
}

/// Which tool calls run without asking.
pub const PERMISSION_MODE: &str = "behavior.permission_mode";

/// The model that decides that in Auto, and with `.reasoning` after it, how
/// hard it thinks.
const CLASSIFIER: &str = "internal_agents.permission-classifier";

/// How much permission mode `mode` lets run without asking, as rho orders
/// them; `None` for one this rho-ui doesn't know.
fn permissiveness(mode: Option<&SettingValue>) -> Option<u8> {
    let Some(SettingValue::Text(mode)) = mode else {
        return None;
    };
    Some(match PermissionMode::from_slug(mode)? {
        PermissionMode::Plan => 0,
        PermissionMode::Supervised => 1,
        PermissionMode::AllowEdits => 2,
        PermissionMode::Auto => 3,
        PermissionMode::Bypass => 4,
    })
}

/// Whether writing `after` over `before` lets agents do more without
/// asking: a more permissive mode, or one this rho-ui can't place, or any
/// change to who decides in Auto.
pub(crate) fn loosens(
    key: &SettingKey,
    before: Option<&SettingValue>,
    after: Option<&SettingValue>,
) -> bool {
    let key = key.to_string();
    if is_classifier(&key) {
        return true;
    }
    key == PERMISSION_MODE
        && match (permissiveness(before), permissiveness(after)) {
            (Some(before), Some(after)) => after > before,
            _ => true,
        }
}

/// Whether `key` says who decides in Auto.
pub(super) fn is_classifier(key: &str) -> bool {
    key.strip_prefix(CLASSIFIER)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Whether writing `after` to `key` turns Auto on.
pub(super) fn is_auto(key: &SettingKey, after: &Held) -> bool {
    key.to_string() == PERMISSION_MODE && after.text() == Some("auto")
}

/// The settings whose value differs, in the source's order of pages and
/// settings.
pub(super) fn rows(source: &Side, target: &Side) -> Vec<Row> {
    let from = &source.settings;
    from.categories()
        .iter()
        .flat_map(|category| from.settings(&category.id))
        .filter_map(|spec| row(spec, source, target))
        .collect()
}

/// `spec`'s row, if its value differs. A setting only the source's rho
/// has is listed only when the source sets it.
fn row(spec: &SettingSpec, source: &Side, target: &Side) -> Option<Row> {
    let key = &spec.key;
    let from = source.settings.value(key);
    let show = |value, side: &Side| shown(value, spec, side);
    let base = |action, target_value, copy| Row {
        key: RowKey {
            kind: GroupKind::RhoSettings,
            id: key.to_string(),
        },
        label: spec.label.clone(),
        source: Some(show(from, source)),
        target: target_value,
        action,
        one_machine: false,
        restart: false,
        note: None,
        offer: None,
        copy,
    };
    let Some(tspec) = target.settings.spec(key) else {
        let why = format!("Rho on {} doesn't have this setting", target.label);
        return source
            .settings
            .is_set(key)
            .then(|| base(Action::Add, None, Copy::Cannot(why)));
    };
    let to = target.settings.value(key);
    if from == to {
        return None;
    }
    // Nobody chose either, and copying Rho's own choice would pin it. A
    // target that doesn't choose needs the number that goes with one set.
    let nobody_set = !source.settings.is_set(key) && !target.settings.is_set(key);
    let is_automatic = target.settings.can_be_automatic(key)
        || source.settings.can_be_automatic(key) && from.is_none();
    if nobody_set && is_automatic {
        return None;
    }
    let after = Held {
        value: from.cloned(),
        set: source.settings.is_set(key) || tspec.default.as_ref() != from,
    };
    let before = held(target, key);
    // A setting another method changes can't be written here: the
    // credential store, or the trust in projects' hooks.
    let fits = if tspec.read_only {
        let page = if key.as_str() == HookTrust::SETTING {
            "MCP & hooks"
        } else {
            "Providers"
        };
        Err(format!("Change it in {page} on {}", target.label))
    } else {
        fits(from, tspec, target)
    };
    let copy = match fits {
        Ok(()) => Copy::Write(Change::Setting {
            key: key.clone(),
            before,
            after,
        }),
        Err(why) => Copy::Cannot(why),
    };
    Some(Row {
        one_machine: tspec.per_machine,
        restart: tspec.applies == Applies::Restart,
        ..base(Action::Change, Some(show(to, target)), copy)
    })
}

/// Whether the target's rho takes `value` for `spec`, or why not.
fn fits(value: Option<&SettingValue>, spec: &SettingSpec, target: &Side) -> Result<(), String> {
    let label = &target.label;
    let Some(value) = value else {
        // Only a reset leaves a setting unset, and a reset gives the
        // target's default.
        return match spec.default {
            None => Ok(()),
            Some(_) => Err(format!("Rho on {label} can't leave this unset")),
        };
    };
    let takes = match (&spec.kind, value) {
        (SettingKind::Bool, SettingValue::Bool(_)) | (SettingKind::Text, SettingValue::Text(_)) => {
            true
        }
        (SettingKind::Choice { choices }, SettingValue::Text(text)) => {
            choices.iter().any(|choice| choice.value == *text)
        }
        (SettingKind::Integer { min, max, .. }, SettingValue::Integer(number)) => {
            number >= min && max.is_none_or(|max| *number <= max)
        }
        (SettingKind::Integer { .. }, value) if *value == no_cap() => {
            target.settings.takes_no_cap(&spec.key)
        }
        (SettingKind::Model { runtimes }, SettingValue::Model(model)) => {
            runtimes.contains(&match model {
                ModelSelection::Rho { .. } => ModelRuntime::Rho,
                ModelSelection::ClaudeCli { .. } => ModelRuntime::ClaudeCli,
            })
        }
        _ => false,
    };
    takes
        .then_some(())
        .ok_or_else(|| format!("Rho on {label} doesn't take this value"))
}

/// `value`, which `side` has or had, for people, as `spec`'s control shows
/// it.
fn shown(value: Option<&SettingValue>, spec: &SettingSpec, side: &Side) -> String {
    let Some(value) = value else {
        return side.settings.no_value_text(&spec.key).to_owned();
    };
    match (value, &spec.kind) {
        (SettingValue::Bool(on), _) => if *on { "On" } else { "Off" }.to_owned(),
        (SettingValue::Text(text), SettingKind::Choice { choices }) => choices
            .iter()
            .find(|choice| choice.value == *text)
            .map_or_else(|| text.clone(), |choice| choice.label.clone()),
        (SettingValue::Integer(number), SettingKind::Integer { unit, .. }) => {
            match unit.and_then(unit_label) {
                Some(unit) => format!("{number} {unit}"),
                None => number.to_string(),
            }
        }
        (SettingValue::Integer(number), _) => number.to_string(),
        (value, SettingKind::Integer { .. }) if *value == no_cap() => "No cap".to_owned(),
        (SettingValue::Text(text), _) => text.clone(),
        (SettingValue::Model(model), _) => selection_name(model),
    }
}

/// Setting `key` as `side` holds it now.
pub(super) fn held(side: &Side, key: &SettingKey) -> Held {
    Held {
        value: side.settings.value(key).cloned(),
        set: side.settings.is_set(key),
    }
}

/// Writes the settings `items` change, all at once, against `revision`.
pub(super) async fn write(
    target: &Daemon,
    revision: ConfigRevision,
    items: &[Planned],
) -> Result<(), DaemonError> {
    let changes = items
        .iter()
        .filter_map(|item| match &item.change {
            Change::Setting { key, after, .. } => Some(after.write(key)),
            Change::Plugin { .. }
            | Change::Entry { .. }
            | Change::Hooks { .. }
            | Change::Prompt { .. }
            | Change::Key { .. }
            | Change::Mcp { .. }
            | Change::Restore { .. } => None,
        })
        .collect();
    target.set_agent_settings(revision, changes).await
}

/// `item`'s row of a revert: unchanged while the target still holds what
/// the sync wrote.
pub(super) fn revert_row(
    item: &Planned,
    key: &SettingKey,
    before: &Held,
    after: &Held,
    target: &Side,
) -> RevertRow {
    let Some(spec) = target.settings.spec(key) else {
        let not_set = || NOT_SET.to_owned();
        let why = format!("Rho on {} no longer has this setting", target.label);
        return RevertRow::blocked(item, [not_set(), not_set()], not_set(), why);
    };
    let now = held(target, key);
    // Rho's own number follows the settings that go with it: no one's edit.
    let is_automatic = target.settings.can_be_automatic(key) && !after.set && !now.set;
    let after = if is_automatic { &now } else { after };
    let values = [
        before.value.as_ref(),
        after.value.as_ref(),
        now.value.as_ref(),
    ];
    let back = Change::Setting {
        key: key.clone(),
        before: now.clone(),
        after: before.clone(),
    };
    RevertRow::of(item, values, |value| shown(value, spec, target), back)
}
