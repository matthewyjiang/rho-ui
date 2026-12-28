//! Settings, opened with Ctrl+, or the gear at the bottom of the sidebar, in a
//! dialog over the window. Built from GPUI Kit's `Settings` component: pages
//! on the left with a search, groups of items on the right. Each change
//! applies at once and is saved. rho-ui's own settings come first, kept in
//! its settings file: Appearance, whose themes are in [`appearance`] and
//! [`theme_picker`], Notifications, the Machines page in [`machines`],
//! which also syncs settings between machines, the user's own panels, in
//! [`panels`], and the forges of each machine in [`source_control`].
//! Then come rho's own: each machine's sign-ins to providers, in
//! [`providers`], the worktrees it added for sessions, in [`worktrees`], a
//! page per category its daemon describes, saved in that machine's
//! `config.toml`: see [`rho`], the MCP servers and hooks its
//! configuration sets up, in [`configured`], its triggers, in
//! [`triggers`], its agent plugins, which
//! [`plugins`] manages, the skills its sessions find, in [`skills`], the
//! user's global instructions and prompt templates, in [`prompts`], and the
//! agents its sessions load, in [`agents`].
//! [`about`] shows the versions of rho-ui and of Rho on each machine, and
//! [`experimental`] switches the previews rho-ui offers.

mod about;
mod agents;
mod appearance;
mod bot;
mod configured;
mod controls;
mod custom_themes;
mod detailed;
mod exit;
mod experimental;
mod file_dialog;
mod in_browser;
mod machines;
mod model_picker;
mod narrow;
mod navigation;
use navigation::{Destination, Section};
mod panels;
mod plugins;
mod prompts;
mod providers;
mod rho;
mod settle;
mod shared_setup;
mod skills;
mod source_control;
mod theme_picker;
mod triggers;
mod worktrees;

pub(crate) use bot::rename_bot;

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    dialog::DialogEntrance,
    group_box::GroupBoxVariant,
    h_flex,
    input::{Escape, InputState},
    menu::PopupMenuItem,
    radio::{Radio, RadioGroup},
    select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState},
    setting::{
        RenderOptions, SettingField, SettingItem, SettingPage, SettingSection, SettingsState,
    },
    ActiveTheme as _, Disableable as _, Icon, IconName, Side, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rems, size, Anchor, App, AppContext as _, Context, Div, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString, Size,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription, WeakEntity,
    Window,
};

use crate::design::space;
use crate::keys::main_modifier;
use crate::{
    auths::Auths,
    bot::Bots,
    configured::Configured,
    confirm::holding,
    forge::Forges,
    machines::{unreachable_note, MachineId, MachineStatus, Machines, Place},
    menus::DropdownMenu as _,
    missing_hooks::{self, OpenHooksFile},
    projects::Projects,
    rho_install::Installs,
    rho_settings::RhoSettings,
    session_view::SessionView,
    settings::{
        font_families, update, Notifications, SendKey, Settings, SmoothScroll, Streaming, UiScale,
        DEFAULT_CODE_FONT, DEFAULT_UI_FONT, SYSTEM_FONT,
    },
    sidebar::SidebarView,
    triggers::Triggers,
    updates::{UpdateRho, Updates},
    window_fit::Room,
    workspaces::Workspaces,
    worktrees::Worktrees,
};
use agents::AgentsFields;
use bot::BotFields;
pub(crate) use configured::ask_to_trust_hooks;
use configured::{ConfiguredFields, Reveal};
#[cfg(test)]
pub(crate) use machines::{graph_element_id, graph_link_element_id, GraphItem};
use machines::{MachineFields, SyncFields};
pub(crate) use machines::{MachinesView, Places};
use narrow::{Front, Narrow};
use panels::PanelsFields;
#[cfg(test)]
pub(crate) use providers::wizard;
use providers::ProvidersFields;
use rho::RhoFields;
use shared_setup::SharedSetupFields;
use skills::SkillsFields;
pub(crate) use source_control::AddForge;
use source_control::SourceControlFields;
use triggers::TriggersFields;
use worktrees::WorktreesFields;

/// How much of the window the dialog takes in each direction, so a large
/// window gets a large dialog: 900 x 600 px in the default 1200 x 800 window.
const VIEWPORT_SHARE: f32 = 0.75;
/// The smallest dialog, in rems so it follows the UI scale: 832 x 384 px at
/// 100%. GPUI Kit gives an item's label up to 3/5 of its row, so the width
/// also has to leave the controls ([`CONTROL_REMS`]) their 2/5. Kit's dialog
/// still shrinks below this to fit a smaller window.
const MIN_WIDTH_REMS: f32 = 52.;
const MIN_HEIGHT_REMS: f32 = 24.;
/// The widest dialog, 1024 px at 100%: wider only spreads each label further
/// from its control.
const MAX_WIDTH_REMS: f32 = 64.;
/// The page list on the panel's left: room for "Source control" beside
/// its icon and submenu caret.
const PAGES_REMS: f32 = 12.;
/// The border Kit's dialog draws inside its width, on each side.
#[expect(
    clippy::disallowed_methods,
    reason = "border_1's one pixel, whatever the text size"
)]
const DIALOG_BORDER: Pixels = px(1.);
/// Every control's width, so they line up in one column.
const CONTROL_REMS: f32 = 14.;
/// Room on the right of the page title for the dialog's close button.
const CLOSE_ROOM_REMS: f32 = 3.;

/// Where Settings opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Start {
    FirstPage,
    /// The switch that trusts projects' hooks, on MCP & hooks.
    HookTrust,
    /// The bot, on whichever machine it lives.
    Bot,
    /// A hooks file with something wrong in it, on MCP & hooks.
    HooksFile(OpenHooksFile),
    /// The page to add a machine, on Machines.
    AddMachine,
    /// Add forge… on Source control, over the page.
    AddForge(AddForge),
}

/// Opens settings at `start`, unless a dialog is already open. The dialog
/// owns the view: Escape, its close button, or a click outside drops it, and
/// the keyboard goes back where it was. The dialog has no title or padding:
/// the panel fills it, and the page title heads it. `app` holds what the
/// pages read of each machine.
pub(crate) fn open(mut app: AppState, start: Start, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    app.installs.update(cx, Installs::check_bridges);
    match &start {
        Start::AddForge(asked) => app.machine = Some(asked.machine.clone()),
        Start::HooksFile(asked) => {
            app.machine = Some(asked.machine.clone());
            // A project's file: that project, whichever is on screen.
            let home = app.workspaces.read(cx).home(&asked.machine);
            if let Some(root) = missing_hooks::project_of(&asked.path, home.as_deref()) {
                app.project = Some(Place::new(asked.machine.clone(), root.to_path_buf()));
            }
        }
        Start::Bot | Start::FirstPage | Start::HookTrust | Start::AddMachine => {}
    }
    let view = cx.new(|cx| {
        let mut view = SettingsView::new(app, window, cx);
        match &start {
            Start::HookTrust => view.reveal_hooks(Reveal::Trust, cx),
            Start::HooksFile(asked) => view.reveal_hooks(Reveal::File(asked.path.clone()), cx),
            Start::AddMachine => view.start_add_machine(cx),
            Start::Bot => {
                view.bot.list();
                view.start_on(BOT_PAGE, cx);
            }
            Start::AddForge(_) => view.start_on(SOURCE_CONTROL_PAGE, cx),
            Start::FirstPage => {}
        }
        view
    });
    let shown = view.clone();
    crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
        let view = view.clone();
        let dialog = dialog
            .entrance(DialogEntrance::Fade)
            .centered()
            .w(dialog_size(window, cx).width + DIALOG_BORDER * 2.)
            .p_0();
        holding(dialog, move || view.clone())
    });
    if Room::of(window) == Room::Page {
        // Kit would open it in the search box, which raises a phone's keyboard.
        shown.update(cx, |view, cx| view.focus_view(window, cx));
    }
    if let Start::AddForge(asked) = start {
        shown.update(cx, |view, cx| view.add_forge(&asked.host, window, cx));
    }
}

/// The dialog's size in `window`, inside its border: [`VIEWPORT_SHARE`] of
/// the window, within the rem bounds above, and no wider than Kit's dialog
/// lets it be, the window's frame less the dialog's margin on each side.
/// Kit rebuilds the dialog every frame, so it follows a resize. In a narrow
/// window it takes that much of the height too.
pub(super) fn dialog_size(window: &Window, cx: &App) -> Size<Pixels> {
    let rem = window.rem_size();
    let viewport = window.viewport_size();
    let frame = gpui_kit::component::window_paddings(window);
    let margins = cx.theme().spacing_tokens().lg * 2.;
    let room = viewport.width - frame.left - frame.right - margins;
    let width = (viewport.width * VIEWPORT_SHARE).clamp(rem * MIN_WIDTH_REMS, rem * MAX_WIDTH_REMS);
    let inside = |length: Pixels| (length - DIALOG_BORDER * 2.).max(Pixels::ZERO);
    let height = match Room::of(window) {
        Room::Sides => (viewport.height * VIEWPORT_SHARE).max(rem * MIN_HEIGHT_REMS),
        Room::Page => inside(viewport.height - frame.top - frame.bottom - margins),
    };
    size(inside(width.min(room)), height)
}

/// What Settings reads of each machine, from the app.
pub(crate) struct AppState {
    pub(crate) machines: Entity<Machines>,
    /// rho's own settings on each machine.
    pub(crate) rho_settings: Entity<RhoSettings>,
    /// The auth profiles each machine's rho can sign in to.
    pub(crate) auths: Entity<Auths>,
    /// The worktrees each machine's rho added for sessions.
    pub(crate) worktrees: Entity<Worktrees>,
    /// Each machine's triggers.
    pub(crate) triggers: Entity<Triggers>,
    /// Each machine's bot.
    pub(crate) bots: Entity<Bots>,
    /// The MCP servers and hooks each machine's rho configures.
    pub(crate) configured: Entity<Configured>,
    /// The machine of the session or draft on screen, which shows first.
    pub(crate) machine: Option<MachineId>,
    /// The project of the session or draft on screen, whose MCP servers
    /// and hooks show first.
    pub(crate) project: Option<Place>,
    /// The session on screen, in `project`, whose MCP mark says how it
    /// sees each server, which MCP & hooks shows until rho says how
    /// sessions saw each.
    pub(crate) session: Option<Entity<SessionView>>,
    /// The user's projects, to read MCP servers and hooks for.
    pub(crate) projects: Entity<Projects>,
    /// The listed sessions, whose titles name their worktrees.
    pub(crate) sidebar: Entity<SidebarView>,
    /// Each machine's home folder, which paths show as `~`.
    pub(crate) workspaces: Entity<Workspaces>,
    /// Each machine's forges.
    pub(crate) forges: Entity<Forges>,
    /// Each machine's rho, for About: installing and updating.
    pub(crate) installs: Entity<Installs>,
    /// rho-ui's and every Rho's updates, for About.
    pub(crate) updates: Entity<Updates>,
    /// Starts a session, as Agents' New agent… does.
    pub(crate) new_session: agents::NewSession,
    /// Opens a listed session, as a trigger's row does.
    pub(crate) open_session: triggers::OpenSession,
    /// Opens a session of a machine's bot: its private chat, or the one that
    /// answers in a channel.
    pub(crate) open_bot: bot::OpenBot,
}

/// One choice in a font Select.
#[derive(Clone)]
struct Choice {
    value: SharedString,
    title: SharedString,
}

impl Choice {
    fn new(value: SharedString, title: SharedString) -> Self {
        Self { value, title }
    }
}

impl SelectItem for Choice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &SharedString {
        &self.value
    }

    /// Each row draws its name in its own font, as a preview. The trigger
    /// keeps the UI font, so a symbol font's name stays readable there.
    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().font_family(self.value.clone()).child(self.title())
    }
}

type FontSelect = Entity<SelectState<SearchableVec<Choice>>>;

/// Which font a picker sets.
#[derive(Clone, Copy)]
enum FontRole {
    Ui,
    Code,
}

impl FontRole {
    fn current(self, settings: &Settings) -> &SharedString {
        match self {
            FontRole::Ui => &settings.ui_font,
            FontRole::Code => &settings.code_font,
        }
    }

    /// The picker's element ID.
    fn element_id(self) -> &'static str {
        match self {
            FontRole::Ui => "setting-ui-font",
            FontRole::Code => "setting-code-font",
        }
    }

    fn default_family(self) -> &'static str {
        match self {
            FontRole::Ui => DEFAULT_UI_FONT,
            FontRole::Code => DEFAULT_CODE_FONT,
        }
    }
}

/// The settings panel inside the dialog [`open`] shows.
struct SettingsView {
    panel: Entity<SettingsState>,
    narrow: Narrow,
    ui_font: FontSelect,
    code_font: FontSelect,
    /// Every machine, which the machine-scoped pages pick from.
    machine_list: Entity<Machines>,
    /// The machine every one of those pages shows.
    picked: PickedMachine,
    machines: MachineFields,
    panels: PanelsFields,
    rho: RhoFields,
    source_control: SourceControlFields,
    providers: ProvidersFields,
    worktrees: WorktreesFields,
    triggers: TriggersFields,
    bot: BotFields,
    configured: ConfiguredFields,
    agents: AgentsFields,
    skills: SkillsFields,
    sync: SyncFields,
    shared_setup: SharedSetupFields,
    /// Each machine's rho, for About.
    installs: Entity<Installs>,
    /// rho-ui's and every Rho's updates, for About.
    updates: Entity<Updates>,
    _subscriptions: [Subscription; 5],
}

impl SettingsView {
    fn new(app: AppState, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let trigger_fields = TriggersFields::new(&app, cx);
        let AppState {
            machines,
            rho_settings,
            auths,
            worktrees,
            triggers: _,
            bots,
            configured,
            machine,
            project,
            session,
            projects,
            sidebar,
            workspaces,
            forges,
            installs,
            updates,
            new_session,
            open_session: _,
            open_bot,
        } = app;
        let picked = PickedMachine(machine.unwrap_or_else(MachineId::local));
        let installs_subscription = cx.observe(&installs, |_, _, cx| cx.notify());
        let updates_subscription = cx.observe(&updates, |_, _, cx| cx.notify());
        let fonts: Vec<Choice> = font_families(cx)
            .into_iter()
            .map(|name| {
                let name = SharedString::from(name);
                let title = font_title(&name);
                Choice::new(name, title)
            })
            .collect();
        let (ui_font, ui_subscription) = font_select(FontRole::Ui, fonts.clone(), window, cx);
        let (code_font, code_subscription) = font_select(FontRole::Code, fonts, window, cx);
        let agents = AgentsFields::new(&configured, &rho_settings, new_session, window, cx);
        let panel = cx.new(|cx| SettingsState::new(window, cx));
        let panel_subscription = cx.observe_in(&panel, window, |this, _, window, cx| {
            this.panel_changed(window, cx);
        });
        let mut view = Self {
            panel: panel.clone(),
            narrow: Narrow::new(window, cx),
            ui_font,
            code_font,
            agents,
            skills: SkillsFields::default(),
            panels: PanelsFields::new(cx),
            machines: MachineFields::new(
                &rho_settings,
                &machines,
                &sidebar,
                &workspaces,
                window,
                cx,
            ),
            bot: BotFields::new(
                bots,
                &sidebar,
                &projects,
                &workspaces,
                &machines,
                open_bot,
                cx,
            ),
            configured: ConfiguredFields::new(
                &machines, configured, project, session, projects, workspaces, cx,
            ),
            triggers: trigger_fields,
            source_control: SourceControlFields::new(&machines, forges, cx),
            sync: SyncFields::new(&machines, &rho_settings, &auths, cx),
            shared_setup: SharedSetupFields::new(&machines, &rho_settings, cx),
            providers: ProvidersFields::new(&machines, auths, &panel, cx),
            worktrees: WorktreesFields::new(&machines, worktrees, sidebar, window, cx),
            rho: RhoFields::new(&machines, rho_settings, window, cx),
            machine_list: machines,
            picked,
            installs,
            updates,
            _subscriptions: [
                ui_subscription,
                code_subscription,
                installs_subscription,
                updates_subscription,
                panel_subscription,
            ],
        };
        view.sync_machine_fields(window, cx);
        view.sync_rho_controls(window, cx);
        view.sync_agent_pickers(window, cx);
        view.read_machine(&view.machine(cx), cx);
        view
    }

    /// The machine the pages show.
    fn machine(&self, cx: &App) -> MachineId {
        self.picked.shown(self.machine_list.read(cx))
    }

    /// Shows `machine` on every page about one, read afresh.
    fn pick_machine(&mut self, machine: MachineId, cx: &mut Context<'_, Self>) {
        self.read_machine(&machine, cx);
        self.worktrees.clear_ticks();
        self.picked = PickedMachine(machine);
        cx.notify();
    }

    /// Reads what the pages show of `machine` afresh.
    fn read_machine(&self, machine: &MachineId, cx: &mut App) {
        self.providers
            .auths
            .update(cx, |auths, cx| auths.refresh(machine, cx));
        self.source_control.read_afresh(machine, cx);
        self.worktrees.check(machine, cx);
        self.configured.read(machine, cx);
    }

    fn select(&self, role: FontRole) -> &FontSelect {
        match role {
            FontRole::Ui => &self.ui_font,
            FontRole::Code => &self.code_font,
        }
    }

    /// The font picker for `role`, with a reset to its default.
    fn font_item(&self, role: FontRole, title: &'static str) -> SettingItem {
        let select = self.select(role).clone();
        let reset_select = select.clone();
        SettingItem::new(
            title,
            SettingField::render(move |options, window, cx| {
                Select::new(&select)
                    .id(role.element_id())
                    .placeholder(format!(
                        "{} (unavailable)",
                        font_title(role.current(cx.global::<Settings>()))
                    ))
                    .search_placeholder("Search fonts")
                    .with_size(options.size())
                    .accessibility_label(title)
                    .w(rems(CONTROL_REMS))
                    .max_w_full()
                    .menu_width(narrow::menu_width(20., window))
            })
            .on_reset(
                move |cx| role.current(cx.global::<Settings>()) != role.default_family(),
                move |window, cx| {
                    let family = SharedString::from(role.default_family());
                    set_font(role, family.clone(), cx);
                    reset_select.update(cx, |state, cx| {
                        state.set_selected_value(&family, window, cx);
                    });
                },
            ),
        )
    }
}

/// What a picker calls the font `family`. Only macOS offers or saves its
/// system font by GPUI's name, but a browser reads that Mac's settings too.
fn font_title(family: &SharedString) -> SharedString {
    if family == SYSTEM_FONT {
        "System (SF Pro)".into()
    } else {
        family.clone()
    }
}

/// A searchable Select over every installed font, showing `role`'s font.
fn font_select(
    role: FontRole,
    fonts: Vec<Choice>,
    window: &mut Window,
    cx: &mut Context<'_, SettingsView>,
) -> (FontSelect, Subscription) {
    let current = role.current(cx.global::<Settings>()).clone();
    let selected = fonts
        .iter()
        .position(|font| font.value() == &current)
        .map(|ix| gpui_kit::component::IndexPath::default().row(ix));
    let state = cx.new(|cx| {
        SelectState::new(SearchableVec::new(fonts), selected, window, cx).searchable(true)
    });
    let subscription = cx.subscribe_in(
        &state,
        window,
        move |_, _, event: &SelectEvent<SearchableVec<Choice>>, _, cx| {
            if let SelectEvent::Confirm(Some(family)) = event {
                set_font(role, family.clone(), cx);
            }
        },
    );
    (state, subscription)
}

/// Every page's title: large, with room for the dialog's close button.
fn page_header() -> StyleRefinement {
    StyleRefinement::default()
        .border_b_0()
        .pr(rems(CLOSE_ROOM_REMS))
        .pb_0()
        .text_xl()
        .font_weight(FontWeight::SEMIBOLD)
}

/// The machine every page that differs by machine shows: the one picked,
/// while it is still on the list, else this one. One for them all, so what
/// is signed out, removed or reset is on the machine last picked, whichever
/// page that was on.
struct PickedMachine(MachineId);

impl PickedMachine {
    fn shown(&self, machines: &Machines) -> MachineId {
        if machines.get(&self.0).is_some() {
            self.0.clone()
        } else {
            MachineId::local()
        }
    }
}

/// The picker of the machine the pages show, among `machines`, set to
/// `shown`.
fn machine_picker(
    machines: &Machines,
    shown: &MachineId,
    view: WeakEntity<SettingsView>,
) -> impl Fn(&mut Window, &mut App) -> Div {
    let dropdown = MachineDropdown::new("Machine", machines, shown, move |machine, window, cx| {
        let _ = view.update(cx, |this, cx| {
            this.pick_machine(machine, cx);
            this.focus_view(window, cx);
        });
    });
    picker_row(dropdown)
}

/// `dropdown` in a page's header; its choice alone where there is no other.
fn picker_row(dropdown: MachineDropdown) -> impl Fn(&mut Window, &mut App) -> Div {
    move |_, cx| {
        let row = h_flex().min_w_0().gap(space::SIBLING);
        let row = if dropdown.choices.len() > 1 || dropdown.all.is_some() {
            // Beside other tools in a narrow window, its label gives way.
            let button = dropdown.render_button(&RenderOptions::new(), None);
            row.child(div().min_w_0().child(button))
        } else {
            row.text_sm()
                .text_color(cx.theme().foreground)
                .child(dropdown.icon.clone().small())
                .child(div().min_w_0().truncate().child(dropdown.label.clone()))
        };
        h_flex().min_w_0().gap(space::SIBLING).flex_wrap().child(
            div()
                .id("settings-scope")
                .test_support()
                .aria_label(dropdown.label.clone())
                .min_w_0()
                .child(row),
        )
    }
}

/// What the Rho page calls the machines that sync, together.
const ALL_MACHINES: &str = "All machines";

/// The target in a page header, or one side of the Machines sync row.
struct MachineDropdown {
    id: SharedString,
    /// Its accessible name: the title, then the machine shown.
    name: SharedString,
    choices: Vec<(MachineId, SharedString, Icon)>,
    shown: MachineId,
    label: SharedString,
    icon: Icon,
    pick: Pick,
    /// The choice of all machines, above them.
    all: Option<AllMachines>,
}

/// What a [`MachineDropdown`] that offers all machines does with that choice.
struct AllMachines {
    shown: bool,
    pick: PickAll,
}

/// What a [`MachineDropdown`] does with the choice of all machines.
type PickAll = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a [`MachineDropdown`] does with the machine chosen.
type Pick = Rc<dyn Fn(MachineId, &mut Window, &mut App)>;

impl MachineDropdown {
    fn new(
        title: &'static str,
        machines: &Machines,
        shown: &MachineId,
        pick: impl Fn(MachineId, &mut Window, &mut App) + 'static,
    ) -> Self {
        let choices = machines
            .iter()
            .map(|machine| {
                let icon = Icon::new(machine.icon);
                (machine.id.clone(), machine.label.clone(), icon)
            })
            .collect();
        let label = machines.label(shown);
        Self {
            id: format!("machine-picker-{}", title.to_lowercase()).into(),
            name: format!("{title}: {label}").into(),
            choices,
            shown: shown.clone(),
            label,
            icon: Icon::new(machines.icon(shown)),
            pick: Rc::new(pick),
            all: None,
        }
    }

    /// Offers `all` machines above each one.
    fn with_all(mut self, all: AllMachines) -> Self {
        if all.shown {
            self.label = ALL_MACHINES.into();
            self.name = format!("Machine: {ALL_MACHINES}").into();
            self.icon = Icon::new(Lucide::Server);
        }
        self.all = Some(all);
        self
    }

    /// Offers only `machines`.
    fn among(mut self, machines: &[MachineId]) -> Self {
        self.choices
            .retain(|(machine, _, _)| machines.contains(machine));
        self
    }

    /// The button, sized and enabled as `options` say.
    fn button(&self, options: &RenderOptions) -> impl IntoElement {
        self.render_button(options, Some(rems(CONTROL_REMS)))
    }
    fn render_button(
        &self,
        options: &RenderOptions,
        width: Option<gpui_kit::Rems>,
    ) -> impl IntoElement {
        let (choices, shown, pick) = (
            self.choices.clone(),
            self.shown.clone(),
            Rc::clone(&self.pick),
        );
        let all = self.all.as_ref();
        let all = all.map(|all| (all.shown, Rc::clone(&all.pick)));
        let shows_one = all.as_ref().is_none_or(|(shown, _)| !shown);
        Button::new(self.id.clone())
            .outline()
            .with_size(options.size())
            .disabled(options.is_disabled())
            // At a large text size a phone's row is narrower than a control.
            .map(|button| match width {
                Some(width) => button.w(width).max_w_full(),
                None => button.max_w(rems(CONTROL_REMS)),
            })
            .tooltip(self.name.clone())
            .justify_between()
            // One child, so the caret alone goes to the end; a long label
            // ends in "…", as Kit's does.
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .child(self.icon.clone().small().flex_shrink_0())
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(self.label.clone()),
                    ),
            )
            .accessibility_label(self.name.clone())
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let menu = menu.scrollable(true).check_side(Side::Right);
                let menu = match all.clone() {
                    None => menu,
                    Some((shown, pick)) => menu.item(
                        PopupMenuItem::new(ALL_MACHINES)
                            .icon(Lucide::Server)
                            .checked(shown)
                            .on_click(move |_, window, cx| pick(window, cx)),
                    ),
                };
                choices.iter().fold(menu, |menu, (machine, label, icon)| {
                    let (machine, pick) = (machine.clone(), Rc::clone(&pick));
                    menu.item(
                        PopupMenuItem::new(label.clone())
                            .icon(icon.clone())
                            .checked(shows_one && machine == shown)
                            .on_click(move |_, window, cx| pick(machine.clone(), window, cx)),
                    )
                })
            })
    }
}

/// `field`, whose box `state` shows `saved` again on Escape if it holds
/// something else; with nothing half typed, Escape goes on to close
/// Settings.
fn reverting(
    state: &Entity<InputState>,
    saved: impl Fn(&mut App) -> SharedString + 'static,
    field: impl IntoElement,
) -> Div {
    let state = state.clone();
    div()
        .on_action(move |_: &Escape, window, cx| {
            let saved = saved(cx);
            if state.read(cx).value() == saved {
                cx.propagate();
            } else {
                state.update(cx, |state, cx| state.set_value(saved, window, cx));
            }
        })
        .child(field)
}

/// How a value reads: muted when it stands in for one not known yet.
#[derive(Clone, Copy)]
enum Tone {
    Plain,
    Muted,
}

impl Tone {
    fn color(self, cx: &App) -> Hsla {
        match self {
            Tone::Plain => cx.theme().foreground,
            Tone::Muted => cx.theme().muted_foreground,
        }
    }

    /// `text` as a value reads.
    fn text(self, text: impl Into<SharedString>, cx: &App) -> Div {
        div()
            .text_sm()
            .text_color(self.color(cx))
            .child(text.into())
    }
}

/// A value to read, not change.
fn value(text: impl Into<SharedString>, tone: Tone) -> SettingField<SharedString> {
    let text = text.into();
    SettingField::render(move |_, _, cx| tone.text(text.clone(), cx))
}

/// Why `machine`'s daemon can't be asked yet ([`unreachable_note`]), with
/// what updates its Rho where that is older than rho-ui; `None` once it is
/// connected. One still connecting has its settings yet to be read.
fn unreachable_section(machines: &Machines, machine: &MachineId) -> Option<Section> {
    let why = unreachable_note(machines, machine)?;
    let status = |why| SettingItem::new("Status", value(why, Tone::Muted));
    Some(match machines.status(machine) {
        None | Some(MachineStatus::Connecting) => Section::new().item(status(why)).reading(),
        Some(MachineStatus::OlderRho) => {
            Section::new().item(outdated_item("machine-too-old", why, machine))
        }
        Some(_) => Section::new().item(status(why)),
    })
}

/// The quiet line `text`, element `id`, which says Rho on `machine` is too
/// old, with what updates it.
fn outdated_item(id: impl Into<SharedString>, text: String, machine: &MachineId) -> SettingItem {
    let (id, machine) = (id.into(), machine.clone());
    SettingItem::render(move |_, _, cx| {
        h_flex()
            .id(id.clone())
            .test_support()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap_3()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            // Wraps, so what updates it keeps its room: beside it, or below
            // where that leaves the text too little.
            .child(div().flex_1().min_w(rems(12.)).child(text.clone()))
            .child(UpdateRho::new(&id, &machine))
    })
    .keywords(["Status"])
}

/// How a row's status reads.
#[derive(Clone, Copy)]
enum Mark {
    /// As it should be.
    On,
    /// Done as the user asked, such as signed in.
    Good,
    /// Off, idle, or not the user's concern.
    Off,
    /// Needs the user before it runs.
    Warn,
    /// Broken.
    Bad,
}

impl Mark {
    fn icon(self) -> Option<IconName> {
        match self {
            Self::Warn => Some(IconName::TriangleAlert),
            Self::Bad => Some(IconName::CircleX),
            Self::On | Self::Good | Self::Off => None,
        }
    }

    fn color(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Self::On => theme.foreground,
            Self::Good => theme.success,
            Self::Off => theme.muted_foreground,
            Self::Warn => theme.warning,
            Self::Bad => theme.danger,
        }
    }
}

/// A row's status, `text` as `mark` reads, flagged with its icon. `id`
/// finds it in tests, which read it as `label`.
fn status_field(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    mark: Mark,
    text: impl Into<SharedString>,
) -> SettingField<SharedString> {
    let (id, label, text) = (id.into(), label.into(), text.into());
    SettingField::render(move |_, _, cx| {
        status_mark(id.clone(), label.clone(), mark, text.clone(), cx)
    })
}

/// [`status_field`]'s content, for a field that shows more beside it.
fn status_mark(
    id: SharedString,
    label: impl Into<SharedString>,
    mark: Mark,
    text: impl Into<SharedString>,
    cx: &App,
) -> impl IntoElement {
    let color = mark.color(cx);
    h_flex()
        .id(id)
        .test_support()
        .aria_label(label.into())
        .min_w_0()
        .gap(space::PART)
        .text_sm()
        .text_color(color)
        .when_some(mark.icon(), |this, icon| {
            this.child(Icon::new(icon).small().flex_shrink_0().text_color(color))
        })
        .child(div().min_w_0().truncate().child(text.into()))
}

/// A row that only `says` something, as of a list with nothing in it.
fn nothing(says: impl Into<SharedString>) -> SettingItem {
    SettingItem::new(says, value("", Tone::Muted))
}

/// `item`, with `description` under its title if there is one. Kit gives
/// even an empty description a line, which sets the title off its control.
fn described(item: SettingItem, description: Option<String>) -> SettingItem {
    match description {
        Some(description) => item.description(description),
        None => item,
    }
}

fn set_font(role: FontRole, family: SharedString, cx: &mut App) {
    update(cx, |settings| match role {
        FontRole::Ui => settings.ui_font = family,
        FontRole::Code => settings.code_font = family,
    });
}

impl SettingsView {
    /// The Appearance page: the mode and themes, the scale, the fonts, whether
    /// scrolling glides, and which Enter sends.
    fn appearance_page(&self, front: Front, cx: &App) -> SettingPage {
        let scales: Vec<(SharedString, SharedString)> = UiScale::CHOICES
            .into_iter()
            .map(|scale| {
                let percent = SharedString::from(scale.percent().to_string());
                (percent, format!("{}%", scale.percent()).into())
            })
            .collect();
        let page = "Appearance";
        SettingPage::new(page)
            .icon(IconName::Palette)
            .default_open(true)
            .resettable(true)
            .header_style(&page_header())
            .group(front.group(page, [appearance::theme_item(cx)]))
            .group(
                front.group(
                    page,
                    [
                        SettingItem::render(|_, _, _| {
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Typography")
                        }),
                        SettingItem::new(
                            "UI scale",
                            SettingField::dropdown(
                                scales,
                                |cx: &App| {
                                    cx.global::<Settings>()
                                        .ui_scale
                                        .percent()
                                        .to_string()
                                        .into()
                                },
                                |percent: SharedString, cx: &mut App| {
                                    if let Some(scale) =
                                        percent.parse().ok().and_then(UiScale::from_percent)
                                    {
                                        update(cx, |settings| settings.ui_scale = scale);
                                    }
                                },
                            )
                            .default_value(UiScale::default().percent().to_string())
                            .w(rems(CONTROL_REMS))
                            .max_w_full()
                            .justify_between(),
                        )
                        .keywords(["zoom", "size", "magnification"]),
                        self.font_item(FontRole::Ui, "UI font").keywords([
                            "interface",
                            "typeface",
                            &cx.global::<Settings>().ui_font,
                        ]),
                        self.font_item(FontRole::Code, "Code font").keywords([
                            "monospace",
                            "typeface",
                            &cx.global::<Settings>().code_font,
                        ]),
                    ],
                ),
            )
            .group(front.group(
                page,
                [
                    streaming_item(cx),
                    scrolling_item(),
                    send_key_item(),
                    turn_ticks_item(),
                ],
            ))
            .group(
                // Unboxed: the item draws its own box, titled with buttons.
                front
                    .group(page, [custom_themes::item(cx)])
                    .variant(GroupBoxVariant::Normal),
            )
    }
}

/// The switch for the transcript's rail of turns.
fn turn_ticks_item() -> SettingItem {
    SettingItem::new(
        "Turn ticks",
        SettingField::switch(
            |cx: &App| cx.global::<Settings>().turn_ticks,
            |shown: bool, cx: &mut App| update(cx, |settings| settings.turn_ticks = shown),
        )
        .default_value(true),
    )
}

fn streaming_item(cx: &App) -> SettingItem {
    let title = "Output streaming";
    let item = SettingItem::new(
        title,
        SettingField::render(move |_, window, cx| {
            let settings = cx.global::<Settings>();
            // During a shortcut override, either the temporary choice or
            // the saved one can be picked to make it permanent and active.
            let selected =
                (settings.streaming() == settings.streaming).then_some(settings.streaming);
            crate::segmented::group(
                "output-streaming",
                title,
                Streaming::CHOICES.map(|mode| {
                    crate::segmented::item(
                        format!("stream-{}", mode.label()),
                        mode.label(),
                        (Some(mode), selected),
                        Some(
                            move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                                update(cx, |settings| settings.save_streaming(mode));
                            },
                        ),
                        window,
                        cx,
                    )
                    .flex_grow(1.)
                }),
            )
            .w(rems(CONTROL_REMS))
            .max_w_full()
        })
        .on_reset(
            |cx| {
                let settings = cx.global::<Settings>();
                settings.streaming != Streaming::default()
                    || settings.streaming() != settings.streaming
            },
            |_, cx| update(cx, |settings| settings.save_streaming(Streaming::default())),
        ),
    )
    .keywords([
        "assistant",
        "reasoning",
        "live",
        "paragraph",
        "off",
        "alt+s",
    ]);
    let settings = cx.global::<Settings>();
    if settings.streaming() == settings.streaming {
        item
    } else {
        item.description(format!(
            "{} temporarily · {} saved",
            settings.streaming().label(),
            settings.streaming.label()
        ))
    }
}

fn scrolling_item() -> SettingItem {
    let title = "Smooth scrolling";
    SettingItem::new(
        title,
        SettingField::render(move |_, window, cx| {
            let current = cx.global::<Settings>().smooth_scroll;
            crate::segmented::group(
                "smooth-scroll",
                title,
                SmoothScroll::CHOICES.map(|choice| {
                    crate::segmented::item(
                        format!("scroll-{}", choice.name()),
                        choice.label(),
                        (choice, current),
                        Some(
                            move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                                update(cx, |settings| settings.smooth_scroll = choice);
                            },
                        ),
                        window,
                        cx,
                    )
                    .flex_1()
                }),
            )
            .w(rems(CONTROL_REMS))
            .max_w_full()
        })
        .on_reset(
            |cx| cx.global::<Settings>().smooth_scroll != SmoothScroll::default(),
            |_, cx| {
                update(cx, |settings| {
                    settings.smooth_scroll = SmoothScroll::default();
                });
            },
        ),
    )
    .keywords(["reduced motion", "animation", "wheel", "system"])
}

fn send_key_item() -> SettingItem {
    let title = "Send with";
    SettingItem::new(
        title,
        SettingField::render(move |_, window, cx| {
            let current = cx.global::<Settings>().send_key;
            crate::segmented::group(
                "send-key",
                title,
                SendKey::CHOICES.map(|choice| {
                    crate::segmented::item(
                        format!("send-{}", choice.name()),
                        choice.label(cx),
                        (choice, current),
                        Some(
                            move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                                update(cx, |settings| settings.send_key = choice);
                            },
                        ),
                        window,
                        cx,
                    )
                    .flex_1()
                }),
            )
            .w(rems(CONTROL_REMS))
            .max_w_full()
        })
        .on_reset(
            |cx| cx.global::<Settings>().send_key != SendKey::default(),
            |_, cx| {
                update(cx, |settings| settings.send_key = SendKey::default());
            },
        ),
    )
    .keywords([
        "composer", "enter", "newline", "new line", "keyboard", "shortcut",
    ])
}

fn notifications_page(front: Front, cx: &App) -> SettingPage {
    let choices = Notifications::CHOICES;
    let field = SettingField::render(move |options, _, cx| {
        let current = cx.global::<Settings>().notifications;
        RadioGroup::vertical("desktop-notifications")
            .children(choices.map(|choice| {
                Radio::new(choice.name())
                    .accessibility_label(format!("Desktop notifications: {}", choice.label()))
                    .with_size(options.size())
                    .label(choice.label())
            }))
            .selected_index(choices.iter().position(|choice| *choice == current))
            .on_change(move |index, _, cx| {
                update(cx, |settings| settings.notifications = choices[*index]);
            })
            .w(rems(CONTROL_REMS))
            .max_w_full()
    })
    .on_reset(
        |cx| cx.global::<Settings>().notifications != Notifications::default(),
        |_, cx| {
            update(cx, |settings| {
                settings.notifications = Notifications::default();
            });
        },
    );
    let choice = SettingItem::new("Desktop notifications", field)
        .description("When Rho UI is in the background")
        .keywords(
            choices
                .map(Notifications::label)
                .into_iter()
                .chain(["alerts", "mute"]),
        );
    let page = "Notifications";
    SettingPage::new(page)
        .icon(Lucide::Bell)
        .header_style(&page_header())
        .group(front.group(page, in_browser::items(choice, cx)))
}

/// How many pages the App group has, before those of By machine.
const APP_PAGES: usize = 6;
const MACHINE_PAGES: usize = 4;
/// Without Bot's.
const EXTENSION_PAGES: usize = 6;
// Where these pages are among those `render` lists: SettingsState indexes
// pages in declaration order, including hidden pages.
const MACHINES_PAGE: usize = 2;
const EXPERIMENTAL_PAGE: usize = APP_PAGES - 1;
const RHO_PAGE: usize = APP_PAGES;
const PROVIDERS_PAGE: usize = APP_PAGES + 1;
const SOURCE_CONTROL_PAGE: usize = APP_PAGES + 2;
const WORKTREES_PAGE: usize = APP_PAGES + 3;
/// Last, after those that are always there.
const BOT_PAGE: usize = APP_PAGES + MACHINE_PAGES + EXTENSION_PAGES;

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let front = self.front(window);
        let appearance = front.page(self.appearance_page(front, cx));
        let notifications = front.page(notifications_page(front, cx));
        let machines = front.page(Self::machines_page(front, cx));
        let panels = self.panels_page(cx);
        let source_control = self.source_control_page(cx);
        let providers = self.providers_page(window, cx);
        let worktrees = self.worktrees_page(cx);
        let rho = self.rho_page(window, cx);
        let configured = self.configured_page(cx);
        let triggers = self.triggers_page(cx);
        let plugins = self.plugins_page(cx);
        let skills = self.skills_page(cx);
        let prompts = self.prompts_page(cx);
        let agents = self.agents_page(cx);
        let bot = self.bot_page(cx);
        let about = about::about_page(&self.machine_list, &self.installs, &self.updates, cx);
        let experimental = self.experimental_page(front, cx);
        let app: [_; APP_PAGES] = [
            appearance,
            notifications,
            machines,
            panels.finish(front, &self.panel, None),
            about.finish(front, &self.panel, None),
            experimental,
        ];
        let by_machine: [_; MACHINE_PAGES] = [rho, providers, source_control, worktrees];
        let extensions: [_; EXTENSION_PAGES] =
            [configured, triggers, plugins, skills, prompts, agents];
        let first_extension = app.len() + by_machine.len();
        self.keep_hooks_revealed(first_extension, cx);
        self.keep_box_in_view(window, cx);
        let panel = self.panel.read(cx);
        let (selected, query) = (panel.selected_index().page_ix, panel.query(cx));
        // `first` is where the first of `pages` is among all of them.
        let finish = |first: usize, pages: Vec<Destination>| -> Vec<SettingPage> {
            (first..)
                .zip(pages)
                .map(|(ix, page)| {
                    page.finish(front, &self.panel, (ix == selected).then_some(&query))
                })
                .collect()
        };
        let by_machine = finish(app.len(), by_machine.into());
        // Last, as it comes with the first machine that can keep a bot,
        // which would move the pages after it.
        let extensions = extensions.into_iter().chain(bot).collect();
        let extensions = finish(first_extension, extensions);
        let theme = cx.theme();
        // The page list is tinted, and rounded where it meets the dialog's
        // corners, since the dialog has no padding to keep it inside.
        let pages = StyleRefinement::default()
            .bg(theme.tokens.sidebar)
            // Kit makes the selected page's name medium, with no style for the
            // others alone, so the whole list is; the search box is set back
            // to normal below.
            .font_weight(FontWeight::MEDIUM);
        let search = StyleRefinement::default().font_weight(FontWeight::NORMAL);
        let view = div()
            .id("settings-view")
            // Kit exposes focus on SettingsState but has no Find action for Settings.
            .on_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    if key.key == "f"
                        && main_modifier(key.modifiers, cx)
                        && !key.modifiers.alt
                        && !key.modifiers.shift
                    {
                        this.find(window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .test_support()
            .h(dialog_size(window, cx).height)
            .min_h_0()
            .child(
                front
                    .panel(pages, search, window, cx)
                    .state(&self.panel)
                    .with_group_variant(GroupBoxVariant::Fill)
                    .section(SettingSection::new("App").pages(app))
                    .section(SettingSection::new("By machine").pages(by_machine))
                    .section(SettingSection::new("Extensions").pages(extensions)),
            );
        self.narrowed(view, front, cx)
    }
}
