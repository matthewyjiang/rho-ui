//! The Machines page. A toolbar picks the view of the machines, adds a
//! machine or pairs a device, and keeps what is rarer in its Advanced menu:
//! linking two, adding one by address, and copying settings. Under it,
//! that view, the list in [`list`] or the graph in [`graph`], fills the
//! page until something is selected; then an inspector opens beside the
//! list, or below the graph, on what [`Inspected`]
//! says: a machine's settings and paired devices
//! ([`inspector`], [`devices`]) and its MCP server ([`mcp`]), a client of
//! that server and the machines it reaches, a link between two machines
//! and what each may do on the other ([`link_inspector`]), the form to add
//! one ([`add`]), or copying settings between two machines ([`sync`]). Adding a machine
//! connects to it at once; removing one drops its sessions from the
//! sidebar, and they stay on the machine. Which view the page shows is
//! remembered across runs ([`MachinesView`]); the graph shows once a
//! machine's Rho links machines.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{ObservedElement, TestSupportExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    group_box::GroupBoxVariant,
    h_flex,
    input::{InputEvent, InputState},
    menu::PopupMenuItem,
    scroll::ScrollableElement as _,
    setting::{SelectIndex, SettingItem, SettingPage},
    v_flex, ActiveTheme as _, Icon, Sizable as _, Size as ButtonSize,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, rems, size, Anchor, AnyElement, App, AppContext as _, BorrowAppContext as _,
    ClickEvent, Context, Div, Entity, FontWeight, Global, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Pixels, Rems, ScrollHandle, SharedString, Size, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
};
use rho_ui_core::{server::wire::LinkedAsk, KeyThere};
use rho_ui_widgets::graph::{GraphModel, GraphState};

use self::add::AddFields;
use self::bridge::BridgeFields;
use self::devices::DeviceFields;
use self::link_inspector::GrantPickers;
use self::links::LinkFields;
use self::mcp::McpFields;
use self::setup::SetupFields;
use super::{update, SettingsView, CONTROL_REMS, MIN_HEIGHT_REMS};
use crate::{
    design::space,
    keys::in_page,
    machines::{
        self, tell_key_stays, MachineId, Machines, PageServer, Reach, RemoteMachine, Unused,
        DEFAULT_REMOTE_RHO,
    },
    menus::DropdownMenu as _,
    rho_settings::RhoSettings,
    segmented,
    settings::Settings,
    sidebar::SidebarView,
    store::{Key, StateDb},
    workspaces::Workspaces,
};

#[cfg(test)]
pub(crate) use self::graph::{
    element_id as graph_element_id, link_element_id as graph_link_element_id, Item as GraphItem,
};
pub(crate) use self::places::Places;
pub(super) use self::sync::SyncFields;

mod add;
mod bridge;
mod devices;
mod graph;
mod inspector;
mod join;
mod link_dialog;
mod link_inspector;
mod linked;
mod links;
mod list;
mod mcp;
mod places;
mod removal;
mod rename;
mod rho;
mod rows;
mod setup;
mod spread;
mod sync;

/// The page's own state: what the inspector shows, the graph's state, this
/// machine's name and clone folder, the machine being added, each remote
/// machine's fields, each machine's devices, links and MCP server, and the
/// link inspector's pickers. This machine's name and
/// clone folder apply as typed, and follow the settings when another
/// window changes them, as the view does when another window picks the
/// other.
pub(super) struct MachineFields {
    inspected: Option<Inspected>,
    graph: Entity<GraphState<graph::Item>>,
    filter: Entity<InputState>,
    local_name: Entity<InputState>,
    local_clone_folder: Entity<InputState>,
    add: AddFields,
    setup: SetupFields,
    remote: Vec<RemoteFields>,
    devices: DeviceFields,
    links: LinkFields,
    mcp: McpFields,
    pickers: GrantPickers,
    /// The graph's view, with the inspector below it.
    view_scroll: ScrollHandle,
    reveal: bool,
    _subscriptions: [Subscription; 7],
}

/// How the Machines page shows the machines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    /// A row for each, under one another.
    List,
    /// A node for each, with this machine in the middle.
    Graph,
}

/// The view the Machines page shows, under [`Key::MachinesView`] as `list`
/// or `graph` once the user picks one. Until then, the graph once a
/// machine's Rho links machines; the list always while none does.
pub(crate) struct MachinesView {
    picked: Option<View>,
    db: StateDb,
}

impl Global for MachinesView {}

impl View {
    /// What the state database keeps it as.
    fn key(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Graph => "graph",
        }
    }
}

impl MachinesView {
    /// Loads the saved view.
    pub(crate) fn load(db: &StateDb) -> Self {
        let saved = db.get(Key::MachinesView);
        let picked = [View::List, View::Graph]
            .into_iter()
            .find(|view| saved.as_deref() == Some(view.key()));
        Self {
            picked,
            db: db.clone(),
        }
    }

    /// The view shown: the list alone until a machine's Rho in `links`
    /// links machines, then the one picked, the graph by default.
    fn get(links: &LinkFields, cx: &App) -> View {
        if !links.any_links_machines(cx) {
            return View::List;
        }
        cx.try_global::<Self>()
            .and_then(|this| this.picked)
            .unwrap_or(View::Graph)
    }

    /// Shows `view`, and saves it.
    fn set(view: View, cx: &mut App) {
        cx.update_global(|this: &mut Self, _| {
            this.picked = Some(view);
            this.db.set(Key::MachinesView, view.key());
        });
    }
}

/// What the inspector shows, once something is selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Inspected {
    /// A machine's settings, until it leaves them.
    Machine(MachineId),
    /// A machine linked with one in Rho UI, which Rho UI doesn't have.
    Peer(rho_ui_core::DaemonId),
    /// The link between two machines, by its ends in the graph's order.
    Link([graph::Item; 2]),
    /// The form to add a machine.
    AddMachine,
    /// Setting up a machine just added.
    SetUp(MachineId),
    /// Copying settings between two machines.
    Sync,
    /// The client that last called a machine's MCP server with a token, by
    /// the machine and the token's name.
    Client(MachineId, String),
    /// A machine's MCP server, as its clients past the most the graph
    /// shows are selected.
    Clients(MachineId),
}

impl Inspected {
    fn machine(&self) -> Option<&MachineId> {
        match self {
            Self::Machine(id) | Self::Client(id, _) | Self::Clients(id) => Some(id),
            Self::Peer(_) | Self::Link(_) | Self::AddMachine | Self::SetUp(_) | Self::Sync => None,
        }
    }
}

/// One remote machine's fields. Its name shows the host while empty and
/// applies as typed, as does its clone folder; its ssh host, its `rho`
/// program or its bridge's address applies on Enter or when it loses the
/// keyboard, as a change reconnects to the machine.
struct RemoteFields {
    id: MachineId,
    name: Entity<InputState>,
    clone_folder: Entity<InputState>,
    reached: Reached,
    _subscriptions: Vec<Subscription>,
}

/// The fields of how a remote machine is reached.
enum Reached {
    Ssh {
        host: Entity<InputState>,
        /// Why the host typed can't be one, until another is.
        host_problem: Option<SharedString>,
        rho: Entity<InputState>,
    },
    Bridge(Box<BridgeFields>),
}

/// The page's title.
const TITLE: &str = "Machines";

/// What a settings search finds the page by, beside its title: Kit matches
/// its one item by these alone. The inspector's row titles, and the
/// toolbar's tools, with what they were called before.
const KEYWORDS: [&str; 38] = [
    "Graph",
    "Link",
    "Link machines",
    "Unlink",
    "Most permissive mode",
    "Folders",
    "This machine",
    Field::Name.title(),
    "Icon",
    "Reached over",
    "ssh",
    Field::Host.title(),
    "Bridge",
    Field::Rho.title(),
    Field::Address.title(),
    "Token",
    "Rho",
    Field::CloneFolder.title(),
    "Add machine",
    "Add by address",
    "Pairing code",
    "Pairing string",
    "Remove machine",
    "Advanced",
    "Copy settings",
    "Sync settings",
    "From",
    "To",
    "Differences",
    "Revert",
    "Devices",
    "Pair device",
    "Unpair",
    "Revoke everywhere",
    "Remove from all machines",
    "Accept devices vouched for by linked machines",
    "MCP server",
    "Webhooks",
];

/// What an empty clone folder means, on any machine.
const DEFAULT_CLONE_FOLDER: &str = "$RHO_HOME/projects";

/// At the minimum dialog height, four 56px rows fit below the toolbar.
const VISIBLE_ROWS: usize = 4;

/// The narrowest the inspector gets beside the view, 336 pixels: a
/// control, 4.25 rems for its label and 0.75 between them, inside its
/// box's 1 rem padding either side.
const INSPECTOR_LEAST: Rems = rems(CONTROL_REMS + 7.);

/// What an inspector's title line leaves free at its end for Hide, about
/// 47 px wide (measured in the UI tests' shots), and a gap.
const HIDE_ROOM: Rems = rems(3.5);

/// Beside the view, between the dialog's sides, 224 pixels, as measured:
/// the page list and the page's padding ([`PAGE_PADDING`]) either side.
/// The graph's UI test fails when it drifts.
const BESIDE_VIEW: Rems = rems(14.);

/// Around the view, from the dialog's top and to its bottom, 141 pixels,
/// as measured: the page's title, a toolbar of one row, and the space
/// between them and the dialog's edges. The graph's UI test fails when it
/// drifts.
const AROUND_VIEW: Rems = rems(8.8125);

/// The page's padding either side, Kit's: the graph's view reaches into
/// the right one for its scrollbar, 16 pixels wide, to sit in.
const PAGE_PADDING: Rems = rems(1.);

/// How much of the inspector below the graph shows once something is
/// selected, 112 pixels: its head, 88 pixels for a link's as measured
/// in the UI tests' shots, and some of what follows.
const INSPECTOR_IN_SIGHT: Rems = rems(7.);

/// The toolbar with its tools at full size: 480 pixels as measured in the
/// Ubuntu font, with room for a wider one. Below it they are small and
/// without icons.
const TOOLBAR_ROOMY: Rems = rems(33.);

/// The toolbar with its small tools: 416 pixels as measured in the Ubuntu
/// font, 445 in `DejaVu` Sans. Below it, as on a phone, it takes two rows,
/// [`TOOLBAR_ROW`] more.
const TOOLBAR_SMALL: Rems = rems(28.5);

/// A row of small tools, 24 pixels, and the 8 above it.
const TOOLBAR_ROW: Rems = rems(2.);

/// Whether the toolbar takes two rows in a page `across` wide.
fn toolbar_stacks(across: Rems) -> bool {
    across.0 < TOOLBAR_SMALL.0
}

/// What [`SettingsView::no_machines`] takes of the graph's height, while
/// that leaves the graph what the shortest dialog gives it.
const NO_MACHINES: Rems = rems(6.);

/// Reserve the top of the inspector alongside the fitted network. In a
/// short window leave its two-line heading, in taller ones its first rows.
/// At 720×480 this gives 81px for a 56px heading and 16px gap; the
/// 13 rem cap fits the heading, gap and two fields at the widest size.
fn inspected_height(fill: Rems) -> Rems {
    rems(fill.0 - (fill.0 / 3.).min(13.))
}

impl MachineFields {
    pub(super) fn new(
        rho_settings: &Entity<RhoSettings>,
        machine_list: &Entity<Machines>,
        sidebar: &Entity<SidebarView>,
        workspaces: &Entity<Workspaces>,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let label = machines::local_label(cx);
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Find machine"));
        let filtered = cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let local_name = cx.new(|cx| InputState::new(window, cx).default_value(label));
        let local_name_typed = cx.subscribe_in(
            &local_name,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let label = input.read(cx).value();
                    set_local_label(&label, cx);
                    // Emptied while already "local", the settings don't
                    // change, so nothing else puts "local" back.
                    this.sync_local_name(window, cx);
                }
            },
        );
        let folder = cx.global::<Settings>().local_clone_folder.clone();
        let local_clone_folder = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(DEFAULT_CLONE_FOLDER)
                .default_value(folder)
        });
        let local_folder_typed = cx.subscribe_in(
            &local_clone_folder,
            window,
            |_, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let folder = input.read(cx).value().trim().to_owned();
                    set_local_clone_folder(folder, cx);
                }
            },
        );
        // Machines come and go from this page, or from another window's.
        let machines = cx.observe_global_in::<Settings>(window, |this, window, cx| {
            this.sync_local_name(window, cx);
            this.sync_local_clone_folder(window, cx);
            this.sync_machine_fields(window, cx);
        });
        let server = cx.observe_global_in::<machines::ServerName>(window, |this, window, cx| {
            this.sync_local_name(window, cx);
        });
        let view = cx.observe_global::<MachinesView>(|_, cx| cx.notify());
        let changes = cx.observe_global::<machines::token::Changes>(|_, cx| cx.notify());
        Self {
            inspected: None,
            filter,
            graph: cx.new(|cx| GraphState::new(GraphModel::default(), window, cx)),
            local_name,
            local_clone_folder,
            add: AddFields::new(window, cx),
            setup: SetupFields::new(cx),
            remote: Vec::new(),
            devices: DeviceFields::new(rho_settings, cx),
            links: LinkFields::new(rho_settings, machine_list, sidebar, cx),
            mcp: McpFields::new(rho_settings, workspaces),
            pickers: GrantPickers::new(),
            view_scroll: ScrollHandle::new(),
            reveal: false,

            _subscriptions: [
                filtered,
                local_name_typed,
                local_folder_typed,
                machines,
                server,
                view,
                changes,
            ],
        }
    }
}

impl SettingsView {
    /// A toolbar action opens the inspector itself, not a graph selection.
    /// In the graph scroll view the inspector follows the canvas.
    fn open_panel(&mut self, inspected: Inspected, cx: &mut Context<'_, Self>) {
        self.inspect(Some(inspected), cx);
        if MachinesView::get(&self.machines.links, cx) == View::Graph {
            self.machines.view_scroll.scroll_to_top_of_item(1);
            cx.notify();
        }
    }

    /// Opens Settings on the page to add a machine.
    pub(super) fn start_add_machine(&mut self, cx: &mut Context<'_, Self>) {
        self.start_on(super::MACHINES_PAGE, cx);
        self.add_machine(cx);
    }

    /// Opens Settings on page `page_ix`.
    pub(super) fn start_on(&mut self, page_ix: usize, cx: &mut Context<'_, Self>) {
        self.show_page();
        // Kit's reveal_item would tint the whole page.
        let page = SelectIndex {
            page_ix,
            group_ix: None,
        };
        self.panel
            .update(cx, |panel, cx| panel.set_selected_index(page, cx));
    }

    /// Shows `inspected` in the inspector; `None` closes it. Below the
    /// graph, return to the network and the start of the new selection.
    fn inspect(&mut self, inspected: Option<Inspected>, cx: &mut Context<'_, Self>) {
        if self.machines.inspected != inspected {
            self.machines.reveal = self.machines.inspected.is_none() || inspected.is_none();
            if !self.machines.reveal {
                self.machines
                    .view_scroll
                    .set_offset(point(Pixels::ZERO, Pixels::ZERO));
            }
            if inspected == Some(Inspected::AddMachine) {
                self.suggest_hosts(cx);
            }
            self.machines.inspected = inspected;
            // A folder typed for one link's Add folder isn't for the next's.
            self.machines.pickers.clear();
            cx.notify();
        }
    }

    /// Shows this machine's name: the one it goes by unnamed
    /// ([`machines::local_label`]) once the field is emptied. The field keeps
    /// a space typed at its end, as another word may follow.
    fn sync_local_name(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let label = machines::local_label(cx);
        self.machines.local_name.update(cx, |input, cx| {
            if input.value().trim() != label.as_str() {
                input.set_value(label, window, cx);
            }
        });
    }

    /// Shows this machine's clone folder as the settings hold it, unless the
    /// field already does but for the spaces trimmed off as it applies.
    fn sync_local_clone_folder(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let folder = cx.global::<Settings>().local_clone_folder.clone();
        self.machines.local_clone_folder.update(cx, |input, cx| {
            if input.value().trim() != folder {
                input.set_value(folder, window, cx);
            }
        });
    }

    /// Gives each remote machine its fields, drops the fields of machines
    /// that are gone, with the inspector's hold on one, and shows each
    /// machine's name, as after a rename, over its host, and each bridge
    /// machine's address, as after its token row moved it, as the settings
    /// hold them. The graph
    /// shows the machines as the settings have them.
    pub(super) fn sync_machine_fields(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.sync_graph(cx);
        let machines = cx.global::<Settings>().machines.clone();
        let kept = |id: &MachineId| machines.iter().any(|machine| machine.id == *id);
        self.machines.remote.retain(|fields| kept(&fields.id));
        let shown = match &self.machines.inspected {
            Some(Inspected::SetUp(id)) => Some(id),
            other => other.as_ref().and_then(Inspected::machine),
        };
        if shown.is_some_and(|id| !id.is_local() && !kept(id)) {
            self.inspect(None, cx);
        }
        for machine in machines {
            if let Some(fields) = self
                .machines
                .remote
                .iter_mut()
                .find(|fields| fields.id == machine.id)
            {
                fields.name.update(cx, |input, cx| {
                    if input.value().trim() != machine.label {
                        input.set_value(machine.label.clone(), window, cx);
                    }
                    input.set_placeholder(machine.host(), window, cx);
                });
                if let (Reached::Bridge(bridge), Reach::Bridge { address, .. }) =
                    (&mut fields.reached, &machine.reach)
                {
                    bridge.follow(address, window, cx);
                }
                continue;
            }
            let fields = remote_fields(&machine, window, cx);
            self.machines.remote.push(fields);
        }
    }

    /// Says under ssh machine `id`'s host why it can't be one, or with
    /// `None` that it can.
    fn say_host_problem(
        &mut self,
        id: &MachineId,
        problem: Option<&'static str>,
        cx: &mut Context<'_, Self>,
    ) {
        let fields = self.machines.remote.iter_mut();
        for fields in fields.filter(|fields| fields.id == *id) {
            if let Reached::Ssh { host_problem, .. } = &mut fields.reached {
                *host_problem = problem.map(SharedString::from);
            }
        }
        cx.notify();
    }

    /// The Machines page: one item, the toolbar above the view and the
    /// inspector, drawn by [`Self::machines_shell`] as Kit draws it. Its
    /// keywords keep it in a search for what the inspector holds.
    pub(super) fn machines_page(front: super::Front, cx: &mut Context<'_, Self>) -> SettingPage {
        let view = cx.entity().downgrade();
        let scope = view.clone();
        let shell = SettingItem::render(move |_, window, cx| {
            view.update(cx, |this, cx| this.machines_shell(window, cx))
                .unwrap_or_else(|_| div().into_any_element())
        })
        .keywords(KEYWORDS);
        SettingPage::new(TITLE)
            .icon(Lucide::Server)
            .header_style(&super::page_header().pb_3())
            .title_suffix(move |_, cx| {
                let Some(view) = scope.upgrade() else {
                    return div();
                };
                let view = view.read(cx);
                let inspected = view.machines.inspected.as_ref();
                let machines = view.machine_list.read(cx);
                if let Some(id) = inspected
                    .and_then(Inspected::machine)
                    .filter(|id| machines.get(id).is_some())
                {
                    let target = scope.clone();
                    let mut picker = super::MachineDropdown::new(
                        "Machine",
                        machines,
                        id,
                        move |id, window, cx| {
                            let _ = target.update(cx, |this, cx| {
                                this.inspect(Some(Inspected::Machine(id)), cx);
                                this.focus_view(window, cx);
                            });
                        },
                    );
                    for (machine, label, _) in &mut picker.choices {
                        *label = machines.spoken_label(machine).into();
                    }
                    picker.label = machines.spoken_label(id).into();
                    picker.name = format!("Machine: {}", picker.label).into();
                    return div().min_w_0().child(
                        div()
                            .id("settings-scope")
                            .test_support()
                            .aria_label(picker.label.clone())
                            .min_w_0()
                            .child(picker.render_button(
                                &gpui_kit::component::setting::RenderOptions::new(),
                                None,
                            )),
                    );
                }
                let scope = match inspected {
                    Some(Inspected::Sync) => view.sync.direction(machines, cx),
                    Some(Inspected::Link(ends)) => {
                        let mesh = view.mesh(cx);
                        mesh.between(&ends[0], &ends[1]).map(|link| {
                            let [a, b] = link_inspector::endpoint_labels(link, &mesh, cx);
                            format!("{a} ↔ {b}")
                        })
                    }
                    other => other
                        .and_then(Inspected::machine)
                        .map(|id| list::spoken_label(id, cx)),
                };
                scope.map_or_else(div, |label| {
                    div().min_w_0().pl(space::SIBLING).child(
                        div()
                            .id("settings-scope")
                            .test_support()
                            .aria_label(SharedString::from(label.clone()))
                            .max_w(rems(CONTROL_REMS))
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::NORMAL)
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    )
                })
            })
            .group(
                // Unboxed: the view and the inspector draw their own.
                front.group(TITLE, [shell]).variant(GroupBoxVariant::Normal),
            )
    }

    /// The room for the view: beside the page list, and the dialog's height
    /// less the page's title, the toolbar and the space around them: none
    /// in a dialog shorter than those, as above a phone's keyboard.
    fn view_room(&self, window: &Window, cx: &App) -> Size<Rems> {
        let rem = window.rem_size();
        let dialog = super::dialog_size(window, cx);
        let beside_view = match self.front(window) {
            super::Front::Both => BESIDE_VIEW.0,
            super::Front::List | super::Front::Page => PAGE_PADDING.0 * 2.,
        };
        let across = rems(dialog.width / rem - beside_view);
        let second_row = if toolbar_stacks(across) {
            TOOLBAR_ROW.0
        } else {
            0.
        };
        let fill = rems((dialog.height / rem - AROUND_VIEW.0 - second_row).max(0.));
        size(across, fill)
    }

    /// The toolbar, then the view of the machines, with the inspector
    /// once what is selected has something to show: beside the list, or
    /// below it where that is too narrow, or below the fitted network.
    fn machines_shell(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let entity = cx.entity().downgrade();
        if let Some(step) = self.add_step(window, cx) {
            return step;
        }
        let inspected = self.machines.inspected.clone();
        if let Some(Inspected::Link(ends)) = &inspected {
            self.sync_grant_pickers(ends, window, cx);
        }
        let shown = MachinesView::get(&self.machines.links, cx);
        let rem = window.rem_size();
        let room = self.view_room(window, cx);
        let (across, fill) = (room.width, room.height);
        let inspector = inspected
            .clone()
            .and_then(|inspected| self.inspector(inspected, &entity, window, cx));
        // Only while nothing is selected.
        let none = inspector
            .is_none()
            .then(|| self.no_machines(shown, cx))
            .flatten();
        let view = match shown {
            View::List => self.list_view(room, inspector, none, &entity, cx),
            View::Graph => {
                let height = if inspector.is_some() {
                    inspected_height(fill)
                } else if none.is_some() {
                    // The view's gap is 1 rem.
                    let least = fill.0.min(MIN_HEIGHT_REMS - AROUND_VIEW.0);
                    rems((fill.0 - NO_MACHINES.0 - 1.).max(least))
                } else {
                    fill
                };
                let mut room = size(across, height);
                // How many clients this machine shows depends on where its
                // satellites stand in this room.
                let arranged = graph::arrange(self, room, cx);
                let extra = arranged.extra_height(room, fill);
                room.height += extra;
                if self.machines.mcp.set_labels(arranged.labels) {
                    self.sync_graph(cx);
                }
                if (inspector.is_some() || inspected.is_none())
                    && std::mem::take(&mut self.machines.reveal)
                {
                    let down = arranged.reveal(self, room, extra, cx);
                    self.machines
                        .view_scroll
                        .set_offset(point(Pixels::ZERO, -(down.0 * rem)));
                }
                let drawn =
                    graph::machine_graph(self, arranged, inspected.as_ref(), room, &entity, cx);
                let scroll = &self.machines.view_scroll;
                // Kit draws a scrollbar over the element it is added to, so
                // it goes on a still box around the view: on the view, it
                // would scroll away with the graph. The box reaches into
                // the page's right padding, where the bar sits, as on every
                // other page.
                let view = v_flex()
                    .id("machine-graph-view")
                    .test_support()
                    .size_full()
                    .pr(PAGE_PADDING)
                    .gap_4()
                    .track_scroll(scroll)
                    .overflow_y_scroll()
                    .child(drawn)
                    .children(none)
                    .children(inspector.map(|inspector| inspector.w_full().flex_shrink_0()));
                div()
                    .relative()
                    .h(fill)
                    .mr(-PAGE_PADDING)
                    .child(view)
                    .vertical_scrollbar(scroll)
                    .into_any_element()
            }
        };
        v_flex()
            .w_full()
            .gap_4()
            .child(self.machines_toolbar(across, window, cx))
            .child(view)
            .into_any_element()
    }

    /// The list in `room`, with `none` under it, and `inspector` beside it,
    /// or below it where that is too narrow.
    fn list_view(
        &self,
        room: Size<Rems>,
        inspector: Option<ObservedElement<Stateful<Div>>>,
        none: Option<AnyElement>,
        entity: &WeakEntity<Self>,
        cx: &App,
    ) -> AnyElement {
        let (across, fill) = (room.width, room.height);
        let beside = inspector.is_some() && across.0 >= list::WIDTH.0 + 1. + INSPECTOR_LEAST.0;
        let height = if inspector.is_some() && !beside {
            rems((fill.0 - INSPECTOR_IN_SIGHT.0).max(crate::design::LIST_ROW.0))
        } else {
            fill
        };
        let list = self.machine_rows(height, entity, cx);
        h_flex()
            .w_full()
            .flex_wrap()
            .items_start()
            .gap_4()
            .child(
                div()
                    .map(|slot| {
                        if beside {
                            slot.w(list::WIDTH)
                        } else {
                            slot.w_full()
                        }
                    })
                    .child(list)
                    .children(none),
            )
            .children(inspector.map(|inspector| inspector.flex_1().min_w_0()))
            .into_any_element()
    }

    /// The inspector on what `inspected` says, with a Hide button level with
    /// its title: a ✕ would read as the one that closes Settings. None while
    /// there is nothing to say, as of a link not read yet.
    fn inspector(
        &mut self,
        inspected: Inspected,
        entity: &WeakEntity<Self>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<ObservedElement<Stateful<Div>>> {
        let sections = match inspected {
            Inspected::Machine(id) => self.machine_inspector(&id, window, cx),
            Inspected::Peer(id) => self.linked_sections(Some(&id), cx),
            Inspected::Link(ends) => self.link_inspector(&ends, cx),
            Inspected::AddMachine | Inspected::SetUp(_) => return None,
            Inspected::Sync => self.sync_sections(cx),
            Inspected::Client(machine, token) => self.client_inspector(&machine, &token, cx),
            Inspected::Clients(machine) => self.mcp_section(&machine, cx).into_iter().collect(),
        };
        if sections.is_empty() {
            return None;
        }
        let entity = entity.clone();
        let close = Button::new("machine-inspector-close")
            .ghost()
            .small()
            .label("Hide")
            .on_click(move |_, _, cx| {
                let _ = entity.update(cx, |this, cx| this.inspect(None, cx));
            });
        let inspector = v_flex()
            .id("machine-inspector")
            .test_support()
            .relative()
            .gap_4()
            .children(sections)
            .child(div().absolute().top_0().right_0().child(close));
        Some(inspector)
    }

    /// Graph | List, while a machine's Rho links machines, Pair
    /// device…, the Advanced menu and Add machine: in one row `across`
    /// wide, of smaller tools below [`TOOLBAR_ROOMY`], or in two below
    /// [`TOOLBAR_SMALL`], which wrap where large text needs more.
    fn machines_toolbar(
        &self,
        across: Rems,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> impl gpui_kit::IntoElement {
        let narrow = across.0 < TOOLBAR_ROOMY.0;
        let size = if narrow {
            ButtonSize::Small
        } else {
            ButtonSize::Medium
        };
        let links = self.machines.links.any_links_machines(cx);
        let shown = MachinesView::get(&self.machines.links, cx);
        let views = [
            ("machines-view-graph", "Graph", View::Graph),
            ("machines-view-list", "List", View::List),
        ]
        .map(|(id, label, view)| {
            let pick = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                MachinesView::set(view, cx);
            };
            segmented::item(id, label, (view, shown), Some(pick), window, cx)
        });
        let pair = Self::pair_device_tool(cx)
            .label("Pair device…")
            .with_size(size)
            .when(!narrow, |pair| pair.icon(Lucide::Smartphone));
        let add = Self::add_machine_button("machines-add", cx)
            .primary()
            .with_size(size)
            .when(!narrow, |add| add.icon(Lucide::Plus));
        let views = div().when(links, |slot| {
            slot.child(segmented::group("machines-view", "View", views))
        });
        let advanced = self.advanced_menu(size, cx);
        let row = || h_flex().w_full().gap_2();
        v_flex()
            .id("machines-toolbar")
            .test_support()
            .w_full()
            .gap_2()
            .map(|bar| {
                if toolbar_stacks(across) {
                    let row = || row().flex_wrap();
                    bar.child(row().justify_end().child(add).child(pair))
                        .child(row().justify_between().child(views).child(advanced))
                } else {
                    let tools = h_flex().gap_2().child(pair).child(advanced).child(add);
                    bar.child(row().justify_between().child(views).child(tools))
                }
            })
    }

    /// The toolbar's Advanced: Link machines… while a machine's Rho links
    /// machines, from the one the inspector shows, then Add by address…,
    /// which a page lacks, and Copy settings….
    fn advanced_menu(
        &self,
        size: ButtonSize,
        cx: &mut Context<'_, Self>,
    ) -> impl gpui_kit::IntoElement {
        let links = self.machines.links.any_links_machines(cx);
        let view = cx.entity().downgrade();
        let from = self
            .machines
            .inspected
            .as_ref()
            .and_then(Inspected::machine)
            .filter(|id| self.machines.links.links_machines(id, cx))
            .cloned();
        Button::new("machines-advanced")
            .ghost()
            .with_size(size)
            .label("Advanced")
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                // A page's server takes no address but a code's.
                let by_address = !in_page(cx);
                let (link, address, copy) = (view.clone(), view.clone(), view.clone());
                let from = from.clone();
                menu.when(links, |menu| {
                    menu.item(
                        PopupMenuItem::new("Link machines…")
                            .icon(Icon::new(Lucide::Link))
                            .on_click(move |_, window, cx| {
                                link_dialog::open(&link, from.clone(), None, window, cx);
                            }),
                    )
                })
                .when(by_address, |menu| {
                    menu.item(
                        PopupMenuItem::new("Add by address…")
                            .icon(Icon::new(Lucide::Globe))
                            .on_click(move |_, _, cx| {
                                let _ = address.update(cx, Self::add_by_address);
                            }),
                    )
                })
                .item(
                    PopupMenuItem::new("Copy settings…")
                        .icon(Icon::new(Lucide::Copy))
                        .on_click(move |_, _, cx| {
                            let _ =
                                copy.update(cx, |this, cx| this.open_panel(Inspected::Sync, cx));
                        }),
                )
            })
    }

    /// Opens the page to add a machine.
    fn add_machine_button(id: &'static str, cx: &mut Context<'_, Self>) -> Button {
        Button::new(id)
            .label("Add machine")
            .on_click(cx.listener(|this, _, _, cx| this.add_machine(cx)))
    }

    /// What the page says, under this machine, while Rho UI has no other
    /// and `view` shows none linked with it. The graph also shows one that
    /// unlinked itself.
    fn no_machines(&self, view: View, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let linked = match view {
            View::List => !self.peers(cx).is_empty(),
            View::Graph => !self.mesh(cx).peers.is_empty(),
        };
        if linked || !cx.global::<Settings>().machines.is_empty() {
            return None;
        }
        let none = v_flex()
            .id("machines-none")
            .test_support()
            .w_full()
            .h(NO_MACHINES)
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap_2()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child("No machines")
            .child(
                Self::add_machine_button("machines-none-add", cx)
                    .outline()
                    .small(),
            );
        Some(none.into_any_element())
    }
}

/// The fields of `machine`, a remote machine new to the page.
fn remote_fields(
    machine: &RemoteMachine,
    window: &mut Window,
    cx: &mut Context<'_, SettingsView>,
) -> RemoteFields {
    let id = machine.id();
    let name = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(machine.host())
            .default_value(machine.label.clone())
    });
    let clone_folder = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(DEFAULT_CLONE_FOLDER)
            .default_value(machine.clone_folder.clone())
    });
    let (name_id, folder_id) = (id.clone(), id.clone());
    let mut subscriptions = vec![
        cx.subscribe_in(&name, window, move |_, input, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                let label = input.read(cx).value().trim().to_owned();
                set_label(&name_id, &label, cx);
            }
        }),
        cx.subscribe_in(
            &clone_folder,
            window,
            move |_, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let folder = input.read(cx).value().trim().to_owned();
                    set_clone_folder(&folder_id, &folder, cx);
                }
            },
        ),
    ];
    let reached = reached_fields(&machine.reach, &id, &mut subscriptions, window, cx);
    RemoteFields {
        id,
        name,
        clone_folder,
        reached,
        _subscriptions: subscriptions,
    }
}

/// The fields of how a remote machine `id` is reached, over `reach`; what
/// they listen to joins `subscriptions`.
fn reached_fields(
    reach: &Reach,
    id: &MachineId,
    subscriptions: &mut Vec<Subscription>,
    window: &mut Window,
    cx: &mut Context<'_, SettingsView>,
) -> Reached {
    match reach {
        Reach::Ssh { host, rho } => {
            let host = cx.new(|cx| InputState::new(window, cx).default_value(host.clone()));
            let host_id = id.clone();
            subscriptions.push(cx.subscribe_in(
                &host,
                window,
                move |this, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        let host = input.read(cx).value().trim().to_owned();
                        let problem = set_host(&host_id, &host, cx).err();
                        this.say_host_problem(&host_id, problem, cx);
                    }
                },
            ));
            let rho = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(DEFAULT_REMOTE_RHO)
                    .default_value(rho.clone())
            });
            let rho_id = id.clone();
            subscriptions.push(cx.subscribe_in(
                &rho,
                window,
                move |_, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        let rho = input.read(cx).value().trim().to_owned();
                        set_rho(&rho_id, rho, cx);
                    }
                },
            ));
            Reached::Ssh {
                host,
                host_problem: None,
                rho,
            }
        }
        Reach::Bridge { address, .. } => Reached::Bridge(Box::new(BridgeFields::new(
            address,
            id,
            subscriptions,
            window,
            cx,
        ))),
    }
}

/// A text field a machine has in the inspector.
#[derive(Clone, Copy)]
enum Field {
    Name,
    Host,
    Rho,
    Address,
    CloneFolder,
}

impl Field {
    /// What its row says, which begins its accessible name.
    const fn title(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Host => "SSH host",
            Self::Rho => "Rho path",
            Self::Address => "Address",
            Self::CloneFolder => "Clone folder",
        }
    }

    /// What its element ID begins with; the machine's ID ends it.
    fn id(self) -> &'static str {
        match self {
            Self::Name => "machine-name",
            Self::Host => "machine-host",
            Self::Rho => "machine-rho",
            Self::Address => "machine-address",
            Self::CloneFolder => "machine-clone-folder",
        }
    }
}

/// Sets this machine's name, [`machines::LOCAL`] when emptied or when it is
/// what the machine is called anyway: a page's server would keep that name
/// on the desktop too, and after its Rho changed it.
fn set_local_label(label: &str, cx: &mut App) {
    let label = label.trim();
    let label: SharedString = if label.is_empty() || machines::unnamed_label(cx) == label {
        machines::LOCAL.into()
    } else {
        label.to_owned().into()
    };
    if cx.global::<Settings>().local_label != label {
        update(cx, |settings| settings.local_label = label);
    }
}

/// Sets this machine's clone folder.
fn set_local_clone_folder(folder: String, cx: &mut App) {
    if cx.global::<Settings>().local_clone_folder != folder {
        update(cx, |settings| settings.local_clone_folder = folder);
    }
}

/// Changes remote machine `id` as `change` does, unless `unchanged` says
/// it already is.
fn change_machine(
    id: &MachineId,
    unchanged: impl FnOnce(&RemoteMachine) -> bool,
    change: impl FnOnce(&mut RemoteMachine),
    cx: &mut App,
) {
    let settings = cx.global::<Settings>();
    if settings.machine(id.as_str()).is_none_or(unchanged) {
        return;
    }
    update(cx, |settings| {
        if let Some(machine) = settings.machine_mut(id.as_str()) {
            change(machine);
        }
    });
}

/// Sets the clone folder of machine `id`.
fn set_clone_folder(id: &MachineId, folder: &str, cx: &mut App) {
    change_machine(
        id,
        |machine| machine.clone_folder == folder,
        |machine| folder.clone_into(&mut machine.clone_folder),
        cx,
    );
}

/// Sets the label of machine `id`; empty shows its host.
fn set_label(id: &MachineId, label: &str, cx: &mut App) {
    change_machine(
        id,
        |machine| machine.label == label,
        |machine| label.clone_into(&mut machine.label),
        cx,
    );
}

/// Why `host` can't be the ssh host of `machine`, or of a new machine for
/// `None`: `ssh` couldn't take it, or another machine has it.
fn ssh_host_problem(
    host: &str,
    machine: Option<&MachineId>,
    settings: &Settings,
) -> Option<&'static str> {
    let taken = settings.machines.iter().any(|other| {
        Some(&other.id) != machine
            && matches!(&other.reach, Reach::Ssh { host: known, .. } if known == host)
    });
    machines::host_problem(host).or(taken.then_some("That machine is on the list."))
}

/// Reaches ssh machine `id` at `host` from now on. Its ID stays, and with
/// it its sessions, drafts and settings.
///
/// # Errors
///
/// Why `host` can't be its host; see [`ssh_host_problem`].
fn set_host(id: &MachineId, host: &str, cx: &mut App) -> Result<(), &'static str> {
    if let Some(problem) = ssh_host_problem(host, Some(id), cx.global::<Settings>()) {
        return Err(problem);
    }
    change_machine(
        id,
        |machine| !matches!(&machine.reach, Reach::Ssh { host: was, .. } if was != host),
        |machine| {
            if let Reach::Ssh { host: was, .. } = &mut machine.reach {
                host.clone_into(was);
            }
        },
        cx,
    );
    Ok(())
}

/// Sets the `rho` program of ssh machine `id`; empty means
/// [`DEFAULT_REMOTE_RHO`].
fn set_rho(id: &MachineId, rho: String, cx: &mut App) {
    let rho = if rho.is_empty() {
        DEFAULT_REMOTE_RHO.to_owned()
    } else {
        rho
    };
    change_machine(
        id,
        |machine| !matches!(&machine.reach, Reach::Ssh { rho: was, .. } if *was != rho),
        |machine| {
            if let Reach::Ssh { rho: was, .. } = &mut machine.reach {
                was.clone_from(&rho);
            }
        },
        cx,
    );
}

/// Whether machine `id` is reached over its WebSocket bridge.
fn is_bridge(id: &MachineId, cx: &App) -> bool {
    cx.global::<Settings>()
        .machine(id.as_str())
        .is_some_and(|machine| matches!(machine.reach, Reach::Bridge { .. }))
}

/// Removes machine `id`. A bridge machine's token is first ended there,
/// unless the person was `told` that it stays, then forgotten here whatever
/// came of that. A page's server does both, and the page says why if it
/// can't. Until then the machine says that it is being removed.
fn remove_machine(id: &MachineId, told: KeyThere, cx: &mut App) {
    if !machines::token::begin_removal(id, cx) {
        return;
    }
    let label = list::spoken_label(id, cx);
    let ask = LinkedAsk::Remove {
        id: id.clone(),
        told,
    };
    let bridge = is_bridge(id, cx);
    if let Some(asked) = bridge.then(|| PageServer::ask(ask, cx)).flatten() {
        let id = id.clone();
        cx.spawn(async move |cx| {
            let answer = asked.await;
            let removed = answer.is_ok();
            cx.update(|cx| match answer {
                // Only what the person wasn't told before.
                Ok(done) if told == KeyThere::Gone && done.old_key == KeyThere::Stays => {
                    tell_key_stays(Unused::Other, &label, cx);
                }
                Ok(_) => {}
                Err(why) => {
                    let why = bridge::linked_note(&why, cx).text;
                    crate::failure::tell_app(format!("Couldn't remove {label}"), why, cx);
                }
            });
            if removed {
                let gone = id.clone();
                let gone = move |it: &Settings| it.machine(gone.as_str()).is_none();
                cx.update(|cx| PageServer::heard(gone, cx)).await;
            }
            cx.update(|cx| machines::token::end_removal(&id, cx));
        })
        .detach();
        return;
    }
    let Some(machine) = cx.global::<Settings>().machine(id.as_str()).cloned() else {
        return machines::token::end_removal(id, cx);
    };
    let removing = machines::token::remove(&machine, told, cx);
    cx.spawn(async move |cx| {
        // Only what the person wasn't told before.
        if removing.await == KeyThere::Stays && told == KeyThere::Gone {
            cx.update(|cx| tell_key_stays(Unused::Other, &label, cx));
        }
    })
    .detach();
}
