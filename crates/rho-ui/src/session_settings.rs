//! The session settings in the composer footer, laid out by what rho lets a
//! session change. The permission mode sits on the left as a menu. On the
//! right, one button names the model and its reasoning, and the runtime
//! when it isn't rho's, and opens a panel (see [`panel`]): one model list with search,
//! grouped by runtime (see [`model_list`]), and under it a band with the
//! reasoning levels and fast mode. A runtime that sets those itself has no
//! band. A search that matches no model offers to refresh the model lists,
//! which the session's daemon fetches again; the new models then join the
//! list, still searched for what was typed.
//!
//! Once the session has said what the sessions it starts open with, a
//! switch over the list says whose model it picks: this session's, or the
//! sessions it starts' (see [`started`]), whose band holds their mode.
//! Their `Default` names the model rho's config names, as Settings keeps
//! it ([`crate::rho_settings`]).
//! Typing goes to the search whichever control was last used, so a
//! keyboard user never leaves it.
//!
//! The daemon owns the values. [`SessionSettings`] sends a user change itself
//! and tells its owner, a session or a new session's draft, what the daemon
//! answered; options the daemon pushes come in through [`SessionSettings::sync`].
//! The controls show the daemon's values with every change on its way on
//! top, and take more changes meanwhile: the session's own go one at a
//! time, in order, and so do those for the sessions it starts
//! ([`changes`]), so nothing else on screen changes while the daemon
//! answers. Only the reasoning and fast mode wait for a switch of the
//! model, whose answer says what the new model offers. A session's next
//! prompt waits for every change ([`SessionSettings::changing`]).
//! A model switch that hands the conversation off asks first, in a
//! dialog: the owner asks its session whether it does
//! ([`SettingsEvent::Switch`]). A change made while a turn runs applies,
//! and is answered, when the turn ends; but a switch of the model picked
//! then is asked for at once and queued here, unsent,
//! until the turn ends: a chip beside the model button names it, "→
//! {model}", and a click on it, or picking the model in effect, clears it.
//! The reasoning and fast mode wait for it, as for any switch, dimmed and
//! saying so. An open session's
//! button names the model the daemon runs until it answers a switch,
//! after any handoff the switch makes. Changes for child sessions apply
//! immediately on daemons with live inheritance, and take none while the
//! session switches to another runtime. Their choice comes back
//! through [`SessionSettings::sync_started`], not in the answer.
//!
//! In a bot's sessions the panel's foot says how far a model goes
//! ([`Reach`]), as each of the bot's channels has its own. Settings → Bots
//! opens the same panel from a channel's row, over the composer's settings
//! where a view has the session open ([`Place`]), else over settings of no
//! session, which tell their owner what was picked.

mod bypass;
mod changes;
mod groups;
mod install;
mod install_notice;
mod model_list;
mod panel;
mod providers;
mod runtime_options;
mod started;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    list::{ListEvent, ListState},
    popover::Popover,
    select::Caret,
    ActiveTheme as _, Disableable as _, ElementExt as _, Icon, Sizable as _, ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter,
    FocusHandle, Focusable as _, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, ScrollStrategy, SharedString, StyleRefinement, Styled as _, StyledText,
    Subscription, Task, WeakEntity, Window,
};
use rho_ui_core::{
    provider_mark, Capability, Choices, Daemon, DaemonError, Engine, HandoffAsk, Kind, Mark,
    ModelChoice, ModelOptions, ModelRef, OptionChange, PermissionMode, ProviderEntry,
    ReasoningLevel, Runtime, RuntimeInfo, RuntimeModels, SessionId, SessionOptions, StartedMode,
    StartedSessionChange, StartedSessionDefaults, Switch,
};

use crate::agent_sign_in;
use crate::auths::{Auths, Read};
use crate::bot::BotKey;
use crate::composer::FooterFit;
use crate::confirm::{Confirmation, Stakes};
use crate::design::{ghost_on_secondary, space, Touch as _, CHROME, LIST_ROW};
use crate::experimental;
use crate::keys;
use crate::logos;
use crate::machines::MachineId;
use crate::menus::{self, DropdownMenu as _};
use crate::model_refresh::ModelRefresh;
use crate::motion;
use crate::previews;
use crate::rho_settings::{LeadsRunOn, Loaded, Model, RhoSettings};
use crate::settings::Settings;
use crate::view_focus::leave_field_on_press;
pub(crate) use bypass::{Asker, NeedsBypass, BYPASS_ALLOWS};
use bypass::{ModelSwitch, Unswitched};
use changes::{Answer, Changes, Whose};
pub(crate) use groups::ModelGroups;
#[cfg(test)]
pub(crate) use install::Failure;
pub(crate) use install::{bind_keys, Attempt, InstallChanged, RuntimeInstalls};
use install::{InstallFocus, Offer};
use install_notice::InstallRow;
pub(crate) use install_notice::{failure_buttons, InstallNotice, Installed};
use model_list::{
    awaits_models, set_refresh, Catalog, Fixed, Listing, ModelList, Others, Pick, Probe, Runtimes,
    SearchRefresh, StartedRuntimes, Target,
};
pub(crate) use model_list::{runtime_id, Scope};
use panel::{render_panel, Band, Panel, Room, PANEL_INSET};
use providers::ProviderNames;
use started::Applies;

/// Whether the user can change settings right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    Enabled,
    /// The session is still opening, or the view doesn't hold it; or, for
    /// the reasoning and fast mode, a switch of the model waits.
    Disabled,
}

/// Whether the session's turn is under way, which holds a change back
/// until it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    Idle,
    UnderWay,
}

/// What became of a change: what the daemon answered, or that none waits;
/// or what the owner is to do for one.
pub(crate) enum SettingsEvent {
    /// The daemon took it, with the session's options now. A change for the
    /// sessions it starts brings none: their choice comes in a session event.
    Changed(Option<SessionOptions>),
    /// The daemon refused it, in these words; the controls show the old
    /// values again. `switch` is a model switch it refused, where more
    /// than the message can say why, or go on from it.
    Failed {
        message: String,
        switch: Option<RefusedSwitch>,
    },
    /// In a draft, the user picked a model of another runtime: open the
    /// draft's session again on `runtime`, then switch it to `model`, or
    /// leave it on the runtime's default with `None`.
    Runtime {
        runtime: Runtime,
        model: Option<ModelRef>,
    },
    /// No change waits now, though the daemon answered none: the switch
    /// queued for the turn's end was cleared, or came to nothing.
    Settled,
    /// The user picked `model` for the session: the owner asks its session
    /// what that takes ([`rho_ui_core::Session::switch_to`]) and hands
    /// the answer to [`SessionSettings::switch`].
    Switch(ModelRef),
    /// The user picked this for a session still to open: the owner opens it
    /// first.
    Configure(OptionChange),
    /// Open the session this one inherits from.
    OpenSource(SessionId),
    /// Show the models of this bot's channels.
    ChannelModels(BotKey),
}

/// What a model picked in the panel is for, where that isn't plain.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Reach {
    #[default]
    Session,
    /// A bot's Rho chat, while it answers in channels too, each on a model of
    /// its own.
    Chat(BotKey),
    /// A bot's channel, which runs on Rho alone, and on no model of xAI's.
    Channel,
}

/// Where a panel opens from. Settings can be open over the composer of the
/// same session, whose panel stays shut then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Composer,
    /// A channel's row in Settings → Bots.
    Settings,
}

/// How the controls at one [`Place`] were last drawn.
#[derive(Default)]
struct Drawn {
    /// Where the panel's button is, which sizes the panel's list.
    room: Rc<Room>,
    /// Whether the chip of a queued switch cuts its model's.
    queued_cut: Cut,
}

/// A model switch the daemon refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RefusedSwitch {
    /// As a handoff, whose failure the transcript may show too.
    Handoff(RefusedHandoff),
    /// As the runtime of `to` runs in Bypass alone.
    Mode { to: ModelRef, needs: NeedsBypass },
}

impl RefusedSwitch {
    /// The refusal `error` of the switch to `to`, unless its message says
    /// all there is.
    fn of(error: &DaemonError, to: ModelRef) -> Option<Self> {
        if let DaemonError::HandoffFailed(why) = error {
            let why = why.clone();
            return Some(Self::Handoff(RefusedHandoff { to, why }));
        }
        NeedsBypass::of(error).map(|needs| Self::Mode { to, needs })
    }
}

/// A model switch the daemon refused with `HandoffFailed`: the handoff to
/// `to` failed or never began, as `why` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RefusedHandoff {
    pub(crate) to: ModelRef,
    pub(crate) why: String,
}

/// Whose model the panel's list picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Picking {
    /// The session's own.
    Own,
    /// The sessions it starts'.
    Started,
}

/// What the daemon said of its runtimes.
#[derive(PartialEq, Eq)]
enum RuntimeList {
    /// It hasn't answered yet.
    Listing,
    /// A daemon before rho 3.10: lists no runtimes.
    Unsupported,
    /// No list yet, after a failed read or a reconnect; retry when the
    /// panel opens.
    Unasked,
    Listed(Listed),
}

/// The settings controls for one session, shared by its session view or draft.
pub(crate) struct SessionSettings {
    daemon: Daemon,
    /// `None` for one still to open: the owner hears what was picked.
    session: Option<SessionId>,
    reach: Reach,
    /// Whether the owner lets the user change settings: not until a saved
    /// session's attach has answered.
    allowed: Availability,
    /// Whether the session's turn is under way, as its owner last said.
    turn: Turn,
    /// What the daemon said, and the changes it has yet to answer.
    changes: Changes,
    /// What the controls show: the options the daemon sent, with the
    /// changes on their way on top.
    shown: Option<SessionOptions>,
    /// What the controls for the sessions this one starts show, likewise.
    /// `None` leaves them out until the daemon has said.
    started_shown: Option<StartedSessionDefaults>,
    started_source: Option<started::Source>,
    /// The options of its agent the controls show, likewise.
    runtime_shown: Option<BTreeMap<String, String>>,
    /// The model picker list, kept so its search and scroll survive a value
    /// update.
    models: Option<ModelPicker>,
    /// Where the picker is, which says what it does with another runtime's
    /// models.
    scope: Scope,
    /// The runtimes the daemon listed, with rho's own models.
    runtimes: RuntimeList,
    /// The models they list, which a handoff's notice names its sides by
    /// ([`Self::listed_names`]): read again only with them.
    listed_names: Rc<[ModelChoice]>,
    /// The latest `rho/runtime/list` request in flight, if any.
    runtimes_task: Option<Task<()>>,
    /// Whether the panel opened during that request, whose answer may say
    /// what was so before: they are listed again once it lands.
    picker_queued: bool,
    /// The installs of runtimes' programs, every connection's.
    installs: Entity<RuntimeInstalls>,
    _installs: Subscription,
    /// The keyboard's places in the row that installs the runtime of the
    /// sessions it starts.
    started_install: InstallFocus,
    /// The panel's own focus: keys typed there search, and it tells whether
    /// one of its controls had the keyboard ([`Self::keep_keyboard`]).
    panel_focus: FocusHandle,
    _focus_lost: Subscription,
    /// Follows the experimental runtimes as they are switched on and off.
    _experimental: Subscription,
    /// Asking for the models of the runtimes that list none yet, since the
    /// panel last opened.
    asked_models: ModelAsk,
    /// Whose model the list picks; the panel opens on the session's own.
    picking: Picking,
    /// Where `Default` for the sessions it starts is read.
    config: Option<Config>,
    /// Where the model list's providers are named.
    providers: Option<ProviderSource>,
    /// What runs the session, and what it can't do, as it last said.
    engine: Engine,
    /// The runtime the session was opened on, until its engine says.
    opened_on: Runtime,
    /// Where the settings panel is open.
    open: Option<Place>,
    /// A lead or another session, by the agent it runs as.
    kind: Kind,
    composer: Drawn,
    in_settings: Drawn,
    /// Whether the panel's button cuts the model's name short.
    name_cut: Cut,
    /// As [`Self::name_cut`], for the reasoning level beside the name.
    level_cut: Cut,
}

/// The model rho's config on the session's machine names, which the
/// sessions it starts take while none is chosen for them, as Settings
/// keeps it.
struct Config {
    settings: Entity<RhoSettings>,
    machine: MachineId,
    _observe: Subscription,
}

impl Config {
    /// The model, while the settings are read and it is one of rho's.
    fn model(&self, cx: &App) -> Option<ModelRef> {
        let Some(Loaded::Ready(settings)) = self.settings.read(cx).loaded(&self.machine) else {
            return None;
        };
        settings.conversation_model()
    }
}

/// The providers the session's machine lists, as the app's sign-ins keep
/// them, which name the model list's provider groups.
struct ProviderSource {
    auths: Entity<Auths>,
    machine: MachineId,
    /// As last read, empty until then: the same list until it changes.
    entries: Rc<[ProviderEntry]>,
    _observe: Subscription,
}

/// How far this session's picker has got asking the daemon for
/// Antigravity's models ([`SessionSettings::ask_models`]): once per
/// connection, never twice at once. A refresh of the model lists asks too.
enum ModelAsk {
    /// Not on this connection.
    Unasked,
    /// Under way, until its task ends or drops.
    Asking { _task: Task<()> },
    /// Asked on this connection; if they are still unlisted, they couldn't
    /// be.
    Asked,
}

/// What `rho/runtime/list` and `rho/model/list` answered.
#[derive(Clone)]
pub(crate) enum Fetched {
    /// The runtimes, and rho's own models unless their read failed.
    Listed(Vec<RuntimeInfo>, Option<Vec<ModelChoice>>),
    /// A daemon before rho 3.10.
    Unsupported,
    Failed(DaemonError),
}

enum ListFor {
    Background,
    PickerOpen,
}

impl Fetched {
    async fn read(daemon: &Daemon, reason: ListFor) -> Self {
        let listed = match reason {
            ListFor::Background => daemon.list_runtimes().await,
            ListFor::PickerOpen => daemon.discover_runtimes().await,
        };
        match listed {
            Ok(Some(runtimes)) => Self::Listed(runtimes, daemon.list_models().await.ok()),
            Ok(None) => Self::Unsupported,
            Err(error) => Self::Failed(error),
        }
    }
}

/// What the daemon listed for a picker grouped by runtime.
#[derive(PartialEq, Eq)]
struct Listed {
    runtimes: Vec<RuntimeInfo>,
    /// rho's own models, for a session on another runtime.
    rho_models: Vec<ModelChoice>,
}

struct ModelPicker {
    list: Entity<ListState<ModelList>>,
    _subscription: Subscription,
    /// Shows the groups again as the user arranges them, in any picker.
    _groups: Subscription,
}

impl EventEmitter<SettingsEvent> for SessionSettings {}

impl SessionSettings {
    /// The controls for `session`, whose picker is in `scope`; see
    /// [`Self::scope`].
    pub(crate) fn new(
        daemon: Daemon,
        session: Option<SessionId>,
        options: Option<&SessionOptions>,
        scope: Scope,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let installs = RuntimeInstalls::shared(cx);
        let changed = cx.subscribe_in(&installs, window, Self::on_install_changed);
        let mut settings = Self {
            daemon,
            session,
            reach: Reach::Session,
            allowed: Availability::Enabled,
            turn: Turn::Idle,
            changes: Changes::default(),
            shown: None,
            started_shown: None,
            started_source: None,
            runtime_shown: None,
            models: None,
            scope,
            runtimes: RuntimeList::Listing,
            listed_names: Rc::from([]),
            runtimes_task: None,
            picker_queued: false,
            installs,
            _installs: changed,
            started_install: InstallFocus::new(cx),
            panel_focus: cx.focus_handle(),
            _focus_lost: cx.on_focus_lost(window, Self::keep_keyboard),
            _experimental: cx.observe_global_in::<Settings>(window, |this, window, cx| {
                this.show_catalog(window, cx);
            }),
            asked_models: ModelAsk::Unasked,
            picking: Picking::Own,
            config: None,
            providers: None,
            engine: Engine::default(),
            opened_on: Runtime::Rho,
            open: None,
            // An open lead says so in `set_agent`: its list is a session's.
            kind: if scope == Scope::Lead {
                Kind::Lead
            } else {
                Kind::Session
            },
            composer: Drawn::default(),
            in_settings: Drawn::default(),
            name_cut: Cut::default(),
            level_cut: Cut::default(),
        };
        settings.sync(options, window, cx);
        settings.list_runtimes(ListFor::Background, window, cx);
        settings
    }

    /// Asks the daemon for its runtimes and rho's own models, for a picker
    /// grouped by runtime. A daemon before rho 3.10 lists none, and the
    /// picker keeps the session's own models alone; a first list that
    /// fails does too until the panel opens again, and a later one keeps
    /// the runtimes listed before.
    fn list_runtimes(&mut self, reason: ListFor, window: &mut Window, cx: &mut Context<'_, Self>) {
        let daemon = self.daemon.clone();
        self.picker_queued = false;
        self.runtimes_task = Some(cx.spawn_in(window, async move |this, cx| {
            let fetched = Fetched::read(&daemon, reason).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.runtimes_task = None;
                this.show_runtimes(fetched, window, cx);
                if this.picker_queued {
                    this.list_runtimes(ListFor::PickerOpen, window, cx);
                } else {
                    this.ask_models(window, cx);
                }
                this.check_sign_ins(cx);
            });
        }));
    }

    /// Asks whether the agents the open panel lists are signed in: it says
    /// so there once known.
    fn check_sign_ins(&self, cx: &mut Context<'_, Self>) {
        let (Some(source), RuntimeList::Listed(listed), true) =
            (&self.providers, &self.runtimes, self.open.is_some())
        else {
            return;
        };
        let runs = (listed.runtimes.iter())
            .filter(|info| info.unavailable().is_none())
            .map(RuntimeInfo::runtime);
        source.auths.update(cx, |auths, cx| {
            auths.check_listed(&source.machine, runs, cx);
        });
    }

    /// Those of `runtimes` whose agent needs signing in on the session's
    /// machine, as far as is known, and why.
    fn signed_out(&self, runtimes: &[RuntimeInfo], cx: &App) -> Vec<(Runtime, &'static str)> {
        let Some(source) = &self.providers else {
            return Vec::new();
        };
        let auths = source.auths.read(cx);
        runtimes
            .iter()
            .map(RuntimeInfo::runtime)
            .filter_map(|runtime| {
                let state = auths.agent_state(&source.machine, runtime)?;
                Some((runtime, agent_sign_in::needs(state)?))
            })
            .collect()
    }

    /// Signs `runtime`'s agent in on the session's machine, in a dialog in
    /// the panel's place.
    fn sign_in(&mut self, runtime: Runtime, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.close_panel(cx);
        if let Some(source) = &self.providers {
            let (auths, machine) = (source.auths.clone(), source.machine.clone());
            window.defer(cx, move |window, cx| {
                agent_sign_in::open(&auths, &machine, runtime, window, cx);
            });
        }
    }

    /// Shows an install on the session's connection as it stands now, and
    /// once one worked, the runtimes as listed after it: a list asked for
    /// earlier says what was so before.
    fn on_install_changed(
        &mut self,
        _: &Entity<RuntimeInstalls>,
        event: &InstallChanged,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !event.on.is_of(&self.daemon) {
            return;
        }
        if let Some(listed) = &event.listed {
            self.runtimes_task = None;
            self.show_runtimes(listed.clone(), window, cx);
            self.ask_models(window, cx);
            self.check_sign_ins(cx);
        }
        let started = (self.started_controls()).and_then(StartedSessionDefaults::runtime);
        let attempt =
            started.and_then(|runtime| self.installs.read(cx).attempt(&self.daemon, runtime));
        self.started_install.keep(attempt.as_ref(), window, cx);
        self.show_catalog(window, cx);
    }

    /// Has the session's daemon install `runtime`'s program.
    fn install(&self, runtime: Runtime, cx: &mut App) {
        if self.allowed == Availability::Enabled {
            let daemon = self.daemon.clone();
            self.installs
                .update(cx, |installs, cx| installs.start(runtime, daemon, cx));
        }
    }

    /// Shows the runtimes as `fetched` lists them.
    fn show_runtimes(&mut self, fetched: Fetched, window: &mut Window, cx: &mut Context<'_, Self>) {
        let next = match fetched {
            // Without rho's models, rho's group lists the session's own on
            // rho, and keeps any models listed before beside another
            // runtime.
            Fetched::Listed(runtimes, rho_models) => {
                previews::note(&runtimes, cx);
                let rho_models = rho_models.unwrap_or_else(|| match &self.runtimes {
                    RuntimeList::Listed(prev) => prev.rho_models.clone(),
                    _ => Vec::new(),
                });
                Some(RuntimeList::Listed(Listed {
                    runtimes,
                    rho_models,
                }))
            }
            Fetched::Unsupported => Some(RuntimeList::Unsupported),
            Fetched::Failed(_) if self.runtimes == RuntimeList::Listing => {
                Some(RuntimeList::Unasked)
            }
            Fetched::Failed(_) => None,
        };
        if let Some(next) = next.filter(|next| *next != self.runtimes) {
            self.runtimes = next;
            self.listed_names = (self.listed_choices())
                .map(|(_, choice)| choice.clone())
                .collect();
            self.show_catalog(window, cx);
        }
    }

    /// Asks the daemon for Antigravity's models where the open panel could
    /// switch the session to it but rho hasn't listed them yet
    /// ([`awaits_models`]), then lists the runtimes again; if they are
    /// still unlisted, they couldn't be. It asks after an open's own runtime
    /// list, once per connection of this session's picker: rho 3.17 asks
    /// agy only in a full `rho/model/refresh`, which fetches every
    /// provider's lists again too, and only logs a probe that fails. Once
    /// agy has listed them, rho keeps them.
    fn ask_models(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let own = self.runtime();
        let unlisted = match &self.runtimes {
            RuntimeList::Listed(listed) => {
                (listed.runtimes.iter()).any(|info| info.runtime() != own && awaits_models(info))
            }
            RuntimeList::Listing | RuntimeList::Unsupported | RuntimeList::Unasked => false,
        };
        let wanted = self.open.is_some()
            && self.reach != Reach::Channel
            && own == Runtime::Rho
            && unlisted
            && matches!(self.asked_models, ModelAsk::Unasked)
            && self.runtimes_task.is_none()
            && matches!(self.others(cx), Others::Switch(_));
        if !wanted {
            return;
        }
        let daemon = self.daemon.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            // A refresh refused leaves them unlisted, as a failed probe does.
            let _ = daemon.refresh_models().await;
            let fetched = Fetched::read(&daemon, ListFor::Background).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.asked_models = ModelAsk::Asked;
                this.show_runtimes(fetched, window, cx);
                this.show_catalog(window, cx);
            });
        });
        self.asked_models = ModelAsk::Asking { _task: task };
    }

    /// Names `Default` for the sessions this one starts after the model
    /// rho's config on `machine` names, following it as it changes.
    pub(crate) fn follow_config(
        &mut self,
        settings: &Entity<RhoSettings>,
        machine: MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let observe = cx.observe_in(settings, window, |this, _, window, cx| {
            this.show_catalog(window, cx);
        });
        self.config = Some(Config {
            settings: settings.clone(),
            machine,
            _observe: observe,
        });
        self.show_catalog(window, cx);
    }

    /// Names the model list's providers as `auths` lists them for
    /// `machine`, following the list as it's read again.
    pub(crate) fn follow_providers(
        &mut self,
        auths: &Entity<Auths>,
        machine: MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let observe = cx.observe_in(auths, window, |this, _, window, cx| {
            this.read_providers(cx);
            this.show_catalog(window, cx);
        });
        self.providers = Some(ProviderSource {
            auths: auths.clone(),
            machine,
            entries: Rc::from([]),
            _observe: observe,
        });
        self.read_providers(cx);
        self.show_catalog(window, cx);
    }

    /// Says which agent the session runs as, which names the panel's tab
    /// for its own model, a lead's "Lead session", and keeps a lead's list
    /// to the runtimes a lead runs on.
    pub(crate) fn set_agent(
        &mut self,
        agent: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let kind = agent.map_or(Kind::Session, Kind::of);
        if self.kind != kind {
            self.kind = kind;
            // An open lead's list differs from a session's.
            self.show_catalog(window, cx);
            self.ask_models(window, cx);
        }
    }

    /// Says what a model picked for the session is for.
    pub(crate) fn set_reach(
        &mut self,
        reach: Reach,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.reach != reach {
            self.reach = reach;
            self.show_catalog(window, cx);
        }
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
            self.ask_models(window, cx);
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

    /// Makes the switch the session said `switch` takes: one that hands
    /// the conversation off asks first, and goes only on Switch. A pick
    /// of the model a switch already on its way or queued names asks
    /// nothing again.
    pub(crate) fn switch(
        &mut self,
        switch: Switch,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match switch {
            Switch::Ask(ask) if self.switching_to(ask.to()) => {}
            Switch::Ask(ask) => self.ask_handoff(ask, window, cx),
            Switch::Go(change) => self.request(Change::Model(change.into()), window, cx),
        }
    }

    /// Whether a switch to `model` is on its way or queued.
    fn switching_to(&self, model: &ModelRef) -> bool {
        let shown = self.shown.as_ref().map(|options| options.model().current());
        shown == Some(model) || self.changes.queued() == Some(model)
    }

    /// Asks, in the app's confirm dialog, before a switch that hands the
    /// conversation off. Cancel leaves the session as it was.
    fn ask_handoff(&self, ask: HandoffAsk, window: &mut Window, cx: &mut Context<'_, Self>) {
        let from = self.named(ask.from()).1.to_owned();
        let (to, picks_up) = match self.named(ask.to()) {
            (runtime, to) if runtime == self.runtime() => {
                (to.to_owned(), format!("{to} picks up from there"))
            }
            (runtime, to) => (
                format!("{} · {to}", previews::label(runtime, cx)),
                format!("{} starts fresh from the summary", runtime.name()),
            ),
        };
        let when = if ask.after_turn() {
            "After this turn, "
        } else {
            ""
        };
        let title = format!("Switch to {to}?");
        let hidden = if ask.hides_tools() {
            let agent = self.runtime().name();
            format!(" {agent}'s tool calls no longer show in the chat.")
        } else {
            String::new()
        };
        let description =
            format!("{when}{from} summarizes the conversation so far, and {picks_up}.{hidden}");
        let weak = cx.entity().downgrade();
        Confirmation {
            icon: Lucide::ArrowRightLeft,
            stakes: Stakes::Change,
            title: title.into(),
            consequence: description.into(),
            confirm: "Switch".into(),
        }
        .ask(window, cx, move |window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.request(Change::Model(ask.confirm().into()), window, cx);
            });
        });
    }

    /// The label of the session's model: the runtime list's, as the picker
    /// shows it, where it lists the model; else the options'.
    fn model_label<'a>(&'a self, options: &'a SessionOptions) -> Option<&'a str> {
        let current = options.model().current();
        self.listed_models(self.runtime())
            .iter()
            .find(|choice| choice.model() == current)
            .or_else(|| options.model().current_choice())
            .map(ModelChoice::label)
    }

    /// Takes the providers the session's machine lists, once read. While
    /// they are read again, or can't be, the last ones stay.
    fn read_providers(&mut self, cx: &App) {
        let Some(source) = &mut self.providers else {
            return;
        };
        if let Some(Read::Ready(entries)) = source.auths.read(cx).providers(&source.machine) {
            if *source.entries != **entries {
                source.entries = Rc::from(entries.as_slice());
            }
        }
    }

    /// The providers the session's machine lists, once read, which mark
    /// the models; the same list until the machine lists others.
    pub(crate) fn provider_entries(&self) -> Rc<[ProviderEntry]> {
        (self.providers.as_ref()).map_or_else(|| Rc::from([]), |source| Rc::clone(&source.entries))
    }

    /// The models the daemon listed, which name a handoff's sides as the
    /// picker names them; the same list until the daemon lists others.
    pub(crate) fn listed_names(&self) -> Rc<[ModelChoice]> {
        Rc::clone(&self.listed_names)
    }

    /// The models the daemon listed, each with the runtime that runs it:
    /// rho's own, then each other runtime's, where it lists them.
    fn listed_choices(&self) -> impl Iterator<Item = (Runtime, &ModelChoice)> {
        let listed = match &self.runtimes {
            RuntimeList::Listed(listed) => Some(listed),
            RuntimeList::Listing | RuntimeList::Unsupported | RuntimeList::Unasked => None,
        };
        let rho = listed
            .into_iter()
            .flat_map(|listed| &listed.rho_models)
            .map(|choice| (Runtime::Rho, choice));
        let others = listed
            .into_iter()
            .flat_map(|listed| &listed.runtimes)
            .filter_map(|info| match info.models() {
                RuntimeModels::Listed { models, .. } => Some((info.runtime(), models)),
                RuntimeModels::Session | RuntimeModels::Unlisted => None,
            })
            .flat_map(|(runtime, models)| models.iter().map(move |choice| (runtime, choice)));
        rho.chain(others)
    }

    /// Every model the daemon lists or the session offers, with the
    /// runtime that runs it: the runtimes list's first.
    fn choices(&self) -> impl Iterator<Item = (Runtime, &ModelChoice)> {
        let own = self.runtime();
        let offered = (self.shown.iter())
            .flat_map(|options| options.model().available())
            .map(move |choice| (own, choice));
        self.listed_choices().chain(offered)
    }

    /// The runtime that runs `model`, and its label, as the runtimes list
    /// it, as a handoff names it; else the session's runtime and its ID.
    fn named<'a>(&'a self, model: &'a ModelRef) -> (Runtime, &'a str) {
        let found = self.choices().find(|(_, choice)| choice.model() == model);
        found.map_or((self.runtime(), model.model()), |(runtime, choice)| {
            (runtime, choice.label())
        })
    }

    /// The name of `model`, a switch's: its label, after its runtime's
    /// name when it isn't the session's.
    fn switch_name(&self, model: &ModelRef, cx: &App) -> String {
        match self.named(model) {
            (runtime, label) if runtime == self.runtime() => label.to_owned(),
            (runtime, label) => format!("{} · {label}", previews::label(runtime, cx)),
        }
    }

    /// What the daemon listed of `runtime`, once it has.
    fn runtime_info(&self, runtime: Runtime) -> Option<&RuntimeInfo> {
        match &self.runtimes {
            RuntimeList::Listed(listed) => listed
                .runtimes
                .iter()
                .find(|info| info.runtime() == runtime),
            RuntimeList::Listing | RuntimeList::Unsupported | RuntimeList::Unasked => None,
        }
    }

    /// The model `started` opens on: its own, or, on another runtime that
    /// lists its models, the one the runtime names its default. `None` for
    /// a default rho-ui can't name: rho's loop's, the config's, is named on
    /// its own row.
    fn started_model(&self, started: &StartedSessionDefaults) -> Option<ModelRef> {
        let runtime = started.runtime()?;
        started.model().cloned().or_else(|| {
            match self.runtime_info(runtime).map(RuntimeInfo::models) {
                Some(RuntimeModels::Listed { default, .. }) if runtime != Runtime::Rho => {
                    Some(default.clone())
                }
                _ => None,
            }
        })
    }

    /// The models the daemon lists for `runtime` before a session runs on
    /// it, with their labels: none for rho's loop, whose are the session's.
    fn listed_models(&self, runtime: Runtime) -> &[ModelChoice] {
        match self.runtime_info(runtime).map(RuntimeInfo::models) {
            Some(RuntimeModels::Listed { models, .. }) => models,
            Some(RuntimeModels::Session | RuntimeModels::Unlisted) | None => &[],
        }
    }

    /// rho's own models: those the session's options offer while it runs on
    /// rho, else those the daemon lists, none until it has.
    fn rho_models(&self) -> &[ModelChoice] {
        match (self.runtime(), &self.shown, &self.runtimes) {
            (Runtime::Rho, Some(shown), _) => shown.model().available(),
            (_, _, RuntimeList::Listed(listed)) => &listed.rho_models,
            _ => &[],
        }
    }

    /// The session's runtime: as its engine says, else the one it was
    /// opened on.
    pub(crate) fn runtime(&self) -> Runtime {
        self.engine.runtime().unwrap_or(self.opened_on)
    }

    /// The model the controls show, once the session has options.
    pub(crate) fn shown_model(&self) -> Option<&ModelRef> {
        Some(self.shown.as_ref()?.model().current())
    }

    /// The mode the controls show, once the session has options.
    pub(crate) fn shown_mode(&self) -> Option<PermissionMode> {
        let options = self.shown.as_ref()?;
        options.permission_mode().map(Choices::current)
    }

    /// The reasoning level the controls show, if the model has any.
    pub(crate) fn shown_reasoning(&self) -> Option<ReasoningLevel> {
        self.shown.as_ref()?.reasoning().map(Choices::current)
    }

    /// Whether the controls show fast mode on, if the model has it.
    pub(crate) fn shown_fast_mode(&self) -> Option<bool> {
        self.shown.as_ref()?.fast_mode()
    }

    /// What the sessions this one starts open with, as the controls show
    /// it, while the session can start any, which its engine says.
    fn started_controls(&self) -> Option<&StartedSessionDefaults> {
        self.started_shown
            .as_ref()
            .filter(|_| self.engine.unavailable(Capability::Delegation).is_none())
    }

    /// What the panel shows of `started`: why the runtime it runs on can't
    /// run here, if it can't, with the install that changes that, the
    /// levels they can reason at, and the modes they can open in.
    fn started_view(&self, started: &StartedSessionDefaults, cx: &App) -> started::Shown {
        let info = (started.runtime()).and_then(|runtime| self.runtime_info(runtime));
        let on_rho = started.runtime() == Some(Runtime::Rho);
        let classifier = self.classifier_model(cx);
        let auto_chosen = on_rho && started.mode() == StartedMode::Chosen(PermissionMode::Auto);
        let mut modes = self.started_modes(started);
        if on_rho {
            // The settings say when Auto can run, as that changes: rho's
            // list was read as the panel opened, and before rho 3.32 has
            // Auto either way. A chosen Auto stays, to show as the choice.
            let offers_auto = auto_chosen
                || match classifier {
                    Model::Chosen => true,
                    Model::Unchosen => false,
                    Model::Unread => modes.contains(&PermissionMode::Auto),
                };
            modes.retain(|mode| *mode != PermissionMode::Auto);
            if offers_auto {
                // Strictest first, as rho lists them.
                let bypass = modes
                    .iter()
                    .position(|mode| *mode == PermissionMode::Bypass);
                modes.insert(bypass.unwrap_or(modes.len()), PermissionMode::Auto);
            }
        }
        started::Shown {
            source: self.shown_source(),
            awaiting_override: self.changes.changing_started()
                || !matches!(self.started_source, Some(started::Source::Overridden)),
            defaults: started.clone(),
            unavailable: info
                .and_then(RuntimeInfo::unavailable)
                .map(|why| why.to_owned().into()),
            install: info.and_then(|info| {
                Some(InstallRow {
                    place: "config-started",
                    offer: Offer {
                        runtime: info.runtime(),
                        command: info.install()?.to_owned().into(),
                        attempt: (self.installs.read(cx)).attempt(&self.daemon, info.runtime()),
                    },
                    machine: self.config.as_ref().map(|config| config.machine.clone()),
                    availability: self.panel_availability(),
                    focus: self.started_install.clone(),
                })
            }),
            levels: self.started_levels(started, cx),
            modes,
            needs_classifier: auto_chosen && classifier == Model::Unchosen,
        }
    }

    /// Whether rho on the session's machine has the classifier model Auto
    /// needs.
    fn classifier_model(&self, cx: &App) -> Model {
        (self.config.as_ref()).map_or(Model::Unread, |config| {
            config.settings.read(cx).classifier_model(&config.machine)
        })
    }

    /// The modes the runtime of the sessions it starts takes, as the daemon
    /// lists them. On the session's own runtime, unless that is rho's loop,
    /// these are the session's, and so they are where the daemon doesn't
    /// say.
    fn started_modes(&self, started: &StartedSessionDefaults) -> Vec<PermissionMode> {
        let own = (self.shown.as_ref())
            .and_then(SessionOptions::permission_mode)
            .map_or(&[][..], Choices::available);
        (started.runtime())
            .filter(|runtime| *runtime == Runtime::Rho || *runtime != self.runtime())
            .and_then(|runtime| self.runtime_info(runtime)?.permission_modes())
            .unwrap_or(own)
            .to_vec()
    }

    /// The levels the sessions it starts can be chosen to reason at: those
    /// their model takes, on rho's loop, from a daemon that takes the
    /// choice. Every level where the daemon doesn't say which their model
    /// takes, as for a model it doesn't list: it runs them at the nearest
    /// one. None where their model's reasoning can't be set, or another
    /// runtime runs them, whose agent sets its own.
    fn started_levels(
        &self,
        started: &StartedSessionDefaults,
        cx: &App,
    ) -> Option<Vec<ReasoningLevel>> {
        if !self.daemon.info().chooses_started_reasoning()
            || started.runtime() != Some(Runtime::Rho)
        {
            return None;
        }
        let model = match started.model() {
            Some(model) => Some(model.clone()),
            None => self.config.as_ref().and_then(|config| config.model(cx)),
        };
        let levels = model
            .and_then(|model| {
                self.rho_models()
                    .iter()
                    .find(|choice| *choice.model() == model)
            })
            .and_then(ModelChoice::reasoning)
            .map_or(&ReasoningLevel::ALL[..], |levels| levels);
        (!levels.is_empty()).then(|| levels.to_vec())
    }

    /// The sessions it starts' choice, while the list picks for them.
    fn picking_started(&self) -> Option<&StartedSessionDefaults> {
        self.started_controls()
            .filter(|_| self.picking == Picking::Started)
    }

    /// What the picker does with a runtime other than the session's: a
    /// draft's opens again on it; an open session switches to it where its
    /// engine can, but a lead only where it stays one.
    fn others(&self, cx: &App) -> Others {
        let switches = self.engine.unavailable(Capability::SwitchRuntime).is_none();
        match self.scope {
            Scope::Draft | Scope::Lead => Others::Reopen,
            Scope::Session if self.kind == Kind::Lead && !self.switches_as_lead() => {
                Others::Fixed(match (self.runtime(), self.leads_run_on(cx)) {
                    (Runtime::Rho, LeadsRunOn::Rho) => Fixed::Lead,
                    _ => Fixed::NewSessionsOnly,
                })
            }
            Scope::Session if switches => Others::Switch(match self.asked_models {
                ModelAsk::Unasked | ModelAsk::Asking { .. } => Probe::Asking,
                ModelAsk::Asked => Probe::Failed,
            }),
            Scope::Session => Others::Fixed(Fixed::NewSessionsOnly),
        }
    }

    /// Whether an open lead can switch runtime, and is a lead still.
    fn switches_as_lead(&self) -> bool {
        self.daemon.info().switch_keeps_agent()
            && self.engine.unavailable(Capability::SwitchRuntime).is_none()
    }

    /// What the picker lists, from the options shown; `None` before they
    /// arrive. For a session still to open, rho's models.
    fn catalog(&self, cx: &App) -> Option<Catalog> {
        let model = self.shown.as_ref().map(SessionOptions::model);
        if model.is_none() && self.session.is_some() {
            return None;
        }
        let runtimes = match &self.runtimes {
            RuntimeList::Listing => Listing::Loading,
            RuntimeList::Unsupported | RuntimeList::Unasked => Listing::None,
            RuntimeList::Listed(listed) => Listing::Listed(Runtimes {
                listed: listed.runtimes.clone(),
                rho_models: listed.rho_models.clone(),
                attempts: self.installs.read(cx).attempts(&self.daemon),
                signed_out: self.signed_out(&listed.runtimes, cx),
                engine: self.engine.clone(),
                others: self.others(cx),
            }),
        };
        let target = match self.picking_started() {
            Some(started) => Target::Started {
                runtime: started.runtime(),
                model: self.started_model(started),
                runtimes: if self.daemon.info().chooses_started_runtimes() {
                    StartedRuntimes::Any
                } else {
                    StartedRuntimes::RhoOnly
                },
                default: self
                    .config
                    .as_ref()
                    .and_then(|config| config.model(cx))
                    .map(|config| started::model_name(&config, self.rho_models())),
                rho_models: self.rho_models().to_vec(),
            },
            None => Target::Session,
        };
        let runtimes = match (self.scope, &target) {
            (Scope::Lead, Target::Session) => self.for_a_lead(runtimes, cx),
            (Scope::Session, Target::Session)
                if self.kind == Kind::Lead && self.switches_as_lead() =>
            {
                self.for_a_lead(runtimes, cx)
            }
            _ => runtimes,
        };
        let mut runtimes = self.offered(runtimes, &target, cx);
        let mut own = model
            .map_or_else(|| self.rho_models(), ModelOptions::available)
            .to_vec();
        if self.reach == Reach::Channel {
            own.retain(|choice| !choice.model().searches_x());
            if let Listing::Listed(runtimes) = &mut runtimes {
                (runtimes.listed).retain(|info| info.runtime() == Runtime::Rho);
            }
        }
        Some(Catalog {
            current: model.map(|model| model.current().clone()),
            own,
            own_runtime: self.runtime(),
            runtimes,
            queued: self.changes.queued().cloned(),
            target,
            providers: ProviderNames(self.provider_entries().to_vec()),
            availability: self.panel_availability(),
        })
    }

    /// Where a new lead can run on the session's machine, as far as is known.
    fn leads_run_on(&self, cx: &App) -> LeadsRunOn {
        if !self.daemon.info().runs_agents_on_runtimes() {
            return LeadsRunOn::Rho;
        }
        (self.config.as_ref()).map_or(LeadsRunOn::Unread, |config| {
            config.settings.read(cx).leads_run_on(&config.machine)
        })
    }

    /// The lead definition limits where a lead can start, not its way
    /// back to Rho from Claude Code.
    fn for_a_lead(&self, mut runtimes: Listing, cx: &App) -> Listing {
        if !matches!(self.scope, Scope::Session) || self.runtime() != Runtime::ClaudeCode {
            match self.leads_run_on(cx) {
                LeadsRunOn::Rho => return Listing::None,
                LeadsRunOn::Unread => return Listing::Loading,
                LeadsRunOn::ClaudeCode => {}
            }
        }
        if let Listing::Listed(runtimes) = &mut runtimes {
            (runtimes.listed)
                .retain(|info| matches!(info.runtime(), Runtime::Rho | Runtime::ClaudeCode));
        }
        runtimes
    }

    /// Of `runtimes`, those the list offers `target`: all but an experimental
    /// one switched off, which stays where the choice in effect, or the one a
    /// switch waits for, is on it.
    fn offered(&self, mut runtimes: Listing, target: &Target, cx: &App) -> Listing {
        let in_use = match target {
            Target::Session => {
                let next = self.changes.switch_target();
                [Some(self.runtime()), next.map(|model| self.named(model).0)]
            }
            Target::Started { runtime, .. } => [*runtime, None],
        };
        if let Listing::Listed(runtimes) = &mut runtimes {
            (runtimes.listed).retain(|info| {
                let runtime = info.runtime();
                experimental::offers(runtime, cx) || in_use.contains(&Some(runtime))
            });
        }
        runtimes
    }

    /// Makes the picker list what [`Self::catalog`] says.
    fn show_catalog(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        cx.notify();
        // Without controls for the sessions it starts, the list picks for
        // the session, and goes on doing so once they come back.
        if self.started_controls().is_none() {
            self.picking = Picking::Own;
        }
        let Some(catalog) = self.catalog(cx) else {
            self.models = None;
            return;
        };
        match &self.models {
            Some(picker) => set_catalog(&picker.list, catalog, window, cx),
            None => self.models = Some(new_model_picker(catalog, window, cx)),
        }
    }

    /// Makes the list pick for `picking`, its search cleared.
    fn set_picking(&mut self, picking: Picking, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.picking != picking {
            self.picking = picking;
            if let Some(picker) = &self.models {
                picker
                    .list
                    .update(cx, |list, cx| list.set_query("", window, cx));
            }
            self.show_catalog(window, cx);
        }
    }

    /// Hands the keyboard to the list's search, or after a tap in a page to
    /// the panel ([`keys::field_or_view`]), whose keys go to the search.
    fn focus_search(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(picker) = &self.models {
            let search = picker.list.focus_handle(cx);
            window.focus(
                &keys::field_or_view(search, &self.panel_focus, window, cx),
                cx,
            );
        }
    }

    /// Hands the search the keyboard as a control of the open panel that
    /// had it leaves the screen, as a button of the list does scrolled out;
    /// or the panel, after a tap in a page ([`keys::field_or_view`]).
    /// The app's own listener, there before this one and so run before it,
    /// gave it to the session's view, where Escape stops the turn.
    fn keep_keyboard(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let in_panel = window
            .focus_lost_restore_target(cx)
            .is_some_and(|left| self.panel_focus.contains(&left, window));
        if let Some(picker) = self.models.as_ref().filter(|_| in_panel) {
            let search = picker.list.focus_handle(cx);
            let to = keys::field_or_view(search, &self.panel_focus, window, cx);
            window.focus(&to, cx);
            // GPUI draws nothing for focus moved as focus is lost, and the
            // search takes text only once drawn with it.
            window.defer(cx, |window, _| window.refresh());
        }
    }

    /// Takes a key typed on another control of the panel: one that types
    /// text goes on the end of the search, which takes the keyboard. A
    /// space stays with the control, which it presses. `true` if the
    /// search took it. The search goes on from its query as GPUI Kit
    /// keeps it, trimmed: a space typed last in the field is lost.
    fn type_into_search(
        &self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(picker) = &self.models else {
            return false;
        };
        let Some(text) = keys::written(&event.keystroke, cx).filter(|text| text != " ") else {
            return false;
        };
        if picker.list.focus_handle(cx).is_focused(window) {
            return false;
        }
        picker.list.update(cx, |list, cx| {
            let query = format!("{}{text}", list.delegate().query);
            list.set_query(&query, window, cx);
            list.focus(window, cx);
        });
        true
    }

    /// Has a word an input method starts on the panel go on in the search.
    fn start_word(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(picker) = &self.models {
            picker.list.update(cx, |list, cx| list.focus(window, cx));
        }
    }

    /// Sends changes to `daemon` from now on, as once the session's
    /// machine connected again.
    pub(crate) fn set_daemon(
        &mut self,
        daemon: Daemon,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // A session followed again on the same connection keeps what was
        // asked for over it.
        if daemon.is_same_connection(&self.daemon) {
            self.daemon = daemon;
            return;
        }
        self.daemon = daemon;
        self.runtimes_task = None;
        self.picker_queued = false;
        // Antigravity's models are asked for once per connection.
        self.asked_models = ModelAsk::Unasked;
        if self.runtimes == RuntimeList::Unsupported {
            self.runtimes = RuntimeList::Unasked;
        }
        // An install on the old connection is no longer known here.
        self.show_catalog(window, cx);
        // An open panel hears what is so now; a closed one asks as it opens.
        if self.open.is_some() {
            self.list_runtimes(ListFor::Background, window, cx);
        }
    }

    /// Says whether the owner lets the user change settings; the list takes
    /// picks only while it does.
    pub(crate) fn set_allowed(
        &mut self,
        allowed: Availability,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.allowed != allowed {
            self.allowed = allowed;
            self.show_catalog(window, cx);
            self.release_queued(window, cx);
        }
    }

    /// Says whether the session's turn is under way: a change sent then
    /// waits for its end, and a switch of the model picked then is queued
    /// here until it ends.
    pub(crate) fn set_turn(&mut self, turn: Turn, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.turn != turn {
            self.turn = turn;
            cx.notify();
            self.release_queued(window, cx);
        }
    }

    /// Whether a change waits for the daemon's answer, or for the turn's
    /// end.
    pub(crate) fn changing(&self) -> bool {
        self.changes.waiting()
    }

    /// Whether a change picked here has yet to go to the daemon, which a
    /// message sent now would overtake.
    pub(crate) fn keeps_change(&self) -> bool {
        self.changes.unsent()
    }

    /// Clears the switch queued for the turn's end, as its chip's click
    /// does.
    fn unqueue(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.changes.unqueue() {
            self.show_catalog(window, cx);
            self.say_if_settled(cx);
        }
    }

    /// Sends the switch queued for the turn's end once the turn has ended,
    /// while the user may change settings.
    fn release_queued(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.turn == Turn::Idle && self.allowed == Availability::Enabled {
            let effort = self.changes.effort();
            if let Some(change) = self.changes.release() {
                self.request(change, window, cx);
                // A switch that went nowhere, as the session runs on its
                // model already, leaves the level picked for it to send as
                // any; the list drops its mark either way.
                if let (Some(level), None) = (effort, self.changes.switch_target()) {
                    self.request(Change::Own(OptionChange::Reasoning(level)), window, cx);
                }
                self.show_catalog(window, cx);
                self.say_if_settled(cx);
            }
        }
    }

    /// Tells the owner when no change waits, which no answer will say.
    fn say_if_settled(&self, cx: &mut Context<'_, Self>) {
        if !self.changing() {
            cx.emit(SettingsEvent::Settled);
        }
    }

    /// What the sessions this one starts open with, as the user picked it:
    /// a change the daemon took counts before the session's event says so.
    pub(crate) fn started_picked(&self) -> Option<&StartedSessionDefaults> {
        self.started_shown.as_ref()
    }

    /// Whether the session's reasoning and fast mode take a change. While
    /// a switch of its model waits, its levels pick the new model's, when
    /// the daemon lists them; else they wait for the switch's answer,
    /// which says what the new model offers. Fast mode waits either way.
    fn band(&self) -> Band {
        match self.allowed {
            Availability::Disabled => Band::Off,
            Availability::Enabled if self.changes.switch_target().is_some() => {
                match self.switch_levels() {
                    Some((levels, current)) => Band::ForSwitch {
                        levels: levels.to_vec(),
                        current,
                    },
                    None => Band::AfterSwitch,
                }
            }
            Availability::Enabled => Band::Open,
        }
    }

    /// The levels the model a waiting switch goes to takes, as the daemon
    /// lists them, with the one it will run at: the one picked for it,
    /// else the session's, at the nearest of them, as rho keeps it across
    /// the switch. `None` while no switch waits, or the daemon doesn't
    /// list them, as one before rho 3.18.
    fn switch_levels(&self) -> Option<(&[ReasoningLevel], Option<ReasoningLevel>)> {
        let to = self.changes.switch_target()?;
        let levels = self
            .choices()
            .filter(|(_, choice)| choice.model() == to)
            .find_map(|(_, choice)| choice.reasoning())?;
        let carried = (self.shown.as_ref())
            .and_then(SessionOptions::reasoning)
            .and_then(|reasoning| reasoning.current().nearest_in(levels));
        Some((levels, self.changes.effort().or(carried)))
    }

    /// Until removal brings the inherited choice, a pick for child sessions
    /// would edit settings other than those on screen, possibly even a
    /// looser mode. While the session switches to another runtime, the
    /// daemon refuses one.
    fn panel_availability(&self) -> Availability {
        let leaves_runtime = (self.changes.switching_to())
            .is_some_and(|model| self.named(model).0 != self.runtime());
        if self.picking == Picking::Started && (leaves_runtime || self.changes.removing_override())
        {
            Availability::Disabled
        } else {
            self.allowed
        }
    }

    /// Only older daemons wait for the turn to end.
    fn started_applies(&self) -> Applies {
        if self.daemon.info().inherits_started_sessions() {
            return Applies::NewChildren;
        }
        match (self.changes.changing_started(), self.turn) {
            (true, Turn::UnderWay) => Applies::WhenTurnEnds,
            _ => Applies::Now,
        }
    }

    /// Makes the controls show `options`, with the changes still on their
    /// way on top. Does nothing if the daemon said so already.
    pub(crate) fn sync(
        &mut self,
        options: Option<&SessionOptions>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.changes.sync(options) {
            self.reshow(window, cx);
        }
    }

    /// Shows what the daemon said with the changes on their way on top.
    fn reshow(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.shown = self.changes.shown();
        self.started_shown = self.changes.started_shown();
        self.runtime_shown = self.changes.runtime_shown();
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
        // A full refresh asks agy too, so no ask need follow it: it is the
        // user's retry once one couldn't list Antigravity's models.
        if matches!(self.asked_models, ModelAsk::Unasked) {
            self.asked_models = ModelAsk::Asked;
        }
        let daemon = self.daemon.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = ModelRefresh::finish(daemon.refresh_models()).await;
            let _ = this.update_in(cx, |this, window, cx| {
                set_refresh(&list, refresh(done), cx);
                this.list_runtimes(ListFor::Background, window, cx);
            });
        })
        .detach();
    }

    /// Makes the controls for the sessions this one starts show `defaults`,
    /// the session's choice, once it differs from the one they last had,
    /// with the changes still on their way on top. Until then a change the
    /// daemon took stays shown: its answer doesn't carry the choice, and
    /// the session's event may come after it. `None` leaves them out: the
    /// daemon hasn't said yet.
    pub(crate) fn sync_started(
        &mut self,
        defaults: Option<&StartedSessionDefaults>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .changes
            .sync_started(defaults, self.started_source.as_ref())
        {
            self.reshow(window, cx);
        }
    }

    /// Sends a change once those it waits for are answered, unless it shows
    /// nothing new. Until the daemon answers, the controls show it.
    fn request(&mut self, change: Change, window: &mut Window, cx: &mut Context<'_, Self>) {
        debug_assert!(
            !matches!(change, Change::Own(OptionChange::Model(_))),
            "a model goes as Change::Model, which Session::switch_to cleared"
        );
        let allowed = match Whose::of(&change) {
            Whose::Session => self.allowed,
            Whose::Children => self.panel_availability(),
        };
        if allowed == Availability::Disabled {
            return;
        }
        if let (None, Change::Own(change)) = (&self.session, &change) {
            cx.emit(SettingsEvent::Configure(change.clone()));
            return;
        }
        // The daemon can't take back a switch it was sent: one picked
        // while the turn runs waits here for its end.
        if let (Change::Model(switch), Turn::UnderWay) = (&change, self.turn) {
            if self.changes.queue(switch.clone()) {
                self.show_catalog(window, cx);
                self.say_if_settled(cx);
            }
            return;
        }
        // While a switch waits, a level picked is the new model's, which
        // goes once the daemon took the switch; none goes to the model
        // before it.
        if let Change::Own(OptionChange::Reasoning(level)) = &change {
            if self.changes.switch_target().is_some() {
                let takes = self
                    .switch_levels()
                    .is_some_and(|(levels, _)| levels.contains(level));
                if takes && self.changes.choose_effort(*level) {
                    cx.notify();
                }
                return;
            }
        }
        if self.changes.push(change) {
            self.reshow(window, cx);
            self.send_changes(window, cx);
        }
    }

    /// Sends the changes that wait for no answer.
    fn send_changes(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        while let Some(change) = self.changes.next() {
            self.send(change, window, cx);
            // A switch on its way can disable the list.
            self.show_catalog(window, cx);
        }
    }

    /// Sends `change`, and those that waited for it once the daemon answers.
    fn send(&self, change: Change, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let whose = Whose::of(&change);
        let daemon = self.daemon.clone();
        let mode = self.changes.mode();
        let name = setting_name(&change).to_owned();
        let model = match &change {
            Change::Model(switch) => Some(switch.model().clone()),
            Change::Own(_)
            | Change::Started(_)
            | Change::Inherit
            | Change::RuntimeOptions { .. } => None,
        };
        cx.spawn_in(window, async move |this, cx| {
            // A change to the sessions it starts is answered with the
            // session's own options, which a change of theirs may have
            // moved on from by now. What the panel shows stays until the
            // session's event brings the choice.
            let result = match change {
                Change::Own(change) => daemon
                    .set_option(&session, change)
                    .await
                    .map(Some)
                    .map_err(Unswitched::from),
                Change::Model(switch) => switch.send(&daemon, &session, mode).await.map(Some),
                Change::Inherit => daemon
                    .inherit_started_sessions(&session)
                    .await
                    .map(|()| None)
                    .map_err(Unswitched::from),
                Change::Started(change) => daemon
                    .set_started_session_default(&session, change)
                    .await
                    .map(|_| None)
                    .map_err(Unswitched::from),
                Change::RuntimeOptions { options, .. } => daemon
                    .set_runtime_options(&session, options)
                    .await
                    .map(Some)
                    .map_err(Unswitched::from),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(options) => {
                        this.changes.answered(whose, Answer::Took);
                        if let Some(options) = &options {
                            this.changes.sync(Some(options));
                        }
                        this.reshow(window, cx);
                        cx.emit(SettingsEvent::Changed(options));
                    }
                    Err(Unswitched { error, left_in }) => {
                        // What the daemon still has shows again.
                        this.changes.answered(whose, Answer::Refused);
                        this.reshow(window, cx);
                        let left = left_in.map_or_else(String::new, |mode| {
                            format!(". The session may still be in {}.", mode.label())
                        });
                        cx.emit(SettingsEvent::Failed {
                            message: format!("Couldn't change {name}: {error}{left}"),
                            // The transcript doesn't say which mode it's in.
                            switch: (model.filter(|_| left_in.is_none()))
                                .and_then(|to| RefusedSwitch::of(&error, to)),
                        });
                    }
                }
                this.send_changes(window, cx);
            });
        })
        .detach();
    }

    /// Opens the panel, on the session's own model. Reads the runtimes
    /// again in the background, as Antigravity's models can arrive after a
    /// session opens or another refreshes them.
    fn open_panel(&mut self, place: Place, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.open.is_some() {
            return;
        }
        self.open = Some(place);
        if self.runtimes_task.is_some() {
            self.picker_queued = true;
        } else if self.runtimes != RuntimeList::Unsupported {
            self.list_runtimes(ListFor::PickerOpen, window, cx);
        }
        if let (Scope::Lead, Some(config)) = (self.scope, &self.config) {
            (config.settings).update(cx, |settings, cx| settings.read_leads(&config.machine, cx));
        }
        if self.picking != Picking::Own {
            self.set_picking(Picking::Own, window, cx);
        }
        self.focus_search(window, cx);
        if let Some(picker) = &self.models {
            let list = picker.list.clone();
            // A drag the panel closed during never dropped.
            let searching = list.update(cx, |list, cx| {
                list.delegate_mut().end_drag(window, cx);
                !list.delegate().query.is_empty()
            });
            // Folds made in another picker may have moved its rows.
            if !searching {
                select_checked(&list, window, cx);
            }
        }
        cx.notify();
    }

    fn close_panel(&mut self, cx: &mut Context<'_, Self>) {
        if self.open.take().is_some() {
            cx.notify();
        }
    }

    /// The permission mode menu, for the left of the composer footer.
    pub(crate) fn render_mode(
        this: &Entity<Self>,
        fit: FooterFit,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let settings = this.read(cx);
        let availability = settings.allowed;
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
                .map(|modes| mode_menu(modes, availability, fixed, &weak, fit, window, cx)),
        )
    }

    /// What the panel button doesn't show in words: `whole` where a part of
    /// it is cut short, and `fast`, which is an icon there.
    pub(crate) fn panel_tooltip(
        &self,
        whole: &SharedString,
        fast: Option<&'static str>,
    ) -> Option<SharedString> {
        match (self.name_cut.get() || self.level_cut.get(), fast) {
            (true, Some(fast)) => Some(format!("{whole} · {fast}").into()),
            (true, None) => Some(whole.clone()),
            (false, fast) => fast.map(SharedString::from),
        }
    }

    /// The button that names the model and opens the settings panel, for the
    /// right of the composer footer. Nothing until the session's options
    /// arrive.
    pub(crate) fn render_panel_button(
        this: &Entity<Self>,
        fit: FooterFit,
        window: &Window,
        cx: &App,
    ) -> Option<impl IntoElement> {
        let settings = this.read(cx);
        let options = settings.shown.clone()?;
        // An open session's switch may hand off, which takes a while: the
        // button names the model it runs until then. A draft's goes at once.
        let named = match settings.scope {
            Scope::Session => settings.changes.named().unwrap_or_else(|| options.clone()),
            Scope::Draft | Scope::Lead => options.clone(),
        };
        let runtime = (settings.runtime().external()).map(|runtime| previews::label(runtime, cx));
        let (name, reasoning) = panel_label(
            runtime.as_deref(),
            settings.model_label(&named),
            &named,
            &settings.engine,
        );
        let queued = settings.queued_chip(this, Place::Composer, window, cx);
        let whole = panel_name(&name, reasoning.as_ref());
        let fast = (options.fast_mode() == Some(true)).then_some("Fast mode");
        let tooltip = settings.panel_tooltip(&whole, fast);
        let name = settings.name_cut.watch(name);
        // A word space gives way with the level, unlike a fixed margin.
        let reasoning = reasoning.map(|level| settings.level_cut.watch(format!(" {level}").into()));
        let compact = fit == FooterFit::Compact;
        let mark = (!compact)
            .then(|| button_mark(named.model().current(), &settings.provider_entries(), cx));
        let trigger = Button::new("config-panel")
            .custom(ghost_on_secondary(cx))
            .with_size(CHROME)
            .flex_shrink_1()
            .min_w_0()
            .touch_area(window)
            .when(fast.is_some(), |this| this.icon(Lucide::Zap))
            .when_some(tooltip, Button::tooltip)
            .accessibility_label(whole)
            .child(panel_button_label(mark, name, reasoning, fit, cx))
            .pl_1p5()
            .when(compact, gpui_kit::Styled::pl_0p5)
            .pr_1()
            .disabled(settings.allowed == Availability::Disabled);
        let popover = Self::panel_popover(this, Place::Composer, trigger, window, cx)?;
        Some(h_flex().min_w_0().gap_1().children(queued).child(popover))
    }

    /// The panel on a channel's row in Settings, opened by `trigger`, with
    /// the chip of a switch queued for the turn's end beside it. Nothing
    /// until the session's options arrive, if it has a session.
    pub(crate) fn render_in_settings(
        this: &Entity<Self>,
        trigger: Button,
        window: &Window,
        cx: &App,
    ) -> Option<impl IntoElement> {
        let settings = this.read(cx);
        let queued = settings.queued_chip(this, Place::Settings, window, cx);
        let trigger = trigger.disabled(settings.allowed == Availability::Disabled);
        let popover = Self::panel_popover(this, Place::Settings, trigger, window, cx)?;
        // The chip goes before the button, or under it where both don't fit,
        // each in a row at least as tall as the setting's label.
        let row = || h_flex().min_h(LIST_ROW).min_w_0();
        Some(
            h_flex()
                .min_w_0()
                .flex_row_reverse()
                .flex_wrap()
                .gap_x(space::PART)
                .child(row().child(popover))
                .children(queued.map(|chip| row().child(chip))),
        )
    }

    /// The model the session runs on, as the panel's button names it, once
    /// the session has options.
    pub(crate) fn model_name(&self) -> Option<SharedString> {
        let named = self.changes.named()?;
        let name = self.model_label(&named);
        Some(name.map_or_else(
            || named.model().current().to_string().into(),
            |name| name.to_owned().into(),
        ))
    }

    /// The session's options as the controls show them.
    pub(crate) fn options(&self) -> Option<&SessionOptions> {
        self.shown.as_ref()
    }

    /// Makes `change`, as a pick of it in the panel does.
    pub(crate) fn pick(
        &mut self,
        change: OptionChange,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match change {
            OptionChange::Model(model) => cx.emit(SettingsEvent::Switch(model)),
            change => self.request(Change::Own(change), window, cx),
        }
    }

    /// Whether the daemon has yet to answer a switch of the model.
    pub(crate) fn is_switching(&self) -> bool {
        self.changes.switching_to().is_some()
    }

    fn drawn(&self, place: Place) -> &Drawn {
        match place {
            Place::Composer => &self.composer,
            Place::Settings => &self.in_settings,
        }
    }

    /// The chip of the switch queued for the turn's end, if one is, naming
    /// the level the new model will run at.
    fn queued_chip(
        &self,
        this: &Entity<Self>,
        place: Place,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let model = self.changes.queued()?;
        let name = self.switch_name(model, cx);
        let name = match self.switch_levels() {
            Some((_, Some(level))) => format!("{name} · {}", level.label()),
            _ => name,
        };
        Some(queued_chip(name, place, this, window, cx))
    }

    /// What the panel opened from `place` shows besides the list.
    fn panel(&self, place: Place, cx: &App) -> Panel {
        Panel {
            started: self
                .started_controls()
                .map(|started| (self.started_view(started, cx), self.picking)),
            // Settings shows it under its channel.
            reach: match place {
                Place::Composer => self.reach.clone(),
                Place::Settings => Reach::Session,
            },
            place,
            kind: self.kind,
            applies: self.started_applies(),
            availability: self.panel_availability(),
            band: self.band(),
            sets_own_reasoning: self.engine.unavailable(Capability::ModelSettings).is_some(),
            runtime_options: self.options_view(),
            room: Rc::clone(&self.drawn(place).room),
            focus: self.panel_focus.clone(),
        }
    }

    /// The panel, which `trigger` opens at `place`.
    fn panel_popover(
        this: &Entity<Self>,
        place: Place,
        trigger: Button,
        window: &Window,
        cx: &App,
    ) -> Option<impl IntoElement> {
        let settings = this.read(cx);
        let options = settings.shown.clone();
        let panel = settings.panel(place, cx);
        let room = Rc::clone(&panel.room);
        let is_open = settings.open == Some(place);
        let (id, anchor) = match place {
            Place::Composer => ("settings-panel", Anchor::BottomRight),
            Place::Settings => ("channel-settings-panel", room.opens_from(window)),
        };
        let list = settings.models.as_ref()?.list.clone();
        let weak = this.downgrade();
        let open = weak.clone();
        // Kit's popover has no motion of its own: the panel draws its own
        // surface, to rise into place with it.
        let popover = Popover::new(id)
            .anchor(anchor)
            .appearance(false)
            .open(is_open)
            .on_open_change(move |is_open, window, cx| {
                let _ = open.update(cx, |this, cx| {
                    if *is_open {
                        this.open_panel(place, window, cx);
                    } else {
                        this.close_panel(cx);
                    }
                });
            })
            .track_focus(&list.focus_handle(cx))
            // The footer's one control that gives way in a narrow pane,
            // as far as the composer lets it: the reasoning level first.
            .trigger_style(StyleRefinement::default().min_w_0())
            .trigger(trigger)
            .content(move |_, window, cx| {
                let surface = div().popover_style(cx).p(PANEL_INSET).child(render_panel(
                    &list,
                    options.as_ref(),
                    &panel,
                    &weak,
                    window,
                    cx,
                ));
                motion::enter("settings-panel-enter", surface, cx)
            });
        Some(
            h_flex()
                .min_w_0()
                .child(popover)
                // Kit's popover gives the keyboard back to what has it
                // now, before it says that it opens.
                .when(!is_open, leave_field_on_press)
                .on_prepaint(move |bounds, window, _| room.button_drawn(bounds, window)),
        )
    }
}

/// Whether a name was last drawn cut short, which its button's tooltip then
/// gives whole.
#[derive(Clone, Default)]
struct Cut(Rc<Cell<bool>>);

impl Cut {
    fn get(&self) -> bool {
        self.0.get()
    }

    /// Draws `name`, which gives way when space is tight, and draws again
    /// when it starts or stops being cut.
    fn watch(&self, name: SharedString) -> Div {
        let cut = Rc::clone(&self.0);
        let text = StyledText::new(name.clone());
        let drawn = text.layout().clone();
        div()
            .min_w_0()
            .truncate()
            .child(text)
            .on_prepaint(move |_, window, _| {
                // The text as laid out, with an ellipsis where it is cut.
                let is_cut = drawn.text() != name.as_ref();
                if cut.replace(is_cut) != is_cut {
                    window.request_animation_frame();
                }
            })
    }
}

/// The accessible name and tooltip use one color, so keep the separator.
fn panel_name(name: &SharedString, reasoning: Option<&SharedString>) -> SharedString {
    reasoning.map_or_else(|| name.clone(), |level| format!("{name} · {level}").into())
}

/// Give the model name priority over the level.
fn panel_button_label(
    mark: Option<impl IntoElement>,
    name: Div,
    reasoning: Option<Div>,
    fit: FooterFit,
    cx: &App,
) -> impl IntoElement {
    // Round the name's share of the shrink to zero until the level is gone.
    const GIVES_WAY_FIRST: f32 = 1e9;
    h_flex()
        // The mark and its gap, so the caret never slides over the mark.
        .min_w(rems(1.))
        .children(mark)
        .child(
            name.text_right()
                .id("config-panel-name")
                .test_support()
                .font_weight(gpui_kit::FontWeight::MEDIUM),
        )
        .children(reasoning.map(|level| {
            level
                .text_right()
                .flex_shrink(GIVES_WAY_FIRST)
                .text_color(cx.theme().muted_foreground)
        }))
        .child(footer_caret(fit, cx))
}

fn footer_caret(fit: FooterFit, cx: &App) -> Div {
    // The narrowest Side chat has 34px for a name. The two half gaps
    // give back 4px so even a wider font can show “ink…”.
    let gap = if fit == FooterFit::Compact {
        space::PART / 2.
    } else {
        space::PART
    };
    div()
        .flex_shrink_0()
        .ml(gap)
        .child(Caret::new(CHROME).text_color(cx.theme().muted_foreground))
}

/// Mark the provider of the model the button names, not a queued switch.
fn button_mark(model: &ModelRef, providers: &[ProviderEntry], cx: &App) -> impl IntoElement {
    let mark = provider_mark(model.provider(), providers);
    div()
        .id(SharedString::from(format!(
            "config-panel-mark-{}",
            mark.map_or("none", Mark::name)
        )))
        .test_support()
        .flex_shrink_0()
        .mr(space::PART)
        .text_color(cx.theme().muted_foreground)
        .child(logos::provider_icon(mark).xsmall())
}

/// The chip naming the switch to `name` queued for the turn's end: a click
/// clears it, as picking the model in effect does.
fn queued_chip(
    name: String,
    place: Place,
    settings: &Entity<SessionSettings>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let cut = &settings.read(cx).drawn(place).queued_cut;
    let weak = settings.downgrade();
    let id = match place {
        Place::Composer => "config-queued",
        Place::Settings => "channel-config-queued",
    };
    Button::new(id)
        .custom(ghost_on_secondary(cx))
        .with_size(CHROME)
        .flex_shrink_1()
        // Its name gives way, not its X.
        .min_w(rems(2.25))
        .touch_area(window)
        .accessibility_label(format!("Cancel the switch to {name}"))
        .child(
            h_flex()
                .min_w_0()
                .gap_1()
                .child(cut.watch(format!("→ {name}").into()))
                .child(Icon::new(Lucide::X).xsmall().flex_shrink_0()),
        )
        .when(cut.get(), |this| this.tooltip(name))
        .on_click(move |_, window, cx| {
            let _ = weak.update(cx, |this, cx| this.unqueue(window, cx));
        })
        .into_any_element()
}

/// The panel button's label in two: `model`, after `runtime`, the name of
/// the runtime when it isn't rho's, which a narrow footer cuts short, then
/// the muted reasoning level. With neither name, the reasoning level
/// alone, or "Settings".
fn panel_label(
    runtime: Option<&str>,
    model: Option<&str>,
    options: &SessionOptions,
    engine: &Engine,
) -> (SharedString, Option<SharedString>) {
    let name: Vec<&str> = runtime.into_iter().chain(model).collect();
    match (name.is_empty(), reasoning_label(options, engine)) {
        (true, None) => ("Settings".into(), None),
        (true, Some(reasoning)) => (reasoning.into(), None),
        (false, reasoning) => (name.join(" · ").into(), reasoning.map(SharedString::from)),
    }
}

/// "Claude Opus 5.5 · High": the model as the options label it, then the
/// reasoning level, when the options name either. A runtime that sets its
/// own reasoning leaves it out ([`reasoning_label`]). Fast mode is the panel
/// button's icon instead.
pub(crate) fn model_summary(options: &SessionOptions, engine: &Engine) -> Option<SharedString> {
    let model = options.model().current_choice().map(ModelChoice::label);
    let parts: Vec<&str> = model
        .into_iter()
        .chain(reasoning_label(options, engine))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · ").into())
}

/// The reasoning level the options name, unless the runtime sets its own,
/// as Claude Code and Antigravity do.
fn reasoning_label(options: &SessionOptions, engine: &Engine) -> Option<&'static str> {
    options
        .reasoning()
        .filter(|_| engine.unavailable(Capability::ModelSettings).is_none())
        .map(|reasoning| reasoning.current().label())
}

/// A change the controls send: to the session's own settings, a switch
/// of its model, to what the sessions it starts open with, or to the
/// options of its agent.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Change {
    /// Any but the model, which [`Self::Model`] switches.
    Own(OptionChange),
    Model(ModelSwitch),
    Started(StartedSessionChange),
    Inherit,
    /// Every option of the session's agent, the one changed, by the
    /// agent's `name`, among them: an option left out goes back to the
    /// agent's default.
    RuntimeOptions {
        options: BTreeMap<String, String>,
        name: String,
    },
}

/// What `change` changes, for the message that says the daemon refused it.
fn setting_name(change: &Change) -> &str {
    match change {
        Change::RuntimeOptions { name, .. } => name,
        Change::Own(OptionChange::PermissionMode(_)) => "mode",
        Change::Own(OptionChange::Model(_)) | Change::Model(_) => "model",
        Change::Own(OptionChange::Reasoning(_)) => "reasoning",
        Change::Own(OptionChange::FastMode(_)) => "fast mode",
        Change::Inherit => "the child sessions' override",
        Change::Started(StartedSessionChange::PermissionMode(_)) => "the child sessions' mode",
        Change::Started(StartedSessionChange::Model { .. }) => "the child sessions' model",
        Change::Started(StartedSessionChange::Reasoning(_)) => "the child sessions' reasoning",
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
/// 18rem, less than the panel's 22rem list, so one opened from the panel
/// stays inside it: a press outside the panel closes the panel before the
/// menu's item takes the click. The menu stays on a button disabled while
/// it is open: taking the menu away then would drop it before it hands
/// the keyboard back.
fn choice_menu(
    button: Button,
    availability: Availability,
    anchor: Anchor,
    choices: Vec<MenuChoice>,
    settings: &WeakEntity<SessionSettings>,
) -> impl IntoElement {
    let settings = settings.clone();
    button
        .disabled(availability == Availability::Disabled)
        .dropdown_menu_with_anchor(anchor, move |menu, window, _| {
            let menu = menus::fit_within(menu, rems(18.), window);
            choices.iter().fold(menu, |menu, choice| {
                let settings = settings.clone();
                let change = choice.change.clone();
                menu.item(
                    menus::choice(choice.label.clone())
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

/// A button naming the current permission mode, opening a menu of the
/// others; with `fixed`, why the session can't switch, a button that only
/// says so.
fn mode_menu(
    modes: &Choices<PermissionMode>,
    availability: Availability,
    fixed: Option<SharedString>,
    settings: &WeakEntity<SessionSettings>,
    fit: FooterFit,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let current = modes.current();
    let name = current.label();
    let disabled = fixed.is_some();
    let labeled = fit == FooterFit::Labeled;
    let button = Button::new("config-mode")
        .accessibility_label(format!("Mode, {name}"))
        .custom(ghost_on_secondary(cx))
        .with_size(CHROME)
        .touch_area(window)
        .disabled(disabled)
        .px_0()
        .when(labeled, gpui_kit::Styled::px_1)
        .child(
            h_flex()
                .child(Icon::new(Lucide::Shield).with_size(CHROME))
                .when(labeled, |row| row.child(div().ml(space::PART).child(name)))
                .when(!disabled, |row| row.child(footer_caret(fit, cx))),
        );
    let button = if labeled {
        button.when_some(fixed, Button::tooltip)
    } else {
        button.tooltip(match fixed {
            Some(why) => format!("{name}: {why}").into(),
            None => SharedString::from(name),
        })
    };
    if disabled {
        return button.into_any_element();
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
    choice_menu(button, availability, Anchor::BottomLeft, choices, settings).into_any_element()
}

fn new_model_picker(
    catalog: Catalog,
    window: &mut Window,
    cx: &mut Context<'_, SessionSettings>,
) -> ModelPicker {
    let delegate = ModelList::new(catalog, cx.weak_entity(), window, cx);
    let list = cx.new(|cx| ListState::new(delegate, window, cx).searchable(true));
    select_checked(&list, window, cx);
    let subscription = cx.subscribe_in(
        &list,
        window,
        |this: &mut SessionSettings, list, event: &ListEvent, window, cx| match event {
            ListEvent::Confirm(ix) => {
                if list.update(cx, |list, cx| list.delegate().toggle_at(*ix, cx)) {
                    return;
                }
                if let Some(runtime) = list.read(cx).delegate().install_at(*ix) {
                    this.install(runtime, cx);
                    return;
                }
                if let Some(runtime) = list.read(cx).delegate().sign_in_at(*ix) {
                    this.sign_in(runtime, window, cx);
                    return;
                }
                let Some(pick) = list.read(cx).delegate().pick_at(*ix) else {
                    return;
                };
                match pick {
                    Pick::Model(model) => {
                        this.close_panel(cx);
                        cx.emit(SettingsEvent::Switch(model));
                    }
                    Pick::Runtime { runtime, model } => {
                        this.close_panel(cx);
                        cx.emit(SettingsEvent::Runtime { runtime, model });
                    }
                    // The panel stays open on the tab, which names the
                    // choice.
                    Pick::Started { runtime, model } => this.request(
                        Change::Started(StartedSessionChange::Model { runtime, model }),
                        window,
                        cx,
                    ),
                }
            }
            ListEvent::Cancel => this.close_panel(cx),
            ListEvent::Select(_) => {}
        },
    );
    let shown = list.clone();
    let groups = cx.observe_global_in::<ModelGroups>(window, move |_, window, cx| {
        shown.update(cx, |list, cx| {
            list.delegate_mut().show(window, cx);
            cx.notify();
        });
    });
    ModelPicker {
        list,
        _subscription: subscription,
        _groups: groups,
    }
}

/// Lists `catalog` in place of the picker's, if it differs, searched again
/// for what was typed. Keep the highlighted model across runtime updates;
/// otherwise return the keyboard to the choice in effect. A search
/// that leaves that choice out keeps its own first match. A row that
/// installs keeps the keyboard while it shows, and never leaves it on the
/// model that takes its place; from its buttons, the search takes it.
fn set_catalog(
    list: &Entity<ListState<ModelList>>,
    catalog: Catalog,
    window: &mut Window,
    cx: &mut App,
) {
    let shown = list.read(cx);
    let before = shown.delegate().install_row();
    let selected = before.is_some() && shown.selected_index() == before;
    let on_button = shown.delegate().install_focused(window, cx);
    let model = shown
        .selected_index()
        .and_then(|ix| shown.delegate().model_to_keep(ix, &catalog));
    let changed = list.update(cx, |list, cx| {
        list.delegate_mut().set_catalog(catalog, window, cx)
    });
    if !changed {
        return;
    }
    if selected || on_button {
        let Some(row) = list.read(cx).delegate().install_row() else {
            select_checked(list, window, cx);
            if on_button {
                list.update(cx, |list, cx| list.focus(window, cx));
            }
            return;
        };
        list.update(cx, |list, cx| {
            if on_button {
                list.delegate().keep_install_focus(window, cx);
            }
            // Why it failed goes in over the row, and may push it out.
            if before != Some(row) {
                list.scroll_to_item(row, ScrollStrategy::Nearest, window, cx);
            }
            if selected {
                list.set_selected_index(Some(row), window, cx);
                cx.notify();
            }
        });
        if selected {
            return;
        }
    }
    let delegate = list.read(cx).delegate();
    if let Some(row) = model.as_ref().and_then(|pick| delegate.row_for(pick)) {
        list.update(cx, |list, cx| {
            list.set_selected_index(Some(row), window, cx);
            cx.notify();
        });
    } else if delegate.query.is_empty() || delegate.checked_row().is_some() {
        select_checked(list, window, cx);
    }
}

/// Moves the keyboard selection to the choice in effect, so arrows start
/// from there.
fn select_checked(list: &Entity<ListState<ModelList>>, window: &mut Window, cx: &mut App) {
    list.update(cx, |list, cx| {
        let row = list.delegate().checked_row();
        list.set_selected_index(row, window, cx);
        cx.notify();
    });
}
