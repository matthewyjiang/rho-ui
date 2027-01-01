//! The settings panel's model list. From a daemon that lists its runtimes
//! (`rho/runtime/list`, rho 3.10), one list grouped by runtime: rho's own
//! models under their providers, then each other runtime's. In a new
//! session's draft, a model of another runtime opens the draft's session
//! again on that runtime ([`Pick::Runtime`]). An open session that can
//! switch runtime (rho 3.17's on rho's loop) lists the others' models too,
//! whose pick is a model change that hands the session off to that
//! runtime's agent, and Antigravity's load while the picker asks for them
//! ([`Probe`]); in any other, the others list only their heading, with why
//! ([`Fixed`]). A runtime this machine can't run is greyed out with
//! the daemon's reason, or where the daemon can install what is missing,
//! a row that does ([`super::install`]). From an older daemon, the session's own models
//! alone.
//!
//! The same list picks the model of the sessions a session starts
//! ([`Target::Started`]): `Default`, which leaves them on the config's
//! model, then rho's models, whatever runs the session, then those of the
//! other runtimes the daemon takes for them.
//!
//! Every row keeps two lanes: a glyph slot as wide as the search field's
//! icon, at its edge, and the text after it, where the search field's text
//! starts. A runtime's heading puts its glyph in the slot; its providers,
//! models and reasons sit on the text lane under its name.
//!
//! One search covers every runtime: it matches a model's label, its
//! `provider/model` id, its provider's name, and its runtime's name. A search that matches
//! nothing offers to refresh the model lists.
//!
//! A click or Enter on a runtime's heading or a provider's label folds its
//! group to that header, and again opens it; a folded group still shows the
//! model in effect. A drag of a provider's label moves its group among
//! rho's providers, every group folded while the drag lasts. A search shows
//! every match, whatever the folds. The user's arrangement is
//! [`ModelGroups`], the same in every picker.

use std::borrow::Cow;
use std::cmp::Ordering;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    h_flex,
    label::Label,
    list::{ListDelegate, ListItem, ListState},
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, IndexPath, Sizable, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, font, px, rems, AnyElement, App, AppContext as _, Context, Div, Entity, Font,
    IndentAdjustment, InteractiveElement, IntoElement, LineFragment, LineWrapper, MouseButton,
    ParentElement as _, Pixels, Rems, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, WeakEntity, Window,
};
use rho_ui_core::{
    Capability, Engine, ModelChoice, ModelListKind, ModelRef, ModelRefreshOutcome,
    ModelRefreshResponse, Runtime, RuntimeInfo, RuntimeModels,
};

use super::groups::{Group, ModelGroups, Side};
use super::install::{install_item, sign_in_item, Attempt, InstallFocus, Offer, Output};
use super::panel::{content_width, PANEL_INSET};
use super::providers::{ProviderLabel, ProviderNames};
use super::{Availability, SessionSettings};
use crate::design::{space, DISABLED_OPACITY, LIST_ROW, TOOL};
use crate::logos;
use crate::model_refresh::{sentence, ModelRefresh};
use crate::previews;
use crate::session_list::contains_ignore_case;

/// Where a model list is, which says what it does with other runtimes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// A new session's draft, whose runtime a model of another changes.
    Draft,
    /// An open session, whose runtime is fixed unless its engine can
    /// switch it ([`Others`]).
    Session,
    /// A lead's draft: as [`Self::Draft`], over the runtimes the daemon runs
    /// rho's lead agent on, which may be rho's own loop alone.
    Lead,
}

/// What the list does with a runtime other than the session's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Others {
    /// A draft's session opens again on it ([`Pick::Runtime`]).
    Reopen,
    /// The open session switches to it, as a model change that hands it
    /// off to that runtime's agent ([`Pick::Model`]); one that lists no
    /// model to switch to yet says how asking for them goes.
    Switch(Probe),
    /// The open session's runtime is fixed: its heading alone, saying why.
    Fixed(Fixed),
}

/// How asking the daemon for Antigravity's models goes, before rho has
/// listed them ([`awaits_models`]): an open session's picker asks once per
/// connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Probe {
    /// Under way, or about to be: their headings say they are loading.
    Asking,
    /// Asked, and they still list none.
    Failed,
}

/// Why an open session's picker lists another runtime by its heading
/// alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fixed {
    /// Only a new session can run on it: the session's engine can't
    /// switch, or the runtime lists no model to switch to.
    NewSessionsOnly,
    /// The session is a lead, on a daemon that runs leads on rho's loop
    /// alone.
    Lead,
}

impl Fixed {
    /// What the heading says, for people.
    fn note(self) -> &'static str {
        match self {
            Self::NewSessionsOnly => "New sessions only",
            Self::Lead => "Leads run on Rho",
        }
    }
}

/// What a row picks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// A model change: of the session's own runtime, or of another, which
    /// hands an open session off to that runtime's agent.
    Model(ModelRef),
    /// A model of another runtime, which the draft's session opens again
    /// on; `None` for the runtime's own default.
    Runtime {
        runtime: Runtime,
        model: Option<ModelRef>,
    },
    /// What the sessions it starts run on: `runtime`, on `model`, or with
    /// `None`, the runtime's default, for rho's loop the config's model.
    Started {
        runtime: Runtime,
        model: Option<ModelRef>,
    },
}

/// Whose model the list picks.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
    /// The session's own.
    Session,
    /// The sessions it starts, on `runtime` (`None` for one this client
    /// can't name) and `model`. Without a model on rho's loop they take
    /// the config's, which `default` names once known. With `runtimes`,
    /// any runtime the daemon lists.
    Started {
        runtime: Option<Runtime>,
        model: Option<ModelRef>,
        default: Option<SharedString>,
        /// What rho's loop runs them on.
        rho_models: Vec<ModelChoice>,
        runtimes: StartedRuntimes,
    },
}

/// Whether the daemon runs the sessions a session starts on other runtimes
/// than rho's own loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StartedRuntimes {
    /// It names `started_session_runtimes`.
    Any,
    /// An earlier daemon: rho's loop alone.
    RhoOnly,
}

/// What the list shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Catalog {
    /// The session's model; `None` for one still to open.
    pub(super) current: Option<ModelRef>,
    /// The model a switch queued for the turn's end goes to, which the
    /// session's list marks.
    pub(super) queued: Option<ModelRef>,
    /// The models the session's options offer: its own runtime's.
    pub(super) own: Vec<ModelChoice>,
    /// The session's runtime: its engine's, or before the engine is known,
    /// the one it was opened on.
    pub(super) own_runtime: Runtime,
    pub(super) runtimes: Listing,
    pub(super) target: Target,
    /// What rho's providers read as over their models.
    pub(super) providers: ProviderNames,
    /// Whether a pick goes through: not while the session can't change.
    pub(super) availability: Availability,
}

/// What the daemon said of its runtimes.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Listing {
    /// It hasn't answered yet: the session's own models, under its
    /// runtime's heading, which says more are coming.
    Loading,
    /// It lists none, as a daemon before rho 3.10, or runs a lead on rho's
    /// loop alone: the session's own, untitled.
    None,
    Listed(Runtimes),
}

/// The runtimes the daemon listed, and what the list needs to group them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Runtimes {
    pub(super) listed: Vec<RuntimeInfo>,
    /// rho's own models (`rho/model/list`), for a session on another
    /// runtime, whose options offer only that runtime's.
    pub(super) rho_models: Vec<ModelChoice>,
    /// The installs of the runtimes' programs on the machine, under way or
    /// failed.
    pub(super) attempts: Vec<(Runtime, Attempt)>,
    /// The runtimes whose agent needs signing in on the machine, as far as
    /// is known, and why, in short.
    pub(super) signed_out: Vec<(Runtime, &'static str)>,
    /// What runs the session, and what it can't do.
    pub(super) engine: Engine,
    pub(super) others: Others,
}

/// A runtime's heading over its rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Heading {
    runtime: Runtime,
    state: HeadingState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeadingState {
    /// Its models can be picked.
    Open,
    /// Its models can't be picked; a reason follows.
    Refused,
    /// The other runtimes are still being listed.
    Loading,
    /// Its models are being asked for ([`Probe::Asking`]).
    Asking,
    /// An open session's runtime is fixed, so its models aren't listed.
    Fixed(Fixed),
}

/// How a header that folds its group shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fold {
    /// Its rows show, `models` of them models.
    Open { models: usize },
    /// Folded to its header, and the model in effect if it has it.
    Folded { models: usize },
    /// A search is on, which shows its matches whatever the fold.
    Searching,
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    OtherAgents,
    /// A runtime's name, first in its section, and how it folds its
    /// section, if it can.
    Heading(Heading, Option<Fold>),
    /// A provider's label over its models, which it folds: shown only, as
    /// [`arrange`] lays out a [`ProviderGroup`].
    Provider(ProviderLabel, Fold),
    /// Why its runtime's models can't be picked, after its heading: whole
    /// in [`ModelList::sections`], and once shown, up to [`REASON_LINES`]
    /// of its lines a row, each ending in a newline but the last.
    Reason(SharedString, Tone),
    /// Installs what its runtime's models need, in place of why they can't
    /// be picked.
    Install(Offer),
    /// Signs its runtime's agent in, and says why.
    SignIn(Runtime, &'static str),
    /// The sessions it starts on the config's model, which `resolves_to`
    /// names once known.
    Default {
        resolves_to: Option<SharedString>,
    },
    /// A model: `pick` is `None` while it can't be picked.
    Model {
        label: SharedString,
        model: Option<ModelRef>,
        pick: Option<Pick>,
    },
}

/// What a [`Row::Reason`] tells of, which colours it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    /// How things are.
    State,
    /// Something the user started that failed.
    Failure,
    /// What it printed, which the list shows on request.
    Output,
}

/// The rows of one runtime, under its heading; an untitled section for
/// rows that belong to none.
#[derive(Clone, Debug, PartialEq)]
struct Section {
    heading: Option<Heading>,
    /// Its rows before any provider's: why its models can't be picked,
    /// `Default`, and the models of a runtime that lists them ungrouped.
    rows: Vec<Row>,
    /// rho's models, under their providers.
    groups: Vec<ProviderGroup>,
}

/// One of rho's providers, and its models' rows.
#[derive(Clone, Debug, PartialEq)]
struct ProviderGroup {
    label: ProviderLabel,
    models: Vec<Row>,
}

impl Catalog {
    /// The list's sections, before any search.
    fn sections(&self) -> Vec<Section> {
        match &self.target {
            Target::Session => self.own_sections(),
            Target::Started {
                default,
                rho_models,
                runtimes,
                ..
            } => self.started_sections(default.clone(), rho_models, *runtimes),
        }
    }

    /// `Default`, then rho's models, which the daemon takes for the
    /// sessions it starts on rho's loop; then, from a daemon that runs them
    /// on others, each other runtime's.
    fn started_sections(
        &self,
        default: Option<SharedString>,
        rho_models: &[ModelChoice],
        runtimes: StartedRuntimes,
    ) -> Vec<Section> {
        let rho = |model: &ModelRef| {
            Some(Pick::Started {
                runtime: Runtime::Rho,
                model: Some(model.clone()),
            })
        };
        let mut sections = vec![
            Section {
                heading: None,
                rows: vec![Row::Default {
                    resolves_to: default,
                }],
                groups: Vec::new(),
            },
            Section {
                heading: Some(Heading {
                    runtime: Runtime::Rho,
                    // A session on another runtime has them with the list.
                    state: match self.runtimes {
                        Listing::Loading if rho_models.is_empty() => HeadingState::Loading,
                        _ => HeadingState::Open,
                    },
                }),
                rows: Vec::new(),
                groups: by_provider(rho_models, &self.providers, rho),
            },
        ];
        if let (StartedRuntimes::Any, Listing::Listed(listed)) = (runtimes, &self.runtimes) {
            sections.extend(
                listed
                    .listed
                    .iter()
                    .filter(|info| info.runtime() != Runtime::Rho)
                    .map(|info| {
                        let runtime = info.runtime();
                        other_section(info, listed, &self.providers, |model| {
                            Some(Pick::Started {
                                runtime,
                                model: model.cloned(),
                            })
                        })
                    }),
            );
        }
        sections
    }

    fn own_sections(&self) -> Vec<Section> {
        let own_rows = || {
            self.own
                .iter()
                .map(|choice| model_row(choice, Some(Pick::Model(choice.model().clone()))))
                .collect()
        };
        let runtimes = match &self.runtimes {
            Listing::None => {
                return vec![Section {
                    heading: None,
                    rows: own_rows(),
                    groups: Vec::new(),
                }]
            }
            Listing::Loading => {
                return vec![Section {
                    heading: Some(Heading {
                        runtime: self.own_runtime,
                        state: HeadingState::Loading,
                    }),
                    rows: own_rows(),
                    groups: Vec::new(),
                }]
            }
            Listing::Listed(runtimes) => runtimes,
        };
        let own = self.own_runtime;
        let mut listed: Vec<&RuntimeInfo> = runtimes.listed.iter().collect();
        // A session's own runtime leads: an open one's is the one it can
        // use, and a search's first match in a draft keeps its runtime.
        listed.sort_by_key(|info| {
            let runtime = info.runtime();
            (
                runtime.external().is_some() != own.external().is_some(),
                runtime != own,
            )
        });
        listed
            .into_iter()
            .map(|info| self.section(info, runtimes))
            .collect()
    }

    fn section(&self, info: &RuntimeInfo, runtimes: &Runtimes) -> Section {
        let runtime = info.runtime();
        if runtime != self.own_runtime {
            // A switch is a model change, which needs a model to name:
            // before the runtime lists its models, there is none.
            let others = match (runtimes.others, info.models()) {
                // From an agent's runtime, rho switches only to its own loop.
                (Others::Switch(_), _)
                    if self.own_runtime != Runtime::Rho && runtime != Runtime::Rho =>
                {
                    Others::Fixed(Fixed::NewSessionsOnly)
                }
                (Others::Switch(probe), _) if awaits_models(info) => {
                    return unlisted_section(runtime, probe);
                }
                (Others::Switch(_), RuntimeModels::Unlisted) => {
                    Others::Fixed(Fixed::NewSessionsOnly)
                }
                (others, _) => others,
            };
            if let Others::Switch(_) = others {
                return other_section(info, runtimes, &self.providers, |model| {
                    model.map(|model| Pick::Model(model.clone()))
                });
            }
            // A fixed runtime's others list only their heading, saying
            // why, or with why none can run there.
            if let Others::Fixed(fixed) = others {
                let rows = unavailable_rows(info, &runtimes.attempts);
                let state = if rows.is_empty() {
                    HeadingState::Fixed(fixed)
                } else {
                    HeadingState::Refused
                };
                return Section {
                    heading: Some(Heading { runtime, state }),
                    rows,
                    groups: Vec::new(),
                };
            }
            return other_section(info, runtimes, &self.providers, |model| {
                Some(Pick::Runtime {
                    runtime,
                    model: model.cloned(),
                })
            });
        }
        let reason = runtimes.engine.unavailable(Capability::SwitchModel);
        let pick = |model: &ModelRef| reason.is_none().then(|| Pick::Model(model.clone()));
        let models: Cow<'_, [ModelChoice]> = match info.models() {
            RuntimeModels::Listed { models, .. } => own_listed(&self.own, models).into(),
            RuntimeModels::Session | RuntimeModels::Unlisted => (&self.own[..]).into(),
        };
        let mut rows: Vec<Row> = reason
            .map(|why| Row::Reason(why.to_owned().into(), Tone::State))
            .into_iter()
            .chain(sign_in_row(info, runtimes))
            .collect();
        let mut groups = Vec::new();
        if matches!(info.models(), RuntimeModels::Session) {
            groups = by_provider(&models, &self.providers, pick);
        } else {
            rows.extend(
                models
                    .iter()
                    .map(|choice| model_row(choice, pick(choice.model()))),
            );
        }
        let state = if reason.is_some() {
            HeadingState::Refused
        } else {
            HeadingState::Open
        };
        Section {
            heading: Some(Heading { runtime, state }),
            rows,
            groups,
        }
    }

    /// Whether `row` is the choice in effect, which the list checks.
    fn is_checked(&self, row: &Row) -> bool {
        match (&self.target, row) {
            (Target::Session, Row::Model { model, .. }) => {
                model.is_some() && *model == self.current
            }
            // A row of the runtime and model chosen; one that can't be
            // picked can't be the choice either.
            (
                Target::Started {
                    runtime: chosen_runtime,
                    model: chosen,
                    ..
                },
                Row::Model {
                    pick: Some(Pick::Started { runtime, model }),
                    ..
                },
            ) => *chosen_runtime == Some(*runtime) && chosen == model,
            (Target::Started { runtime, model, .. }, Row::Default { .. }) => {
                *runtime == Some(Runtime::Rho) && model.is_none()
            }
            _ => false,
        }
    }
}

/// Why this machine can't run the runtime of `info`, if it can't: the
/// daemon's reason, or where the daemon can install what is missing, the
/// row that does, with why the last of `attempts` at it failed over it and
/// what the installer printed under it ([`Tone::Output`]).
fn unavailable_rows(info: &RuntimeInfo, attempts: &[(Runtime, Attempt)]) -> Vec<Row> {
    let Some(why) = info.unavailable() else {
        return Vec::new();
    };
    let Some(command) = info.install() else {
        return vec![Row::Reason(why.to_owned().into(), Tone::State)];
    };
    let runtime = info.runtime();
    let attempt = attempts
        .iter()
        .find(|(of, _)| *of == runtime)
        .map(|(_, attempt)| attempt.clone());
    let failure = match &attempt {
        Some(Attempt::Failed(failure)) => Some(failure.clone()),
        Some(Attempt::Running) | None => None,
    };
    let (why, output) = failure.map_or((None, None), |failure| (Some(failure.why), failure.output));
    let offer = Row::Install(Offer {
        runtime,
        command: command.to_owned().into(),
        attempt,
    });
    why.map(|why| Row::Reason(why, Tone::Failure))
        .into_iter()
        .chain([offer])
        .chain(output.map(|output| Row::Reason(output, Tone::Output)))
        .collect()
}

/// The row that signs the runtime of `info` in, where this machine runs it
/// and it needs to be. Its models stay there to pick, as that can be wrong.
fn sign_in_row(info: &RuntimeInfo, runtimes: &Runtimes) -> Option<Row> {
    if info.unavailable().is_some() {
        return None;
    }
    let runtime = info.runtime();
    let (_, why) = (runtimes.signed_out.iter()).find(|(of, _)| *of == runtime)?;
    Some(Row::SignIn(runtime, why))
}

/// The section of a runtime that isn't the session's own, whose rows
/// `pick` what they name: its models, rho's under their providers, or for
/// a runtime that names none, its own default. One this machine can't run
/// says why, or offers to install it, and picks nothing.
fn other_section(
    info: &RuntimeInfo,
    runtimes: &Runtimes,
    providers: &ProviderNames,
    pick: impl Fn(Option<&ModelRef>) -> Option<Pick>,
) -> Section {
    let runtime = info.runtime();
    let reason = info.unavailable();
    let pick = |model: Option<&ModelRef>| reason.is_none().then(|| pick(model)).flatten();
    let mut rows = unavailable_rows(info, &runtimes.attempts);
    rows.extend(sign_in_row(info, runtimes));
    let mut groups = Vec::new();
    match info.models() {
        RuntimeModels::Session => {
            groups = by_provider(&runtimes.rho_models, providers, |model| pick(Some(model)));
        }
        RuntimeModels::Listed { models, .. } => rows.extend(
            models
                .iter()
                .map(|choice| model_row(choice, pick(Some(choice.model())))),
        ),
        // It opens on its own default, which only a runtime this machine
        // runs can.
        RuntimeModels::Unlisted if reason.is_none() => rows.push(Row::Model {
            label: "Default".into(),
            model: None,
            pick: pick(None),
        }),
        RuntimeModels::Unlisted => {}
    }
    let state = if reason.is_some() {
        HeadingState::Refused
    } else {
        HeadingState::Open
    };
    Section {
        heading: Some(Heading { runtime, state }),
        rows,
        groups,
    }
}

/// Whether an open session could switch to the runtime of `info` once the
/// daemon is asked for its models ([`Probe`]): Antigravity, while this
/// machine runs it and rho hasn't listed agy's models yet. rho lists every
/// other runtime's up front.
pub(super) fn awaits_models(info: &RuntimeInfo) -> bool {
    info.runtime() == Runtime::Antigravity
        && matches!(info.models(), RuntimeModels::Unlisted)
        && info.unavailable().is_none()
}

/// The section of a runtime that [`awaits_models`]: loading while they are
/// asked for, else saying they couldn't be listed. rho 3.17 only logs why.
fn unlisted_section(runtime: Runtime, probe: Probe) -> Section {
    let (state, rows) = match probe {
        Probe::Asking => (HeadingState::Asking, Vec::new()),
        Probe::Failed => (
            HeadingState::Refused,
            vec![Row::Reason(
                format!("Couldn't list {}'s models", runtime.name()).into(),
                Tone::State,
            )],
        ),
    };
    Section {
        heading: Some(Heading { runtime, state }),
        rows,
        groups: Vec::new(),
    }
}

/// The models of a session's own runtime, where the runtime lists them:
/// those the session's options offer that `listed` lacks, as an agent's
/// own `default`, then `listed`, with its labels. An agent's session offers
/// only the model it runs.
fn own_listed(offered: &[ModelChoice], listed: &[ModelChoice]) -> Vec<ModelChoice> {
    let unlisted = offered
        .iter()
        .filter(|choice| !listed.iter().any(|on| on.model() == choice.model()));
    unlisted.chain(listed).cloned().collect()
}

fn model_row(choice: &ModelChoice, pick: Option<Pick>) -> Row {
    Row::Model {
        label: choice.label().to_owned().into(),
        model: Some(choice.model().clone()),
        pick,
    }
}

/// rho's models under their providers, as `names` labels them, each
/// provider where its first model is, so the favorites' providers come
/// first, until the user orders them ([`arrange`]).
fn by_provider(
    models: &[ModelChoice],
    names: &ProviderNames,
    pick: impl Fn(&ModelRef) -> Option<Pick>,
) -> Vec<ProviderGroup> {
    let mut providers: Vec<&str> = Vec::new();
    for choice in models {
        if !providers.contains(&choice.model().provider()) {
            providers.push(choice.model().provider());
        }
    }
    providers
        .into_iter()
        .map(|provider| ProviderGroup {
            label: names.label(provider),
            models: models
                .iter()
                .filter(|choice| choice.model().provider() == provider)
                .map(|choice| model_row(choice, pick(choice.model())))
                .collect(),
        })
        .collect()
}

/// Each word can match a different part of the same model's path. A
/// runtime or provider matching the whole query keeps all its children.
fn search(sections: &[Section], query: &str) -> Vec<Section> {
    let words: Vec<_> = query.split_whitespace().collect();
    if words.is_empty() {
        return sections.to_vec();
    }
    sections
        .iter()
        .filter_map(|section| {
            let remaining = words.iter().copied().filter(|word| {
                !section
                    .heading
                    .is_some_and(|heading| contains_ignore_case(heading.runtime.name(), word))
            });
            let terms: Vec<_> = remaining.collect();
            if terms.is_empty() {
                return Some(section.clone());
            }
            let hit = |row: &Row, provider: Option<&str>| {
                terms.iter().all(|word| {
                    provider.is_some_and(|name| contains_ignore_case(name, word))
                        || match row {
                            Row::Model { label, model, .. } => {
                                contains_ignore_case(label, word)
                                    || model.as_ref().is_some_and(|model| {
                                        contains_ignore_case(&model.to_string(), word)
                                    })
                            }
                            Row::Default { .. } => contains_ignore_case("Default", word),
                            Row::OtherAgents
                            | Row::Heading(..)
                            | Row::Provider(..)
                            | Row::Reason(..)
                            | Row::Install(_)
                            | Row::SignIn(..) => false,
                        }
                })
            };
            let matches: Vec<Row> = section
                .rows
                .iter()
                .filter(|row| hit(row, None))
                .cloned()
                .collect();
            let groups: Vec<ProviderGroup> = section
                .groups
                .iter()
                .filter_map(|group| {
                    let models: Vec<Row> = group
                        .models
                        .iter()
                        .filter(|row| hit(row, Some(&group.label.name)))
                        .cloned()
                        .collect();
                    (!models.is_empty()).then(|| ProviderGroup {
                        label: group.label.clone(),
                        models,
                    })
                })
                .collect();
            if matches.is_empty() && groups.is_empty() {
                return None;
            }
            let reason = section
                .rows
                .iter()
                .filter(|row| matches!(row, Row::Reason(..) | Row::Install(_) | Row::SignIn(..)))
                .cloned();
            Some(Section {
                heading: section.heading,
                rows: reason.chain(matches).collect(),
                groups,
            })
        })
        .collect()
}

/// A refresh of the model lists, and the search it was made for: how it
/// went shows only while that search is on.
pub(super) struct SearchRefresh {
    pub(super) query: String,
    pub(super) refresh: ModelRefresh,
}

/// A row's edge to its glyph slot: GPUI Kit's Medium list puts the search
/// field's icon there (`px_2`), so the rows' glyphs line up under it.
pub(super) const ROW_INSET: Rems = space::SIBLING;

/// The glyph slot: as wide as the search field's icon, which takes the
/// field's `text_sm`, and as wide as [`Icon::small`].
const GLYPH: Rems = Rems(0.875);

/// From the glyph slot to the text: GPUI Kit's Medium input puts its
/// prefix this far from the text, in pixels that don't follow the UI
/// scale, so the rows' text starts where the search field's does.
#[expect(
    clippy::disallowed_methods,
    reason = "matches the fixed gap GPUI Kit's Medium input keeps after its prefix icon"
)]
fn glyph_gap() -> Pixels {
    px(6.)
}

/// The text lane's start from the panel's edge, in the window's pixels:
/// what a reason or the empty state's text may not reach left of.
fn text_lane(rem: Pixels) -> Pixels {
    (PANEL_INSET.0 + ROW_INSET.0 + GLYPH.0) * rem + glyph_gap()
}

/// A row's two lanes: `glyph`, centred in its slot, or nothing, then
/// `content` on the text lane.
pub(super) fn lane(glyph: Option<AnyElement>, content: impl IntoElement) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .gap(glyph_gap())
        .child(
            h_flex()
                .flex_shrink_0()
                .size(GLYPH)
                .justify_center()
                .children(glyph),
        )
        .child(div().flex_1().min_w_0().child(content))
}

/// How much larger than its square the letter ρ is set, to stand as tall
/// as the brand marks: 11.5 px of ink in a 14 px square, measured in Noto
/// Sans, the default UI font. It is a lowercase letter, a bowl and a tail.
const RHO_SCALE: f32 = 1.4;

/// How far the letter ρ is lifted, as a share of its square, so the middle
/// of its ink meets the heading text's, as the marks' do: set on the
/// baseline, its tail hangs 3.8 px low in a 14 px square, in Noto Sans.
const RHO_LIFT: f32 = 0.27;

/// A runtime's glyph in the list's headings, `size`
/// square, in the text colour: the letter ρ for rho's own loop, else its
/// brand mark (Claude's for Claude Code).
fn glyph(runtime: Runtime, size: Rems) -> AnyElement {
    match runtime.mark() {
        Some(mark) => Icon::empty()
            .path(logos::path(mark))
            .size(size)
            .into_any_element(),
        None => rho_letter(size).into_any_element(),
    }
}

/// The letter ρ, `size` square, set larger and lifted to stand as the
/// marks do. A raw `div`, not Kit's `Label`, which would name the row
/// "ρ" to assistive tech beside its runtime's name, and draw in the
/// foreground colour rather than the text colour around it.
fn rho_letter(size: Rems) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .size(size)
        .items_center()
        .justify_center()
        .relative()
        .top(Rems(-size.0 * RHO_LIFT))
        .text_size(Rems(size.0 * RHO_SCALE))
        .line_height(size)
        .font_semibold()
        .child("ρ")
}

/// The size of a reason's text, `text_xs`'s.
const REASON_TEXT: Rems = Rems(0.75);

/// How many of a reason's lines a row holds: a [`LIST_ROW`] of 2 rem holds
/// two lines of [`REASON_TEXT`] at [`REASON_LEADING`].
const REASON_LINES: usize = 2;

/// The line height of a reason, so [`REASON_LINES`] fill a row.
const REASON_LEADING: Rems = Rems(LIST_ROW.0 / 2.);

/// How a reason wraps: on the text lane, to the row's far inset, in the UI
/// font at [`REASON_TEXT`], as the window draws them. The list sizes every
/// row alike, so a long reason takes more rows rather than one taller row.
#[derive(Clone, Debug, PartialEq)]
struct ReasonWrap {
    font: Font,
    size: Pixels,
    width: Pixels,
}

impl ReasonWrap {
    fn of(window: &Window, cx: &App) -> Self {
        let rem = window.rem_size();
        let far_edge = content_width(window) + rems(PANEL_INSET.0 - ROW_INSET.0).to_pixels(rem);
        Self {
            font: font(cx.theme().font_family.clone()),
            size: REASON_TEXT.to_pixels(rem),
            width: far_edge - text_lane(rem),
        }
    }

    /// `sections` with each reason in rows of [`REASON_LINES`] lines.
    fn lines(&self, sections: Vec<Section>, cx: &App) -> Vec<Section> {
        let mut wrapper = cx.text_system().line_wrapper(self.font.clone(), self.size);
        sections
            .into_iter()
            .map(|section| Section {
                heading: section.heading,
                groups: section.groups,
                rows: section
                    .rows
                    .into_iter()
                    .flat_map(|row| match row {
                        Row::Reason(why, tone) => wrap(&why, &mut wrapper, self.width)
                            .chunks(REASON_LINES)
                            .map(|lines| Row::Reason(lines.join("\n").into(), tone))
                            .collect(),
                        row => vec![row],
                    })
                    .collect(),
            })
            .collect()
    }
}

/// `text`'s lines as `wrapper` breaks each at `width`, blank ones left out.
fn wrap(text: &str, wrapper: &mut LineWrapper, width: Pixels) -> Vec<SharedString> {
    text.lines()
        .flat_map(|line| wrap_line(line, wrapper, width))
        .collect()
}

fn wrap_line(text: &str, wrapper: &mut LineWrapper, width: Pixels) -> Vec<SharedString> {
    let fragments = [LineFragment::text(text)];
    let mut ends: Vec<usize> = wrapper
        .wrap_line(&fragments, width, IndentAdjustment::NoIndent)
        .map(|boundary| boundary.ix)
        .collect();
    ends.push(text.len());
    let mut start = 0;
    ends.into_iter()
        .filter_map(|end| {
            let line = text.get(start..end)?.trim();
            start = end;
            (!line.is_empty()).then(|| SharedString::from(line.to_owned()))
        })
        .collect()
}

/// What the list is doing, which says how [`arrange`] folds its groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Browse {
    /// The groups fold as the user left them.
    AsLeft,
    /// A search is on: every match shows.
    Searching,
    /// A provider group is dragged: every provider group folds to its
    /// label, so every place it can land shows.
    Dragging,
}

/// `sections` as rows, each heading first in its section, rho's provider
/// groups in the order `groups` keeps, and each group folded as `browse`
/// says. A folded group keeps the model in effect.
fn arrange(
    sections: Vec<Section>,
    browse: Browse,
    groups: Option<&ModelGroups>,
    catalog: &Catalog,
) -> Vec<Vec<Row>> {
    let folded = |group: &Group| groups.is_some_and(|groups| groups.is_folded(group));
    let models = |rows: &[Row]| {
        rows.iter()
            .filter(|row| matches!(row, Row::Model { .. }))
            .count()
    };
    let fold = |models: usize, folded: bool| match (browse, folded) {
        (Browse::Searching, _) => Fold::Searching,
        (_, true) => Fold::Folded { models },
        (_, false) => Fold::Open { models },
    };
    // `rows` under a header folded as `fold` says: a folded group keeps
    // the model in effect, but for a drag, which shows only the labels.
    let under = |fold: Fold, rows: Vec<Row>| -> Vec<Row> {
        match fold {
            Fold::Folded { .. } if browse == Browse::Dragging => Vec::new(),
            Fold::Folded { .. } => rows
                .into_iter()
                .filter(|row| catalog.is_checked(row))
                .collect(),
            Fold::Open { .. } | Fold::Searching => rows,
        }
    };
    let mut other_agents = sections.iter().any(|section| {
        section
            .heading
            .is_some_and(|heading| heading.runtime == Runtime::Rho)
    });
    sections
        .into_iter()
        .map(|section| {
            let mut providers = section.groups;
            providers.sort_by_key(|group| {
                groups.map_or(usize::MAX, |groups| groups.place(&group.label.id))
            });
            let in_section = models(&section.rows)
                + providers
                    .iter()
                    .map(|group| models(&group.models))
                    .sum::<usize>();
            let mut rows = section.rows;
            for ProviderGroup {
                label,
                models: group,
            } in providers
            {
                let fold = fold(
                    models(&group),
                    browse == Browse::Dragging || folded(&Group::Provider(label.id.clone())),
                );
                rows.push(Row::Provider(label, fold));
                rows.extend(under(fold, group));
            }
            let Some(heading) = section.heading else {
                return rows;
            };
            let foldable = matches!(heading.state, HeadingState::Open | HeadingState::Refused)
                && !rows.is_empty();
            let (fold, rows) = if foldable {
                let fold = fold(in_section, folded(&Group::Runtime(heading.runtime)));
                (Some(fold), under(fold, rows))
            } else {
                (None, rows)
            };
            let label = if heading.runtime != Runtime::Rho && other_agents {
                other_agents = false;
                Some(Row::OtherAgents)
            } else {
                None
            };
            label
                .into_iter()
                .chain(std::iter::once(Row::Heading(heading, fold)))
                .chain(rows)
                .collect()
        })
        .collect()
}

/// What a header that folds its group shows on its far side: how many
/// models the group has, and which way it is folded. Nothing while a
/// search is on, which shows its matches whatever the fold.
fn fold_marks(fold: Fold, cx: &App) -> Option<impl IntoElement> {
    let muted = cx.theme().muted_foreground;
    let (models, chevron) = match fold {
        Fold::Open { models } => (models, IconName::ChevronDown),
        Fold::Folded { models } => (models, IconName::ChevronRight),
        Fold::Searching => return None,
    };
    Some(
        h_flex()
            .flex_shrink_0()
            .gap(space::PART)
            .when(models > 0, |marks| {
                marks.child(Label::new(models.to_string()).text_xs().text_color(muted))
            })
            .child(Icon::new(chevron).xsmall().text_color(muted)),
    )
}

/// A header that folds its group: a click on it, or Enter, which the list
/// confirms, folds or opens the group ([`ModelList::toggle_at`]).
fn fold_header(id: String, label: SharedString, fold: Fold, cx: &App) -> ListItem {
    ListItem::new(SharedString::from(id))
        .rounded(cx.theme().radius)
        .accessibility_label(label)
        .aria_expanded(!matches!(fold, Fold::Folded { .. }))
}

/// A runtime's heading: its glyph and name, dimmed while its models can't
/// be picked, and on the far side what is under way or why it is folded,
/// or with `fold`, how it folds its section.
fn heading_item(heading: Heading, fold: Option<Fold>, cx: &App) -> ListItem {
    let theme = cx.theme();
    let trailing = match heading.state {
        HeadingState::Open | HeadingState::Refused => fold
            .and_then(|fold| fold_marks(fold, cx))
            .map(IntoElement::into_any_element),
        HeadingState::Loading => Some(
            h_flex()
                .w_5()
                .justify_center()
                .child(Spinner::new().small().color(theme.muted_foreground))
                .into_any_element(),
        ),
        HeadingState::Asking | HeadingState::Fixed(_) => heading_note(heading.state).map(|note| {
            Label::new(note)
                .text_xs()
                .text_color(theme.muted_foreground)
                .flex_shrink_0()
                .into_any_element()
        }),
    };
    let dim = matches!(
        heading.state,
        HeadingState::Refused | HeadingState::Fixed(_)
    );
    let name = h_flex()
        .gap(space::SIBLING)
        .justify_between()
        .child(
            Label::new(runtime_title(heading.runtime, cx))
                .font_semibold()
                .text_color(theme.foreground)
                .when(dim, |label| label.opacity(0.6))
                .truncate(),
        )
        .children(trailing);
    let id = format!("model-runtime-{}", runtime_id(heading.runtime));
    let row = match fold {
        Some(fold @ (Fold::Open { .. } | Fold::Folded { .. })) => {
            fold_header(id, heading_name(heading, cx), fold, cx)
        }
        Some(Fold::Searching) | None => {
            label_row(id).accessibility_label(heading_name(heading, cx))
        }
    };
    row.child(lane(
        Some(
            div()
                .text_color(theme.foreground)
                .when(dim, |slot| slot.opacity(0.6))
                .child(glyph(heading.runtime, GLYPH))
                .into_any_element(),
        ),
        name,
    ))
}

/// What a heading says beside its runtime's name, if anything: that its
/// models are loading, or why a fixed one's aren't listed.
fn heading_note(state: HeadingState) -> Option<&'static str> {
    match state {
        HeadingState::Asking => Some("Loading…"),
        HeadingState::Fixed(fixed) => Some(fixed.note()),
        HeadingState::Open | HeadingState::Refused | HeadingState::Loading => None,
    }
}

fn runtime_title(runtime: Runtime, cx: &App) -> SharedString {
    if runtime == Runtime::Rho {
        "In Rho".into()
    } else {
        previews::label(runtime, cx)
    }
}

/// What a heading reads as: its runtime's name, and its note.
fn heading_name(heading: Heading, cx: &App) -> SharedString {
    let runtime = runtime_title(heading.runtime, cx);
    match heading_note(heading.state) {
        Some(note) => format!("{runtime} ({note})").into(),
        None => runtime,
    }
}

/// A row that labels the rows under it, and takes no pick. Kit's row
/// confirms on a click even on a separator, so it stops the click.
fn label_row(id: String) -> ListItem {
    // GPUI's listener, not Kit's `ListItem::on_mouse_down`, which a
    // separator never attaches.
    let row = ListItem::new(SharedString::from(id)).separator();
    InteractiveElement::on_mouse_down(row, MouseButton::Left, |_, _, cx| {
        cx.stop_propagation();
    })
}

/// Lines of a reason, which follows the heading of `runtime`: the `n`th row
/// under it.
fn reason_item(
    runtime: Option<Runtime>,
    n: usize,
    lines: &SharedString,
    tone: Tone,
    cx: &App,
) -> ListItem {
    let theme = cx.theme();
    let id = match (runtime, n) {
        (Some(runtime), 0) => format!("model-reason-{}", runtime_id(runtime)),
        (Some(runtime), n) => format!("model-reason-{}-{n}", runtime_id(runtime)),
        (None, n) => format!("model-reason-{n}"),
    };
    label_row(id)
        .accessibility_label(lines.replace('\n', " "))
        // Its lines fill the row.
        .py_0()
        .child(lane(
            None,
            v_flex()
                .text_size(REASON_TEXT)
                .line_height(REASON_LEADING)
                .text_color(match tone {
                    Tone::State | Tone::Output => theme.muted_foreground,
                    Tone::Failure => theme.danger,
                })
                .children(lines.split('\n').map(|line| div().child(line.to_owned()))),
        ))
}

/// A provider's label, a step below its runtime's heading: its mark and
/// name on the text lane, muted, then how it folds its group. A drag moves
/// the group among the others; `dragged` is the one a drag moves, if any,
/// and `at` this one's place among them.
fn provider_item(
    provider: &ProviderLabel,
    fold: Fold,
    at: Option<usize>,
    dragged: Option<&SharedString>,
    cx: &mut Context<'_, ListState<ModelList>>,
) -> ListItem {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let border = theme.drag_border;
    let id = format!("model-provider-{}", provider.id);
    let item = match fold {
        Fold::Open { .. } | Fold::Folded { .. } => fold_header(id, provider.name.clone(), fold, cx),
        Fold::Searching => label_row(id).accessibility_label(provider.name.clone()),
    }
    .when(dragged == Some(&provider.id), |item| item.opacity(0.4))
    .child(lane(
        None,
        h_flex()
            .gap(space::PART)
            .justify_between()
            .child(
                h_flex()
                    .min_w_0()
                    .gap(space::PART)
                    .child(
                        logos::provider_icon(provider.mark)
                            .xsmall()
                            .text_color(muted),
                    )
                    .child(
                        Label::new(provider.name.clone())
                            .text_xs()
                            .font_medium()
                            .text_color(muted)
                            .truncate(),
                    ),
            )
            .children(fold_marks(fold, cx)),
    ));
    // No drag while a search is on.
    let Some(at) = at else {
        return item;
    };
    let list = cx.entity().downgrade();
    let target = provider.id.clone();
    item.on_drag(
        DragGroup {
            provider: provider.clone(),
            from: at,
        },
        move |drag, _, window, cx| {
            let _ = list.update(cx, |list, cx| {
                list.delegate_mut()
                    .start_drag(drag.provider.id.clone(), window, cx);
                cx.notify();
            });
            cx.new(|_| drag.clone())
        },
    )
    // A line marks where the group lands.
    .drag_over::<DragGroup>(move |style, drag, _, _| match landing(drag.from, at) {
        Some(Side::Before) => style.border_t_2().border_color(border),
        Some(Side::After) => style.border_b_2().border_color(border),
        None => style,
    })
    .on_drop(cx.listener(move |list, drag: &DragGroup, window, cx| {
        if let Some(side) = landing(drag.from, at) {
            let moved =
                list.delegate_mut()
                    .drop_group(&drag.provider.id, side, &target, window, cx);
            list.set_selected_index(moved, window, cx);
        } else {
            list.delegate_mut().end_drag(window, cx);
        }
        cx.notify();
    }))
}

/// Where a group dragged from place `from` lands when dropped on the group
/// at `at`: above it when it comes from below, else under it, and nowhere
/// on itself.
fn landing(from: usize, at: usize) -> Option<Side> {
    match from.cmp(&at) {
        Ordering::Greater => Some(Side::Before),
        Ordering::Less => Some(Side::After),
        Ordering::Equal => None,
    }
}

/// What a drag of a provider's label carries: the provider, and its
/// group's place among the others when the drag began. It draws the label
/// under the pointer.
#[derive(Clone)]
struct DragGroup {
    provider: ProviderLabel,
    from: usize,
}

impl Render for DragGroup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .gap(space::PART)
            .px_2()
            .py_1()
            .text_xs()
            .font_medium()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .opacity(0.9)
            .child(logos::provider_icon(self.provider.mark).xsmall())
            .child(self.provider.name.clone())
    }
}

/// The model list's delegate for a searchable [`gpui_kit::component::list::List`].
/// Headings are rows, as tall as the others, so every row of the list
/// measures alike.
pub(super) struct ModelList {
    catalog: Catalog,
    /// Every section, before any search.
    sections: Vec<Section>,
    /// The rows the search matches, by section, headings first and reasons
    /// wrapped.
    shown: Vec<Vec<Row>>,
    /// How [`Self::shown`]'s reasons were wrapped.
    wrap: ReasonWrap,
    /// What was searched for last.
    pub(super) query: String,
    /// The last refresh of the model lists a search with no match made.
    pub(super) refresh: Option<SearchRefresh>,
    /// The settings that run that refresh.
    settings: WeakEntity<SessionSettings>,
    /// The provider whose group a drag moves, while one does.
    dragged: Option<SharedString>,
    /// rho's providers in the order their groups show, while no search is
    /// on: where a drag can put a group.
    providers: Vec<SharedString>,
    /// The keyboard's places in the row that installs a runtime's program:
    /// one, as rho offers to install only Claude Code's.
    install_focus: InstallFocus,
    install_output: Output,
}

impl ModelList {
    pub(super) fn new(
        catalog: Catalog,
        settings: WeakEntity<SessionSettings>,
        window: &Window,
        cx: &mut App,
    ) -> Self {
        let mut list = Self {
            shown: Vec::new(),
            sections: catalog.sections(),
            wrap: ReasonWrap::of(window, cx),
            catalog,
            query: String::new(),
            refresh: None,
            settings,
            dragged: None,
            providers: Vec::new(),
            install_focus: InstallFocus::new(cx),
            install_output: Output::Hidden,
        };
        list.show(window, cx);
        list
    }

    /// Lists `catalog`, searched again for what was typed; `false` if it
    /// lists that already.
    pub(super) fn set_catalog(&mut self, catalog: Catalog, window: &Window, cx: &App) -> bool {
        if self.catalog == catalog {
            return false;
        }
        self.sections = catalog.sections();
        self.catalog = catalog;
        self.show(window, cx);
        true
    }

    /// Wraps the reasons again if the window now draws them otherwise, as
    /// after a resize or a new UI scale; whether it did.
    pub(super) fn rewrap(&mut self, window: &Window, cx: &App) -> bool {
        let changed = self.wrap != ReasonWrap::of(window, cx);
        if changed {
            self.show(window, cx);
        }
        changed
    }

    /// Shows the sections the search matches, each reason wrapped as the
    /// window draws it now, the groups arranged as the user left them.
    pub(super) fn show(&mut self, window: &Window, cx: &App) {
        self.wrap = ReasonWrap::of(window, cx);
        let browse = match (&self.dragged, self.query.is_empty()) {
            (_, false) => Browse::Searching,
            (Some(_), true) => Browse::Dragging,
            (None, true) => Browse::AsLeft,
        };
        let mut sections = search(&self.sections, &self.query);
        if self.install_output == Output::Hidden {
            for section in &mut sections {
                (section.rows).retain(|row| !matches!(row, Row::Reason(_, Tone::Output)));
            }
        }
        let sections = self.wrap.lines(sections, cx);
        self.shown = arrange(sections, browse, cx.try_global(), &self.catalog);
        if browse != Browse::Searching {
            self.providers = self
                .shown
                .iter()
                .flatten()
                .filter_map(|row| match row {
                    Row::Provider(label, _) => Some(label.id.clone()),
                    _ => None,
                })
                .collect();
        }
    }

    /// Folds or opens the group whose header is at `ix`; `false` if no
    /// header that folds is there, as while a search is on.
    pub(super) fn toggle_at(&self, ix: IndexPath, cx: &mut App) -> bool {
        let group = match self.row(ix) {
            Some(Row::Provider(label, fold)) if *fold != Fold::Searching => {
                Group::Provider(label.id.clone())
            }
            Some(Row::Heading(heading, Some(fold))) if *fold != Fold::Searching => {
                Group::Runtime(heading.runtime)
            }
            _ => return false,
        };
        // Every picker, this one too, shows the folds again as they change.
        ModelGroups::toggle(&group, cx);
        true
    }

    /// Folds every provider group while `provider`'s is dragged.
    fn start_drag(&mut self, provider: SharedString, window: &Window, cx: &App) {
        self.dragged = Some(provider);
        self.show(window, cx);
    }

    /// Ends a drag that dropped nowhere: the groups fold as they were.
    /// `false` if no drag was on.
    pub(super) fn end_drag(&mut self, window: &Window, cx: &App) -> bool {
        let ended = self.dragged.take().is_some();
        if ended {
            self.show(window, cx);
        }
        ended
    }

    /// Moves `provider`'s group to `side` of `target`'s, where a drag
    /// dropped it, and ends the drag. Returns where its label is now.
    fn drop_group(
        &mut self,
        provider: &SharedString,
        side: Side,
        target: &SharedString,
        window: &Window,
        cx: &mut App,
    ) -> Option<IndexPath> {
        ModelGroups::reorder(provider, side, target, &self.providers, cx);
        self.dragged = None;
        self.show(window, cx);
        self.shown.iter().enumerate().find_map(|(section, rows)| {
            let row = rows
                .iter()
                .position(|row| matches!(row, Row::Provider(label, _) if label.id == *provider))?;
            Some(IndexPath::default().section(section).row(row))
        })
    }

    fn row(&self, ix: IndexPath) -> Option<&Row> {
        self.shown.get(ix.section)?.get(ix.row)
    }

    /// The runtime whose program Enter on the row at `ix` installs, if it
    /// is that row, whether or not an install can start now.
    pub(super) fn install_at(&self, ix: IndexPath) -> Option<Runtime> {
        match self.row(ix)? {
            Row::Install(offer) => Some(offer.runtime),
            _ => None,
        }
    }

    /// The runtime whose agent Enter on the row at `ix` signs in, if it is
    /// that row.
    pub(super) fn sign_in_at(&self, ix: IndexPath) -> Option<Runtime> {
        match self.row(ix)? {
            Row::SignIn(runtime, _) => Some(*runtime),
            _ => None,
        }
    }

    /// Signs `runtime`'s agent in.
    pub(super) fn sign_in(&self, runtime: Runtime, window: &mut Window, cx: &mut App) {
        let _ = self
            .settings
            .update(cx, |settings, cx| settings.sign_in(runtime, window, cx));
    }

    /// Where the row that installs a runtime's program is, if it shows.
    pub(super) fn install_row(&self) -> Option<IndexPath> {
        self.shown.iter().enumerate().find_map(|(section, rows)| {
            let row = (rows.iter()).position(|row| matches!(row, Row::Install(_)))?;
            Some(IndexPath::default().section(section).row(row))
        })
    }

    /// Whether the keyboard is on a button of the row that installs.
    pub(super) fn install_focused(&self, window: &Window, cx: &App) -> bool {
        self.install_focus.row.contains_focused(window, cx)
    }

    /// Keeps the keyboard, which was on a button of the row that installs,
    /// on one the row still has.
    pub(super) fn keep_install_focus(&self, window: &mut Window, cx: &mut App) {
        let attempt = self.shown.iter().flatten().find_map(|row| match row {
            Row::Install(offer) => offer.attempt.as_ref(),
            _ => None,
        });
        self.install_focus.keep(attempt, window, cx);
    }

    /// Has the session's daemon install `runtime`'s program.
    pub(super) fn install(&self, runtime: Runtime, cx: &mut App) {
        let _ = self
            .settings
            .update(cx, |settings, cx| settings.install(runtime, cx));
    }

    /// Shows or hides what a failed install printed.
    pub(super) fn toggle_install_output(&mut self, window: &Window, cx: &App) {
        self.install_output = match self.install_output {
            Output::Shown => Output::Hidden,
            Output::Hidden => Output::Shown,
        };
        self.show(window, cx);
    }

    /// What Enter on the row at `ix` picks: a model's pick, and `None` for
    /// one that can't be picked, or while the session can't change. A
    /// heading or note picks nothing, but for the first row a search
    /// highlights, which picks the first model of its runtime that can be.
    pub(super) fn pick_at(&self, ix: IndexPath) -> Option<Pick> {
        if self.catalog.availability == Availability::Disabled {
            return None;
        }
        let pick = |row: &Row| match row {
            Row::Model { pick, .. } => pick.clone(),
            Row::Default { .. } => Some(Pick::Started {
                runtime: Runtime::Rho,
                model: None,
            }),
            Row::OtherAgents
            | Row::Heading(..)
            | Row::Provider(..)
            | Row::Reason(..)
            | Row::Install(_)
            | Row::SignIn(..) => None,
        };
        let row = self.row(ix)?;
        let searched_first = ix == IndexPath::default() && !self.query.is_empty();
        match row {
            Row::Model { .. } | Row::Default { .. } => pick(row),
            Row::OtherAgents | Row::Heading(..) | Row::Provider(..) | Row::Reason(..)
                if searched_first =>
            {
                self.shown.first()?.iter().find_map(pick)
            }
            Row::OtherAgents
            | Row::Heading(..)
            | Row::Provider(..)
            | Row::Reason(..)
            | Row::Install(_)
            | Row::SignIn(..) => None,
        }
    }

    /// A late runtime list may move the model under the keyboard. Keep the
    /// pick, not the row number, unless the choice in effect changed too.
    pub(super) fn model_to_keep(&self, ix: IndexPath, next: &Catalog) -> Option<Pick> {
        if self.catalog.current != next.current
            || self.catalog.queued != next.queued
            || self.catalog.own_runtime != next.own_runtime
            || self.catalog.runtimes == next.runtimes
            || self.catalog.target != next.target
            || !matches!(self.row(ix), Some(Row::Model { .. }))
        {
            return None;
        }
        self.pick_at(ix)
    }

    pub(super) fn row_for(&self, pick: &Pick) -> Option<IndexPath> {
        self.shown.iter().enumerate().find_map(|(section, rows)| {
            let row = rows.iter().position(
                |row| matches!(row, Row::Model { pick: Some(candidate), .. } if candidate == pick),
            )?;
            Some(IndexPath::default().section(section).row(row))
        })
    }

    /// Where the row in effect is among the rows shown, which the list
    /// checks.
    pub(super) fn checked_row(&self) -> Option<IndexPath> {
        self.shown.iter().enumerate().find_map(|(section, rows)| {
            let row = rows.iter().position(|row| self.catalog.is_checked(row))?;
            Some(IndexPath::default().section(section).row(row))
        })
    }
}

/// A runtime's part of its rows' element IDs, and how [`ModelGroups`]
/// saves a runtime whose section is folded.
pub(crate) fn runtime_id(runtime: Runtime) -> &'static str {
    match runtime {
        Runtime::Rho => "rho",
        Runtime::ClaudeCode => "claude-code",
        Runtime::Antigravity => "antigravity",
        Runtime::Devin => "devin",
        Runtime::Kiro => "kiro",
    }
}

impl ListDelegate for ModelList {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> Task<()> {
        query.clone_into(&mut self.query);
        self.show(window, cx);
        Task::ready(())
    }

    fn sections_count(&self, _: &App) -> usize {
        self.shown.len()
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.shown.get(section).map_or(0, Vec::len)
    }

    /// Every row is [`LIST_ROW`] tall, as the list needs: a reason takes a
    /// row every [`REASON_LINES`] lines, as [`ReasonWrap`] wraps it.
    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> Option<ListItem> {
        let theme = cx.theme();
        let section = self.shown.get(ix.section)?;
        let group = usize::from(matches!(section.first(), Some(Row::OtherAgents)));
        let runtime = match section.get(group) {
            Some(Row::Heading(heading, _)) => Some(heading.runtime),
            _ => None,
        };
        let row = self.row(ix)?;
        let checked = self.catalog.is_checked(row);
        let locked = self.catalog.availability == Availability::Disabled;
        let item = match row {
            Row::OtherAgents => label_row("model-other-agents".to_owned())
                .accessibility_label("In other agents")
                .child(
                    Label::new("In other agents")
                        .font_semibold()
                        .text_color(theme.foreground),
                ),
            Row::Heading(heading, fold) => heading_item(*heading, *fold, cx),
            Row::Provider(provider, fold) => {
                let (provider, fold) = (provider.clone(), *fold);
                // Its place among the groups a drag can reorder: none while
                // a search is on.
                let at = (fold != Fold::Searching)
                    .then(|| self.providers.iter().position(|id| *id == provider.id))
                    .flatten();
                let dragged = self.dragged.clone();
                provider_item(&provider, fold, at, dragged.as_ref(), cx)
            }
            Row::Install(offer) => {
                let (focus, output) = (&self.install_focus, self.install_output);
                install_item(offer, self.catalog.availability, focus, output, cx)
            }
            Row::SignIn(runtime, why) => sign_in_item(*runtime, why, cx),
            Row::Reason(lines, tone) => {
                reason_item(runtime, ix.row.saturating_sub(group + 1), lines, *tone, cx)
            }
            Row::Default { resolves_to } => ListItem::new("model-started-default")
                .rounded(theme.radius)
                .check_icon(IconName::Check)
                .confirmed(checked)
                .disabled(locked)
                .when(locked, |item| item.opacity(DISABLED_OPACITY))
                .accessibility_label(resolves_to.as_ref().map_or_else(
                    || SharedString::from("Default"),
                    |name| format!("Default · {name}").into(),
                ))
                .child(lane(
                    None,
                    h_flex()
                        .gap(space::SIBLING)
                        .justify_between()
                        .child(Label::new("Default").truncate())
                        .children(resolves_to.clone().map(|name| {
                            Label::new(name)
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .truncate()
                        })),
                )),
            Row::Model { label, model, pick } => {
                let id = match (model, runtime) {
                    (Some(model), _) => format!("model-{model}"),
                    (None, Some(runtime)) => format!("model-{}-default", runtime_id(runtime)),
                    (None, None) => "model-default".to_owned(),
                };
                let disabled = locked || pick.is_none();
                // The session's list marks the model a queued switch goes
                // to, beside where the check goes.
                let queued = matches!(self.catalog.target, Target::Session)
                    && model.is_some()
                    && *model == self.catalog.queued;
                let mark = queued.then(|| {
                    div()
                        .id("model-queued")
                        .test_support()
                        .flex_shrink_0()
                        .text_color(theme.muted_foreground)
                        .child(Icon::new(Lucide::ArrowRight).xsmall())
                });
                ListItem::new(SharedString::from(id))
                    .rounded(theme.radius)
                    .check_icon(IconName::Check)
                    .confirmed(checked)
                    .disabled(disabled)
                    .accessibility_label(label.clone())
                    // Kit's disabled row only stops clicks: it greys out here.
                    .when(disabled, |item| item.opacity(DISABLED_OPACITY))
                    .child(lane(
                        None,
                        h_flex()
                            .gap(space::SIBLING)
                            .justify_between()
                            .child(Label::new(label.clone()).truncate())
                            .children(mark),
                    ))
            }
        };
        Some(item.px(ROW_INSET).text_sm().h(LIST_ROW))
    }

    /// What no match offers: refreshing the model lists, as for a model
    /// released since they were fetched.
    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let heading = if self.query.is_empty() {
            "No models to pick".to_owned()
        } else {
            format!("No model matches “{}”.", self.query)
        };
        let refresh = self.refresh.as_ref();
        let running = refresh.is_some_and(|r| r.refresh.is_running());
        let answer = refresh
            .filter(|r| r.query == self.query)
            .and_then(|r| match &r.refresh {
                ModelRefresh::Done(answer) => Some(answer),
                ModelRefresh::Running => None,
            });
        let note = answer.map(refresh_note);
        let settings = self.settings.clone();
        let body = v_flex()
            .items_start()
            .gap(space::SIBLING)
            .child(div().text_color(theme.muted_foreground).child(heading))
            .child(
                Button::new("model-refresh")
                    .outline()
                    .with_size(TOOL)
                    .icon(Lucide::RotateCw)
                    .label(if running {
                        "Refreshing…"
                    } else {
                        "Refresh model lists"
                    })
                    .loading(running)
                    .disabled(running)
                    .on_click(move |_, window, cx| {
                        let _ = settings.update(cx, |this, cx| this.refresh_models(window, cx));
                    }),
            )
            .when_some(note, |view, (note, problem)| {
                let color = if problem {
                    theme.danger
                } else {
                    theme.muted_foreground
                };
                view.child(
                    div()
                        .id(if problem {
                            "model-refresh-problem"
                        } else {
                            "model-refresh-note"
                        })
                        .test_support()
                        .text_xs()
                        .text_color(color)
                        .child(note),
                )
            });
        div()
            .id("model-none")
            .test_support()
            .size_full()
            .px(ROW_INSET)
            .py_2()
            .text_sm()
            .child(lane(None, body).items_start())
    }

    fn set_selected_index(
        &mut self,
        _: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<'_, ListState<Self>>,
    ) {
        // ListState keeps the selection; rows read it when it renders them.
    }
}

/// What the picker says of a refresh that found no match, and whether it
/// is a problem: the first list or catalog that failed, or why the request
/// did.
fn refresh_note(answer: &Result<ModelRefreshResponse, SharedString>) -> (String, bool) {
    let answer = match answer {
        Ok(answer) => answer,
        Err(why) => return (format!("Couldn't refresh the model lists: {why}"), true),
    };
    let chat_failure = answer.lists.iter().find_map(|list| match &list.outcome {
        ModelRefreshOutcome::Failed { message } if list.list == ModelListKind::Chat => Some(
            format!("{}'s list didn't refresh: {message}", list.provider),
        ),
        _ => None,
    });
    let catalog_failure = match &answer.catalog {
        Some(ModelRefreshOutcome::Failed { message }) => {
            Some(format!("The models.dev catalog didn't refresh: {message}"))
        }
        _ => None,
    };
    if let Some(failure) = chat_failure.or(catalog_failure) {
        return (sentence(&failure), true);
    }
    let note = if answer.lists.is_empty() {
        "No signed-in provider lists models."
    } else {
        "Refreshed: no list has a match."
    };
    (note.to_owned(), false)
}

/// Shows how the picker's refresh of the model lists stands.
pub(super) fn set_refresh(
    list: &Entity<ListState<ModelList>>,
    refresh: Option<SearchRefresh>,
    cx: &mut App,
) {
    list.update(cx, |list, cx| {
        list.delegate_mut().refresh = refresh;
        cx.notify();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A search for a provider's name, which its models' IDs needn't
    /// share, keeps its whole group, and no other provider's models.
    #[test]
    fn a_search_for_a_provider_keeps_its_models() {
        let group = |id: &str, name: &str, models: &[&str]| ProviderGroup {
            label: ProviderLabel {
                id: id.to_owned().into(),
                name: name.to_owned().into(),
                mark: None,
            },
            models: models
                .iter()
                .map(|model| Row::Model {
                    label: (*model).to_owned().into(),
                    model: Some(ModelRef::new(id, *model)),
                    pick: None,
                })
                .collect(),
        };
        let kimi = group(
            "kimi-code",
            "Moonshot AI · Kimi account",
            &["k2", "k2-turbo"],
        );
        let sections = [Section {
            heading: Some(Heading {
                runtime: Runtime::Rho,
                state: HeadingState::Open,
            }),
            rows: Vec::new(),
            groups: vec![kimi.clone(), group("xai", "xAI", &["grok"])],
        }];
        assert_eq!(search(&sections, "rho moonshot grok"), []);
        let narrowed = search(&sections, "turbo  Rho moonshot");
        assert_eq!(
            narrowed[0].groups,
            [group(
                "kimi-code",
                "Moonshot AI · Kimi account",
                &["k2-turbo"]
            )]
        );
        let shown = search(&sections, "moonshot");
        assert_eq!(
            shown
                .iter()
                .map(|section| &section.groups)
                .collect::<Vec<_>>(),
            [&vec![kimi]]
        );
    }
}
