//! The settings panel's model list. From a daemon that lists its runtimes
//! (`rho/runtime/list`, rho 3.10), one list grouped by runtime: rho's own
//! models under their providers, then each other runtime's. In a new
//! session's draft, a model of another runtime opens the draft's session
//! again on that runtime ([`Pick::Runtime`]); once a session runs, its
//! runtime is fixed, and the others are greyed out with the daemon's
//! reason. A runtime this machine can't run is greyed out with its own. From
//! an older daemon, the session's own models alone, as before.
//!
//! One search covers every runtime: it matches a model's label, its
//! `provider/model` id, and its runtime's name. A search that matches
//! nothing offers to refresh the model lists.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    h_flex,
    label::Label,
    list::{ListDelegate, ListItem, ListState},
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, IndexPath, Sizable as _,
    StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, WeakEntity, Window,
};
use rho_ui_core::{
    Capability, Engine, ModelChoice, ModelListKind, ModelRef, ModelRefreshOutcome,
    ModelRefreshResponse, Runtime, RuntimeInfo, RuntimeModels,
};

use super::SessionSettings;
use crate::design::{space, LIST_ROW, TOOL};
use crate::model_refresh::{sentence, ModelRefresh};
use crate::session_list::contains_ignore_case;

/// Where a model list is, which says what it does with other runtimes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// A new session's draft, whose runtime a model of another changes.
    Draft,
    /// An open session, whose runtime is fixed.
    Session,
    /// A lead's draft or session: rho's lead agent runs on rho's own loop
    /// alone, so the list offers its own models and no other runtime.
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
}

/// What the list shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Catalog {
    /// The session's model.
    pub(super) current: ModelRef,
    /// The models the session's options offer: its own runtime's.
    pub(super) own: Vec<ModelChoice>,
    /// Every runtime, once the daemon listed them; `None` lists `own`
    /// alone, as for a daemon before rho 3.10.
    pub(super) runtimes: Option<Runtimes>,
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
    /// The session's runtime: the engine's, or before the engine is known,
    /// the one it was opened on.
    pub(super) own: Runtime,
    pub(super) scope: Scope,
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// A provider's name over its models.
    Provider(SharedString),
    /// Why its runtime's models can't be picked, first in its section.
    Reason(SharedString),
    /// A model: `pick` is `None` while it can't be picked.
    Model {
        label: SharedString,
        model: Option<ModelRef>,
        pick: Option<Pick>,
    },
}

/// The rows of one runtime, under its name; one untitled section of the
/// session's own models from a daemon that lists no runtimes.
#[derive(Clone, Debug, PartialEq)]
struct Section {
    runtime: Option<Runtime>,
    rows: Vec<Row>,
}

impl Catalog {
    /// The list's sections, before any search.
    fn sections(&self) -> Vec<Section> {
        let Some(runtimes) = &self.runtimes else {
            let rows = self
                .own
                .iter()
                .map(|choice| model_row(choice, Some(Pick::Model(choice.model().clone()))))
                .collect();
            return vec![Section {
                runtime: None,
                rows,
            }];
        };
        let own = runtimes.own;
        let mut listed: Vec<&RuntimeInfo> = runtimes.listed.iter().collect();
        // A session's own runtime leads: an open one's is the one it can
        // use, and a search's first match in a draft keeps its runtime.
        listed.sort_by_key(|info| info.runtime() != own);
        listed
            .into_iter()
            .map(|info| self.section(info, own, runtimes))
            .collect()
    }

    fn section(&self, info: &RuntimeInfo, own: Runtime, runtimes: &Runtimes) -> Section {
        let runtime = info.runtime();
        let is_own = runtime == own;
        let reason = if is_own {
            runtimes.engine.unavailable(Capability::SwitchModel)
        } else {
            info.unavailable().or(match runtimes.scope {
                Scope::Draft => None,
                Scope::Session | Scope::Lead => Some(
                    runtimes
                        .engine
                        .unavailable(Capability::SwitchRuntime)
                        .unwrap_or("A session's runtime is fixed once it opens."),
                ),
            })
        };
        let pick = |model: Option<&ModelRef>| {
            if reason.is_some() {
                return None;
            }
            Some(match (is_own, model) {
                (true, Some(model)) => Pick::Model(model.clone()),
                (true, None) => return None,
                (false, model) => Pick::Runtime {
                    runtime,
                    model: model.cloned(),
                },
            })
        };
        let models: &[ModelChoice] = match (is_own, info.models()) {
            (true, _) => &self.own,
            (false, RuntimeModels::Session) => &runtimes.rho_models,
            (false, RuntimeModels::Listed { models, .. }) => models,
            (false, RuntimeModels::Unlisted) => &[],
        };
        let mut rows: Vec<Row> = reason
            .map(|why| Row::Reason(why.to_owned().into()))
            .into_iter()
            .collect();
        match (runtime, info.models()) {
            (Runtime::Rho, _) => rows.extend(by_provider(models, |model| pick(Some(model)))),
            // One that names no models opens on its own default, which only
            // a runtime this machine runs can.
            (_, RuntimeModels::Unlisted) if !is_own && info.unavailable().is_none() => {
                rows.push(Row::Model {
                    label: "Default".into(),
                    model: None,
                    pick: pick(None),
                });
            }
            _ => rows.extend(
                models
                    .iter()
                    .map(|choice| model_row(choice, pick(Some(choice.model())))),
            ),
        }
        Section {
            runtime: Some(runtime),
            rows,
        }
    }
}

fn model_row(choice: &ModelChoice, pick: Option<Pick>) -> Row {
    Row::Model {
        label: choice.label().to_owned().into(),
        model: Some(choice.model().clone()),
        pick,
    }
}

/// rho's models under their providers, each provider where its first
/// model is, so the favorites' providers come first.
fn by_provider(models: &[ModelChoice], pick: impl Fn(&ModelRef) -> Option<Pick>) -> Vec<Row> {
    let mut providers: Vec<&str> = Vec::new();
    for choice in models {
        if !providers.contains(&choice.model().provider()) {
            providers.push(choice.model().provider());
        }
    }
    providers
        .into_iter()
        .flat_map(|provider| {
            let note = Row::Provider(provider.to_owned().into());
            let rows = models
                .iter()
                .filter(move |choice| choice.model().provider() == provider)
                .map(|choice| model_row(choice, pick(choice.model())));
            std::iter::once(note).chain(rows.collect::<Vec<_>>())
        })
        .collect()
}

/// `sections` as far as `query` matches them: a runtime whose name matches
/// whole, else the models that match, under their provider and after the
/// reason they can't be picked. A section with no match goes.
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
                .runtime
                .is_some_and(|runtime| contains_ignore_case(runtime.label(), query))
            {
                return Some(section.clone());
            }
            let mut rows = Vec::new();
            let mut reason = None;
            let mut provider = None;
            for row in &section.rows {
                match row {
                    Row::Reason(_) => reason = Some(row),
                    Row::Provider(_) => provider = Some(row),
                    Row::Model { label, model, .. } if hit(label, model.as_ref()) => {
                        rows.extend(provider.take().cloned());
                        rows.push(row.clone());
                    }
                    Row::Model { .. } => {}
                }
            }
            if rows.is_empty() {
                return None;
            }
            rows.splice(0..0, reason.cloned());
            Some(Section {
                runtime: section.runtime,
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

/// The model list's delegate for a searchable [`gpui_kit::component::list::List`].
pub(super) struct ModelList {
    catalog: Catalog,
    /// Every section, before any search.
    sections: Vec<Section>,
    /// The sections the search matches.
    shown: Vec<Section>,
    /// What was searched for last.
    pub(super) query: String,
    /// The last refresh of the model lists a search with no match made.
    pub(super) refresh: Option<SearchRefresh>,
    /// The settings that run that refresh.
    settings: WeakEntity<SessionSettings>,
}

impl ModelList {
    pub(super) fn new(catalog: Catalog, settings: WeakEntity<SessionSettings>) -> Self {
        let sections = catalog.sections();
        Self {
            shown: sections.clone(),
            sections,
            catalog,
            query: String::new(),
            refresh: None,
            settings,
        }
    }

    /// Lists `catalog`, searched again for what was typed; `false` if it
    /// lists that already.
    pub(super) fn set_catalog(&mut self, catalog: Catalog) -> bool {
        if self.catalog == catalog {
            return false;
        }
        self.sections = catalog.sections();
        self.shown = search(&self.sections, &self.query);
        self.catalog = catalog;
        true
    }

    pub(super) fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    fn row(&self, ix: IndexPath) -> Option<&Row> {
        self.shown.get(ix.section)?.rows.get(ix.row)
    }

    /// What Enter on the row at `ix` picks: a model's pick, `None` for one
    /// that can't be picked, and for a note, which a search highlights
    /// first, the first model after it that can.
    pub(super) fn pick_at(&self, ix: IndexPath) -> Option<Pick> {
        match self.row(ix)? {
            Row::Model { pick, .. } => pick.clone(),
            Row::Provider(_) | Row::Reason(_) => {
                let mut after =
                    self.shown
                        .iter()
                        .enumerate()
                        .skip(ix.section)
                        .flat_map(|(section, shown)| {
                            let skip = if section == ix.section { ix.row + 1 } else { 0 };
                            shown.rows.iter().skip(skip)
                        });
                after.find_map(|row| match row {
                    Row::Model { pick, .. } => pick.clone(),
                    Row::Provider(_) | Row::Reason(_) => None,
                })
            }
        }
    }

    /// Where `model` is among the rows shown.
    pub(super) fn row_of(&self, model: &ModelRef) -> Option<IndexPath> {
        self.shown.iter().enumerate().find_map(|(section, shown)| {
            let row = shown
                .rows
                .iter()
                .position(|row| matches!(row, Row::Model { model: Some(m), .. } if m == model))?;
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
        _: &mut Window,
        _: &mut Context<'_, ListState<Self>>,
    ) -> Task<()> {
        query.clone_into(&mut self.query);
        self.shown = search(&self.sections, query);
        Task::ready(())
    }

    fn sections_count(&self, _: &App) -> usize {
        self.shown.len()
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.shown.get(section).map_or(0, |shown| shown.rows.len())
    }

    /// The runtime's name, dimmed over a reason its models can't be
    /// picked. Every header is as tall, as the list needs.
    fn render_section_header(
        &mut self,
        section: usize,
        _: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> Option<impl IntoElement> {
        let shown = self.shown.get(section)?;
        let runtime = shown.runtime?;
        let refused = matches!(shown.rows.first(), Some(Row::Reason(_)));
        Some(
            h_flex()
                .id(SharedString::from(format!(
                    "model-runtime-{}",
                    runtime_id(runtime)
                )))
                .test_support()
                .items_end()
                .gap(space::PART)
                .h(rems(1.75))
                .px_3()
                .pb_1()
                .text_xs()
                .font_semibold()
                .text_color(cx.theme().muted_foreground)
                .when(refused, |header| header.opacity(0.6))
                .child(Icon::new(Lucide::Bot).xsmall().flex_shrink_0())
                .child(runtime.label()),
        )
    }

    /// Every row is [`LIST_ROW`] tall, as the list needs: a note's line,
    /// which a long reason is cut to, shows whole in its tooltip.
    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> Option<ListItem> {
        let runtime = self.shown.get(ix.section)?.runtime;
        let item = match self.row(ix)? {
            Row::Provider(name) => {
                ListItem::new(SharedString::from(format!("model-provider-{name}")))
                    .separator()
                    .accessibility_label(name.clone())
                    .child(Label::new(name.clone()).text_xs().truncate())
            }
            Row::Reason(why) => {
                let id = match runtime {
                    Some(runtime) => format!("model-reason-{}", runtime_id(runtime)),
                    None => "model-reason".to_owned(),
                };
                let tip = why.clone();
                ListItem::new(SharedString::from(id))
                    .separator()
                    .accessibility_label(why.clone())
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(Label::new(why.clone()).text_xs().truncate())
            }
            Row::Model { label, model, pick } => {
                let id = match (model, runtime) {
                    (Some(model), _) => format!("model-{model}"),
                    (None, Some(runtime)) => format!("model-{}-default", runtime_id(runtime)),
                    (None, None) => "model-default".to_owned(),
                };
                ListItem::new(SharedString::from(id))
                    .rounded(cx.theme().radius)
                    .check_icon(IconName::Check)
                    .confirmed(model.as_ref() == Some(&self.catalog.current))
                    .disabled(pick.is_none())
                    .accessibility_label(label.clone())
                    // Kit's disabled row only stops clicks: it greys out here.
                    .when(pick.is_none(), |item| item.opacity(0.5))
                    .child(Label::new(label.clone()).truncate())
            }
        };
        Some(item.h(LIST_ROW))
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
        let (note, problem) = match answer {
            Some(answer) => refresh_note(answer),
            None => (
                "Rho lists the models each provider had when it last fetched them.".to_owned(),
                false,
            ),
        };
        let color = if problem {
            theme.danger
        } else {
            theme.muted_foreground
        };
        let settings = self.settings.clone();
        v_flex()
            .id("model-none")
            .test_support()
            .size_full()
            .items_start()
            .gap(space::SIBLING)
            .px_3()
            .py_2()
            .text_sm()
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
            .child(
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
        return (
            format!(
                "{} Settings → Providers shows each list.",
                sentence(&failure)
            ),
            true,
        );
    }
    let note = if answer.lists.is_empty() {
        "Refreshed, but no provider Rho is signed in to here lists its models."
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
