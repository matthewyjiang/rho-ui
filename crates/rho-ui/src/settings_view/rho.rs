//! Rho's schema settings, grouped by subject across tabs. Each row names the
//! setting, says why the file's value isn't used or when a restart is needed,
//! and shows a control for its kind: a switch, direct or searchable
//! choices, a number or text box (applied on Enter or when it loses the
//! keyboard), a number that also takes no cap beside a checkbox for that,
//! or, for a model, a searchable picker of the models the
//! daemon lists ([`models`]). A daemon that can't list them shows the
//! model's name alone.
//! A setting the user's file sets can be reset to its default from the
//! page's reset button, which asks first ([`SettingsView::offer_reset`]).
//! A change that doesn't land says why under its control, and a text box
//! keeps what was typed.
//!
//! Every machine has its own `config.toml`: the page shows that of the
//! machine picked for all of Settings. One that can't be reached says so
//! instead of showing settings. While machines keep settings the same, the
//! page also shows those of all of them ([`Scope::All`]), and says beside a
//! setting where a machine differs ([`shared_rows`]).

use std::collections::HashMap;

use crate::settings_view::{Section, Tab};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState, MaskPattern, NumberInput, NumberStep},
    select::Select,
    setting::{RenderOptions, SettingField, SettingItem},
    switch::Switch,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Axis, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
};
use rho_ui_core::{
    agent_settings::{
        no_cap, selection_name, unit_label, Applies, ConfigCategory, IntegerUnit, ListedModels,
        SettingChoice, SettingKey, SettingKind, SettingSpec, SettingValue,
    },
    shared_setup::plain,
    AgentSettings,
};

use self::{
    setting::{
        settings_of, typed_change, BoxText, LastDrawn, SettingInput, SettingRef, TextKind, Typed,
    },
    shared_lines::{offers_removal, reset_lines, settles, Settles},
};
use super::model_picker::{ModelPickers, ModelSelect};
use super::shared_setup::later_words;
use super::{narrow::menu_width, reverting, unreachable_section, SettingsView, CONTROL_REMS};
use crate::{
    confirm::{Confirmation, Extras, Stakes},
    design::space,
    machines::Machines,
    rho_settings::{Loaded, RhoSettings, Tried},
    shared_changes::{syncs, Scope, SharedChanges},
    window_fit::Room,
    words::listed,
};

pub(super) mod choices;
mod models;
mod setting;
mod shared_lines;
mod shared_rows;

/// Inputs and model pickers for the selected scope, shared across tabs.
pub(super) struct RhoFields {
    pub(super) settings: Entity<RhoSettings>,
    /// The settings that machines keep the same.
    shared: Entity<SharedChanges>,
    shows: Shows,
    inputs: Vec<SettingInput>,
    models: ModelPickers<(Scope, SettingKey)>,
    /// Whose settings `inputs` and `models` hold.
    controls_for: Option<Scope>,
    /// The settings the reset button was just pressed for, by label, until
    /// [`SettingsView::offer_reset`] asks about them.
    resetting: Vec<(SharedString, SettingRef)>,
    /// The page these are for.
    view: WeakEntity<SettingsView>,
    _subscriptions: [Subscription; 3],
}

/// Which settings the page shows while machines sync.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shows {
    /// All machines' while any of them answers, as nobody picked yet.
    #[default]
    Unpicked,
    /// What it opened on, all machines' or not, until another page shows: it
    /// doesn't turn under a person as machines come and go.
    Opened { all: bool },
    /// All machines', as a person picked.
    All,
    /// Those of the machine picked for all of Settings.
    One,
}

/// Draws one setting's control.
pub(super) type Control = Box<dyn Fn(&RenderOptions, &mut Window, &mut App) -> AnyElement>;

impl RhoFields {
    pub(super) fn new(
        machines: &Entity<Machines>,
        settings: Entity<RhoSettings>,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let shared = SharedChanges::shared(machines, &settings, cx);
        // One that a page which closed left is about what was on it.
        shared.update(cx, |shared, _| shared.take_question());
        let subscriptions = [
            // A change from this page, another client, or a hand edit.
            cx.observe_in(&settings, window, |this, _, window, cx| {
                this.sync_rho_controls(window, cx);
                cx.notify();
            }),
            // A machine connecting, failing, or leaving the list.
            cx.observe(machines, |_, _, cx| cx.notify()),
            cx.observe_in(&shared, window, |this, shared, window, cx| {
                this.sync_rho_controls(window, cx);
                if let Some(question) = shared.update(cx, |shared, _| shared.take_question()) {
                    shared_rows::ask(question, &shared, window, cx);
                }
                cx.notify();
            }),
        ];
        Self {
            settings,
            shared,
            shows: Shows::default(),
            inputs: Vec::new(),
            models: ModelPickers::default(),
            controls_for: None,
            resetting: Vec::new(),
            view: cx.weak_entity(),
            _subscriptions: subscriptions,
        }
    }
}

/// Something a page says about the machine's settings, and how loudly.
#[derive(Clone)]
enum Note {
    /// Why there are no settings to show.
    Status(String),
    /// What is still being read, so that there are none to show yet.
    Reading(String),
    /// A problem rho works around: one in the file, or models it
    /// couldn't list.
    Warning {
        key: Option<SettingKey>,
        text: String,
    },
}

type SchemaGroups = HashMap<Tab, Vec<Section>>;

impl SettingsView {
    /// rho's own settings on each machine, with the models a model
    /// setting may take.
    pub(super) fn rho_settings<'a>(&self, cx: &'a App) -> &'a RhoSettings {
        self.rho.settings.read(cx)
    }

    /// Gives each text and number setting of the shown machine a text box,
    /// and each model setting a picker, showing its value, and drops the
    /// controls of settings that are gone. Called as the settings change,
    /// and as the page draws a machine it hasn't yet.
    pub(super) fn sync_rho_controls(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let scope = self.rho_scope(cx);
        if self.rho.controls_for.as_ref() != Some(&scope) {
            self.rho.inputs.clear();
            self.rho.models = ModelPickers::default();
            self.rho.controls_for = Some(scope.clone());
        }
        self.sync_text_boxes(&scope, window, cx);
        self.sync_model_pickers(&scope, window, cx);
    }

    /// Whose settings the page shows: those of all machines while any that
    /// syncs answers, unless a person picked.
    pub(super) fn rho_scope(&self, cx: &App) -> Scope {
        let shared = self.rho.shared.read(cx);
        let shows_all = match self.rho.shows {
            Shows::One | Shows::Opened { all: false } => false,
            Shows::All | Shows::Opened { all: true } => shared.has_page_of_all(),
            Shows::Unpicked => shared.is_any_awake(),
        };
        if shows_all {
            Scope::All
        } else {
            Scope::One(self.machine(cx))
        }
    }

    /// Hold the initial scope while browsing schema tabs, even as machines
    /// reconnect. An explicit choice lasts across all tabs.
    fn keep_open(&mut self, cx: &App) {
        let panel = self.panel.read(cx);
        // A search shows settings of any page.
        let is_shown =
            Tab::selected(&self.panel, cx).schema() || !panel.query(cx).trim().is_empty();
        self.rho.shows = match self.rho.shows {
            Shows::Opened { .. } if !is_shown => Shows::Unpicked,
            Shows::Unpicked if is_shown => {
                let scope = self.rho_scope(cx);
                let shared = self.rho.shared.read(cx);
                let is_known = match &scope {
                    Scope::All => true,
                    Scope::One(machine) => shared.knows(machine),
                };
                if !is_known || self.settings_of(&scope, cx).is_none() {
                    return;
                }
                Shows::Opened {
                    all: scope == Scope::All,
                }
            }
            shows => shows,
        };
    }

    fn setting(&self, scope: &Scope, key: &SettingKey) -> SettingRef {
        SettingRef {
            settings: self.rho.settings.clone(),
            shared: self.rho.shared.clone(),
            scope: scope.clone(),
            key: key.clone(),
        }
    }

    /// The settings of `scope`, once they are read.
    fn settings_of<'a>(&self, scope: &Scope, cx: &'a App) -> Option<&'a AgentSettings> {
        settings_of(scope, self.rho.shared.read(cx), self.rho.settings.read(cx))
    }

    pub(super) fn select_one(&mut self) {
        self.rho.shows = Shows::One;
    }

    /// A shared setting waiting for a decision has no input yet. A machine's
    /// own settings only have controls when that machine is selected.
    fn controls<'a>(&self, scope: &Scope, cx: &'a App) -> Vec<(SettingRef, &'a SettingSpec)> {
        let shared = self.rho.shared.read(cx);
        let Some(settings) = self.settings_of(scope, cx) else {
            return Vec::new();
        };
        specs(settings)
            .filter(|spec| has_control(spec) && dedicated(&spec.key).is_none())
            .filter(|spec| {
                *scope != Scope::All
                    || (syncs(spec) && matches!(settles(shared, &spec.key), Settles::Control))
            })
            .map(|spec| (self.setting(scope, &spec.key), spec))
            .collect()
    }

    /// The text and number settings the page shows for `scope`, each with
    /// what its box shows. None while they aren't read.
    fn box_texts(&self, scope: &Scope, cx: &App) -> Vec<BoxText> {
        let controls = self.controls(scope, cx).into_iter();
        controls
            .filter_map(|(setting, spec)| setting.box_text(spec, cx))
            .collect()
    }

    /// The text boxes of [`Self::sync_rho_controls`]: each shows its
    /// setting's value, or what was typed that didn't save, unless the user
    /// is typing in it.
    fn sync_text_boxes(&mut self, scope: &Scope, window: &mut Window, cx: &mut Context<'_, Self>) {
        let wanted = self.box_texts(scope, cx);
        self.rho
            .inputs
            .retain(|input| wanted.iter().any(|saved| saved.at == input.at));
        for saved in wanted {
            let mut inputs = self.rho.inputs.iter_mut();
            if let Some(input) = inputs.find(|input| input.at == saved.at) {
                let focused = input.state.focus_handle(cx).is_focused(window);
                // Escape put `text` back itself, so it is shown again.
                let empty = saved.empty;
                if input.empty != empty {
                    input.empty = empty;
                    input
                        .state
                        .update(cx, |state, cx| state.set_placeholder(empty, window, cx));
                }
                let holds = input.state.read(cx).value() == saved.text;
                if !focused || holds || saved.no_cap || !input.is_typed_in(cx) {
                    input.show(saved, window, cx);
                }
                continue;
            }
            let BoxText {
                at,
                kind,
                text,
                empty,
                ..
            } = saved;
            let shown = text.clone();
            let state = cx.new(|cx| {
                let input = InputState::new(window, cx)
                    .placeholder(empty)
                    .default_value(text);
                match kind {
                    TextKind::Integer { min, max } => {
                        // Bounds for its steps only: with its number mask
                        // Kit would clamp what was typed as the keyboard
                        // leaves, before the page can say so.
                        let input = input.mask_pattern(MaskPattern::None).min(as_f64(min));
                        let mut input = match max {
                            Some(max) => input.max(as_f64(max)),
                            None => input,
                        };
                        step_only_numbers(&mut input, window, cx);
                        input
                    }
                    TextKind::Text => input,
                }
            });
            let typed = at.clone();
            let subscription = cx.subscribe_in(
                &state,
                window,
                move |this, input, event: &InputEvent, window, cx| {
                    let text = input.read(cx).value();
                    let commits = match event {
                        InputEvent::PressEnter { .. } => true,
                        // Text that didn't save, which the page shows,
                        // waits for Enter to try again.
                        InputEvent::Blur => {
                            let mut inputs = this.rho.inputs.iter();
                            inputs.any(|input| input.at == typed && input.is_typed_in(cx))
                        }
                        InputEvent::Change | InputEvent::Focus => false,
                    };
                    if commits {
                        this.commit_rho_input(&typed, &text, window, cx);
                    }
                },
            );
            self.rho.inputs.push(SettingInput {
                at,
                state,
                number: shown.parse().ok(),
                shown,
                empty,
                drawn: LastDrawn::default(),
                _subscription: subscription,
            });
        }
    }

    /// Writes what the box of setting `at` holds, if the setting takes it
    /// and it changes something. Text it doesn't take stays in the box; a
    /// number past its bounds is clamped to them. The setting says why,
    /// either way.
    fn commit_rho_input(
        &mut self,
        at: &(Scope, SettingKey),
        text: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let text = text.trim();
        let setting = self.setting(&at.0, &at.1);
        let Some(typed) = typed_change(&setting, text, cx) else {
            return;
        };
        match typed {
            Typed::Refused(why) => {
                setting.set_problem(why.into(), Tried::Text(text.to_owned().into()), cx);
            }
            Typed::Takes { change, clamped } => {
                let made = if let Some(change) = change {
                    setting.change(change, cx)
                } else {
                    setting.give_up(cx);
                    true
                };
                // A question names the number it became.
                if let Some((kept, why)) = clamped.filter(|_| made) {
                    setting.set_problem(why.into(), Tried::Clamped(kept), cx);
                }
            }
        }
        self.show_saved(|shown| shown == at, window, cx);
    }

    fn schema_and_notes<'a>(
        &self,
        scope: &Scope,
        cx: &'a App,
    ) -> Result<(&'a AgentSettings, Vec<Note>), SchemaGroups> {
        let machines = self.machine_list.read(cx);
        let shared = self.rho.shared.read(cx);
        let mut notes = Vec::new();
        match scope {
            Scope::All => notes = self.sync_notes(cx),
            Scope::One(machine) => {
                if super::unreachable_note(machines, machine).is_some() {
                    // Worktree management already reports this machine's status.
                    return Err(status_groups(|tab| match tab {
                        Tab::Worktrees => None,
                        _ => unreachable_section(machines, machine),
                    }));
                }
                let label = machines.label(machine);
                let reading = || Note::Reading(format!("Reading Rho's settings on {label}…"));
                let failed = |why: &str| {
                    Note::Status(format!("Couldn't read Rho's settings on {label}: {why}"))
                };
                let status = match self.rho_settings(cx).loaded(machine) {
                    Some(_) if shared.is_reading(machine, cx) => Some(reading()),
                    Some(Loaded::Ready(_)) => shared.unreadable(machine, cx).map(failed),
                    Some(Loaded::Failed(why)) => Some(failed(why)),
                    Some(Loaded::Reading) | None => Some(reading()),
                };
                if let Some(status) = status {
                    return Err(status_groups(|_| header_group(vec![status.clone()])));
                }
                if shared.settings(scope).is_some() {
                    notes.push(Note::Status(format!("Changes here apply to {label} only.")));
                }
            }
        }
        let Some(settings) = self.settings_of(scope, cx) else {
            return Err(status_groups(|_| header_group(notes.clone())));
        };
        Ok((settings, notes))
    }

    /// Route the schema once, independent of the active tab: search needs the
    /// same rows, including conflicts and machine-only settings, as browsing.
    pub(super) fn rho_groups(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> SchemaGroups {
        self.keep_open(cx);
        let scope = self.rho_scope(cx);
        if self.rho.controls_for.as_ref() != Some(&scope) {
            self.sync_rho_controls(window, cx);
        }
        let (settings, mut notes) = match self.schema_and_notes(&scope, cx) {
            Ok(data) => data,
            Err(status) => return status,
        };
        let shared = self.rho.shared.read(cx);
        let query = self.panel.read(cx).query(cx);
        let mut pages = HashMap::<Tab, SchemaPage>::new();
        let syncing = shared.settings(&scope).is_some();
        for category in settings.categories() {
            for spec in settings
                .settings(&category.id)
                .filter(|spec| dedicated(&spec.key).is_none())
            {
                let (tab, heading) = route(category, spec);
                let page = pages.entry(tab).or_default();
                if scope == Scope::All && !syncs(spec) {
                    page.own.push(spec.label.clone().into());
                    page.terms.extend(keywords(spec, &heading));
                    continue;
                }
                if let Some(controller) = inactive(spec, settings) {
                    // A conflict or failed save still needs attention even if its mode is off.
                    if self.setting(&scope, &spec.key).problem(cx).is_none()
                        && (!syncing || shared_lines::lines(shared, &scope, &spec.key).is_empty())
                        && file_problem(spec, settings).is_none()
                        && !shared.lacks_one_value(&scope, &SettingKey::new(controller))
                    {
                        continue;
                    }
                }
                page.models |= matches!(spec.kind, SettingKind::Model { .. });
                let setting = self.setting(&scope, &spec.key);
                let item = if !has_control(spec) {
                    let field = super::value("Read only", super::Tone::Muted);
                    let item = SettingItem::new(spec.label.clone(), field);
                    Some(
                        super::described(item, setting_description(spec, settings))
                            .keywords(keywords(spec, &heading)),
                    )
                } else if syncing && syncs(spec) {
                    self.shared_item((spec, &heading), settings, &setting, window, cx)
                } else {
                    self.setting_item(spec, settings, setting, window, cx)
                        .map(|item| item.keywords(keywords(spec, &heading)))
                };
                if let Some(item) = item {
                    page.add(spec, settings, heading, item, &query);
                }
            }
        }
        if scope != Scope::All {
            file_notes(settings, &mut pages, &mut notes);
        }
        if pages.is_empty() {
            if let Scope::One(machine) = &scope {
                notes.push(Note::Status(format!(
                    "No supported settings on {}",
                    self.machine_list.read(cx).label(machine)
                )));
            }
            return status_groups(|_| header_group(notes.clone()));
        }
        pages
            .into_iter()
            .map(|(tab, page)| (tab, page.sections(tab, notes.clone(), settings.models())))
            .collect()
    }

    /// Asks before resetting `setting`, called `label`. Kit's reset button
    /// calls this for each setting it shows in turn, only those that match
    /// while a search is typed, whether the file sets them or not. So this
    /// gathers those the file sets and asks once.
    fn offer_reset(
        &mut self,
        label: SharedString,
        setting: SettingRef,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !setting.is_set(cx) {
            return;
        }
        self.rho.resetting.push((label, setting));
        if self.rho.resetting.len() > 1 {
            return;
        }
        cx.defer_in(window, |this, window, cx| {
            let (labels, settings): (Vec<_>, Vec<_>) =
                std::mem::take(&mut this.rho.resetting).into_iter().unzip();
            // Where machines sync: which ones this is about.
            let shared = this.rho.shared.read(cx);
            let on = match settings.first().map(|setting| &setting.scope) {
                Some(Scope::All) => " on all machines".to_owned(),
                Some(scope @ Scope::One(machine)) => shared
                    .settings(scope)
                    .and_then(|_| shared.machine(machine))
                    .map_or_else(String::new, |machine| format!(" on {}", machine.name)),
                None => String::new(),
            };
            let (title, go) = match labels.as_slice() {
                [label] => (format!("Reset {label}{on}?"), "goes back to its default"),
                labels => (
                    format!("Reset {} settings{on}?", labels.len()),
                    "go back to their defaults",
                ),
            };
            let mut consequence = format!("{} {go}.", listed(&labels));
            // What a default lets agents do there is part of the question.
            let mut extras = Extras::default();
            for setting in &settings {
                let (lines, warning) = reset_lines(setting, &settings, cx);
                extras.warning = extras.warning.or(warning.map(Into::into));
                for line in lines {
                    consequence.push('\n');
                    consequence.push_str(&line);
                }
            }
            let for_all = settings
                .iter()
                .filter(|setting| setting.scope == Scope::All);
            let for_all: Vec<SettingKey> = for_all.map(|setting| setting.key.clone()).collect();
            for later in this.rho.shared.read(cx).resets_later(&for_all) {
                consequence.push('\n');
                consequence.push_str(&later_words(&later));
            }
            let resets: Vec<_> = settings.iter().map(|setting| setting.reset(cx)).collect();
            let view = cx.weak_entity();
            Confirmation {
                icon: Lucide::Undo2,
                stakes: Stakes::Loss,
                title: title.into(),
                consequence: consequence.into(),
                confirm: "Reset".into(),
            }
            .ask_with(extras, window, cx, move |window, cx| {
                for reset in resets {
                    reset(cx);
                }
                let _ = view.update(cx, |this, cx| {
                    let reset = |(scope, key): &(Scope, SettingKey)| {
                        settings
                            .iter()
                            .any(|it| it.scope == *scope && it.key == *key)
                    };
                    this.show_saved(reset, window, cx);
                });
            });
        });
    }

    /// Shows the settings as they are in the text boxes of those `which`
    /// picks, even in the one with the keyboard: it would write its old text
    /// back as it loses it.
    fn show_saved(
        &mut self,
        which: impl Fn(&(Scope, SettingKey)) -> bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(scope) = self.rho.controls_for.clone() else {
            return;
        };
        for saved in self.box_texts(&scope, cx) {
            let mut inputs = self.rho.inputs.iter_mut();
            let input = inputs.find(|input| input.at == saved.at);
            if let Some(input) = input.filter(|_| which(&saved.at)) {
                input.show(saved, window, cx);
            }
        }
    }

    /// Turns the cap `setting` sets off, or back on at the number its box
    /// shows.
    fn toggle_cap(
        &mut self,
        setting: &SettingRef,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let at = (setting.scope.clone(), setting.key.clone());
        let mut inputs = self.rho.inputs.iter();
        let number = inputs
            .find(|input| input.at == at)
            .and_then(|input| input.number);
        let value = match number {
            Some(number) if setting.has_no_cap(cx) => SettingValue::Integer(number),
            _ => no_cap(),
        };
        setting.set(value, cx);
        self.show_saved(|shown| *shown == at, window, cx);
    }

    /// Whether the user's file sets `setting`, called `label`, and what
    /// Kit's reset button does to it, for its item.
    fn resets(
        &self,
        label: &str,
        setting: &SettingRef,
    ) -> (
        impl Fn(&App) -> bool + 'static,
        impl Fn(&mut Window, &mut App) + 'static,
    ) {
        let (view, label) = (self.rho.view.clone(), SharedString::from(label.to_owned()));
        let (dirty, reset) = (setting.clone(), setting.clone());
        let offer = move |window: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |this, cx| {
                this.offer_reset(label.clone(), reset.clone(), window, cx);
            });
        };
        (move |cx: &App| dirty.is_set(cx), offer)
    }

    /// The item for `spec`: its label, why the file's value isn't used if
    /// it isn't, that a change waits for a restart if it does, and the
    /// control for its kind, over why the last change to it didn't land;
    /// `None` for a kind this app doesn't know.
    fn setting_item(
        &self,
        spec: &SettingSpec,
        settings: &AgentSettings,
        setting: SettingRef,
        window: &Window,
        cx: &App,
    ) -> Option<SettingItem> {
        let (is_set, reset) = self.resets(&spec.label, &setting);
        let said = setting.clone();
        let (control, axis) = self.control(spec, settings, setting, window, cx)?;
        let problem_id = SharedString::from(format!("setting-{}-problem", spec.key));
        let field = SettingField::render(move |options, window, cx| {
            let problem = problem_text(&said, problem_id.clone(), CONTROL_REMS, cx);
            v_flex()
                .gap(space::PART)
                // A switch stays at the end, over a wider note, or in a narrow
                // window at the start. Stretched, all its line would press it.
                .when(axis == Axis::Horizontal, |this| match Room::of(window) {
                    Room::Sides => this.items_end(),
                    Room::Page => this.items_start(),
                })
                .child(control(options, window, cx))
                .children(problem)
        })
        .on_reset(is_set, reset);
        Some(super::described(
            SettingItem::new(spec.label.clone(), field).layout(axis),
            setting_description(spec, settings),
        ))
    }

    /// The control for `spec`'s kind, and the side of its label it goes:
    /// beside, or under for choices too wide for that.
    fn control(
        &self,
        spec: &SettingSpec,
        settings: &AgentSettings,
        setting: SettingRef,
        window: &Window,
        cx: &App,
    ) -> Option<(Control, Axis)> {
        let mut axis = Axis::Horizontal;
        let id = SharedString::from(format!("setting-{}", spec.key));
        let label = SharedString::from(spec.label.clone());
        let separate = setting.lacks_one_value(cx);
        let unset = if separate {
            shared_rows::SEPARATE
        } else {
            settings.unset_text(&spec.key)
        };
        let control: Control = match &spec.kind {
            // A switch is on or off, which machines that differ aren't.
            SettingKind::Bool if separate => {
                let items = ["On", "Off"].map(|name| choices::Choice {
                    value: name.into(),
                    label: name.into(),
                });
                let scope = setting.scope.clone();
                Box::new(choices::control(
                    id,
                    label,
                    &scope,
                    items.into(),
                    Some((SharedString::default(), choices::Layout::Search)),
                    unset,
                    move |value, _, cx| setting.set(SettingValue::Bool(value == "On"), cx),
                ))
            }
            SettingKind::Bool => Box::new(move |options, _, cx| {
                let on = matches!(setting.value(cx), Some(SettingValue::Bool(true)));
                let setting = setting.clone();
                Switch::new(id.clone())
                    .accessibility_label(label.clone())
                    .checked(on)
                    .with_size(options.size())
                    .on_click(move |on: &bool, _, cx| setting.set(SettingValue::Bool(*on), cx))
                    .into_any_element()
            }),
            SettingKind::Choice { choices } => {
                let current = match setting.value(cx) {
                    Some(SettingValue::Text(value)) => value.into(),
                    _ => SharedString::default(),
                };
                let items = choice_items(choices, setting.is_shared(cx).then_some(&current));
                let layout = if separate {
                    choices::Layout::Search
                } else {
                    choices::layout(&items, window, cx)
                };
                if layout == choices::Layout::Stacked {
                    axis = Axis::Vertical;
                }
                Box::new(choices::control(
                    id,
                    label,
                    &setting.scope.clone(),
                    items,
                    Some((current, layout)),
                    unset,
                    move |value, _, cx| setting.set(SettingValue::Text(value.to_string()), cx),
                ))
            }
            SettingKind::Integer { unit, .. } => {
                self.number_control(spec, *unit, settings, setting)?
            }
            SettingKind::Text => {
                let (state, drawn) = self.input_for(&setting)?;
                Box::new(move |options, _, _| {
                    let input = Input::new(&state)
                        .aria_label(label.clone())
                        .with_size(options.size())
                        .w(rems(CONTROL_REMS))
                        .max_w_full();
                    let setting = setting.clone();
                    let field = reverting(&state, move |cx| setting.give_up(cx), input);
                    drawn.watch(&state, field, options).into_any_element()
                })
            }
            SettingKind::Model { .. } => {
                let state = self.model_picker_for(&setting);
                model_control(state, (id, label), setting, unset)
            }
            _ => return None,
        };
        Some((control, axis))
    }

    /// The control of number setting `spec`: its box, and beside it a
    /// checkbox for no cap if it takes that, or while the file sets one that
    /// can be automatic, what resets it, unless [`offers_removal`].
    fn number_control(
        &self,
        spec: &SettingSpec,
        unit: Option<IntegerUnit>,
        settings: &AgentSettings,
        setting: SettingRef,
    ) -> Option<Control> {
        let id = SharedString::from(format!("setting-{}-no-cap", spec.key));
        let label = SharedString::from(spec.label.clone());
        let (state, drawn) = self.input_for(&setting)?;
        let unit = unit.and_then(unit_label);
        let takes_no_cap = settings.takes_no_cap(&spec.key);
        let can_be_automatic = settings.can_be_automatic(&spec.key);
        let view = self.rho.view.clone();
        Some(Box::new(move |options, _, cx| {
            let uncapped = setting.has_no_cap(cx);
            let input = NumberInput::new(&state)
                .accessibility_label(label.clone())
                .with_size(options.size())
                .disabled(uncapped)
                .w_full();
            // A unit goes with a number, not with the word instead of one.
            let says_word = can_be_automatic && state.read(cx).value().is_empty();
            let input = match unit.filter(|_| !says_word) {
                Some(unit) => input.suffix(unit),
                None => input,
            };
            let field = if uncapped {
                div().child(input)
            } else {
                let setting = setting.clone();
                let field = reverting(&state, move |cx| setting.give_up(cx), input);
                drawn.watch(&state, field, options)
            };
            let no_cap = takes_no_cap.then(|| {
                let (view, setting) = (view.clone(), setting.clone());
                Checkbox::new(id.clone())
                    .label("No cap")
                    .accessibility_label(format!("{label}: no cap"))
                    .with_size(options.size())
                    .checked(uncapped)
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.toggle_cap(&setting, window, cx);
                        });
                    })
            });
            let resets = can_be_automatic
                && setting.is_set(cx)
                && !offers_removal(setting.shared.read(cx), &setting.scope, &setting.key);
            let reset = resets.then(|| reset_button(&label, view.clone(), setting.clone()));
            h_flex()
                .w(rems(CONTROL_REMS))
                .max_w_full()
                .gap(space::GROUP)
                .child(field.flex_1().min_w_0())
                .children(no_cap)
                .children(reset)
                .into_any_element()
        }))
    }

    /// Keeps the box in use in view as the window gets lower, as when a
    /// phone's keyboard comes up. Kit doesn't draw a group out of view, so
    /// the box would lose the keyboard, which saves what is half typed.
    pub(super) fn keep_box_in_view(&self, window: &Window, cx: &mut App) {
        let mut inputs = self.rho.inputs.iter();
        let in_use = inputs.find(|input| input.state.focus_handle(cx).is_focused(window));
        if let Some(group) = in_use.and_then(|input| input.drawn.cut_off(window, cx)) {
            self.panel
                .update(cx, |panel, cx| panel.set_selected_index(group, cx));
        }
    }

    /// The text box of `setting`, once [`Self::sync_rho_controls`]
    /// made it, and where it was drawn.
    fn input_for(&self, setting: &SettingRef) -> Option<(Entity<InputState>, LastDrawn)> {
        self.rho
            .inputs
            .iter()
            .find(|input| input.at.0 == setting.scope && input.at.1 == setting.key)
            .map(|input| (input.state.clone(), input.drawn.clone()))
    }
}

/// Every setting of `settings`, in the daemon's order.
fn specs(settings: &AgentSettings) -> impl Iterator<Item = &SettingSpec> {
    settings
        .categories()
        .iter()
        .flat_map(|category| settings.settings(&category.id))
}

/// Tabs with schema rows even before the machine tells us its schema.
fn status_groups(status: impl Fn(Tab) -> Option<Section>) -> SchemaGroups {
    [
        Tab::Defaults,
        Tab::Behavior,
        Tab::WebSearch,
        Tab::Worktrees,
        Tab::Advanced,
    ]
    .into_iter()
    .filter_map(|tab| status(tab).map(|section| (tab, vec![section])))
    .collect()
}

/// These have dedicated flows, including trust confirmation and credential migration.
fn dedicated(key: &SettingKey) -> Option<Tab> {
    match key.as_str() {
        "behavior.credential_store" => Some(Tab::Providers),
        "behavior.trust_project_hooks" => Some(Tab::Hooks),
        _ => None,
    }
}

/// Only exceptions to category routing need to know keys. A newer Rho can
/// add settings and sections without waiting for a new UI release.
fn route(category: &ConfigCategory, spec: &SettingSpec) -> (Tab, String) {
    let section = spec.section.as_deref();
    let (tab, title) = match spec.key.as_str() {
        "model" | "model.reasoning" | "model.fast_mode" => (Tab::Defaults, "Defaults"),
        "behavior.permission_mode"
        | "internal_agents.permission-classifier"
        | "internal_agents.permission-classifier.reasoning" => (Tab::Behavior, "Permissions"),
        "behavior.enable_subagents" | "behavior.agent_concurrency" => {
            (Tab::Behavior, "Other agents")
        }
        "behavior.max_session_depth"
        | "behavior.max_peer_conversation_hops"
        | "behavior.provider_max_retries"
        | "questionnaire.timeout_seconds"
        | "output.max_output_bytes" => (Tab::Advanced, "Limits"),
        "compaction.auto_compact"
        | "compaction.compact_threshold_percent"
        | "compaction.compact_target_percent" => (Tab::Advanced, "Compaction"),
        "web_search.openai.api_base_url"
        | "web_search.exa.api_base_url"
        | "web_search.exa.mcp_url"
        | "web_search.brave.api_base_url"
        | "web_search.firecrawl.api_base_url" => (Tab::Advanced, "Web search endpoints"),
        key if key.starts_with("web_search.") => (Tab::WebSearch, section.unwrap_or("Web search")),
        "git.worktree_from_remote" => (Tab::Worktrees, "Worktrees"),
        _ => match category.id.as_str() {
            "models" => (Tab::Defaults, section.unwrap_or("Defaults")),
            "providers" => (Tab::Providers, section.unwrap_or("Providers")),
            "agent" => (Tab::Behavior, section.unwrap_or("Behavior")),
            "git" => (Tab::SourceControl, section.unwrap_or("Source control")),
            "tools" => (Tab::Advanced, section.unwrap_or("Tools")),
            "context" => (Tab::Advanced, section.unwrap_or("Context")),
            "notifications" => (Tab::Advanced, section.unwrap_or("Notifications")),
            _ => {
                let label = &category.label;
                let title = match section {
                    Some(section) => format!("{label} · {section}"),
                    None => label.clone(),
                };
                return (Tab::Advanced, title);
            }
        },
    };
    (tab, title.to_owned())
}

fn inactive(spec: &SettingSpec, settings: &AgentSettings) -> Option<&'static str> {
    let advisor = "behavior.advisor_mode";
    let permission = "behavior.permission_mode";
    match spec.key.as_str() {
        "internal_agents.permission-classifier.reasoning" if matches!(settings.value(&SettingKey::new(permission)), Some(SettingValue::Text(mode)) if mode != "auto") => {
            Some(permission)
        }
        "internal_agents.advisor" | "internal_agents.advisor.reasoning"
            if matches!(
                settings.value(&SettingKey::new(advisor)),
                Some(SettingValue::Bool(false))
            ) =>
        {
            Some(advisor)
        }
        _ => None,
    }
}

#[derive(Default)]
struct SchemaPage {
    warnings: Vec<Note>,
    groups: Vec<(String, Vec<SettingItem>)>,
    models: bool,
    /// On All machines, collect machine-only rows into one searchable note.
    own: Vec<SharedString>,
    terms: Vec<String>,
}

impl SchemaPage {
    fn add(
        &mut self,
        spec: &SettingSpec,
        settings: &AgentSettings,
        heading: String,
        mut item: SettingItem,
        query: &str,
    ) {
        let searching = !query.is_empty();
        if searching && spec.key.as_str() == "internal_agents.permission-classifier" {
            if let Some(mode) = settings.spec(&SettingKey::new("behavior.permission_mode")) {
                let (SettingItem::Item {
                    keywords: terms, ..
                }
                | SettingItem::Element {
                    keywords: terms, ..
                }) = &mut item;
                terms.extend(keywords(mode, &heading).map(SharedString::from));
                terms.push(mode.label.clone().into());
                terms.extend(setting_description(mode, settings).map(SharedString::from));
            }
        }
        if searching
            && matches!(
                spec.key.as_str(),
                "behavior.advisor_mode" | "behavior.permission_mode"
            )
        {
            let (SettingItem::Item { keywords, .. } | SettingItem::Element { keywords, .. }) =
                &mut item;
            for hidden in specs(settings)
                .filter(|hidden| inactive(hidden, settings) == Some(spec.key.as_str()))
            {
                keywords.push(hidden.label.clone().into());
                keywords.push(hidden.key.to_string().into());
            }
        }
        self.push(heading, item);
        if spec.key.as_str() == "behavior.advisor_mode"
            && searching
            && matches!(settings.value(&spec.key), Some(SettingValue::Bool(false)))
        {
            self.push(
                "Advisor".to_owned(),
                super::nothing("Turn on Advisor mode to choose its model and reasoning.").keywords(
                    [
                        "Advisor model",
                        "Advisor reasoning",
                        "internal_agents.advisor.reasoning",
                    ],
                ),
            );
        }
    }

    fn push(&mut self, heading: String, item: SettingItem) {
        match self.groups.iter_mut().find(|(name, _)| *name == heading) {
            Some((_, items)) => items.push(item),
            None => self.groups.push((heading, vec![item])),
        }
    }

    fn sections(mut self, tab: Tab, mut notes: Vec<Note>, models: &ListedModels) -> Vec<Section> {
        notes.append(&mut self.warnings);
        if self.models {
            if let ListedModels::Failed(why) = models {
                notes.push(models_failed(why));
            }
        }
        if tab == Tab::Advanced {
            let order = [
                "Compaction",
                "Limits",
                "Tools",
                "Web search endpoints",
                "Notifications",
            ];
            self.groups.sort_by_key(|(name, _)| {
                order
                    .iter()
                    .position(|title| *title == name.as_str())
                    .unwrap_or(order.len())
            });
        }
        let mut sections: Vec<_> = header_group(notes).into_iter().collect();
        sections.extend(
            self.groups
                .into_iter()
                .map(|(name, items)| Section::named(name).items(items)),
        );
        if !self.own.is_empty() {
            let message = format!("Choose a machine to edit {}.", listed(&self.own));
            sections.push(Section::new().item(super::nothing(message).keywords(self.terms)));
        }
        sections
    }
}

/// Keep the old page and schema names searchable along with the new heading.
fn keywords(spec: &SettingSpec, heading: &str) -> impl Iterator<Item = String> {
    [
        "Rho".to_owned(),
        spec.category.clone(),
        heading.to_owned(),
        spec.help.clone(),
        spec.key.to_string(),
    ]
    .into_iter()
    .chain(spec.section.clone())
    .chain(spec.per_machine.then(|| "Per machine".to_owned()))
}

/// Why the last change to `setting` didn't land as made, as element `id`,
/// under its control of `width` rems.
fn problem_text(
    setting: &SettingRef,
    id: SharedString,
    width: f32,
    cx: &App,
) -> Option<AnyElement> {
    let why = setting.problem(cx)?.why.clone();
    let text = div()
        .id(id)
        .test_support()
        .aria_label(why.clone())
        .max_w(rems(width))
        .text_xs()
        .text_color(cx.theme().danger)
        .child(why);
    Some(text.into_any_element())
}

/// The button that resets `setting`, called `label`, once a person confirms,
/// as the page's own reset does.
fn reset_button(
    label: &SharedString,
    view: WeakEntity<SettingsView>,
    setting: SettingRef,
) -> Button {
    let label = label.clone();
    Button::new(SharedString::from(format!("setting-{}-reset", setting.key)))
        .outline()
        .small()
        .label("Reset…")
        .accessibility_label(format!("Reset {label}…"))
        .on_click(move |_, window, cx| {
            let _ = view.update(cx, |this, cx| {
                this.offer_reset(label.clone(), setting.clone(), window, cx);
            });
        })
}

/// What stands under the name of `spec`: why the file's value isn't used, how
/// Rho chooses one while it is unset, in Rho's words, and that a change waits
/// for a restart.
fn setting_description(spec: &SettingSpec, settings: &AgentSettings) -> Option<String> {
    let timing = (spec.applies == Applies::Restart).then_some("After Rho restarts");
    let rule = match spec.key.as_str() {
        "behavior.permission_mode" => Some("What agents may do without asking"),
        "internal_agents.permission-classifier" => Some("Needed to review actions in Auto"),
        "behavior.advisor_mode" => Some("A second model to ask"),
        "compaction.compact_threshold_percent" => Some("When to summarize older messages"),
        "compaction.compact_target_percent" => Some("How much to keep after summarizing"),
        "behavior.provider_max_retries" => Some("Times to try again after a temporary failure"),
        "behavior.max_peer_conversation_hops" => {
            Some("Replies between unrelated sessions before you step in")
        }
        "behavior.max_session_depth" => Some("How many levels of child sessions are allowed"),
        "behavior.rtk" => Some("Shorten command output before the model reads it"),
        "codemode.mode" => Some("Call several tools in one script"),
        _ if settings.can_be_automatic(&spec.key) => Some(spec.help.as_str()),
        _ => None,
    };
    let lines: Vec<String> = file_problem(spec, settings)
        .into_iter()
        .chain(rule.filter(|rule| !rule.is_empty()).map(str::to_owned))
        .chain(timing.map(str::to_owned))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// A keyed warning belongs beside its editor, or in Advanced for unknown
/// keys. Only file-wide problems apply to all tabs.
fn file_notes(
    settings: &AgentSettings,
    pages: &mut HashMap<Tab, SchemaPage>,
    general: &mut Vec<Note>,
) {
    for error in settings.errors() {
        let target = match &error.key {
            Some(key) => {
                let tab = match dedicated(key) {
                    Some(tab) => tab,
                    None if settings.spec(key).is_some() => continue,
                    None => match Tab::file_editor(key.as_str()) {
                        // Forges::loads already puts the diagnostic in Source control.
                        Some(Tab::SourceControl) => continue,
                        Some(tab) => tab,
                        None => Tab::guide_tab(key.as_str()),
                    },
                };
                &mut pages.entry(tab).or_default().warnings
            }
            None => &mut *general,
        };
        let place = error.key.as_ref().map_or_default(|key| format!(" ({key})"));
        target.push(Note::Warning {
            key: error.key.clone(),
            text: format!("config.toml doesn't load{place}: {}", error.message),
        });
    }
}

fn has_control(spec: &SettingSpec) -> bool {
    let is_known = matches!(
        spec.kind,
        SettingKind::Bool
            | SettingKind::Choice { .. }
            | SettingKind::Integer { .. }
            | SettingKind::Text
            | SettingKind::Model { .. }
    );
    is_known && !spec.read_only
}

/// Notices above the machine’s settings, when present.
fn header_group(notes: Vec<Note>) -> Option<Section> {
    if notes.is_empty() {
        return None;
    }
    let is_reading = notes.iter().any(|note| matches!(note, Note::Reading(_)));
    let mut terms = vec!["Rho".to_owned()];
    for note in &notes {
        if let Note::Warning { key: Some(key), .. } = note {
            terms.push(key.to_string());
        }
    }
    let notes = SettingItem::render(move |_, _, cx| {
        let theme = cx.theme();
        v_flex()
            .id("rho-settings-notes")
            .test_support()
            .w_full()
            .gap_1()
            .text_sm()
            .children(notes.iter().map(|note| {
                let (text, color) = match note {
                    Note::Status(text) | Note::Reading(text) => {
                        (SharedString::from(text.clone()), theme.muted_foreground)
                    }
                    Note::Warning { text, .. } => (SharedString::from(text.clone()), theme.warning),
                };
                div().text_color(color).child(text)
            }))
    })
    .keywords(terms);
    Some(
        Section::new()
            .item(notes)
            .when(is_reading, Section::reading),
    )
}

/// The choices of a setting, whose value `shared` is if machines share it. A newer Rho
/// may share one this one doesn't list. It is on screen all the same: what is
/// approved beside it counts on that.
fn choice_items(choices: &[SettingChoice], shared: Option<&SharedString>) -> Vec<choices::Choice> {
    let known = choices.iter().map(|choice| choices::Choice {
        value: choice.value.clone().into(),
        label: choice.label.clone().into(),
    });
    let mut items: Vec<_> = known.collect();
    if let Some(shared) = shared.filter(|shared| !shared.is_empty()) {
        if !items.iter().any(|item| item.value == *shared) {
            items.push(choices::Choice {
                value: shared.clone(),
                label: plain(shared).into(),
            });
        }
    }
    items
}

fn models_failed(why: &str) -> Note {
    let why = plain(why);
    Note::Warning {
        key: None,
        text: format!("Couldn't list the models Rho runs: {why}"),
    }
}

/// Why the file's value of `spec` isn't used, if it isn't.
fn file_problem(spec: &SettingSpec, settings: &AgentSettings) -> Option<String> {
    let problems: Vec<&str> = settings
        .errors()
        .iter()
        .filter(|error| error.key.as_ref() == Some(&spec.key))
        .map(|error| error.message.as_str())
        .collect();
    (!problems.is_empty()).then(|| format!("The file's value isn't used: {}", problems.join("; ")))
}

/// The control of a model setting: `picker`, or the model alone from a
/// daemon that can't list them.
fn model_control(
    picker: Option<ModelSelect>,
    (id, label): (SharedString, SharedString),
    setting: SettingRef,
    unset: &'static str,
) -> Control {
    let width = rems(CONTROL_REMS);
    match picker {
        Some(state) => Box::new(move |options, window, _| {
            Select::new(&state)
                .id(id.clone())
                .with_size(options.size())
                .accessibility_label(label.clone())
                .placeholder(unset)
                .w(width)
                .max_w_full()
                .menu_width(menu_width(20., window))
                .into_any_element()
        }),
        None => Box::new(move |_, _, cx| {
            div()
                .id(id.clone())
                .test_support()
                .w(width)
                .max_w_full()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(model_name(setting.value(cx).as_ref(), unset))
                .into_any_element()
        }),
    }
}

/// A model setting's value as rho names it, or `unset`.
fn model_name(value: Option<&SettingValue>, unset: &'static str) -> SharedString {
    match value {
        Some(SettingValue::Model(model)) => plain(&selection_name(model)).into(),
        Some(SettingValue::Text(text)) => plain(text).into(),
        _ => unset.into(),
    }
}

/// Has number box `input` step by one while it holds a number, and not at
/// all otherwise: Kit counts an empty box up from its minimum, which would
/// save a value nobody chose.
fn step_only_numbers(
    input: &mut InputState,
    window: &mut Window,
    cx: &mut Context<'_, InputState>,
) {
    let steps = |input: &InputState| input.value().trim().parse::<f64>().is_ok();
    let step = |steps: bool| steps.then_some(NumberStep::Fixed(1.));
    let mut stepping = steps(input);
    input.set_step(step(stepping), window, cx);
    cx.observe_in(&cx.entity(), window, move |input, _, window, cx| {
        // Setting the step notifies this again.
        if stepping != steps(input) {
            stepping = !stepping;
            input.set_step(step(stepping), window, cx);
        }
    })
    .detach();
}

/// A setting's bound as the number box takes it.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "GPUI Kit's number box bounds are f64; a bound past 2^53 only rounds"
)]
fn as_f64(number: u64) -> f64 {
    number as f64
}
