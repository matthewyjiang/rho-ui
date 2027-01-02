//! Which of several machines' changes hold, whether two values do the same,
//! and how a value reads.

use std::cmp::Ordering;

use rho_protocol::{
    methods::{SharedRecord, SharedValue},
    SettingChange, SettingKey, SettingKind, SettingSpec, SettingValue,
};

use crate::{
    agent_settings::{no_cap, selection_name, unit_label, IntegerUnit, ModelSelection},
    sync::loosens,
};

/// The changes of `records` that no other one covers, each once: one, or
/// more when machines changed a setting apart.
pub(super) fn current<'a>(
    records: impl IntoIterator<Item = &'a SharedRecord>,
) -> Vec<&'a SharedRecord> {
    let mut current: Vec<&SharedRecord> = Vec::new();
    for record in records {
        if !current.iter().any(|held| held.covers(record)) {
            current.retain(|held| !record.covers(held));
            current.push(record);
        }
    }
    current
}

/// The model that screens requests in Auto. Rho names it in what a value
/// allows, as another conversation model may change it, but lists no such
/// setting.
const SCREEN_MODEL: &str = "internal_agents.permission-classifier-screen";

/// What one machine's Rho says its settings are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Specs {
    pub(super) settings: Vec<SettingSpec>,
}

impl Specs {
    pub(super) fn spec(&self, key: &SettingKey) -> Option<&SettingSpec> {
        self.settings.iter().find(|spec| spec.key == *key)
    }

    /// Where Rho lists `key`; a setting it doesn't know comes last.
    pub(super) fn place(&self, key: &SettingKey) -> usize {
        self.settings
            .iter()
            .position(|spec| spec.key == *key)
            .unwrap_or(self.settings.len())
    }

    /// The setting's label, or its key when this Rho doesn't list it.
    pub(super) fn label(&self, key: &SettingKey) -> String {
        match self.spec(key) {
            Some(spec) => plain(&spec.label),
            None if key.as_str() == SCREEN_MODEL => "Permission screen model".to_owned(),
            None => plain(key.as_str()),
        }
    }

    /// The value `change` leaves the setting at: a reset leaves the
    /// default, or none.
    pub(super) fn effect<'a>(&'a self, change: &'a SettingChange) -> Option<&'a SettingValue> {
        match change {
            SettingChange::Set { value, .. } => Some(value),
            SettingChange::Reset { key } => self.spec(key)?.default.as_ref(),
        }
    }

    /// Whether `a` and `b`, two values of one group, do the same, as one
    /// that names a default and one that resets to it do. An automatic
    /// setting has no default, so there the two differ.
    pub(super) fn same(&self, a: &SharedValue, b: &SharedValue) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(a, b)| {
                a == b
                    || a.key() == b.key()
                        && self.effect(a).is_some_and(|it| Some(it) == self.effect(b))
            })
    }

    /// Whether Rho asks a person before it uses `after` in place of
    /// `before`, as far as the two values tell: a new address would get the
    /// machine's saved API key. Only for words; what a value allows is
    /// Rho's to say.
    pub(super) fn asks(&self, before: &SharedValue, after: &SharedValue) -> bool {
        after.iter().any(|change| {
            let key = change.key();
            let now = before.iter().find(|held| held.key() == key);
            let (now, next) = (now.and_then(|held| self.effect(held)), self.effect(change));
            let name = key.as_str();
            let address = name.starts_with("web_search.") && name.ends_with("_url");
            now != next && (address || loosens(key, now, next))
        })
    }

    /// `value` of the group `item` as it reads beside `others`: the leading
    /// setting, then each other one on which they differ, as in
    /// `85%, target 50%`.
    pub(super) fn text(
        &self,
        item: &SettingKey,
        value: &SharedValue,
        others: &[&SharedValue],
    ) -> String {
        self.text_of(item, value, value, others)
    }

    /// [`Self::text`] of `part` alone, some of the settings of `value`.
    pub(super) fn text_of(
        &self,
        item: &SettingKey,
        part: &SharedValue,
        value: &SharedValue,
        others: &[&SharedValue],
    ) -> String {
        let theirs = |key: &SettingKey| {
            others
                .iter()
                .filter_map(|other| other.iter().find(|change| change.key() == key))
                .filter_map(|change| self.effect(change))
                .collect::<Vec<_>>()
        };
        let one = |change: &SettingChange| self.one(change, value, &theirs(change.key()));
        let differs = |change: &SettingChange| {
            others.iter().any(|other| {
                other
                    .iter()
                    .find(|theirs| theirs.key() == change.key())
                    .is_none_or(|theirs| self.effect(theirs) != self.effect(change))
            })
        };
        let group = self.label(item);
        let leading = part.iter().find(|change| change.key() == item);
        let mut parts: Vec<String> = leading.map(one).into_iter().collect();
        // One word says it of the settings that go with it too.
        let is_automatic = leading.is_some() && self.unset_text(item, value) == AUTOMATIC;
        let is_said = |key: &SettingKey| {
            key == item || is_automatic && self.spec(key).is_some_and(|spec| spec.automatic)
        };
        for change in part
            .iter()
            .filter(|change| !is_said(change.key()) && differs(change))
        {
            let label = member_label(&group, &self.label(change.key()));
            parts.push(format!("{label} {}", one(change)));
        }
        parts.join(", ")
    }

    /// How setting `key` reads where `whole`, its group's value, leaves it
    /// unset.
    fn unset_text(&self, key: &SettingKey, whole: &SharedValue) -> &'static str {
        unset_text(key, &self.settings, |other| {
            let mut members = whole.iter();
            members.any(|member| member.key() == other && self.effect(member).is_some())
        })
    }

    /// `change`, one of the group's value `whole`, in words.
    fn one(&self, change: &SettingChange, whole: &SharedValue, others: &[&SettingValue]) -> String {
        let Some(value) = self.effect(change) else {
            return self.unset_text(change.key(), whole).to_owned();
        };
        let kind = self.spec(change.key()).map(|spec| &spec.kind);
        let text = match (value, kind) {
            (SettingValue::Bool(true), _) => "On".to_owned(),
            (SettingValue::Bool(false), _) => "Off".to_owned(),
            (value, Some(SettingKind::Integer { .. })) if *value == no_cap() => "No cap".to_owned(),
            (SettingValue::Integer(number), Some(SettingKind::Integer { unit, .. })) => {
                number_text(*number, *unit)
            }
            (SettingValue::Integer(number), _) => number.to_string(),
            (SettingValue::Text(text), Some(SettingKind::Choice { choices })) => choices
                .iter()
                .find(|choice| choice.value == *text)
                .map_or_else(|| text.clone(), |choice| choice.label.clone()),
            (SettingValue::Text(text), _) => text.clone(),
            (SettingValue::Model(model), _) => model_text(model, others),
        };
        plain(&text)
    }
}

/// A model by its own name, or with its provider beside another provider's:
/// a change of provider always shows, as an approval may rest on these words.
fn model_text(model: &ModelSelection, others: &[&SettingValue]) -> String {
    let ModelSelection::Rho {
        provider,
        model: name,
    } = model
    else {
        return selection_name(model);
    };
    let provider_differs = others.iter().any(|other| match other {
        SettingValue::Model(ModelSelection::Rho {
            provider: theirs, ..
        }) => theirs != provider,
        SettingValue::Model(_) => true,
        _ => false,
    });
    if provider_differs {
        selection_name(model)
    } else {
        name.clone()
    }
}

fn number_text(number: u64, unit: Option<IntegerUnit>) -> String {
    match unit {
        Some(IntegerUnit::Percent) => format!("{number}%"),
        Some(IntegerUnit::Seconds) if number >= 60 && number.is_multiple_of(60) => {
            format!("{} min", number / 60)
        }
        unit => match unit.and_then(unit_label) {
            Some(unit) => format!("{number} {unit}"),
            None => number.to_string(),
        },
    }
}

/// `label` after its group's own: `target` for `Compact target` beside
/// `Compact threshold`.
fn member_label(group: &str, label: &str) -> String {
    let shared = group
        .split(' ')
        .zip(label.split(' '))
        .take_while(|(a, b)| a.cmp(b) == Ordering::Equal)
        .count();
    let rest: Vec<&str> = label.split(' ').skip(shared).collect();
    if rest.is_empty() {
        label.to_lowercase()
    } else {
        rest.join(" ").to_lowercase()
    }
}

/// How a setting left unset, without a default, reads.
pub const NOT_SET: &str = "Not set";

/// How a setting reads that Rho chooses the value of.
const AUTOMATIC: &str = "Automatic";

/// How setting `key` reads while it has no value to show. Rho chooses the
/// values of the automatic ones of `settings`, but not freely while a person
/// set one that goes with it, of which `is_set` tells.
pub(crate) fn unset_text(
    key: &SettingKey,
    settings: &[SettingSpec],
    is_set: impl Fn(&SettingKey) -> bool,
) -> &'static str {
    let automatic = || (settings.iter().filter(|spec| spec.automatic)).map(|spec| &spec.key);
    if automatic().any(|other| other == key) && !automatic().any(is_set) {
        AUTOMATIC
    } else {
        NOT_SET
    }
}

/// `text`, which another machine wrote, on one line, without the characters
/// that would reorder what stands beside it.
pub fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}
