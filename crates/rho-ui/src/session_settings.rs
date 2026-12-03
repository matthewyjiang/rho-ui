//! The session settings in the composer footer, laid out by what rho lets a
//! session change. The permission mode sits on the left as a menu. On the
//! right, one button names the model and its reasoning, and the runtime
//! when it isn't rho's, and opens a panel: the model list with search,
//! grouped by runtime (see [`model_list`]), beside the reasoning levels and
//! fast mode. A search that matches no model offers to refresh the model
//! lists, which the session's daemon fetches again; the new models then
//! join the list, still searched for what was typed. What the session's
//! runtime can't do is greyed out with the daemon's reason. Under
//! them, once the session has said what they open with, the mode and model of
//! the sessions it starts.
//!
//! The daemon owns the values. [`SessionSettings`] sends a user change itself
//! and tells its owner, a session or a new session's draft, what the daemon
//! answered; options the daemon pushes come in through [`SessionSettings::sync`].
//! A change made while a turn runs applies, and is answered, when the turn
//! ends; the controls wait for it. The sessions it starts are the same, but
//! their choice comes back as a session event, through
//! [`SessionSettings::sync_started`], not in the answer, and the section says
//! when a change to it waits for the turn.

mod model_list;
mod started;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    list::{List, ListEvent, ListItem, ListState},
    menu::{DropdownMenu as _, PopupMenuItem},
    popover::Popover,
    separator::Separator,
    switch::Switch,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, AppContext as _, Context, Entity, EventEmitter,
    Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Subscription, WeakEntity, Window,
};
use rho_ui_core::{
    Capability, Choices, Daemon, Engine, ModelChoice, ModelRef, OptionChange, PermissionMode,
    ReasoningLevel, Runtime, RuntimeInfo, RuntimeModels, SessionId, SessionOptions,
    StartedSessionChange, StartedSessionDefaults,
};

use crate::design::{ghost_on_secondary, space, CHROME};
use crate::model_refresh::ModelRefresh;
pub(crate) use model_list::Scope;
use model_list::{set_refresh, Catalog, ModelList, Pick, Runtimes, SearchRefresh};
use started::Applies;

/// Whether the user can change settings right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    Enabled,
    /// The session is still opening, or a change is on its way.
    Disabled,
}

/// Whether the session's turn is under way, which holds a change back
/// until it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    Idle,
    UnderWay,
}

/// What the daemon answered to a change.
pub(crate) enum SettingsEvent {
    /// The daemon took it; these are all the options now. A change to the
    /// sessions it starts leaves them as they were, and the session hears
    /// of the choice as an event.
    Changed(SessionOptions),
    /// The daemon refused it, in these words; the controls show the old
    /// values again.
    Failed(String),
    /// In a draft, the user picked a model of another runtime: open the
    /// draft's session again on `runtime`, then switch it to `model`, or
    /// leave it on the runtime's default with `None`.
    Runtime {
        runtime: Runtime,
        model: Option<ModelRef>,
    },
}

/// The settings controls for one session, shared by its session view or draft.
pub(crate) struct SessionSettings {
    daemon: Daemon,
    session: SessionId,
    /// Whether the owner lets the user change settings: not until a saved
    /// session's attach has answered.
    allowed: Availability,
    /// Whether the session's turn is under way, as its owner last said.
    turn: Turn,
    /// The change on its way, one at a time. Controls wait for the answer.
    in_flight: Option<Change>,
    /// The options as the daemon last sent them.
    synced: Option<SessionOptions>,
    /// What the controls show: `synced` plus a change on its way.
    shown: Option<SessionOptions>,
    /// What the sessions this one starts open with, as the session last
    /// heard. `None` leaves their controls out until the daemon has said.
    started: Option<StartedSessionDefaults>,
    /// What those controls show: `started` plus a change on its way.
    started_shown: Option<StartedSessionDefaults>,
    /// The model picker list, kept so its search and scroll survive a value
    /// update.
    models: Option<ModelPicker>,
    /// Where the picker is, which says what it does with another runtime's
    /// models.
    scope: Scope,
    /// The runtimes the daemon listed, with rho's own models; `None` until
    /// it answers, and from a daemon before rho 3.10, which lists none.
    runtimes: Option<Listed>,
    /// What runs the session, and what it can't do, as it last said.
    engine: Engine,
    /// The runtime the session was opened on, until its engine says.
    opened_on: Runtime,
    /// Whether the settings panel is open.
    open: bool,
}

/// What the daemon listed for a picker grouped by runtime.
struct Listed {
    runtimes: Vec<RuntimeInfo>,
    /// rho's own models, for a session on another runtime.
    rho_models: Vec<ModelChoice>,
}

struct ModelPicker {
    list: Entity<ListState<ModelList>>,
    _subscription: Subscription,
}

impl EventEmitter<SettingsEvent> for SessionSettings {}

impl SessionSettings {
    /// The controls for `session`, whose picker is in `scope`; see
    /// [`Self::scope`].
    pub(crate) fn new(
        daemon: Daemon,
        session: SessionId,
        options: Option<&SessionOptions>,
        scope: Scope,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let mut settings = Self {
            daemon,
            session,
            allowed: Availability::Enabled,
            turn: Turn::Idle,
            in_flight: None,
            synced: None,
            shown: None,
            started: None,
            started_shown: None,
            models: None,
            scope,
            runtimes: None,
            engine: Engine::default(),
            opened_on: Runtime::Rho,
            open: false,
        };
        settings.sync(options, window, cx);
        settings.list_runtimes(window, cx);
        settings
    }

    /// Asks the daemon for its runtimes and rho's own models, for a picker
    /// grouped by runtime. A daemon before rho 3.10 lists none, and the
    /// picker keeps the session's own models alone; a failed list does too.
    fn list_runtimes(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.scope == Scope::Lead {
            return;
        }
        let daemon = self.daemon.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Some(runtimes)) = daemon.list_runtimes().await else {
                return;
            };
            // Without rho's models, rho's group lists the session's own on
            // rho, and none beside a session on another runtime.
            let models = daemon.list_models().await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                this.runtimes = Some(Listed {
                    runtimes,
                    rho_models: models,
                });
                this.show_catalog(window, cx);
            });
        })
        .detach();
    }

    /// Says what runs the session, and what it can't do; the picker and
    /// controls follow.
    pub(crate) fn set_engine(
        &mut self,
        engine: &Engine,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if &self.engine != engine {
            self.engine = engine.clone();
            self.show_catalog(window, cx);
        }
    }

    /// Says which runtime the session was opened on, which the picker
    /// groups it under until its engine says.
    pub(crate) fn set_opened_on(
        &mut self,
        runtime: Runtime,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.opened_on != runtime {
            self.opened_on = runtime;
            self.show_catalog(window, cx);
        }
    }

    /// Switches the session to `model`, as picking it does.
    pub(crate) fn choose_model(
        &mut self,
        model: ModelRef,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.request(Change::Own(OptionChange::Model(model)), window, cx);
    }

    /// The label of the session's model: the runtime list's, as the picker
    /// shows it, where it lists the model; else the options'.
    fn model_label<'a>(&'a self, options: &'a SessionOptions) -> Option<&'a str> {
        let current = options.model().current();
        let runtime = self.runtime();
        let listed = self
            .runtimes
            .iter()
            .flat_map(|listed| &listed.runtimes)
            .filter(|info| info.runtime() == runtime)
            .find_map(|info| match info.models() {
                RuntimeModels::Listed { models, .. } => {
                    models.iter().find(|choice| choice.model() == current)
                }
                RuntimeModels::Session | RuntimeModels::Unlisted => None,
            });
        listed
            .or_else(|| options.model().current_choice())
            .map(ModelChoice::label)
    }

    /// The session's runtime: as its engine says, else the one it was
    /// opened on.
    fn runtime(&self) -> Runtime {
        self.engine.runtime().unwrap_or(self.opened_on)
    }

    /// What the picker lists, from the options shown; `None` before they
    /// arrive.
    fn catalog(&self) -> Option<Catalog> {
        let model = self.shown.as_ref()?.model();
        let runtimes = self.runtimes.as_ref().map(|listed| Runtimes {
            listed: listed.runtimes.clone(),
            rho_models: listed.rho_models.clone(),
            engine: self.engine.clone(),
            own: self.runtime(),
            scope: self.scope,
        });
        Some(Catalog {
            current: model.current().clone(),
            own: model.available().to_vec(),
            runtimes,
        })
    }

    /// Makes the picker list what [`Self::catalog`] says.
    fn show_catalog(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        cx.notify();
        let Some(catalog) = self.catalog() else {
            self.models = None;
            return;
        };
        match &self.models {
            Some(picker) => set_catalog(&picker.list, catalog, window, cx),
            None => self.models = Some(new_model_picker(catalog, window, cx)),
        }
    }

    /// Sends changes to `daemon` from now on, as once the session's
    /// machine connected again.
    pub(crate) fn set_daemon(&mut self, daemon: Daemon) {
        self.daemon = daemon;
    }

    pub(crate) fn set_allowed(&mut self, allowed: Availability, cx: &mut Context<'_, Self>) {
        if self.allowed != allowed {
            self.allowed = allowed;
            cx.notify();
        }
    }

    /// Says whether the session's turn is under way: a change sent then
    /// waits for its end.
    pub(crate) fn set_turn(&mut self, turn: Turn, cx: &mut Context<'_, Self>) {
        if self.turn != turn {
            self.turn = turn;
            cx.notify();
        }
    }

    fn availability(&self) -> Availability {
        if self.in_flight.is_none() {
            self.allowed
        } else {
            Availability::Disabled
        }
    }

    /// When the change to the sessions it starts on its way applies: once
    /// the turn under way ends, if there is one.
    fn started_applies(&self) -> Applies {
        match (&self.in_flight, self.turn) {
            (Some(Change::Started(_)), Turn::UnderWay) => Applies::WhenTurnEnds,
            _ => Applies::Now,
        }
    }

    /// Makes the controls show `options`, dropping any change still shown as
    /// requested. Does nothing if they already do.
    pub(crate) fn sync(
        &mut self,
        options: Option<&SessionOptions>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.synced.as_ref() == options && self.shown.as_ref() == options {
            return;
        }
        self.synced = options.cloned();
        self.shown = options.cloned();
        self.show_catalog(window, cx);
    }

    /// Has the session's daemon fetch the model lists again, for the
    /// search that found no model. The session's options bring any new
    /// models of its own runtime, and listing the runtimes again the
    /// others'; the picker says how the fetches went.
    fn refresh_models(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(picker) = &self.models else {
            return;
        };
        let list = picker.list.clone();
        let delegate = list.read(cx).delegate();
        if delegate
            .refresh
            .as_ref()
            .is_some_and(|r| r.refresh.is_running())
        {
            return;
        }
        let query = delegate.query.clone();
        let refresh = move |refresh| {
            Some(SearchRefresh {
                query: query.clone(),
                refresh,
            })
        };
        set_refresh(&list, refresh(ModelRefresh::Running), cx);
        let daemon = self.daemon.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = ModelRefresh::finish(daemon.refresh_models()).await;
            let _ = this.update_in(cx, |this, window, cx| {
                set_refresh(&list, refresh(done), cx);
                this.list_runtimes(window, cx);
            });
        })
        .detach();
    }

    /// Makes the controls for the sessions this one starts show `defaults`,
    /// the session's choice, once it differs from the one they last had,
    /// dropping any change still shown as requested. Until then a change
    /// the daemon took stays shown: its answer doesn't carry the choice,
    /// and the session's event may come after it. `None` leaves them out:
    /// the daemon hasn't said yet.
    pub(crate) fn sync_started(
        &mut self,
        defaults: Option<&StartedSessionDefaults>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.started.as_ref() == defaults {
            return;
        }
        self.started = defaults.cloned();
        self.started_shown = defaults.cloned();
        cx.notify();
    }

    /// Sends a change. Until the daemon answers, the controls show it and
    /// take no other.
    fn request(&mut self, change: Change, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.availability() == Availability::Disabled {
            return;
        }
        match &change {
            Change::Own(change) => {
                if let Some(shown) = &mut self.shown {
                    shown.apply_change(change);
                }
                if let (Some(picker), OptionChange::Model(model)) = (&self.models, change) {
                    set_current_model(&picker.list, model, window, cx);
                }
            }
            Change::Started(change) => {
                if let Some(shown) = &mut self.started_shown {
                    shown.apply_change(change);
                }
            }
        }
        self.in_flight = Some(change.clone());
        cx.notify();

        let daemon = self.daemon.clone();
        let session = self.session.clone();
        let name = setting_name(&change);
        cx.spawn_in(window, async move |this, cx| {
            // A change to the sessions it starts is answered with the
            // session's own options, unchanged; what the section shows stays
            // until the session's event brings the choice.
            let result = match change {
                Change::Own(change) => daemon.set_option(&session, change).await,
                Change::Started(change) => {
                    daemon.set_started_session_default(&session, change).await
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.in_flight = None;
                match result {
                    Ok(options) => {
                        this.sync(Some(&options), window, cx);
                        cx.emit(SettingsEvent::Changed(options));
                    }
                    Err(error) => {
                        // Put back what the daemon still has.
                        let synced = this.synced.take();
                        this.sync(synced.as_ref(), window, cx);
                        let started = this.started.take();
                        this.sync_started(started.as_ref(), cx);
                        cx.emit(SettingsEvent::Failed(format!(
                            "Couldn't change {name}: {error}"
                        )));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn close_panel(&mut self, cx: &mut Context<'_, Self>) {
        if self.open {
            self.open = false;
            cx.notify();
        }
    }

    /// The permission mode menu, for the left of the composer footer.
    pub(crate) fn render_mode(this: &Entity<Self>, cx: &App) -> impl IntoElement {
        let settings = this.read(cx);
        let availability = settings.availability();
        let fixed = settings
            .engine
            .unavailable(Capability::PermissionMode)
            .map(|why| SharedString::from(why.to_owned()));
        let weak = this.downgrade();
        h_flex().gap_1().children(
            settings
                .shown
                .as_ref()
                .and_then(SessionOptions::permission_mode)
                .map(|modes| mode_menu(modes, availability, fixed, &weak, cx)),
        )
    }

    /// The button that names the model and opens the settings panel, for the
    /// right of the composer footer. Nothing until the session's options
    /// arrive.
    pub(crate) fn render_panel_button(this: &Entity<Self>, cx: &App) -> Option<impl IntoElement> {
        let settings = this.read(cx);
        let options = settings.shown.clone()?;
        // An agent of another runtime starts none of rho's sessions.
        let started = settings.started_shown.clone().filter(|_| {
            settings
                .engine
                .unavailable(Capability::Delegation)
                .is_none()
        });
        let label = summary(
            settings.runtime(),
            settings.model_label(&options),
            &options,
            &settings.engine,
        );
        let applies = settings.started_applies();
        let list = settings.models.as_ref()?.list.clone();
        let focus = list.focus_handle(cx);
        let availability = settings.availability();
        let weak = this.downgrade();
        let close = weak.clone();
        Some(
            Popover::new("settings-panel")
                .anchor(Anchor::BottomRight)
                .open(settings.open)
                .on_open_change(move |open, _, cx| {
                    let _ = close.update(cx, |this, cx| {
                        this.open = *open;
                        cx.notify();
                    });
                })
                .track_focus(&focus)
                .trigger(
                    Button::new("config-panel")
                        .custom(ghost_on_secondary(cx))
                        .with_size(CHROME)
                        .when(options.fast_mode() == Some(true), |this| {
                            this.icon(Lucide::Zap).tooltip("Fast mode")
                        })
                        .label(label)
                        .dropdown_caret(true)
                        .disabled(availability == Availability::Disabled),
                )
                .content(move |_, _, cx| {
                    render_panel(
                        &list,
                        &options,
                        started.as_ref(),
                        applies,
                        availability,
                        &weak,
                        cx,
                    )
                }),
        )
    }
}

/// The panel button's label: [`summary_of`] `model`, after the runtime's
/// name when it isn't rho's, or "Settings" when there is none.
fn summary(
    runtime: Runtime,
    model: Option<&str>,
    options: &SessionOptions,
    engine: &Engine,
) -> SharedString {
    let model = summary_of(model, options, engine);
    match (runtime, model) {
        (Runtime::Rho, model) => model.unwrap_or_else(|| "Settings".into()),
        (runtime, Some(model)) => format!("{} · {model}", runtime.label()).into(),
        (runtime, None) => runtime.label().into(),
    }
}

/// "Claude Opus 5.5 · High": [`summary_of`] the model as the options
/// label it.
pub(crate) fn model_summary(options: &SessionOptions, engine: &Engine) -> Option<SharedString> {
    let model = options.model().current_choice().map(ModelChoice::label);
    summary_of(model, options, engine)
}

/// `model`, then the reasoning level, when the options name either. A
/// runtime that sets its own reasoning, as Claude Code and Antigravity do,
/// leaves it out. Fast mode is the panel button's icon instead.
fn summary_of(
    model: Option<&str>,
    options: &SessionOptions,
    engine: &Engine,
) -> Option<SharedString> {
    let reasoning = options
        .reasoning()
        .filter(|_| engine.unavailable(Capability::ModelSettings).is_none())
        .map(|reasoning| reasoning.current().label());
    let parts: Vec<&str> = model.into_iter().chain(reasoning).collect();
    (!parts.is_empty()).then(|| parts.join(" · ").into())
}

/// A change the controls send: to the session's own settings, or to what
/// the sessions it starts open with.
#[derive(Clone, Debug)]
enum Change {
    Own(OptionChange),
    Started(StartedSessionChange),
}

/// What `change` changes, for the message that says the daemon refused it.
fn setting_name(change: &Change) -> &'static str {
    match change {
        Change::Own(OptionChange::PermissionMode(_)) => "mode",
        Change::Own(OptionChange::Model(_)) => "model",
        Change::Own(OptionChange::Reasoning(_)) => "reasoning",
        Change::Own(OptionChange::FastMode(_)) => "fast mode",
        Change::Started(StartedSessionChange::PermissionMode(_)) => "the started sessions' mode",
        Change::Started(StartedSessionChange::Model(_)) => "the started sessions' model",
    }
}

fn reasoning_id(level: ReasoningLevel) -> &'static str {
    match level {
        ReasoningLevel::Off => "off",
        ReasoningLevel::Minimal => "minimal",
        ReasoningLevel::Low => "low",
        ReasoningLevel::Medium => "medium",
        ReasoningLevel::High => "high",
        ReasoningLevel::Xhigh => "xhigh",
        ReasoningLevel::Max => "max",
    }
}

/// One entry of a [`choice_menu`].
struct MenuChoice {
    label: SharedString,
    /// Whether it is the choice in effect, which the menu checks.
    checked: bool,
    change: Change,
}

/// Opens a menu of `choices` from `button`, its `anchor` corner at the
/// button's; choosing one sends its change. A long menu scrolls within
/// 18rem, less than the panel's 22rem model list, so one opened from the
/// panel stays inside it: a press outside the panel closes the panel before
/// the menu's item takes the click. The menu stays on a disabled button, as
/// a change in flight disables it: taking the menu away then would drop it
/// before it hands the keyboard back.
fn choice_menu(
    button: Button,
    availability: Availability,
    anchor: Anchor,
    choices: Vec<MenuChoice>,
    settings: &WeakEntity<SessionSettings>,
) -> impl IntoElement {
    let settings = settings.clone();
    button
        .dropdown_caret(true)
        .disabled(availability == Availability::Disabled)
        .dropdown_menu_with_anchor(anchor, move |menu, window, _| {
            let menu = menu
                .scrollable(true)
                .max_h(rems(18.).to_pixels(window.rem_size()));
            choices.iter().fold(menu, |menu, choice| {
                let settings = settings.clone();
                let change = choice.change.clone();
                menu.item(
                    PopupMenuItem::new(choice.label.clone())
                        .checked(choice.checked)
                        .on_click(move |_, window, cx| {
                            let _ = settings.update(cx, |this, cx| {
                                this.request(change.clone(), window, cx);
                            });
                        }),
                )
            })
        })
}

/// A footer button naming the current permission mode, opening a menu of the
/// others; with `fixed`, why the session can't switch, a button that only
/// says so.
fn mode_menu(
    modes: &Choices<PermissionMode>,
    availability: Availability,
    fixed: Option<SharedString>,
    settings: &WeakEntity<SessionSettings>,
    cx: &App,
) -> AnyElement {
    let current = modes.current();
    if let Some(why) = fixed {
        return Button::new("config-mode")
            .custom(ghost_on_secondary(cx))
            .with_size(CHROME)
            .icon(Lucide::Shield)
            .label(current.label())
            .accessibility_label("Mode")
            .tooltip(why)
            .disabled(true)
            .into_any_element();
    }
    let choices = modes
        .available()
        .iter()
        .map(|&mode| MenuChoice {
            label: mode.label().into(),
            checked: mode == current,
            change: Change::Own(OptionChange::PermissionMode(mode)),
        })
        .collect();
    choice_menu(
        Button::new("config-mode")
            .custom(ghost_on_secondary(cx))
            .with_size(CHROME)
            .icon(Lucide::Shield)
            .label(current.label())
            .accessibility_label("Mode"),
        availability,
        Anchor::BottomLeft,
        choices,
        settings,
    )
    .into_any_element()
}

/// The panel's content: models on the left, reasoning and fast mode on the
/// right, and under them the sessions it starts, once `started` says what
/// they open with.
fn render_panel(
    models: &Entity<ListState<ModelList>>,
    options: &SessionOptions,
    started: Option<&StartedSessionDefaults>,
    applies: Applies,
    availability: Availability,
    settings: &WeakEntity<SessionSettings>,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .gap_3()
        .child(render_own(models, options, availability, settings, cx))
        .when_some(started, |this, defaults| {
            this.child(Separator::horizontal()).child(started::render(
                defaults,
                applies,
                options,
                availability,
                settings,
                cx,
            ))
        })
}

/// The session's own model, reasoning and fast mode; the latter two
/// greyed out, saying why, on a runtime that chooses them itself.
fn render_own(
    models: &Entity<ListState<ModelList>>,
    options: &SessionOptions,
    availability: Availability,
    settings: &WeakEntity<SessionSettings>,
    cx: &App,
) -> impl IntoElement {
    let reasoning = options.reasoning();
    let fast_mode = options.fast_mode();
    let has_side = reasoning.is_some() || fast_mode.is_some();
    let fixed = settings.upgrade().and_then(|settings| {
        let why = settings
            .read(cx)
            .engine
            .unavailable(Capability::ModelSettings)?;
        Some(SharedString::from(why.to_owned()))
    });
    let availability = if fixed.is_some() {
        Availability::Disabled
    } else {
        availability
    };
    let disabled = availability == Availability::Disabled;
    h_flex()
        .items_stretch()
        .gap(space::GROUP)
        // Ten rows of about two rem each, under the search field.
        .child(
            v_flex().w(model_list::LIST_WIDTH).h(rems(22.)).child(
                List::new(models)
                    .small()
                    .search_placeholder("Search models"),
            ),
        )
        .when(has_side, |this| this.child(Separator::vertical()))
        .when(has_side, |this| {
            this.child(
                v_flex()
                    .w(rems(13.))
                    .gap(space::SIBLING)
                    .when_some(fixed, |this, why| {
                        this.child(
                            div()
                                .id("config-model-settings-fixed")
                                .test_support()
                                .px_3()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(why),
                        )
                    })
                    .when_some(reasoning, |this, reasoning| {
                        this.child(render_reasoning(reasoning, availability, settings, cx))
                    })
                    .when_some(fast_mode, |this, on| {
                        let settings = settings.clone();
                        this.child(
                            h_flex()
                                .px_3()
                                .py_1()
                                .justify_between()
                                .text_sm()
                                .child(
                                    h_flex()
                                        .gap(space::SIBLING)
                                        .child(Icon::new(Lucide::Zap).small().flex_shrink_0())
                                        .child("Fast mode"),
                                )
                                .child(
                                    Switch::new("config-fast_mode")
                                        .small()
                                        .checked(on)
                                        .accessibility_label("Fast mode")
                                        .disabled(disabled)
                                        .on_change(move |on: &bool, window, cx| {
                                            let _ = settings.update(cx, |this, cx| {
                                                this.request(
                                                    Change::Own(OptionChange::FastMode(*on)),
                                                    window,
                                                    cx,
                                                );
                                            });
                                        }),
                                ),
                        )
                    }),
            )
        })
}

/// The reasoning levels offered by the current model.
fn render_reasoning(
    reasoning: &Choices<ReasoningLevel>,
    availability: Availability,
    settings: &WeakEntity<SessionSettings>,
    cx: &App,
) -> impl IntoElement {
    let current = reasoning.current();
    let disabled = availability == Availability::Disabled;
    v_flex()
        .child(
            div()
                .text_xs()
                .font_semibold()
                .text_color(cx.theme().muted_foreground)
                .px_3()
                .pb_1()
                .child("Reasoning"),
        )
        .children(reasoning.available().iter().copied().map(|level| {
            let settings = settings.clone();
            ListItem::new(SharedString::from(format!(
                "config-reasoning-{}",
                reasoning_id(level)
            )))
            .py_1()
            .text_sm()
            .rounded(cx.theme().radius)
            .check_icon(IconName::Check)
            .confirmed(level == current)
            .disabled(disabled)
            .accessibility_label(level.label())
            .child(level.label())
            .on_click(move |_, window, cx| {
                let _ = settings.update(cx, |this, cx| {
                    this.request(Change::Own(OptionChange::Reasoning(level)), window, cx);
                });
            })
        }))
}

fn new_model_picker(
    catalog: Catalog,
    window: &mut Window,
    cx: &mut Context<'_, SessionSettings>,
) -> ModelPicker {
    let current = catalog.current.clone();
    let delegate = ModelList::new(catalog, cx.weak_entity(), window, cx);
    let list = cx.new(|cx| ListState::new(delegate, window, cx).searchable(true));
    set_current_model(&list, &current, window, cx);
    let subscription = cx.subscribe_in(
        &list,
        window,
        |this: &mut SessionSettings, list, event: &ListEvent, window, cx| match event {
            ListEvent::Confirm(ix) => {
                let Some(pick) = list.read(cx).delegate().pick_at(*ix) else {
                    return;
                };
                this.close_panel(cx);
                match pick {
                    Pick::Model(model) => {
                        this.request(Change::Own(OptionChange::Model(model)), window, cx);
                    }
                    Pick::Runtime { runtime, model } => {
                        cx.emit(SettingsEvent::Runtime { runtime, model });
                    }
                }
            }
            ListEvent::Cancel => this.close_panel(cx),
            ListEvent::Select(_) => {}
        },
    );
    ModelPicker {
        list,
        _subscription: subscription,
    }
}

/// Lists `catalog` in place of the picker's, if it differs, searched again
/// for what was typed, with its model the one in use.
fn set_catalog(
    list: &Entity<ListState<ModelList>>,
    catalog: Catalog,
    window: &mut Window,
    cx: &mut App,
) {
    let current = catalog.current.clone();
    let changed = list.update(cx, |list, cx| {
        list.delegate_mut().set_catalog(catalog, window, cx)
    });
    if changed {
        set_current_model(list, &current, window, cx);
    }
}

/// Marks `model` as the model in use and moves the keyboard selection to it,
/// so arrows start from there.
fn set_current_model(
    list: &Entity<ListState<ModelList>>,
    model: &ModelRef,
    window: &mut Window,
    cx: &mut App,
) {
    list.update(cx, |list, cx| {
        if &list.delegate().catalog().current != model {
            let mut catalog = list.delegate().catalog().clone();
            catalog.current = model.clone();
            list.delegate_mut().set_catalog(catalog, window, cx);
        }
        let row = list.delegate().row_of(model);
        list.set_selected_index(row, window, cx);
        cx.notify();
    });
}
