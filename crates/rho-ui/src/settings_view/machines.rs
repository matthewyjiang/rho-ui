//! The Machines page. A toolbar picks the view of the machines, and adds
//! a machine, pairs a device or opens settings sync. Under it, that view,
//! the list in [`list`] or the graph in [`graph`], sits beside an
//! inspector that is always open, on what [`Inspected`] says: a machine's
//! settings and paired devices ([`inspector`], [`devices`]), the form to
//! add one ([`add`]), or settings sync between two machines ([`sync`]).
//! Adding a machine connects to it at once; removing one drops its
//! sessions from the sidebar, and they stay on the machine. Which view
//! the page shows is remembered across runs ([`MachinesView`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::Button,
    group_box::GroupBoxVariant,
    h_flex,
    input::{InputEvent, InputState},
    setting::{SettingGroup, SettingItem, SettingPage},
    v_flex, Selectable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, BorrowAppContext as _, ClickEvent, Context,
    Entity, Global, InteractiveElement as _, IntoElement as _, ParentElement as _, Rems,
    SharedString, Styled as _, Subscription, Window,
};
use rho_ui_widgets::graph::{GraphModel, GraphState};

use self::add::AddFields;
use self::bridge::{forget_token, BridgeFields};
use self::devices::DeviceFields;
use super::{update, SettingsView, CONTROL_REMS};
use crate::{
    machines::{self, MachineId, Reach, RemoteMachine, DEFAULT_REMOTE_RHO},
    rho_settings::RhoSettings,
    segmented,
    settings::Settings,
    store::{Key, StateDb},
};

#[cfg(test)]
pub(crate) use self::graph::{element_id as graph_element_id, Item as GraphItem};
pub(super) use self::sync::SyncFields;

mod add;
mod bridge;
mod devices;
mod graph;
mod inspector;
mod list;
mod rho;
mod rows;
mod sync;

/// The page's own state: what the inspector shows, the graph's state, this
/// machine's name and clone folder, the machine being added, each remote
/// machine's fields, and each machine's devices. This machine's name and
/// clone folder apply as typed, and follow the settings when another
/// window changes them, as the view does when another window picks the
/// other.
pub(super) struct MachineFields {
    inspected: Inspected,
    graph: Entity<GraphState<graph::Item>>,
    local_name: Entity<InputState>,
    local_clone_folder: Entity<InputState>,
    add: AddFields,
    remote: Vec<RemoteFields>,
    devices: DeviceFields,
    _subscriptions: [Subscription; 4],
}

/// How the Machines page shows the machines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    /// A row for each, under one another.
    List,
    /// A node for each, with this machine in the middle.
    Graph,
}

/// The view the Machines page shows, remembered across runs under
/// [`Key::MachinesView`] as `list` or `graph`: the list until the user
/// picks the graph.
pub(crate) struct MachinesView {
    view: View,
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
        let view = [View::List, View::Graph]
            .into_iter()
            .find(|view| saved.as_deref() == Some(view.key()))
            .unwrap_or(View::List);
        Self {
            view,
            db: db.clone(),
        }
    }

    fn get(cx: &App) -> View {
        cx.try_global::<Self>().map_or(View::List, |this| this.view)
    }

    /// Shows `view`, and saves it.
    fn set(view: View, cx: &mut App) {
        cx.update_global(|this: &mut Self, _| {
            this.view = view;
            this.db.set(Key::MachinesView, view.key());
        });
    }
}

/// What the inspector shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Inspected {
    /// A machine's settings: this machine's until the user picks another,
    /// and again once the one picked leaves the settings.
    Machine(MachineId),
    /// The form to add a machine.
    AddMachine,
    /// Settings sync between two machines.
    Sync,
}

/// One remote machine's fields. Its name shows the host while empty and
/// applies as typed, as does its clone folder; its `rho` program or its
/// bridge's address applies on Enter or when it loses the keyboard, as a
/// change reconnects to the machine.
struct RemoteFields {
    id: MachineId,
    name: Entity<InputState>,
    clone_folder: Entity<InputState>,
    reached: Reached,
    _subscriptions: Vec<Subscription>,
}

/// The fields of how a remote machine is reached.
enum Reached {
    Ssh { rho: Entity<InputState> },
    Bridge(BridgeFields),
}

/// What a settings search finds the page by: Kit matches its one item by
/// these alone. The inspector's row titles, and the toolbar's tools.
const KEYWORDS: [&str; 23] = [
    "Machines",
    "Graph",
    "This machine",
    Field::Name.title(),
    "Icon",
    "Reached over",
    "ssh",
    "Bridge",
    Field::Rho.title(),
    Field::Address.title(),
    "Token",
    "Rho",
    Field::CloneFolder.title(),
    "Add machine",
    "Remove machine",
    "Sync settings",
    "From",
    "To",
    "Differences",
    "Revert",
    "Devices",
    "Pair device",
    "Unpair",
];

/// What an empty clone folder means, on any machine.
const DEFAULT_CLONE_FOLDER: &str = "$RHO_HOME/projects";

/// The narrowest the inspector gets beside the view, 336 pixels: a
/// control, 4.25 rems for its label and 0.75 between them, inside its
/// box's 1 rem padding either side.
const INSPECTOR_LEAST: Rems = rems(CONTROL_REMS + 7.);

/// Around the view, from the dialog's top and to its bottom, 141 pixels,
/// as measured: the page's title, a toolbar of one row, and the space
/// between them and the dialog's edges. The graph's UI test fails when it
/// drifts; in a window narrow enough to wrap the toolbar, the page scrolls
/// as far as the second row.
const AROUND_VIEW: Rems = rems(8.8125);

impl MachineFields {
    pub(super) fn new(
        rho_settings: &Entity<RhoSettings>,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let label = cx.global::<Settings>().local_label.clone();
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
        let view = cx.observe_global::<MachinesView>(|_, cx| cx.notify());
        Self {
            inspected: Inspected::Machine(MachineId::local()),
            graph: cx.new(|cx| GraphState::new(GraphModel::default(), window, cx)),
            local_name,
            local_clone_folder,
            add: AddFields::new(window, cx),
            remote: Vec::new(),
            devices: DeviceFields::new(rho_settings, cx),
            _subscriptions: [local_name_typed, local_folder_typed, machines, view],
        }
    }
}

impl SettingsView {
    /// Shows `inspected` in the inspector.
    fn inspect(&mut self, inspected: Inspected, cx: &mut Context<'_, Self>) {
        if self.machines.inspected != inspected {
            self.machines.inspected = inspected;
            cx.notify();
        }
    }

    /// Shows this machine's name as the settings hold it: [`machines::LOCAL`]
    /// once the field is emptied.
    fn sync_local_name(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let label = cx.global::<Settings>().local_label.clone();
        self.machines.local_name.update(cx, |input, cx| {
            if input.value() != label {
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
    /// bridge machine's address as the settings hold it, as after its token
    /// row moved it. The graph shows the machines as the settings have them.
    pub(super) fn sync_machine_fields(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.sync_graph(cx);
        let machines = cx.global::<Settings>().machines.clone();
        let kept = |id: &MachineId| machines.iter().any(|machine| machine.id == *id);
        self.machines.remote.retain(|fields| kept(&fields.id));
        if matches!(&self.machines.inspected, Inspected::Machine(id) if !id.is_local() && !kept(id))
        {
            self.machines.inspected = Inspected::Machine(MachineId::local());
        }
        for machine in machines {
            if let Some(fields) = self
                .machines
                .remote
                .iter()
                .find(|fields| fields.id == machine.id)
            {
                if let (Reached::Bridge(bridge), Reach::Bridge { address, .. }) =
                    (&fields.reached, &machine.reach)
                {
                    bridge.show_address(address, window, cx);
                }
                continue;
            }
            let fields = remote_fields(&machine, window, cx);
            self.machines.remote.push(fields);
        }
    }

    /// The Machines page: one item, the toolbar above the view and the
    /// inspector, drawn by [`Self::machines_shell`] as Kit draws it. Its
    /// keywords keep it in a search for what the inspector holds.
    pub(super) fn machines_page(cx: &mut Context<'_, Self>) -> SettingPage {
        let view = cx.entity().downgrade();
        let shell = SettingItem::render(move |_, window, cx| {
            view.update(cx, |this, cx| this.machines_shell(window, cx))
                .unwrap_or_else(|_| div().into_any_element())
        })
        .keywords(KEYWORDS);
        SettingPage::new("Machines")
            .icon(Lucide::Server)
            .header_style(&super::page_header())
            .group(
                // Unboxed: the view and the inspector draw their own.
                SettingGroup::new()
                    .variant(GroupBoxVariant::Normal)
                    .item(shell),
            )
    }

    /// The toolbar, then the view of the machines beside the inspector.
    fn machines_shell(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let entity = cx.entity().downgrade();
        let inspected = self.machines.inspected.clone();
        let picked = match &inspected {
            Inspected::Machine(id) => Some(id.clone()),
            Inspected::AddMachine | Inspected::Sync => None,
        };
        let shown = MachinesView::get(cx);
        // What the graph fills beside the inspector: the dialog, less the
        // page's title, the toolbar and the space around them.
        let fill = rems(super::dialog_size(window).height / window.rem_size() - AROUND_VIEW.0);
        let view = match shown {
            View::List => list::machine_list(
                self.machine_list.read(cx),
                picked.as_ref(),
                &self.machines.devices,
                &entity,
                cx,
            )
            .into_any_element(),
            View::Graph => graph::machine_graph(
                &self.machines.graph,
                &self.machine_list,
                picked.as_ref(),
                &self.machines.devices,
                &entity,
                cx,
            )
            .into_any_element(),
        };
        let inspector: Vec<AnyElement> = match inspected {
            Inspected::Machine(id) => self.machine_inspector(&id, cx),
            Inspected::AddMachine => vec![self.add_section(cx).into_any_element()],
            Inspected::Sync => self.sync_sections(cx),
        };
        v_flex()
            .w_full()
            .gap_4()
            .child(self.machines_toolbar(window, cx))
            .child(
                // Too narrow for both side by side, the inspector goes
                // below the view.
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_start()
                    .gap_4()
                    .when(shown == View::Graph, |row| row.min_h(fill))
                    .child(view)
                    .child(
                        v_flex()
                            .id("machine-inspector")
                            .flex_1()
                            .min_w(INSPECTOR_LEAST)
                            .gap_4()
                            .children(inspector),
                    ),
            )
            .into_any_element()
    }

    /// Graph | List, then Sync settings and Add machine, each shown selected
    /// while the inspector holds it, with Pair device… between them.
    fn machines_toolbar(
        &self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> impl gpui_kit::IntoElement {
        let pair = Self::pair_device_tool(cx);
        let shown = MachinesView::get(cx);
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
        let inspected = &self.machines.inspected;
        let tool = |id: &'static str, icon: Lucide, label: &'static str, shows: Inspected| {
            let view = cx.entity().downgrade();
            Button::new(id)
                .outline()
                .icon(icon)
                .label(label)
                .selected(*inspected == shows)
                .toggled(*inspected == shows)
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.inspect(shows.clone(), cx));
                })
        };
        h_flex()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .child(segmented::group("machines-view", "View", views))
            .child(
                h_flex()
                    .gap_2()
                    .child(tool(
                        "machines-sync",
                        Lucide::RefreshCw,
                        "Sync settings",
                        Inspected::Sync,
                    ))
                    .child(pair)
                    .child(tool(
                        "machines-add",
                        Lucide::Plus,
                        "Add machine",
                        Inspected::AddMachine,
                    )),
            )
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
        Reach::Ssh { rho, .. } => {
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
            Reached::Ssh { rho }
        }
        Reach::Bridge { address, .. } => {
            Reached::Bridge(BridgeFields::new(address, id, subscriptions, window, cx))
        }
    }
}

/// A text field a machine has in the inspector.
#[derive(Clone, Copy)]
enum Field {
    Name,
    Rho,
    Address,
    CloneFolder,
}

impl Field {
    /// What its row says, which begins its accessible name.
    const fn title(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Rho => "Rho path",
            Self::Address => "Address",
            Self::CloneFolder => "Clone folder",
        }
    }

    /// What its element ID begins with; the machine's ID ends it.
    fn id(self) -> &'static str {
        match self {
            Self::Name => "machine-name",
            Self::Rho => "machine-rho",
            Self::Address => "machine-address",
            Self::CloneFolder => "machine-clone-folder",
        }
    }
}

/// The bridge machine reached at `address`, if one is.
fn bridge_machine_at(address: &rho_ui_core::BridgeAddress, cx: &App) -> Option<MachineId> {
    cx.global::<Settings>()
        .machines
        .iter()
        .find(
            |machine| matches!(&machine.reach, Reach::Bridge { address: at, .. } if at == address),
        )
        .map(RemoteMachine::id)
}

/// Sets this machine's name, [`machines::LOCAL`] when emptied.
fn set_local_label(label: &str, cx: &mut App) {
    let label: SharedString = if label.trim().is_empty() {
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

/// Removes machine `id`, and its bridge token from the keychain.
fn remove_machine(id: &MachineId, cx: &mut App) {
    let bridge = cx
        .global::<Settings>()
        .machine(id.as_str())
        .is_some_and(|machine| matches!(machine.reach, Reach::Bridge { .. }));
    update(cx, |settings| {
        settings.machines.retain(|machine| machine.id != *id);
    });
    if bridge {
        forget_token(id, cx);
    }
}
