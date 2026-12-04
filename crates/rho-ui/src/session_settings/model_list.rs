//! The settings panel's model list. From a daemon that lists its runtimes
//! (`rho/runtime/list`, rho 3.10), one list grouped by runtime: rho's own
//! models under their providers, then each other runtime's. In a new
//! session's draft, a model of another runtime opens the draft's session
//! again on that runtime ([`Pick::Runtime`]); once a session runs, its
//! runtime is fixed, and the others fold to their heading, for new
//! sessions only. A runtime this machine can't run is greyed out with the
//! daemon's reason. From an older daemon, the session's own models alone.
//!
//! The same list picks the model of the sessions a session starts
//! ([`Target::Started`]): `Default`, which leaves them on the config's
//! model, then the models the session offers, which the daemon takes for
//! them.
//!
//! Every row keeps two lanes: a glyph slot as wide as the search field's
//! icon, at its edge, and the text after it, where the search field's text
//! starts. A runtime's heading puts its glyph in the slot; its providers,
//! models and reasons sit on the text lane under its name.
//!
//! One search covers every runtime: it matches a model's label, its
//! `provider/model` id, its provider's name, and its runtime's name. A search that matches
//! nothing offers to refresh the model lists.

use std::borrow::Cow;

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
    div, font, px, AnyElement, App, Context, Div, Entity, Font, IndentAdjustment,
    InteractiveElement as _, IntoElement, LineFragment, LineWrapper, MouseButton,
    ParentElement as _, Pixels, Rems, SharedString, Styled as _, Task, WeakEntity, Window,
};
use rho_ui_core::{
    Capability, Engine, ModelChoice, ModelListKind, ModelRef, ModelRefreshOutcome,
    ModelRefreshResponse, Runtime, RuntimeInfo, RuntimeModels,
};

use super::panel::{PANEL_INSET, PANEL_WIDTH};
use super::providers::{ProviderLabel, ProviderNames};
use super::{Availability, SessionSettings};
use crate::design::{space, LIST_ROW, TOOL};
use crate::logos;
use crate::model_refresh::{sentence, ModelRefresh};
use crate::session_list::contains_ignore_case;

/// Where a model list is, which says what it does with other runtimes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// A new session's draft, whose runtime a model of another changes.
    Draft,
    /// An open session, whose runtime is fixed.
    Session,
    /// A lead's draft: rho's lead agent runs on rho's own loop alone, so
    /// the list offers its own models and no other runtime. An open lead's
    /// runtime is fixed, as any open session's is.
    Lead,
}

/// What a row picks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// A model of the session's own runtime: a model change.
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
    /// The session's model.
    pub(super) current: ModelRef,
    /// The models the session's options offer: its own runtime's.
    pub(super) own: Vec<ModelChoice>,
    /// The session's runtime: its engine's, or before the engine is known,
    /// the one it was opened on.
    pub(super) own_runtime: Runtime,
    pub(super) runtimes: Listing,
    pub(super) target: Target,
    /// What rho's providers read as over their models.
    pub(super) providers: ProviderNames,
    /// Whether a pick goes through: not while a change is on its way.
    pub(super) availability: Availability,
}

/// What the daemon said of its runtimes.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Listing {
    /// It hasn't answered yet: the session's own models, under its
    /// runtime's heading, which says more are coming.
    Loading,
    /// It lists none, as a daemon before rho 3.10, or a lead's list, which
    /// offers rho's models alone: the session's own, untitled.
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
    /// What runs the session, and what it can't do.
    pub(super) engine: Engine,
    pub(super) scope: Scope,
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
    /// Folded to its heading: an open session's runtime is fixed.
    NewSessionsOnly,
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// A runtime's name, first in its section.
    Heading(Heading),
    /// A provider's label over its models.
    Provider(ProviderLabel),
    /// Why its runtime's models can't be picked, after its heading: whole
    /// in [`ModelList::sections`], and once shown, up to [`REASON_LINES`]
    /// of its lines a row, each ending in a newline but the last.
    Reason(SharedString),
    /// The sessions it starts on the config's model, which `resolves_to`
    /// names once known.
    Default { resolves_to: Option<SharedString> },
    /// A model: `pick` is `None` while it can't be picked.
    Model {
        label: SharedString,
        model: Option<ModelRef>,
        pick: Option<Pick>,
    },
}

/// The rows of one runtime, under its heading; an untitled section for
/// rows that belong to none.
#[derive(Clone, Debug, PartialEq)]
struct Section {
    heading: Option<Heading>,
    rows: Vec<Row>,
}

impl Catalog {
    /// The list's sections, before any search.
    fn sections(&self) -> Vec<Section> {
        match &self.target {
            Target::Session => self.own_sections(),
            Target::Started {
                default, runtimes, ..
            } => self.started_sections(default.clone(), *runtimes),
        }
    }

    /// `Default`, then the models the session offers, which the daemon
    /// takes for the sessions it starts on rho's loop; then, from a daemon
    /// that runs them on others, each other runtime's.
    fn started_sections(
        &self,
        default: Option<SharedString>,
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
            },
            Section {
                heading: Some(Heading {
                    runtime: Runtime::Rho,
                    state: HeadingState::Open,
                }),
                rows: by_provider(&self.own, &self.providers, rho),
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
                        other_section(info, &listed.rho_models, &self.providers, |model| {
                            Pick::Started {
                                runtime,
                                model: model.cloned(),
                            }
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
                }]
            }
            Listing::Loading => {
                return vec![Section {
                    heading: Some(Heading {
                        runtime: self.own_runtime,
                        state: HeadingState::Loading,
                    }),
                    rows: own_rows(),
                }]
            }
            Listing::Listed(runtimes) => runtimes,
        };
        let own = self.own_runtime;
        let mut listed: Vec<&RuntimeInfo> = runtimes.listed.iter().collect();
        // A session's own runtime leads: an open one's is the one it can
        // use, and a search's first match in a draft keeps its runtime.
        listed.sort_by_key(|info| info.runtime() != own);
        listed
            .into_iter()
            .map(|info| self.section(info, runtimes))
            .collect()
    }

    fn section(&self, info: &RuntimeInfo, runtimes: &Runtimes) -> Section {
        let runtime = info.runtime();
        if runtime != self.own_runtime {
            // An open session's runtime is fixed: the others fold to their
            // heading, for new sessions only, or with why none can run
            // there.
            if runtimes.scope != Scope::Draft {
                let (state, rows) = match info.unavailable() {
                    Some(why) => (
                        HeadingState::Refused,
                        vec![Row::Reason(why.to_owned().into())],
                    ),
                    None => (HeadingState::NewSessionsOnly, Vec::new()),
                };
                return Section {
                    heading: Some(Heading { runtime, state }),
                    rows,
                };
            }
            return other_section(info, &runtimes.rho_models, &self.providers, |model| {
                Pick::Runtime {
                    runtime,
                    model: model.cloned(),
                }
            });
        }
        let reason = runtimes.engine.unavailable(Capability::SwitchModel);
        let pick = |model: &ModelRef| reason.is_none().then(|| Pick::Model(model.clone()));
        let models: Cow<'_, [ModelChoice]> = match info.models() {
            RuntimeModels::Listed { models, .. } => own_listed(&self.own, models).into(),
            RuntimeModels::Session | RuntimeModels::Unlisted => (&self.own[..]).into(),
        };
        let mut rows: Vec<Row> = reason
            .map(|why| Row::Reason(why.to_owned().into()))
            .into_iter()
            .collect();
        if matches!(info.models(), RuntimeModels::Session) {
            rows.extend(by_provider(&models, &self.providers, pick));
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
        }
    }

    /// Whether `row` is the choice in effect, which the list checks.
    fn is_checked(&self, row: &Row) -> bool {
        match (&self.target, row) {
            (Target::Session, Row::Model { model, .. }) => model.as_ref() == Some(&self.current),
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

/// The section of a runtime that isn't the session's own, whose rows
/// `pick` what they name: its models, rho's (`rho_models`) under their
/// providers, or for a runtime that names none, its own default. One this
/// machine can't run says why, and picks nothing.
fn other_section(
    info: &RuntimeInfo,
    rho_models: &[ModelChoice],
    providers: &ProviderNames,
    pick: impl Fn(Option<&ModelRef>) -> Pick,
) -> Section {
    let runtime = info.runtime();
    let reason = info.unavailable();
    let pick = |model: Option<&ModelRef>| reason.is_none().then(|| pick(model));
    let mut rows: Vec<Row> = reason
        .map(|why| Row::Reason(why.to_owned().into()))
        .into_iter()
        .collect();
    match info.models() {
        RuntimeModels::Session => rows.extend(by_provider(rho_models, providers, |model| {
            pick(Some(model))
        })),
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
/// first.
fn by_provider(
    models: &[ModelChoice],
    names: &ProviderNames,
    pick: impl Fn(&ModelRef) -> Option<Pick>,
) -> Vec<Row> {
    let mut providers: Vec<&str> = Vec::new();
    for choice in models {
        if !providers.contains(&choice.model().provider()) {
            providers.push(choice.model().provider());
        }
    }
    providers
        .into_iter()
        .flat_map(|provider| {
            let note = Row::Provider(names.label(provider));
            let rows = models
                .iter()
                .filter(move |choice| choice.model().provider() == provider)
                .map(|choice| model_row(choice, pick(choice.model())));
            std::iter::once(note).chain(rows.collect::<Vec<_>>())
        })
        .collect()
}

/// `sections` as far as `query` matches them: a runtime whose name matches
/// whole, else a provider whose name matches with its models, and the
/// models that match, under their provider and after the reason they can't
/// be picked. A section with no match goes, and so does
/// a folded runtime, unless its name matches.
fn search(sections: &[Section], query: &str) -> Vec<Section> {
    if query.is_empty() {
        return sections.to_vec();
    }
    let hit = |label: &str, model: Option<&ModelRef>| {
        contains_ignore_case(label, query)
            || model.is_some_and(|model| contains_ignore_case(&model.to_string(), query))
    };
    sections
        .iter()
        .filter_map(|section| {
            if section
                .heading
                .is_some_and(|heading| contains_ignore_case(heading.runtime.label(), query))
            {
                return Some(section.clone());
            }
            let mut rows = Vec::new();
            let mut reason = None;
            let mut provider = None;
            let mut whole = false;
            for row in &section.rows {
                match row {
                    Row::Reason(_) => reason = Some(row),
                    Row::Provider(label) => {
                        provider = Some(row);
                        whole = contains_ignore_case(&label.name, query);
                    }
                    Row::Model { label, model, .. } if whole || hit(label, model.as_ref()) => {
                        rows.extend(provider.take().cloned());
                        rows.push(row.clone());
                    }
                    Row::Default { .. } if hit("Default", None) => rows.push(row.clone()),
                    Row::Model { .. } | Row::Default { .. } | Row::Heading(_) => {}
                }
            }
            if rows.is_empty() {
                return None;
            }
            rows.splice(0..0, reason.cloned());
            Some(Section {
                heading: section.heading,
                rows,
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
    let mark = |path: &'static str| Icon::empty().path(path).size(size).into_any_element();
    match runtime {
        Runtime::Rho => rho_letter(size).into_any_element(),
        Runtime::ClaudeCode => mark(logos::CLAUDE),
        Runtime::Antigravity => mark(logos::ANTIGRAVITY),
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
        let far_edge = (PANEL_WIDTH.0 - PANEL_INSET.0 - ROW_INSET.0) * rem;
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
                rows: section
                    .rows
                    .into_iter()
                    .flat_map(|row| match row {
                        Row::Reason(why) => wrap(&why, &mut wrapper, self.width)
                            .chunks(REASON_LINES)
                            .map(|lines| Row::Reason(lines.join("\n").into()))
                            .collect(),
                        row => vec![row],
                    })
                    .collect(),
            })
            .collect()
    }
}

/// `text`'s lines as `wrapper` breaks it at `width`.
fn wrap(text: &str, wrapper: &mut LineWrapper, width: Pixels) -> Vec<SharedString> {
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

/// `sections` as rows, each heading first in its section.
fn with_headings(sections: Vec<Section>) -> Vec<Vec<Row>> {
    sections
        .into_iter()
        .map(|section| {
            section
                .heading
                .map(Row::Heading)
                .into_iter()
                .chain(section.rows)
                .collect()
        })
        .collect()
}

/// A runtime's heading: its glyph and name, dimmed while its models can't
/// be picked, and on the far side what is under way or why it is folded.
fn heading_item(heading: Heading, cx: &App) -> ListItem {
    let theme = cx.theme();
    let trailing = match heading.state {
        HeadingState::Open | HeadingState::Refused => None,
        HeadingState::Loading => Some(
            h_flex()
                .w_5()
                .justify_center()
                .child(Spinner::new().small().color(theme.muted_foreground))
                .into_any_element(),
        ),
        HeadingState::NewSessionsOnly => Some(
            Label::new("New sessions only")
                .text_xs()
                .text_color(theme.muted_foreground)
                .flex_shrink_0()
                .into_any_element(),
        ),
    };
    let dim = matches!(
        heading.state,
        HeadingState::Refused | HeadingState::NewSessionsOnly
    );
    let name = h_flex()
        .gap(space::SIBLING)
        .justify_between()
        .child(
            Label::new(heading.runtime.label())
                .font_semibold()
                .text_color(theme.foreground)
                .when(dim, |label| label.opacity(0.6))
                .truncate(),
        )
        .children(trailing);
    label_row(format!("model-runtime-{}", runtime_id(heading.runtime)))
        .accessibility_label(heading.runtime.label())
        .child(lane(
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

/// A row that labels the rows under it, and takes no pick. Kit's row
/// confirms on a click even on a separator, so it stops the click.
fn label_row(id: String) -> ListItem {
    ListItem::new(SharedString::from(id))
        .separator()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// A provider's label, a step below its runtime's heading: its mark and
/// name on the text lane, muted, and low in the row, so a little space
/// parts it from the group above.
fn provider_item(provider: &ProviderLabel, cx: &App) -> ListItem {
    let theme = cx.theme();
    let mark = match provider.mark {
        Some(mark) => Icon::empty().path(mark),
        None => Icon::new(Lucide::Server),
    };
    label_row(format!("model-provider-{}", provider.id))
        .accessibility_label(provider.name.clone())
        .child(lane(
            None,
            h_flex()
                .pt(PROVIDER_DROP)
                .gap(space::PART)
                .child(mark.xsmall().text_color(theme.muted_foreground))
                .child(
                    Label::new(provider.name.clone())
                        .text_xs()
                        .font_medium()
                        .text_color(theme.muted_foreground)
                        .truncate(),
                ),
        ))
}

/// How far a provider's label sits below its row's centre line, doubled:
/// the row centres it with this padding above.
const PROVIDER_DROP: Rems = Rems(0.5);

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
}

impl ModelList {
    pub(super) fn new(
        catalog: Catalog,
        settings: WeakEntity<SessionSettings>,
        window: &Window,
        cx: &App,
    ) -> Self {
        let sections = catalog.sections();
        let wrap = ReasonWrap::of(window, cx);
        Self {
            shown: with_headings(wrap.lines(sections.clone(), cx)),
            sections,
            wrap,
            catalog,
            query: String::new(),
            refresh: None,
            settings,
        }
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

    /// Shows the sections the search matches, each reason wrapped as the
    /// window draws it now.
    fn show(&mut self, window: &Window, cx: &App) {
        self.wrap = ReasonWrap::of(window, cx);
        self.shown = with_headings(self.wrap.lines(search(&self.sections, &self.query), cx));
    }

    fn row(&self, ix: IndexPath) -> Option<&Row> {
        self.shown.get(ix.section)?.get(ix.row)
    }

    /// What Enter on the row at `ix` picks: a model's pick, and `None` for
    /// one that can't be picked, or while a change is on its way. A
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
            Row::Heading(_) | Row::Provider(_) | Row::Reason(_) => None,
        };
        let row = self.row(ix)?;
        let searched_first = ix == IndexPath::default() && !self.query.is_empty();
        match row {
            Row::Model { .. } | Row::Default { .. } => pick(row),
            Row::Heading(_) | Row::Provider(_) | Row::Reason(_) if searched_first => {
                self.shown.first()?.iter().find_map(pick)
            }
            Row::Heading(_) | Row::Provider(_) | Row::Reason(_) => None,
        }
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

/// A runtime's part of its rows' element IDs.
pub(crate) fn runtime_id(runtime: Runtime) -> &'static str {
    match runtime {
        Runtime::Rho => "rho",
        Runtime::ClaudeCode => "claude-code",
        Runtime::Antigravity => "antigravity",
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
        let runtime = self
            .shown
            .get(ix.section)
            .and_then(|rows| match rows.first() {
                Some(Row::Heading(heading)) => Some(heading.runtime),
                _ => None,
            });
        let row = self.row(ix)?;
        let checked = self.catalog.is_checked(row);
        let locked = self.catalog.availability == Availability::Disabled;
        let item = match row {
            Row::Heading(heading) => heading_item(*heading, cx),
            Row::Provider(provider) => provider_item(provider, cx),
            // Lines of the reason, which follows its runtime's heading.
            Row::Reason(lines) => {
                let n = ix.row.saturating_sub(1);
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
                            .text_color(theme.muted_foreground)
                            .children(lines.split('\n').map(|line| div().child(line.to_owned()))),
                    ))
            }
            Row::Default { resolves_to } => ListItem::new("model-started-default")
                .rounded(theme.radius)
                .check_icon(IconName::Check)
                .confirmed(checked)
                .disabled(locked)
                .when(locked, |item| item.opacity(0.5))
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
                ListItem::new(SharedString::from(id))
                    .rounded(theme.radius)
                    .check_icon(IconName::Check)
                    .confirmed(checked)
                    .disabled(disabled)
                    .accessibility_label(label.clone())
                    // Kit's disabled row only stops clicks: it greys out here.
                    .when(disabled, |item| item.opacity(0.5))
                    .child(lane(None, Label::new(label.clone()).truncate()))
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
            "No models to pick.".to_owned()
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
        let provider = |id: &str, name: &str| {
            Row::Provider(ProviderLabel {
                id: id.to_owned().into(),
                name: name.to_owned().into(),
                mark: None,
            })
        };
        let model = |provider: &str, id: &str| Row::Model {
            label: id.to_owned().into(),
            model: Some(ModelRef::new(provider, id)),
            pick: None,
        };
        let sections = [Section {
            heading: Some(Heading {
                runtime: Runtime::Rho,
                state: HeadingState::Open,
            }),
            rows: vec![
                provider("kimi-code", "Moonshot AI · Kimi account"),
                model("kimi-code", "k2"),
                model("kimi-code", "k2-turbo"),
                provider("xai", "xAI"),
                model("xai", "grok"),
            ],
        }];
        let shown = search(&sections, "moonshot");
        assert_eq!(
            shown
                .iter()
                .map(|section| &section.rows)
                .collect::<Vec<_>>(),
            [&sections[0].rows[..3].to_vec()]
        );
    }
}
