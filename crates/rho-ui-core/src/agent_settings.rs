//! rho's own settings, the agent's `config.toml`, as its daemon describes
//! them: each setting's kind, label, help and page from `rho/config/schema`,
//! and its value from `rho/config/get`, kept current by
//! `rho/config/changed`; and the models a model setting may take from
//! `rho/model/list`, kept current by `rho/model/changed`. A settings
//! screen draws itself from this, so a setting rho adds shows up with no
//! change here.
//!
//! ```ignore
//! let mut settings = daemon.agent_settings().await?;
//! let change = SettingChange::Set { key, value: SettingValue::Bool(true) };
//! settings.change(&change);
//! daemon.set_agent_settings(settings.revision().clone(), vec![change]).await?;
//! // Later, from the event stream:
//! settings.apply(changed);
//! ```

use std::collections::BTreeMap;

use crate::shared_setup::{plain, unset_text};
pub use rho_protocol::{
    Applies, ClaudeCliModel, ConfigCategory, ConfigError, ConfigRevision, IntegerUnit, ModelList,
    ModelRuntime, ModelSelection, SettingChange, SettingChoice, SettingKey, SettingKind,
    SettingSpec, SettingValue, ValueSource,
};
use rho_protocol::{
    ConfigChangedParams, ConfigGetResponse, ConfigSchema, ConfigSchemaAnswer, SettingEntry,
};

/// One daemon's agent settings: what each one is, its value and where that
/// comes from, what keeps the file from loading, and the models a model
/// setting may take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSettings {
    schema: ConfigSchema,
    /// The number settings that also take no cap.
    unlimited: Vec<SettingKey>,
    /// The settings Rho chooses the value of while they are all unset. They
    /// go together: it has named only the two compaction percentages.
    automatic: Vec<SettingKey>,
    /// Whether what Rho leaves the unset ones of `automatic` at isn't known:
    /// one was changed here since it said so, or these are several machines'.
    guesses: bool,
    revision: ConfigRevision,
    values: BTreeMap<SettingKey, SettingEntry>,
    errors: Vec<ConfigError>,
    models: ListedModels,
}

/// The models a model setting may take, as the daemon listed them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListedModels {
    /// The ones rho runs that this client's credentials reach, and Claude
    /// Code's.
    Listed(ModelList),
    /// A rho older than `rho/model/list`, whose terminal UI changes a
    /// model setting.
    Unsupported,
    /// The daemon couldn't list them: its reason, for people.
    Failed(String),
}

/// A change to a daemon's agent settings, by any client or a hand edit of
/// the file, or to the models a model setting may take, as a sign-in or a
/// refresh of the provider lists makes:
/// [`crate::DaemonEvent::AgentSettingsChanged`]. Apply it with
/// [`AgentSettings::apply`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSettingsChanged(pub(crate) Changed);

impl AgentSettingsChanged {
    /// Whether it moved only the settings' revision, no value: a change to
    /// a key the values don't carry, such as an agent model's auth profile.
    pub fn moves_no_value(&self) -> bool {
        matches!(&self.0, Changed::Config(changed) if changed.values.is_empty())
    }
}

/// What an [`AgentSettingsChanged`] changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Changed {
    /// `rho/config/changed`: the entries it names, and the whole list of
    /// problems.
    Config(ConfigChangedParams),
    /// `rho/model/changed`: the whole new list.
    Models(ModelList),
}

impl AgentSettings {
    pub(crate) fn new(
        answer: ConfigSchemaAnswer,
        read: ConfigGetResponse,
        models: ListedModels,
    ) -> Self {
        Self {
            schema: answer.schema,
            unlimited: answer.unlimited,
            automatic: answer.automatic,
            guesses: false,
            revision: read.revision,
            values: read.values,
            errors: read.errors,
            models,
        }
    }

    /// Permission mode new sessions inherit from the agent configuration.
    pub fn permission_mode(&self) -> Option<crate::PermissionMode> {
        match self.value(&SettingKey::new(crate::sync::PERMISSION_MODE)) {
            Some(SettingValue::Text(mode)) => crate::PermissionMode::from_slug(mode),
            _ => None,
        }
    }

    /// The configured conversation model on Rho's own loop, if known.
    pub fn conversation_model(&self) -> Option<crate::ModelRef> {
        match self.value(&SettingKey::new(crate::CONVERSATION_MODEL)) {
            Some(SettingValue::Model(ModelSelection::Rho { provider, model })) => {
                Some(crate::ModelRef::new(provider, model))
            }
            _ => None,
        }
    }

    /// Rho's model choices from the same read as these settings.
    pub fn model_choices(&self) -> Vec<crate::ModelChoice> {
        match self.models() {
            ListedModels::Listed(list) => list
                .models
                .iter()
                .map(crate::ModelChoice::from_wire)
                .collect(),
            ListedModels::Unsupported | ListedModels::Failed(_) => Vec::new(),
        }
    }

    /// The models a model setting may take, or why there are none.
    pub fn models(&self) -> &ListedModels {
        &self.models
    }

    /// Takes in the models [`crate::Daemon::setting_models`] listed.
    pub fn set_models(&mut self, models: ListedModels) {
        self.models = models;
    }

    /// The key, label and documentation path of each file-only table.
    pub fn file_only(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.schema.file_only.iter().map(|entry| {
            (
                entry.key.as_str(),
                entry.label.as_str(),
                entry.docs.as_str(),
            )
        })
    }

    /// The pages the settings sit on, in the daemon's order.
    pub fn categories(&self) -> &[ConfigCategory] {
        &self.schema.categories
    }

    /// The settings on page `category`, in the daemon's order.
    pub fn settings<'a>(&'a self, category: &'a str) -> impl Iterator<Item = &'a SettingSpec> {
        self.schema
            .settings
            .iter()
            .filter(move |spec| spec.category == category)
    }

    /// The value `key` has now: `None` for an optional setting that is
    /// unset, which reads as [`Self::unset_text`].
    pub fn value(&self, key: &SettingKey) -> Option<&SettingValue> {
        if self.guesses && self.can_be_automatic(key) && !self.is_set(key) {
            return None;
        }
        match self.values.get(key) {
            Some(entry) => entry.value.as_ref(),
            // The daemon lists every setting it describes; one it left out
            // has its default.
            None => self.spec(key)?.default.as_ref(),
        }
    }

    /// Whether the user's file sets `key`, so a reset would change it.
    pub fn is_set(&self, key: &SettingKey) -> bool {
        self.values
            .get(key)
            .is_some_and(|entry| entry.source == ValueSource::Global)
    }

    /// What keeps the file from loading. While there is any, the values are
    /// the last ones that loaded, or the defaults.
    pub fn errors(&self) -> &[ConfigError] {
        &self.errors
    }

    /// The state the values are of: send it with the next
    /// [`crate::Daemon::set_agent_settings`].
    pub fn revision(&self) -> &ConfigRevision {
        &self.revision
    }

    /// Takes in a change the daemon sent: the entries it names and the
    /// whole list of problems, or the whole new model list.
    pub fn apply(&mut self, changed: AgentSettingsChanged) {
        match changed.0 {
            Changed::Config(changed) => {
                if changed.values.keys().any(|key| self.can_be_automatic(key)) {
                    self.guesses = false;
                }
                self.revision = changed.revision;
                self.values.extend(changed.values);
                self.errors = changed.errors;
            }
            Changed::Models(models) => self.models = ListedModels::Listed(models),
        }
    }

    /// Shows `change` before the daemon confirms it, so a control follows a
    /// click at once. The daemon's own [`AgentSettingsChanged`] follows; if
    /// it refuses the write instead, read the settings again.
    pub fn change(&mut self, change: &SettingChange) {
        self.guesses |= self.can_be_automatic(change.key());
        let entry = match change {
            SettingChange::Set { value, .. } => SettingEntry {
                value: Some(value.clone()),
                source: ValueSource::Global,
            },
            SettingChange::Reset { key } => SettingEntry {
                value: self.spec(key).and_then(|spec| spec.default.clone()),
                source: ValueSource::Default,
            },
        };
        self.values.insert(change.key().clone(), entry);
    }

    /// These as the first of several machines', for [`Self::add_missing`]:
    /// their words as plain text, as another machine wrote them, and without
    /// what is wrong in that machine's file alone.
    #[must_use]
    pub fn of_several(mut self) -> Self {
        self.errors.clear();
        self.guesses = true;
        self.in_plain_words()
    }

    /// These, their words as plain text.
    #[must_use]
    pub fn in_plain_words(mut self) -> Self {
        self.schema.settings.iter_mut().for_each(in_plain_words);
        for category in &mut self.schema.categories {
            category.label = plain(&category.label);
        }
        self
    }

    /// Adds the settings that `other`, another machine's, has besides these,
    /// their words as plain text, and its models where these couldn't be
    /// listed. It has no say in what the settings here are called.
    pub fn add_missing(&mut self, other: &Self) {
        if !matches!(self.models, ListedModels::Listed(_)) {
            self.models = other.models.clone();
        }
        let known: Vec<_> = self.schema.settings.iter().map(|spec| &spec.key).collect();
        let missing = other.schema.settings.iter();
        let missing = missing.filter(|spec| !known.contains(&&spec.key));
        let mut added: Vec<SettingSpec> = missing.cloned().collect();
        for spec in &mut added {
            in_plain_words(spec);
            let entry = other.values.get(&spec.key).cloned();
            self.values
                .extend(entry.map(|entry| (spec.key.clone(), entry)));
            if other.takes_no_cap(&spec.key) {
                self.unlimited.push(spec.key.clone());
            }
            if other.can_be_automatic(&spec.key) {
                self.automatic.push(spec.key.clone());
            }
            let has = |category: &&ConfigCategory| category.id == spec.category;
            if !self.schema.categories.iter().any(|known| has(&known)) {
                let category = other.schema.categories.iter().find(has).cloned();
                self.schema
                    .categories
                    .extend(category.map(|category| ConfigCategory {
                        label: plain(&category.label),
                        ..category
                    }));
            }
        }
        self.schema.settings.extend(added);
    }

    /// What setting `key` is, if the daemon describes it.
    pub fn spec(&self, key: &SettingKey) -> Option<&SettingSpec> {
        self.schema.settings.iter().find(|spec| spec.key == *key)
    }

    /// Whether number setting `key` also takes [`no_cap`]. A rho before
    /// 3.29 has none that do.
    pub fn takes_no_cap(&self, key: &SettingKey) -> bool {
        self.unlimited.contains(key)
    }

    /// Whether Rho chooses a value for setting `key` while it is unset. A rho
    /// before 3.34 says so of none.
    pub fn can_be_automatic(&self, key: &SettingKey) -> bool {
        self.automatic.contains(key)
    }

    /// How setting `key` reads with nothing in its box: while it has no
    /// [`Self::value`], or once a person emptied it, which resets it.
    pub fn unset_text(&self, key: &SettingKey) -> &'static str {
        unset_text(key, &self.automatic, |other| {
            other != key && self.is_set(other)
        })
    }

    /// How setting `key` read when Rho had no value for it, whatever is set
    /// now: Rho names a number once one that goes with it is set.
    pub(crate) fn no_value_text(&self, key: &SettingKey) -> &'static str {
        unset_text(key, &self.automatic, |_| false)
    }

    /// Whether number setting `key` has no cap now, so no number either.
    pub fn has_no_cap(&self, key: &SettingKey) -> bool {
        self.takes_no_cap(key) && self.value(key) == Some(&no_cap())
    }
}

fn in_plain_words(spec: &mut SettingSpec) {
    spec.label = plain(&spec.label);
    spec.help = plain(&spec.help);
    spec.section = spec.section.as_deref().map(plain);
    if let SettingKind::Choice { choices } = &mut spec.kind {
        for choice in choices {
            choice.label = plain(&choice.label);
        }
    }
}

/// What turns off the cap a number setting sets, in a setting that
/// [takes it](AgentSettings::takes_no_cap).
pub fn no_cap() -> SettingValue {
    SettingValue::Text(SettingValue::UNLIMITED.to_owned())
}

/// What a number's suffix calls `unit`; nothing for a unit a newer daemon
/// names.
pub fn unit_label(unit: IntegerUnit) -> Option<&'static str> {
    match unit {
        IntegerUnit::Bytes => Some("bytes"),
        IntegerUnit::Lines => Some("lines"),
        IntegerUnit::Percent => Some("%"),
        IntegerUnit::Seconds => Some("seconds"),
        _ => None,
    }
}

/// A model as rho names it: `provider/model`, or `claude-code/model`.
pub fn selection_name(model: &ModelSelection) -> String {
    match model {
        ModelSelection::Rho { provider, model } => format!("{provider}/{model}"),
        ModelSelection::ClaudeCli { model } => {
            format!("claude-code/{}", model.as_deref().unwrap_or("default"))
        }
    }
}

#[cfg(test)]
mod tests {
    use rho_protocol::{Applies, SettingChoice};

    use super::*;

    /// A machine's settings: each key with the label it gives the setting
    /// and its value `bypass`.
    fn settings(specs: &[(&str, &str)]) -> AgentSettings {
        let spec = |(key, label): &(&str, &str)| SettingSpec {
            key: SettingKey::new(*key),
            kind: SettingKind::Choice {
                choices: vec![SettingChoice {
                    value: "bypass".to_owned(),
                    label: (*label).to_owned(),
                    help: None,
                }],
            },
            default: None,
            category: "general".to_owned(),
            section: None,
            label: (*label).to_owned(),
            help: String::new(),
            applies: Applies::NextSession,
            overridable_per_project: false,
            per_machine: false,
            read_only: false,
        };
        let schema = ConfigSchema {
            categories: Vec::new(),
            settings: specs.iter().map(spec).collect(),
            file_only: Vec::new(),
        };
        let read = ConfigGetResponse {
            revision: ConfigRevision::new("r0"),
            values: BTreeMap::new(),
            errors: Vec::new(),
        };
        let answer = ConfigSchemaAnswer::new(schema, Vec::new());
        AgentSettings::new(answer, read, ListedModels::Unsupported)
    }

    /// Another machine can't rename a setting or its choices, or a person
    /// would pick one value and get another; it only adds its own.
    #[test]
    fn another_machine_adds_settings_and_renames_none() {
        let mut all = settings(&[("mode", "Bypass")]);
        all.add_missing(&settings(&[("mode", "Plan"), ("new", "New")]));
        assert_eq!(all, settings(&[("mode", "Bypass"), ("new", "New")]));
    }

    /// Setting one automatic number has Rho hold the other at a number of its
    /// own, which only it knows: until it answers, the other is neither
    /// automatic nor what it was.
    #[test]
    fn automatic_settings_wait_for_rho_to_say_what_one_set_leaves() {
        let keys = ["threshold", "target"].map(SettingKey::new);
        let [threshold, target] = &keys;
        let number = |number, source| SettingEntry {
            value: Some(SettingValue::Integer(number)),
            source,
        };
        let reads = |settings: &AgentSettings| {
            keys.each_ref().map(|key| match settings.value(key) {
                Some(SettingValue::Integer(number)) => number.to_string(),
                Some(other) => format!("{other:?}"),
                None => settings.unset_text(key).to_owned(),
            })
        };
        let set = |key: &SettingKey, number| SettingChange::Set {
            key: key.clone(),
            value: SettingValue::Integer(number),
        };
        let reset = |key: &SettingKey| SettingChange::Reset { key: key.clone() };
        let mut settings = settings(&[("threshold", "Threshold"), ("target", "Target")]);
        settings.automatic = keys.to_vec();
        assert_eq!(reads(&settings), ["Automatic", "Automatic"]);

        settings.change(&set(threshold, 40));
        assert_eq!(reads(&settings), ["40", "Not set"]);
        settings.apply(AgentSettingsChanged(Changed::Config(ConfigChangedParams {
            namespace: rho_protocol::ConfigNamespace::Agent,
            revision: ConfigRevision::new("r1"),
            values: BTreeMap::from([
                (threshold.clone(), number(40, ValueSource::Global)),
                (target.clone(), number(20, ValueSource::Default)),
            ]),
            errors: Vec::new(),
        })));
        assert_eq!(reads(&settings), ["40", "20"]);

        settings.change(&set(threshold, 50));
        assert_eq!(reads(&settings), ["50", "Not set"]);
        settings.change(&reset(threshold));
        assert_eq!(reads(&settings), ["Automatic", "Automatic"]);
        settings.change(&set(target, 6));
        assert_eq!(reads(&settings), ["Not set", "6"]);
        // What emptying the box of each leaves it at.
        assert_eq!(
            keys.each_ref().map(|key| settings.unset_text(key)),
            ["Not set", "Automatic"]
        );
    }
}
