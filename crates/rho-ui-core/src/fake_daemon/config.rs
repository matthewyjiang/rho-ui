//! The fake daemon's agent settings: [`agent_schema`], their values, and
//! the writes `rho/config/set` makes. Each write publishes the whole new
//! state to a watch, which rho-protocol's server turns into
//! `rho/config/changed` for every client that read the settings.

use std::{collections::BTreeMap, sync::Arc};

use rho_protocol::{
    Applies, ConfigCategory, ConfigError, ConfigGetResponse, ConfigNamespace, ConfigRevision,
    ConfigSchema, ConfigSchemaAnswer, ConfigSetParams, ConfigSetResponse, ConfigWatch,
    ConfigWriter, ErrorCode, IntegerUnit, ModelRuntime, ModelSelection, RpcError, SettingChange,
    SettingChoice, SettingEntry, SettingKey, SettingKind, SettingSpec, SettingValue, ValueSource,
};
use tokio::sync::watch;

use super::{ConversationModel, Script, SharedSettings, COMPACT_TARGET, COMPACT_THRESHOLD};
use crate::HookTrust;

/// The setting that caps how many agents run at once.
const AGENT_CAP: &str = "behavior.agent_concurrency";

/// What the fake daemon's cap on concurrent agents,
/// `behavior.agent_concurrency`, takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentCap {
    /// As rho 3.29: 1 to 512, or no cap.
    #[default]
    Unlimited,
    /// As a daemon from before that: 1 to 64.
    Numbers,
}

/// The setting that names the model Auto's permission classifier runs on.
pub const PERMISSION_CLASSIFIER: &str = "internal_agents.permission-classifier";

/// Whether the fake daemon has the setting [`PERMISSION_CLASSIFIER`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PermissionClassifier {
    /// Its settings don't list it, and Auto is never refused for want of
    /// it.
    #[default]
    Unlisted,
    /// As rho's: listed, with no model at first. Until it has one, Auto is
    /// refused for the sessions a session starts, and `rho/runtime/list`
    /// leaves it out of the modes of rho's loop.
    Listed,
    /// As rho's before 3.32: as [`Self::Listed`], but `rho/runtime/list`
    /// lists Auto all the same.
    ListedWithAuto,
}

/// One setting of [`agent_schema`]: `place` is its category and section,
/// `text` its label and help.
fn spec(
    key: &str,
    kind: SettingKind,
    default: Option<SettingValue>,
    (category, section): (&str, Option<&str>),
    (label, help): (&str, &str),
    applies: Applies,
) -> SettingSpec {
    SettingSpec {
        key: SettingKey::new(key),
        kind,
        default,
        category: category.to_owned(),
        section: section.map(str::to_owned),
        label: label.to_owned(),
        help: help.to_owned(),
        applies,
        overridable_per_project: true,
        per_machine: key == "tools.shell",
        read_only: false,
    }
}

/// [`AGENT_CAP`], which takes what `cap` says. As in rho, it belongs to one
/// machine.
fn agent_cap(cap: AgentCap) -> SettingSpec {
    let max = match cap {
        AgentCap::Unlimited => 512,
        AgentCap::Numbers => 64,
    };
    let cap = spec(
        AGENT_CAP,
        SettingKind::Integer {
            min: 1,
            max: Some(max),
            unit: None,
        },
        Some(SettingValue::Integer(10)),
        ("agent", None),
        ("Concurrent agents", "How many agents may run at once."),
        Applies::Immediately,
    );
    SettingSpec {
        per_machine: true,
        ..cap
    }
}

/// What the fake daemon has [`COMPACT_THRESHOLD`] and [`COMPACT_TARGET`] at
/// while they are unset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compaction {
    /// As rho 3.33: 85 and 50.
    #[default]
    Fixed,
    /// As rho 3.34: neither has a value while both are unset, and it names
    /// them automatic. Beside a set one, the other is a number of rho's.
    Automatic,
}

impl Compaction {
    /// The two percentages.
    fn specs(self) -> [SettingSpec; 2] {
        let percent = |key, default, label, help| {
            let kind = SettingKind::Integer {
                min: 1,
                max: Some(100),
                unit: Some(IntegerUnit::Percent),
            };
            let default = (self == Self::Fixed).then_some(SettingValue::Integer(default));
            let words = (label, help);
            spec(
                key,
                kind,
                default,
                ("agent", None),
                words,
                Applies::NextTurn,
            )
        };
        let (threshold, target) = match self {
            Self::Fixed => (
                "Percent of the context window that starts a compaction.",
                "Must be below the threshold.",
            ),
            Self::Automatic => (
                "Automatic: 40% of windows from 450k tokens, 60% from 100k, 85% below.",
                "Automatic: 6% of windows from 450k tokens, 15% from 100k, 50% below. Must stay below the threshold.",
            ),
        };
        [
            percent(COMPACT_THRESHOLD, 85, "Compact threshold", threshold),
            percent(COMPACT_TARGET, 50, "Compact target", target),
        ]
    }

    /// Gives an unset one of the two in `values` what rho has it at beside
    /// the other.
    fn fill(self, values: &mut BTreeMap<SettingKey, SettingEntry>) {
        if self == Self::Fixed {
            return;
        }
        let own = |key| match values.get(&SettingKey::new(key)) {
            Some(SettingEntry {
                value: Some(SettingValue::Integer(number)),
                source: ValueSource::Global,
            }) => Some(*number),
            _ => None,
        };
        let (threshold, target) = (own(COMPACT_THRESHOLD), own(COMPACT_TARGET));
        let beside = [
            (COMPACT_THRESHOLD, threshold, target.map(|_| 85)),
            (COMPACT_TARGET, target, threshold.map(|percent| percent / 2)),
        ];
        for (key, own, in_use) in beside {
            if own.is_none() {
                let entry = SettingEntry {
                    value: in_use.map(SettingValue::Integer),
                    source: ValueSource::Default,
                };
                values.insert(SettingKey::new(key), entry);
            }
        }
    }
}

/// [`PERMISSION_CLASSIFIER`], a model of rho's own, unset at first.
fn permission_classifier() -> SettingSpec {
    spec(
        PERMISSION_CLASSIFIER,
        SettingKind::Model {
            runtimes: vec![ModelRuntime::Rho],
        },
        None,
        ("agent", Some("Permissions")),
        (
            "Permission classifier model",
            "Model Auto permission mode uses to review writes.",
        ),
        Applies::NextSession,
    )
}

/// The settings a daemon with [`SharedSettings::Served`] has besides: two
/// more kinds of value.
fn shared_specs() -> [SettingSpec; 2] {
    let agent = ("agent", None);
    [
        spec(
            "questionnaire.timeout_seconds",
            SettingKind::Integer {
                min: 0,
                max: None,
                unit: Some(IntegerUnit::Seconds),
            },
            Some(SettingValue::Integer(300)),
            agent,
            ("Questionnaire timeout", "How long a form waits."),
            Applies::NextSession,
        ),
        spec(
            "git.worktree_from_remote",
            SettingKind::Bool,
            Some(SettingValue::Bool(true)),
            agent,
            ("Start worktrees from the remote", ""),
            Applies::Immediately,
        ),
    ]
}

/// [`HookTrust::SETTING`], unset until a client chooses.
fn trust_project_hooks() -> SettingSpec {
    let spec = spec(
        HookTrust::SETTING,
        SettingKind::Bool,
        None,
        ("agent", None),
        ("Trust projects' hooks", ""),
        Applies::NextSession,
    );
    SettingSpec {
        per_machine: true,
        read_only: true,
        ..spec
    }
}

/// rho's own settings as the fake describes them: three pages, with every
/// kind of setting a page shows.
fn agent_schema(cap: AgentCap) -> ConfigSchema {
    let choice = |value: &str, label: &str| SettingChoice {
        value: value.to_owned(),
        label: label.to_owned(),
        help: None,
    };
    let general = ("general", None);
    let tools = ("tools", None);
    ConfigSchema {
        categories: vec![
            ConfigCategory {
                id: "general".to_owned(),
                label: "General".to_owned(),
            },
            ConfigCategory {
                id: "tools".to_owned(),
                label: "Tools".to_owned(),
            },
            ConfigCategory {
                id: "agent".to_owned(),
                label: "Agent".to_owned(),
            },
        ],
        settings: vec![
            spec(
                "general.auto_compact",
                SettingKind::Bool,
                Some(SettingValue::Bool(true)),
                general,
                (
                    "Auto-compact",
                    "Compact the conversation when the context window fills.",
                ),
                Applies::NextTurn,
            ),
            spec(
                "behavior.permission_mode",
                SettingKind::Choice {
                    choices: vec![
                        choice("bypass", "Bypass"),
                        choice("auto", "Auto"),
                        choice("plan", "Plan"),
                        choice("supervised", "Supervised"),
                    ],
                },
                Some(SettingValue::Text("auto".to_owned())),
                general,
                ("Permission mode", "Which tool calls run without asking."),
                Applies::NextSession,
            ),
            spec(
                "model",
                SettingKind::Model {
                    runtimes: vec![ModelRuntime::Rho],
                },
                None,
                ("general", Some("Models")),
                ("Model", "The model sessions talk to."),
                Applies::NextSession,
            ),
            spec(
                "general.title_model",
                SettingKind::Model {
                    runtimes: vec![ModelRuntime::Rho],
                },
                Some(SettingValue::Model(ModelSelection::Rho {
                    provider: "fake".to_owned(),
                    model: "small".to_owned(),
                })),
                ("general", Some("Models")),
                ("Title model", "The model that names sessions."),
                Applies::Immediately,
            ),
            spec(
                "tools.shell_timeout",
                SettingKind::Integer {
                    min: 1,
                    max: Some(3600),
                    unit: Some(IntegerUnit::Seconds),
                },
                Some(SettingValue::Integer(120)),
                tools,
                ("Shell timeout", "How long a shell command may run."),
                Applies::NextTurn,
            ),
            spec(
                "tools.shell",
                SettingKind::Text,
                Some(SettingValue::Text("bash".to_owned())),
                tools,
                ("Shell", "The shell commands run in."),
                Applies::Restart,
            ),
            agent_cap(cap),
            trust_project_hooks(),
        ],
        file_only: Vec::new(),
    }
}

/// The fake's agent settings and who wrote them.
#[derive(Debug)]
pub(super) struct FakeConfig {
    schema: ConfigSchemaAnswer,
    /// The current state, which every client that read the settings
    /// follows.
    state: watch::Sender<Arc<ConfigGetResponse>>,
    /// Who made each write, in order: write `n` made revision `rn`.
    writers: Vec<Option<ConfigWriter>>,
    /// How many `rho/config/get` requests it answered.
    reads: usize,
    /// Tells the clients that read the shared settings of any change to the
    /// file or to what is shared.
    shared_changed: watch::Sender<()>,
    /// Whether every new shared value also does something rho-ui doesn't know.
    pub(super) unknown_effect: bool,
    classifier: PermissionClassifier,
    compaction: Compaction,
}

impl FakeConfig {
    /// Every setting at its default, at revision `r0`, and `model` set
    /// as `script` says.
    pub(super) fn new(script: &Script) -> Self {
        let unlimited = match script.agent_cap {
            AgentCap::Unlimited => vec![SettingKey::new(AGENT_CAP)],
            AgentCap::Numbers => Vec::new(),
        };
        let mut schema = agent_schema(script.agent_cap);
        if script.permission_classifier != PermissionClassifier::Unlisted {
            schema.settings.push(permission_classifier());
        }
        if let Some(mode) = script.default_mode {
            let mut specs = schema.settings.iter_mut();
            let spec = specs.find(|spec| spec.key.as_str() == "behavior.permission_mode");
            spec.expect("the schema has the mode").default =
                Some(SettingValue::Text(mode.to_owned()));
        }
        schema.settings.extend(script.compaction.specs());
        if script.shared_settings == SharedSettings::Served {
            schema.settings.extend(shared_specs());
        }
        let mut schema = ConfigSchemaAnswer::new(schema, unlimited);
        if script.compaction == Compaction::Automatic {
            schema.automatic = [COMPACT_THRESHOLD, COMPACT_TARGET]
                .map(SettingKey::new)
                .into();
        }
        let mut values: BTreeMap<SettingKey, SettingEntry> = schema
            .schema
            .settings
            .iter()
            .map(|spec| {
                let entry = SettingEntry {
                    value: spec.default.clone(),
                    source: ValueSource::Default,
                };
                (spec.key.clone(), entry)
            })
            .collect();
        if script.conversation_model == ConversationModel::Chosen {
            let chosen = SettingEntry {
                value: Some(SettingValue::Model(ModelSelection::Rho {
                    provider: "fake".to_owned(),
                    model: "small".to_owned(),
                })),
                source: ValueSource::Global,
            };
            values.insert(SettingKey::new("model"), chosen);
        }
        let (state, _) = watch::channel(Arc::new(ConfigGetResponse {
            revision: ConfigRevision::new("r0"),
            values,
            errors: Vec::new(),
        }));
        Self {
            schema,
            state,
            writers: Vec::new(),
            reads: 0,
            shared_changed: watch::Sender::new(()),
            unknown_effect: false,
            classifier: script.permission_classifier,
            compaction: script.compaction,
        }
    }

    pub(super) fn schema(&self) -> ConfigSchemaAnswer {
        self.schema.clone()
    }

    /// The current state, and every later one, for `rho/config/get`.
    pub(super) fn watch(&mut self, namespace: &ConfigNamespace) -> Result<ConfigWatch, RpcError> {
        if *namespace != ConfigNamespace::Agent {
            return Err(only_agent());
        }
        self.reads += 1;
        Ok(ConfigWatch::new(self.state.subscribe()))
    }

    pub(super) fn value(&self, key: &str) -> Option<SettingValue> {
        self.state
            .borrow()
            .values
            .get(&SettingKey::new(key))?
            .value
            .clone()
    }

    /// Whether [`HookTrust::SETTING`] trusts projects' hooks.
    pub(super) fn hook_trust(&self) -> HookTrust {
        (self.value(HookTrust::SETTING) == Some(SettingValue::Bool(true))).into()
    }

    /// Answers `rho/config/set`: every change, or none.
    pub(super) fn set(&mut self, params: ConfigSetParams) -> Result<ConfigSetResponse, RpcError> {
        if params.namespace != ConfigNamespace::Agent {
            return Err(only_agent());
        }
        if !self.is_good(&params.revision, params.writer.as_ref()) {
            return Err(RpcError::new(
                ErrorCode::ConfigConflict,
                "the settings changed since they were read",
            ));
        }
        let mut values = self.state.borrow().values.clone();
        for change in params.changes {
            let Some(spec) = self
                .schema
                .schema
                .settings
                .iter()
                .find(|spec| spec.key == *change.key())
            else {
                return Err(RpcError::new(
                    ErrorCode::InvalidParams,
                    format!("there is no setting {}", change.key()),
                ));
            };
            let entry = match change {
                SettingChange::Set { value, .. } => SettingEntry {
                    value: Some(value),
                    source: ValueSource::Global,
                },
                SettingChange::Reset { .. } => SettingEntry {
                    value: spec.default.clone(),
                    source: ValueSource::Default,
                },
            };
            values.insert(spec.key.clone(), entry);
        }
        let revision = self.write(values, params.writer);
        Ok(ConfigSetResponse { revision })
    }

    /// Each setting, and the change that would make it as it is.
    pub(super) fn changes(&self) -> Vec<(SettingSpec, SettingChange)> {
        let state = self.state.borrow();
        self.schema
            .schema
            .settings
            .iter()
            .filter_map(|spec| {
                let entry = state.values.get(&spec.key)?;
                let key = spec.key.clone();
                let change = match (&entry.source, &entry.value) {
                    (ValueSource::Global, Some(value)) => SettingChange::Set {
                        key,
                        value: value.clone(),
                    },
                    _ => SettingChange::Reset { key },
                };
                Some((spec.clone(), change))
            })
            .collect()
    }

    /// What `change` leaves its setting at.
    pub(super) fn effect(&self, change: &SettingChange) -> Option<SettingValue> {
        match change {
            SettingChange::Set { value, .. } => Some(value.clone()),
            SettingChange::Reset { key } => {
                let mut specs = self.schema.schema.settings.iter();
                specs.find(|spec| spec.key == *key)?.default.clone()
            }
        }
    }

    /// Writes `changes` as the daemon itself does for a shared value.
    pub(super) fn write_changes(&mut self, changes: Vec<SettingChange>) {
        let mut values = self.state.borrow().values.clone();
        for change in changes {
            let entry = SettingEntry {
                value: self.effect(&change),
                source: match change {
                    SettingChange::Set { .. } => ValueSource::Global,
                    SettingChange::Reset { .. } => ValueSource::Default,
                },
            };
            values.insert(change.key().clone(), entry);
        }
        self.write(values, None);
    }

    /// Hears of every change to the file or to what is shared.
    pub(super) fn shared_changed(&self) -> watch::Receiver<()> {
        self.shared_changed.subscribe()
    }

    /// Says that what is shared changed.
    pub(super) fn tell_shared(&self) {
        self.shared_changed.send_replace(());
    }

    /// Sets `key` to `value` as a hand edit of the file does.
    pub(super) fn edit(&mut self, key: &str, value: SettingValue) {
        let mut values = self.state.borrow().values.clone();
        let entry = SettingEntry {
            value: Some(value),
            source: ValueSource::Global,
        };
        values.insert(SettingKey::new(key), entry);
        self.write(values, None);
    }

    /// Takes `key` out of the file as a hand edit does: back to its
    /// default, or to no value.
    pub(super) fn clear(&mut self, key: &str) {
        let key = SettingKey::new(key);
        let mut values = self.state.borrow().values.clone();
        let spec = (self.schema.schema.settings.iter())
            .find(|spec| spec.key == key)
            .expect("the fake lists the setting");
        let entry = SettingEntry {
            value: spec.default.clone(),
            source: ValueSource::Default,
        };
        values.insert(key, entry);
        self.write(values, None);
    }

    /// Whether Auto can run: not while [`PERMISSION_CLASSIFIER`] is listed
    /// and has no model.
    pub(super) fn runs_auto(&self) -> bool {
        let state = self.state.borrow();
        let classifier = state.values.get(&SettingKey::new(PERMISSION_CLASSIFIER));
        classifier.is_none_or(|entry| entry.value.is_some())
    }

    /// Whether `rho/runtime/list` lists Auto among the modes of rho's loop.
    pub(super) fn lists_auto(&self) -> bool {
        self.classifier == PermissionClassifier::ListedWithAuto || self.runs_auto()
    }

    /// Moves the revision with no value changed, as a hand edit of a key
    /// `values` don't carry does, such as an agent model's auth profile.
    pub(super) fn move_revision(&mut self) {
        let values = self.state.borrow().values.clone();
        self.write(values, None);
    }

    /// How many writes landed.
    pub(super) fn writes(&self) -> usize {
        self.writers.len()
    }

    /// How many `rho/config/get` requests it answered.
    pub(super) fn reads(&self) -> usize {
        self.reads
    }

    /// Has the file not load, for a setting and why, or load again: the
    /// values stay as they were.
    pub(super) fn set_error(&mut self, error: Option<(&str, &str)>) {
        self.move_revision();
        self.state.send_modify(|state| {
            Arc::make_mut(state).errors = error
                .map(|(key, why)| ConfigError {
                    key: Some(SettingKey::new(key)),
                    message: why.to_owned(),
                })
                .into_iter()
                .collect();
        });
    }

    /// Publishes `values` as the next revision, written by `writer`.
    fn write(
        &mut self,
        mut values: BTreeMap<SettingKey, SettingEntry>,
        writer: Option<ConfigWriter>,
    ) -> ConfigRevision {
        self.compaction.fill(&mut values);
        self.writers.push(writer);
        let revision = ConfigRevision::new(format!("r{}", self.writers.len()));
        self.state.send_replace(Arc::new(ConfigGetResponse {
            revision: revision.clone(),
            values,
            errors: Vec::new(),
        }));
        self.tell_shared();
        revision
    }

    /// Whether a write by `writer` against `revision` may land, as rho's
    /// daemon decides: `revision` is the current one, or only `writer` has
    /// written since.
    fn is_good(&self, revision: &ConfigRevision, writer: Option<&ConfigWriter>) -> bool {
        let Some(since) = revision
            .as_str()
            .strip_prefix('r')
            .and_then(|n| n.parse::<usize>().ok())
        else {
            return false;
        };
        self.writers
            .get(since..)
            .is_some_and(|later| later.iter().all(|by| by.is_some() && by.as_ref() == writer))
    }
}

fn only_agent() -> RpcError {
    RpcError::new(
        ErrorCode::InvalidParams,
        "the fake daemon has only the agent's settings",
    )
}
