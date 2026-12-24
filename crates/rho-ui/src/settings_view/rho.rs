//! rho's own settings: one jump destination for each category or section the chosen
//! machine's daemon describes, drawn from its schema alone, so a setting rho adds shows up
//! with no change here. Each item is the setting's label, why the file's
//! value isn't used if it isn't, that a change waits for Rho to restart if
//! it does, and a control for its kind: a switch, direct or searchable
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
//! instead of showing settings.

use crate::settings_view::{Destination, Section};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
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
        SettingChange, SettingKey, SettingKind, SettingSpec, SettingValue,
    },
    AgentSettings,
};

use super::model_picker::ModelPickers;
use super::{
    machine_picker, narrow::menu_width, reverting, unreachable_item, SettingsView, CONTROL_REMS,
};
use crate::{
    brand,
    confirm::{Confirmation, Stakes},
    design::space,
    machines::{MachineId, Machines},
    rho_settings::{Loaded, Problem, RhoSettings, Tried},
    window_fit::Room,
    words::listed,
};

pub(super) mod choices;
mod models;

/// The rho page's own state: the text boxes of the shown machine's text and
/// number settings, and the pickers of its model settings.
pub(super) struct RhoFields {
    pub(super) settings: Entity<RhoSettings>,
    inputs: Vec<SettingInput>,
    models: ModelPickers<SettingKey>,
    /// The machine whose settings `inputs` and `models` hold.
    controls_for: Option<MachineId>,
    /// The settings the reset button was just pressed for, by label, until
    /// [`SettingsView::offer_reset`] asks about them.
    resetting: Vec<(SharedString, SettingRef)>,
    /// The page these are for.
    view: WeakEntity<SettingsView>,
    _subscriptions: [Subscription; 2],
}

/// The text box of one text or number setting.
struct SettingInput {
    key: SettingKey,
    state: Entity<InputState>,
    /// What the page last put in it: anything else was typed.
    shown: SharedString,
    /// The last number it showed, which a setting with no cap goes back to:
    /// a new box, as for a machine picked again, starts from the default.
    number: Option<u64>,
    _subscription: Subscription,
}

impl SettingInput {
    fn is_typed_in(&self, cx: &App) -> bool {
        self.state.read(cx).value() != self.shown
    }

    /// Puts what its setting holds in the box.
    fn show(&mut self, saved: BoxText, window: &mut Window, cx: &mut App) {
        let text = match self.number {
            Some(number) if saved.no_cap => number.to_string().into(),
            _ => saved.text,
        };
        self.number = text.parse().ok().or(self.number);
        if self.state.read(cx).value() != text {
            let text = text.clone();
            self.state
                .update(cx, |state, cx| state.set_value(text, window, cx));
        }
        self.shown = text;
    }
}

/// What the box of one text or number setting shows.
struct BoxText {
    key: SettingKey,
    kind: TextKind,
    /// The setting's value, or what the user typed that didn't save. With no
    /// cap, the default number, for a box that has shown none.
    text: SharedString,
    /// Whether it is a number setting with no cap, whose box is off.
    no_cap: bool,
}

/// Draws one setting's control.
type Control = Box<dyn Fn(&RenderOptions, &mut Window, &mut App) -> AnyElement>;

/// What a text box holds.
#[derive(Clone, Copy)]
enum TextKind {
    Integer { min: u64, max: Option<u64> },
    Text,
}

impl RhoFields {
    pub(super) fn new(
        machines: &Entity<Machines>,
        settings: Entity<RhoSettings>,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let subscriptions = [
            // A change from this page, another client, or a hand edit.
            cx.observe_in(&settings, window, |this, _, window, cx| {
                this.sync_rho_controls(window, cx);
                cx.notify();
            }),
            // A machine connecting, failing, or leaving the list.
            cx.observe(machines, |_, _, cx| cx.notify()),
        ];
        Self {
            settings,
            inputs: Vec::new(),
            models: ModelPickers::default(),
            controls_for: None,
            resetting: Vec::new(),
            view: cx.weak_entity(),
            _subscriptions: subscriptions,
        }
    }
}

/// One setting on one machine, for its control's closures.
#[derive(Clone)]
struct SettingRef {
    settings: Entity<RhoSettings>,
    machine: MachineId,
    key: SettingKey,
}

impl SettingRef {
    fn read<R>(&self, cx: &App, read: impl FnOnce(&AgentSettings) -> R) -> Option<R> {
        match self.settings.read(cx).loaded(&self.machine)? {
            Loaded::Ready(settings) => Some(read(settings)),
            Loaded::Reading | Loaded::Failed(_) => None,
        }
    }

    fn value(&self, cx: &App) -> Option<SettingValue> {
        self.read(cx, |settings| settings.value(&self.key).cloned())
            .flatten()
    }

    fn has_no_cap(&self, cx: &App) -> bool {
        self.read(cx, |settings| settings.has_no_cap(&self.key))
            .unwrap_or_default()
    }

    fn is_set(&self, cx: &App) -> bool {
        self.read(cx, |settings| settings.is_set(&self.key))
            .unwrap_or_default()
    }

    fn set(&self, value: SettingValue, cx: &mut App) {
        let key = self.key.clone();
        self.change(SettingChange::Set { key, value }, cx);
    }

    fn reset(&self, cx: &mut App) {
        let key = self.key.clone();
        self.change(SettingChange::Reset { key }, cx);
    }

    fn change(&self, change: SettingChange, cx: &mut App) {
        self.settings.update(cx, |settings, cx| {
            settings.change(&self.machine, change, cx);
        });
    }

    /// Why the user's last change to it didn't land as made.
    fn problem(&self, cx: &App) -> Option<SharedString> {
        let settings = self.settings.read(cx);
        Some(settings.problem(&self.machine, &self.key)?.why.clone())
    }

    /// Gives up on what was typed in its box but isn't saved, and returns
    /// what the box shows then.
    fn give_up(&self, cx: &mut App) -> SharedString {
        self.settings.update(cx, |settings, cx| {
            settings.give_up(&self.machine, &self.key, cx);
        });
        value_text(self.value(cx).as_ref())
    }
}

/// Something a page says about the machine's settings, and how loudly.
enum Note {
    /// Why there are no settings to show yet.
    Status(String),
    /// A problem rho works around: one in the file, or models it
    /// couldn't list.
    Warning(String),
}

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
        let machine = self.machine(cx);
        if self.rho.controls_for.as_ref() != Some(&machine) {
            self.rho.inputs.clear();
            self.rho.models = ModelPickers::default();
            self.rho.controls_for = Some(machine.clone());
        }
        self.sync_text_boxes(&machine, window, cx);
        self.sync_model_pickers(&machine, window, cx);
    }

    /// The text boxes of [`Self::sync_rho_controls`]: each shows its
    /// setting's value, or what was typed that didn't save, unless the user
    /// is typing in it.
    fn sync_text_boxes(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let wanted = text_settings(self.rho.settings.read(cx), machine);
        self.rho
            .inputs
            .retain(|input| wanted.iter().any(|saved| saved.key == input.key));
        for saved in wanted {
            let mut inputs = self.rho.inputs.iter_mut();
            if let Some(input) = inputs.find(|input| input.key == saved.key) {
                let focused = input.state.focus_handle(cx).is_focused(window);
                // Escape put `text` back itself, so it is shown again.
                let holds = input.state.read(cx).value() == saved.text;
                if !focused || holds || saved.no_cap || !input.is_typed_in(cx) {
                    input.show(saved, window, cx);
                }
                continue;
            }
            let BoxText {
                key, kind, text, ..
            } = saved;
            let shown = text.clone();
            let state = cx.new(|cx| {
                let input = InputState::new(window, cx).default_value(text);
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
            let (on, typed) = (machine.clone(), key.clone());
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
                            inputs.any(|input| input.key == typed && input.is_typed_in(cx))
                        }
                        InputEvent::Change | InputEvent::Focus => false,
                    };
                    if commits {
                        this.commit_rho_input(&on, &typed, &text, window, cx);
                    }
                },
            );
            self.rho.inputs.push(SettingInput {
                key,
                state,
                number: shown.parse().ok(),
                shown,
                _subscription: subscription,
            });
        }
    }

    /// Writes what the box of `machine`'s setting `key` holds, if the
    /// setting takes it and it changes something. Text it doesn't take stays
    /// in the box; a number past its bounds is clamped to them. The setting
    /// says why, either way.
    fn commit_rho_input(
        &mut self,
        machine: &MachineId,
        key: &SettingKey,
        text: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let text = text.trim();
        self.rho.settings.update(cx, |settings, cx| {
            let typed = match settings.loaded(machine) {
                Some(Loaded::Ready(loaded)) => {
                    let unsaved = settings.problem(machine, key).and_then(Problem::unsaved);
                    typed_change(loaded, key, text, unsaved)
                }
                _ => return,
            };
            match typed {
                Typed::Refused(why) => {
                    let tried = Tried::Text(text.to_owned().into());
                    settings.set_problem(machine, key.clone(), why.into(), tried, cx);
                }
                Typed::Takes { change, clamped } => {
                    match change {
                        Some(change) => settings.change(machine, change, cx),
                        None => settings.give_up(machine, key, cx),
                    }
                    if let Some((kept, why)) = clamped {
                        let tried = Tried::Clamped(kept);
                        settings.set_problem(machine, key.clone(), why.into(), tried, cx);
                    }
                }
            }
        });
        self.show_saved(machine, |shown| shown == key, window, cx);
    }

    /// rho's settings page for the shown machine: the machine picker and
    /// notes, then a group per category of its schema, or until they can
    /// show, what stops them.
    pub(super) fn rho_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Destination {
        let machine = self.machine(cx);
        // The controls follow the machine picked since the last draw.
        if self.rho.controls_for.as_ref() != Some(&machine) {
            self.sync_rho_controls(window, cx);
        }
        let view = cx.entity().downgrade();
        let machines = self.machine_list.read(cx);
        let label = machines.label(&machine);
        let page = rho_page().tools(machine_picker(machines, &machine, view));
        if let Some(item) = unreachable_item(machines, &machine) {
            return page.groups([Section::new().item(item)]);
        }
        let rho_settings = self.rho.settings.read(cx);
        let mut notes: Vec<Note> = Vec::new();
        let settings = match rho_settings.loaded(&machine) {
            Some(Loaded::Ready(settings)) => Ok(settings),
            Some(Loaded::Failed(why)) => {
                Err(format!("Couldn't read Rho's settings on {label}: {why}"))
            }
            Some(Loaded::Reading) | None => Err(format!("Reading Rho's settings on {label}…")),
        };
        let settings = match settings {
            Ok(settings) => settings,
            Err(why) => {
                notes.push(Note::Status(why));
                return page.groups(header_group(notes));
            }
        };

        let categories: Vec<(&ConfigCategory, Vec<&SettingSpec>)> = settings
            .categories()
            .iter()
            .map(|category| {
                let shown: Vec<&SettingSpec> = settings
                    .settings(&category.id)
                    // One changed another way has its place elsewhere.
                    .filter(|spec| has_control(&spec.kind) && !spec.read_only)
                    .collect();
                (category, shown)
            })
            .filter(|(_, shown)| !shown.is_empty())
            .collect();
        notes.extend(file_notes(settings, &categories));
        if let ListedModels::Failed(why) = settings.models() {
            notes.push(Note::Warning(format!(
                "Couldn't list the models Rho runs: {why}"
            )));
        }
        if categories.is_empty() && notes.is_empty() {
            notes.push(Note::Status(format!("No supported settings on {label}.")));
        }
        let groups = categories
            .into_iter()
            .flat_map(|(category, shown)| {
                self.category_groups(category, shown, settings, &machine, window, cx)
            })
            .collect::<Vec<_>>();
        page.groups(header_group(notes)).groups(groups)
    }

    /// Jump destinations for `category`: settings outside a section
    /// first, then each section under its heading, in the order the schema
    /// first names it.
    fn category_groups(
        &self,
        category: &ConfigCategory,
        shown: Vec<&SettingSpec>,
        settings: &AgentSettings,
        machine: &MachineId,
        window: &Window,
        cx: &App,
    ) -> Vec<Section> {
        let mut sections: Vec<(Option<&str>, Vec<&SettingSpec>)> = vec![(None, Vec::new())];
        for spec in shown {
            let section = spec.section.as_deref();
            match sections.iter_mut().find(|(name, _)| *name == section) {
                Some((_, specs)) => specs.push(spec),
                None => sections.push((section, vec![spec])),
            }
        }
        sections
            .into_iter()
            .filter(|(_, specs)| !specs.is_empty())
            .map(|(section, specs)| {
                let title = match section {
                    Some(name) => format!("{} · {name}", category.label),
                    None => category.label.clone(),
                };
                Section::named(title.clone()).items(specs.into_iter().filter_map(|spec| {
                    let setting = SettingRef {
                        settings: self.rho.settings.clone(),
                        machine: machine.clone(),
                        key: spec.key.clone(),
                    };
                    let item = self.setting_item(spec, settings, setting, window, cx)?;
                    Some(item.keywords([title.clone(), spec.help.clone(), spec.key.to_string()]))
                }))
            })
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
            let (title, go) = match labels.as_slice() {
                [label] => (format!("Reset {label}?"), "goes back to its default"),
                labels => (
                    format!("Reset {} settings?", labels.len()),
                    "go back to their defaults",
                ),
            };
            let view = cx.weak_entity();
            Confirmation {
                icon: Lucide::Undo2,
                stakes: Stakes::Loss,
                title: title.into(),
                consequence: format!("{} {go}.", listed(&labels)).into(),
                confirm: "Reset".into(),
            }
            .ask(window, cx, move |window, cx| {
                for setting in &settings {
                    setting.reset(cx);
                }
                let _ = view.update(cx, |this, cx| {
                    let reset = |key: &SettingKey| settings.iter().any(|it| it.key == *key);
                    this.show_saved(&this.machine(cx), reset, window, cx);
                });
            });
        });
    }

    /// Shows `machine`'s settings as they are in the text boxes of those
    /// `which` picks, even in the one with the keyboard: it would write its
    /// old text back as it loses it.
    fn show_saved(
        &mut self,
        machine: &MachineId,
        which: impl Fn(&SettingKey) -> bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.rho.controls_for.as_ref() != Some(machine) {
            return;
        }
        for saved in text_settings(self.rho.settings.read(cx), machine) {
            let mut inputs = self.rho.inputs.iter_mut();
            let input = inputs.find(|input| input.key == saved.key);
            if let Some(input) = input.filter(|_| which(&saved.key)) {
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
        let mut inputs = self.rho.inputs.iter();
        let number = inputs
            .find(|input| input.key == setting.key)
            .and_then(|input| input.number);
        let value = match number {
            Some(number) if setting.has_no_cap(cx) => SettingValue::Integer(number),
            _ => no_cap(),
        };
        setting.set(value, cx);
        self.show_saved(&setting.machine, |key| *key == setting.key, window, cx);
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
            let problem = said.problem(cx).map(|why| {
                div()
                    .id(problem_id.clone())
                    .test_support()
                    .aria_label(why.clone())
                    .max_w(rems(CONTROL_REMS))
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(why)
            });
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
        let control: Control = match &spec.kind {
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
                let current = match settings.value(&spec.key) {
                    Some(SettingValue::Text(value)) => value.clone().into(),
                    _ => SharedString::default(),
                };
                let items: Vec<_> = choices
                    .iter()
                    .map(|choice| choices::Choice {
                        value: choice.value.clone().into(),
                        label: choice.label.clone().into(),
                    })
                    .collect();
                let layout = choices::layout(&items, window, cx);
                if layout == choices::Layout::Stacked {
                    axis = Axis::Vertical;
                }
                Box::new(choices::control(
                    id,
                    label,
                    &setting.machine.clone(),
                    items,
                    Some((current, layout)),
                    move |value, _, cx| setting.set(SettingValue::Text(value.to_string()), cx),
                ))
            }
            SettingKind::Integer { unit, .. } => {
                self.number_control(spec, *unit, settings, setting)?
            }
            SettingKind::Text => {
                let state = self.input_for(&spec.key)?;
                Box::new(move |options, _, _| {
                    let input = Input::new(&state)
                        .aria_label(label.clone())
                        .with_size(options.size())
                        .w(rems(CONTROL_REMS))
                        .max_w_full();
                    let setting = setting.clone();
                    reverting(&state, move |cx| setting.give_up(cx), input).into_any_element()
                })
            }
            SettingKind::Model { .. } => {
                match self.model_picker_for(&spec.key) {
                    Some(state) => Box::new(move |options, window, _| {
                        Select::new(&state)
                            .id(id.clone())
                            .with_size(options.size())
                            .accessibility_label(label.clone())
                            .placeholder("Not set")
                            .w(rems(CONTROL_REMS))
                            .max_w_full()
                            .menu_width(menu_width(20., window))
                            .into_any_element()
                    }),
                    // A daemon that can't list the models: the model only
                    // shows here.
                    None => Box::new(move |_, _, cx| {
                        div()
                            .id(id.clone())
                            .test_support()
                            .w(rems(CONTROL_REMS))
                            .max_w_full()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(model_name(setting.value(cx).as_ref()))
                            .into_any_element()
                    }),
                }
            }
            _ => return None,
        };
        Some((control, axis))
    }

    /// The control of number setting `spec`: its box, and beside it a
    /// checkbox for no cap if it takes that.
    fn number_control(
        &self,
        spec: &SettingSpec,
        unit: Option<IntegerUnit>,
        settings: &AgentSettings,
        setting: SettingRef,
    ) -> Option<Control> {
        let id = SharedString::from(format!("setting-{}-no-cap", spec.key));
        let label = SharedString::from(spec.label.clone());
        let state = self.input_for(&spec.key)?;
        let unit = unit.and_then(unit_label);
        let takes_no_cap = settings.takes_no_cap(&spec.key);
        let view = self.rho.view.clone();
        Some(Box::new(move |options, _, cx| {
            let uncapped = setting.has_no_cap(cx);
            let input = NumberInput::new(&state)
                .accessibility_label(label.clone())
                .with_size(options.size())
                .disabled(uncapped)
                .w_full();
            let input = match unit {
                Some(unit) => input.suffix(unit),
                None => input,
            };
            let field = if uncapped {
                div().child(input)
            } else {
                let setting = setting.clone();
                reverting(&state, move |cx| setting.give_up(cx), input)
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
            h_flex()
                .w(rems(CONTROL_REMS))
                .max_w_full()
                .gap(space::GROUP)
                .child(field.flex_1().min_w_0())
                .children(no_cap)
                .into_any_element()
        }))
    }

    /// The text box of setting `key`, once [`Self::sync_rho_controls`]
    /// made it.
    fn input_for(&self, key: &SettingKey) -> Option<Entity<InputState>> {
        self.rho
            .inputs
            .iter()
            .find(|input| input.key == *key)
            .map(|input| input.state.clone())
    }
}

fn setting_description(spec: &SettingSpec, settings: &AgentSettings) -> Option<String> {
    let timing = match spec.applies {
        Applies::NextTurn => Some("Next turn"),
        Applies::NextSession => Some("New sessions"),
        Applies::Restart => Some("After Rho restarts"),
        _ => None,
    };
    let lines: Vec<String> = file_problem(spec, settings)
        .into_iter()
        .chain(timing.map(str::to_owned))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// What the page says of the problems in the file that no item shown in
/// `categories` names, as an item names its own.
fn file_notes(
    settings: &AgentSettings,
    categories: &[(&ConfigCategory, Vec<&SettingSpec>)],
) -> Vec<Note> {
    let shown = |key: &SettingKey| {
        categories
            .iter()
            .any(|(_, shown)| shown.iter().any(|spec| spec.key == *key))
    };
    settings
        .errors()
        .iter()
        .filter(|error| !error.key.as_ref().is_some_and(shown))
        .map(|error| {
            let place = error.key.as_ref().map_or_default(|key| format!(" ({key})"));
            Note::Warning(format!(
                "config.toml doesn't load{place}: {}",
                error.message
            ))
        })
        .collect()
}

/// The rho settings page, before its groups.
fn rho_page() -> Destination {
    Destination::new("Rho", brand::mark())
}

/// Whether this app has a control for settings of `kind`.
fn has_control(kind: &SettingKind) -> bool {
    matches!(
        kind,
        SettingKind::Bool
            | SettingKind::Choice { .. }
            | SettingKind::Integer { .. }
            | SettingKind::Text
            | SettingKind::Model { .. }
    )
}

/// Notices above the machine’s settings, when present.
fn header_group(notes: Vec<Note>) -> Option<Section> {
    if notes.is_empty() {
        return None;
    }
    Some(Section::new().item(SettingItem::render(move |_, _, cx| {
        let theme = cx.theme();
        v_flex()
            .id("rho-settings-notes")
            .test_support()
            .w_full()
            .gap_1()
            .text_sm()
            .children(notes.iter().map(|note| {
                let (text, color) = match note {
                    Note::Status(text) => {
                        (SharedString::from(text.clone()), theme.muted_foreground)
                    }
                    Note::Warning(text) => (SharedString::from(text.clone()), theme.warning),
                };
                div().text_color(color).child(text)
            }))
    })))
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

/// A model setting's value as rho names it.
fn model_name(value: Option<&SettingValue>) -> SharedString {
    match value {
        Some(SettingValue::Model(model)) => selection_name(model).into(),
        Some(SettingValue::Text(text)) => text.clone().into(),
        _ => "Not set".into(),
    }
}

/// What a text or number setting's box shows for `value`.
fn value_text(value: Option<&SettingValue>) -> SharedString {
    match value {
        Some(SettingValue::Integer(number)) => number.to_string().into(),
        Some(SettingValue::Text(text)) => text.clone().into(),
        _ => SharedString::default(),
    }
}

/// `machine`'s text and number settings, each with what its box shows. None
/// while they aren't read.
fn text_settings(rho: &RhoSettings, machine: &MachineId) -> Vec<BoxText> {
    let Some(Loaded::Ready(settings)) = rho.loaded(machine) else {
        return Vec::new();
    };
    settings
        .categories()
        .iter()
        .flat_map(|category| settings.settings(&category.id))
        .filter_map(|spec| {
            let kind = match &spec.kind {
                SettingKind::Integer { min, max, .. } => TextKind::Integer {
                    min: *min,
                    max: *max,
                },
                SettingKind::Text => TextKind::Text,
                _ => return None,
            };
            let uncapped = settings.has_no_cap(&spec.key);
            let text = match (kind, &spec.default) {
                (TextKind::Integer { .. }, Some(SettingValue::Integer(number))) if uncapped => {
                    number.to_string().into()
                }
                (TextKind::Integer { min, .. }, _) if uncapped => min.to_string().into(),
                _ => rho
                    .problem(machine, &spec.key)
                    // Turning the cap off isn't typed in the box.
                    .filter(|problem| {
                        let off = SettingChange::Set {
                            key: spec.key.clone(),
                            value: no_cap(),
                        };
                        !settings.takes_no_cap(&spec.key) || problem.unsaved() != Some(&off)
                    })
                    .and_then(Problem::typed)
                    .unwrap_or_else(|| value_text(settings.value(&spec.key))),
            };
            Some(BoxText {
                key: spec.key.clone(),
                kind,
                text,
                no_cap: uncapped,
            })
        })
        .collect()
}

/// What typing in a setting's box does.
enum Typed {
    /// The setting takes it: the change that makes, if any, and for a
    /// number clamped to the setting's bounds, what it became and why.
    Takes {
        change: Option<SettingChange>,
        clamped: Option<(SettingValue, String)>,
    },
    /// The setting doesn't take it, and why.
    Refused(String),
}

/// What typing `text` in setting `key`'s box does. Empty resets the
/// setting. The change that is `unsaved`, if any, is made again though the
/// settings may still show it.
fn typed_change(
    settings: &AgentSettings,
    key: &SettingKey,
    text: &str,
    unsaved: Option<&SettingChange>,
) -> Typed {
    let takes = |change| Typed::Takes {
        change,
        clamped: None,
    };
    let Some(spec) = settings.spec(key) else {
        return takes(None);
    };
    // Its box is off, but may still have the keyboard.
    if settings.has_no_cap(key) {
        return takes(None);
    }
    if text.is_empty() {
        let reset = SettingChange::Reset { key: key.clone() };
        return takes((settings.is_set(key) || unsaved == Some(&reset)).then_some(reset));
    }
    let (value, clamped) = match &spec.kind {
        SettingKind::Integer { min, max, .. } => {
            let bounds = match max {
                Some(max) => format!("from {min} to {max}"),
                None => format!("of at least {min}"),
            };
            // Signed, as a negative number is clamped to the bounds too.
            let Ok(number) = text.parse::<i128>() else {
                return Typed::Refused(format!("Not saved: takes a whole number {bounds}."));
            };
            let bounded = number
                .max((*min).into())
                .min(max.unwrap_or(u64::MAX).into());
            let kept = u64::try_from(bounded).unwrap_or(*min);
            let clamped = (bounded != number).then(|| {
                let why = format!("Takes a number {bounds}, so {number} became {kept}.");
                (SettingValue::Integer(kept), why)
            });
            (SettingValue::Integer(kept), clamped)
        }
        SettingKind::Text => (SettingValue::Text(text.to_owned()), None),
        _ => return takes(None),
    };
    let held = settings.value(key) == Some(&value);
    let key = key.clone();
    let set = SettingChange::Set { key, value };
    Typed::Takes {
        change: (!held || unsaved == Some(&set)).then_some(set),
        clamped,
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
