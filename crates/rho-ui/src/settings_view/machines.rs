//! The Machines page: this machine's name, icon and clone folder, then each
//! remote machine, with its name and icon, what it is reached over, its
//! clone folder, and Remove: an ssh machine's `rho` there, or a bridge
//! machine's address and token. Then a form to add one over ssh or over
//! its daemon's WebSocket bridge, and last settings sync between two
//! machines ([`super::sync`]). Adding a machine connects to it at once;
//! removing one drops its sessions from the sidebar, and they stay on the
//! machine. A bridge machine's own rows are in [`bridge`].

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputGroup, InputGroupAddon, InputGroupButton, InputState},
    popover::{Popover, PopoverState},
    radio::{Radio, RadioGroup},
    setting::{SettingField, SettingGroup, SettingItem, SettingPage},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
};
use gpui_kit::{
    div, rems, Anchor, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, Window,
};
use rho_ui_core::{BridgeAddress, BridgePaste, LocalNetwork};

use self::bridge::{
    forget_token, note_trust, pair_and_keep, read_paste, BridgeFields, Note, Paired, Unkept,
};
use super::{update, SettingsView, CONTROL_REMS};
use crate::{
    design::space,
    machine_icon::{MachineIcon, GROUPS},
    machines::{self, host_problem, MachineId, Machines, Reach, RemoteMachine, DEFAULT_REMOTE_RHO},
    rho_install::Installs,
    settings::Settings,
};

mod bridge;
mod rho;

/// The page's own state: this machine's name and clone folder, the machine
/// being added, and each remote machine's fields. This machine's name and
/// clone folder apply as typed, and follow the settings when another
/// window changes them.
pub(super) struct MachineFields {
    local_name: Entity<InputState>,
    local_clone_folder: Entity<InputState>,
    /// How the machine being added is reached.
    adding: Adding,
    new_host: Entity<InputState>,
    /// A bridge's pairing string, or its token alone for a bridge run by
    /// hand, which [`Self::new_address`] then joins.
    new_paste: Entity<InputState>,
    /// Whether [`Self::new_paste`] held a token alone when last changed,
    /// so the keyboard moves to [`Self::new_address`] once as one arrives.
    token_alone: bool,
    new_address: Entity<InputState>,
    /// Why the machine typed can't be added, once Add was pressed, with
    /// the network to trust where a pasted code's `ws://` would cross it.
    problem: Option<Note>,
    /// The networks the user trusted for the pasted code, which the machine
    /// keeps once added.
    trusted: Vec<LocalNetwork>,
    /// A pasted code's token the keychain didn't keep.
    unkept: Unkept,
    /// Redeems a new bridge machine's code, then keeps its token in the
    /// keychain, before the machine joins the settings.
    keeping: Option<Task<()>>,
    remote: Vec<RemoteFields>,
    _subscriptions: [Subscription; 6],
}

/// How the machine being added is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Adding {
    Ssh,
    Bridge,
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

/// What an empty clone folder means, on any machine.
const DEFAULT_CLONE_FOLDER: &str = "$RHO_HOME/projects";

impl MachineFields {
    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, SettingsView>) -> Self {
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
        let new_host =
            cx.new(|cx| InputState::new(window, cx).placeholder("SSH host, such as workstation"));
        let new_address = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Address, such as ws://100.101.102.103:8766")
        });
        let new_paste = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Pairing string, rho_pair_…")
        });
        let [host_typed, address_typed, paste_typed] =
            [&new_host, &new_address, &new_paste].map(|input| {
                cx.subscribe_in(
                    input,
                    window,
                    |this, input, event: &InputEvent, window, cx| match event {
                        InputEvent::PressEnter { .. } => this.add_machine(window, cx),
                        InputEvent::Change => {
                            this.machines.problem = None;
                            if *input == this.machines.new_paste {
                                this.machines.trusted.clear();
                                this.pasted(window, cx);
                            }
                            cx.notify();
                        }
                        InputEvent::Focus | InputEvent::Blur => {}
                    },
                )
            });
        // Machines come and go from this page, or from another window's.
        let machines = cx.observe_global_in::<Settings>(window, |this, window, cx| {
            this.sync_local_name(window, cx);
            this.sync_local_clone_folder(window, cx);
            this.sync_machine_fields(window, cx);
        });
        Self {
            local_name,
            local_clone_folder,
            adding: Adding::Ssh,
            new_host,
            new_paste,
            token_alone: false,
            new_address,
            problem: None,
            trusted: Vec::new(),
            unkept: Unkept::default(),
            keeping: None,
            remote: Vec::new(),
            _subscriptions: [
                local_name_typed,
                local_folder_typed,
                host_typed,
                address_typed,
                paste_typed,
                machines,
            ],
        }
    }
}

impl SettingsView {
    /// Adds the machine typed, or says why it can't be one.
    fn add_machine(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        match self.machines.adding {
            Adding::Ssh => self.add_ssh_machine(window, cx),
            Adding::Bridge => self.add_bridge_machine(window, cx),
        }
    }

    /// Adds the typed host as a machine reached over ssh.
    fn add_ssh_machine(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        // A bridge machine being added holds the next free ID.
        if self.machines.keeping.is_some() {
            return;
        }
        let host = self.machines.new_host.read(cx).value().trim().to_owned();
        let settings = cx.global::<Settings>();
        let known = settings.machines.iter().any(
            |machine| matches!(&machine.reach, Reach::Ssh { host: known, .. } if *known == host),
        );
        let problem = host_problem(&host).or(known.then_some("That machine is on the list."));
        if let Some(problem) = problem {
            return self.say(problem, cx);
        }
        let id = settings.new_machine_id(&host);
        let machine = RemoteMachine {
            id,
            ..RemoteMachine::new(&host)
        };
        update(cx, |settings| settings.machines.push(machine));
        self.machines.problem = None;
        self.machines
            .new_host
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    /// A token alone pasted for a bridge brings the address field, with
    /// the keyboard.
    fn pasted(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let token_alone = matches!(
            read_paste(&self.machines.new_paste, cx),
            Some(Ok(BridgePaste::Token(_)))
        );
        if token_alone && !self.machines.token_alone {
            self.machines
                .new_address
                .update(cx, |input, cx| input.focus(window, cx));
        }
        self.machines.token_alone = token_alone;
    }

    /// Keeps the pasted token in the keychain, then adds the machine
    /// reached over its bridge: at the pairing string's address and by its
    /// name, or at the address typed beside a token alone. A one-time code
    /// is redeemed for the token first.
    fn add_bridge_machine(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.machines.keeping.is_some() {
            return;
        }
        let paste = match read_paste(&self.machines.new_paste, cx) {
            None => return self.say("Paste the pairing string.", cx),
            // Already said under the field.
            Some(Err(_)) => return,
            Some(Ok(paste)) => paste,
        };
        let (address, name) = match &paste {
            BridgePaste::Pairing { address, name, .. }
            | BridgePaste::Code { address, name, .. } => (address.clone(), name.clone()),
            BridgePaste::Token(_) => {
                match BridgeAddress::parse(&self.machines.new_address.read(cx).value()) {
                    Ok(address) => (address, String::new()),
                    Err(problem) => return self.say(problem, cx),
                }
            }
        };
        if bridge_machine_at(&address, cx).is_some() {
            return self.say("That machine is on the list.", cx);
        }
        let base = if name.is_empty() {
            address.host()
        } else {
            name.clone()
        };
        let id = cx.global::<Settings>().new_machine_id(&base);
        let trusted = self.machines.trusted.clone();
        let paired = pair_and_keep(&id, &paste, trusted.clone(), &self.machines.unkept, cx);
        self.machines.problem = None;
        self.machines.keeping = Some(cx.spawn_in(window, async move |this, cx| {
            let Paired { note, unkept } = paired.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.machines.keeping = None;
                this.machines.unkept = unkept;
                this.machines.problem = note;
                if this.machines.problem.is_none() {
                    let machine = RemoteMachine {
                        label: name,
                        ..RemoteMachine::bridge(id, address, trusted)
                    };
                    update(cx, |settings| settings.machines.push(machine));
                    this.machines.token_alone = false;
                    this.machines.trusted.clear();
                    for input in [&this.machines.new_paste, &this.machines.new_address] {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The user trusts `network`, which the pasted code's `ws://` would
    /// cross: Add again, crossing it, and the machine keeps the trust.
    fn trust_for_add(
        &mut self,
        network: &LocalNetwork,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.machines.trusted.push(network.clone());
        self.add_bridge_machine(window, cx);
    }

    /// Says `problem` under the Add machine form.
    fn say(&mut self, problem: impl Into<SharedString>, cx: &mut Context<'_, Self>) {
        self.machines.problem = Some(Note::says(problem));
        cx.notify();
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
    /// that are gone, and shows each bridge machine's address as the
    /// settings hold it, as after its token row moved it.
    pub(super) fn sync_machine_fields(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let machines = cx.global::<Settings>().machines.clone();
        self.machines
            .remote
            .retain(|fields| machines.iter().any(|machine| machine.id == fields.id));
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

    /// The Machines page. Each machine's controls are named for a screen
    /// reader by [`Machines::control_name`].
    pub(super) fn machines_page(&self, cx: &mut Context<'_, Self>) -> SettingPage {
        let machines = self.machine_list.read(cx);
        let local = MachineId::local();
        let view = cx.entity().downgrade();
        let remote: Vec<SettingGroup> = self
            .machines
            .remote
            .iter()
            .map(|fields| machine_group(fields, machines, &self.installs, &view, cx))
            .collect();
        let this_machine = SettingGroup::new()
            .title("This machine")
            .item(SettingItem::new(
                Field::Name.title(),
                field_input(Field::Name, &local, machines, &self.machines.local_name),
            ))
            .item(SettingItem::new(
                Field::CloneFolder.title(),
                field_input(
                    Field::CloneFolder,
                    &local,
                    machines,
                    &self.machines.local_clone_folder,
                ),
            ));
        SettingPage::new("Machines")
            .icon(Lucide::Server)
            .header_style(&super::page_header())
            .group(this_machine)
            .groups(remote)
            .group(self.add_group(cx))
            .groups(self.sync_groups(cx))
    }

    /// The form to add a machine: over ssh by its host, or over its bridge
    /// by its pairing string, or a token and the address it needs, with
    /// why the typed one can't be added.
    fn add_group(&self, cx: &mut Context<'_, Self>) -> SettingGroup {
        let fields = &self.machines;
        let adding = fields.adding;
        let (host, paste, address) = (
            fields.new_host.clone(),
            fields.new_paste.clone(),
            fields.new_address.clone(),
        );
        let pasted = match adding {
            Adding::Ssh => None,
            Adding::Bridge => read_paste(&fields.new_paste, cx),
        };
        let problem = match &pasted {
            Some(Err(problem)) => Some(Note::says(problem.to_string())),
            _ => fields.problem.clone(),
        };
        let keeping = fields.keeping.is_some();
        let view = cx.entity().downgrade();
        let theme = cx.theme();
        let (danger, muted, foreground) = (theme.danger, theme.muted_foreground, theme.foreground);
        SettingGroup::new()
            .title("Add machine")
            .item(SettingItem::render(move |options, _, _| {
                let size = options.size();
                let add = {
                    let view = view.clone();
                    Button::new("add-machine")
                        .primary()
                        .with_size(size)
                        .label("Add")
                        .disabled(keeping)
                        .loading(keeping)
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| this.add_machine(window, cx));
                        })
                };
                let field = |input: &Entity<InputState>, id: &'static str| {
                    Input::new(input).id(id).with_size(size)
                };
                let form = match adding {
                    Adding::Ssh => h_flex()
                        .gap_2()
                        .child(div().flex_1().child(field(&host, "new-machine-host")))
                        .child(add)
                        .into_any_element(),
                    Adding::Bridge => {
                        let paired = match &pasted {
                            Some(Ok(
                                BridgePaste::Pairing { address, name, .. }
                                | BridgePaste::Code { address, name, .. },
                            )) => Some(paired_line(name, address, foreground, muted)),
                            _ => None,
                        };
                        let token_alone = matches!(pasted, Some(Ok(BridgePaste::Token(_))));
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        div().flex_1().child(
                                            field(&paste, "new-machine-paste").mask_toggle(),
                                        ),
                                    )
                                    .child(add),
                            )
                            .children(token_alone.then(|| field(&address, "new-machine-address")))
                            .children(paired)
                            .into_any_element()
                    }
                };
                v_flex()
                    .w_full()
                    .gap_2()
                    .children(reach_choice(adding, &view))
                    .child(form)
                    .children(problem.clone().map(|Note { text: note, .. }| {
                        div()
                            .id("new-machine-note")
                            .test_support()
                            .aria_label(note.clone())
                            .text_xs()
                            .text_color(danger)
                            .child(note)
                    }))
                    .children(note_trust(
                        "new-machine-trust".into(),
                        problem.as_ref(),
                        size,
                        &view,
                        SettingsView::trust_for_add,
                    ))
            }))
    }
}

/// The machine a pairing string names, once read: its name, then its
/// bridge's address.
fn paired_line(
    name: &str,
    address: &BridgeAddress,
    foreground: gpui_kit::Hsla,
    muted: gpui_kit::Hsla,
) -> impl IntoElement {
    let spoken = if name.is_empty() {
        address.to_string()
    } else {
        format!("{name}, {address}")
    };
    h_flex()
        .id("new-machine-paired")
        .test_support()
        .aria_label(SharedString::from(spoken))
        .gap_1()
        .min_w_0()
        .text_sm()
        .child(Icon::new(Lucide::Globe).small().text_color(muted))
        .children((!name.is_empty()).then(|| {
            div()
                .flex_shrink_0()
                .max_w(rems(14.))
                .truncate()
                .text_color(foreground)
                .child(name.to_owned())
        }))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(muted)
                .child(address.to_string()),
        )
}

/// The bridge machine reached at `address`, if one is.
fn bridge_machine_at(address: &BridgeAddress, cx: &App) -> Option<MachineId> {
    cx.global::<Settings>()
        .machines
        .iter()
        .find(
            |machine| matches!(&machine.reach, Reach::Bridge { address: at, .. } if at == address),
        )
        .map(RemoteMachine::id)
}

/// Whether the machine being added is reached over ssh or its bridge. A
/// browser offers ssh alone: it can't send a bridge its token.
fn reach_choice(adding: Adding, view: &gpui_kit::WeakEntity<SettingsView>) -> Option<RadioGroup> {
    if cfg!(target_family = "wasm") {
        return None;
    }
    let view = view.clone();
    let selected = match adding {
        Adding::Ssh => 0,
        Adding::Bridge => 1,
    };
    Some(
        RadioGroup::horizontal("add-machine-reach")
            .selected_index(Some(selected))
            .child(Radio::new("add-machine-ssh").label("ssh"))
            .child(Radio::new("add-machine-bridge").label("WebSocket bridge"))
            .on_click(move |ix: &usize, _, cx| {
                let adding = if *ix == 1 {
                    Adding::Bridge
                } else {
                    Adding::Ssh
                };
                let _ = view.update(cx, |this, cx| {
                    this.machines.adding = adding;
                    this.machines.problem = None;
                    cx.notify();
                });
            }),
    )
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

/// One remote machine, titled by its ID: its name, what it is reached
/// over and how, a bridge machine's Rho, its clone folder, and Remove,
/// each named after it as `machines` call it.
fn machine_group(
    fields: &RemoteFields,
    machines: &Machines,
    installs: &Entity<Installs>,
    view: &gpui_kit::WeakEntity<SettingsView>,
    cx: &App,
) -> SettingGroup {
    let id = &fields.id;
    let group = SettingGroup::new()
        .title(id.to_string())
        .item(SettingItem::new(
            Field::Name.title(),
            field_input(Field::Name, id, machines, &fields.name),
        ));
    let group = match &fields.reached {
        Reached::Ssh { rho } => {
            group
                .item(reached_over(id, Lucide::Terminal, "ssh"))
                .item(SettingItem::new(
                    Field::Rho.title(),
                    field_input(Field::Rho, id, machines, rho),
                ))
        }
        Reached::Bridge(bridge) => group
            .item(reached_over(id, Lucide::Globe, "WebSocket bridge"))
            .item(bridge::address_item(id, bridge, machines, view, cx))
            .item(bridge::token_item(id, bridge, machines, view, cx))
            .items(rho::rho_items(id, machines, installs, cx)),
    };
    let remove_id = id.clone();
    let remove_name = SharedString::from(format!("Remove {}", machines.spoken_label(id)));
    let group = group.item(SettingItem::new(
        Field::CloneFolder.title(),
        field_input(Field::CloneFolder, id, machines, &fields.clone_folder),
    ));
    // A browser can't reach the keychain the token is in: the desktop app
    // removes a bridge machine, and its token with it.
    if cfg!(target_family = "wasm") && matches!(fields.reached, Reached::Bridge(_)) {
        return group;
    }
    group.item(SettingItem::new(
        "Remove machine",
        SettingField::render(move |options, _, _| {
            let id = remove_id.clone();
            Button::new(SharedString::from(format!("remove-machine-{id}")))
                .outline()
                .with_size(options.size())
                .label("Remove")
                .accessibility_label(remove_name.clone())
                .on_click(move |_, _, cx| remove_machine(&id, cx))
        }),
    ))
}

/// What `machine` is reached over, which stays as it was added.
fn reached_over(machine: &MachineId, icon: Lucide, how: &'static str) -> SettingItem {
    let id = SharedString::from(format!("machine-reached-{machine}"));
    SettingItem::new(
        "Reached over",
        SettingField::render(move |_, _, cx| {
            let muted = cx.theme().muted_foreground;
            h_flex()
                .id(id.clone())
                .test_support()
                .aria_label(how)
                .gap_1()
                .text_sm()
                .text_color(muted)
                .child(Icon::new(icon).small().text_color(muted))
                .child(how)
        }),
    )
}

/// A text field a machine has on the page.
#[derive(Clone, Copy)]
enum Field {
    Name,
    Rho,
    Address,
    CloneFolder,
}

impl Field {
    /// What its row says, which begins its accessible name.
    fn title(self) -> &'static str {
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

/// `field` of `machine`, a text field the page keeps the state of, so it
/// can show a default as its placeholder. Its element ID is
/// `{field id}-{machine}`, and `machines` name it for assistive technology.
/// The Name field starts with the machine's icon, which chooses another:
/// an addon of a Kit input group, which leaves the button room in the
/// frame and starts the text after it.
fn field_input(
    field: Field,
    machine: &MachineId,
    machines: &Machines,
    state: &Entity<InputState>,
) -> SettingField<SharedString> {
    let state = state.clone();
    let id = SharedString::from(format!("{}-{machine}", field.id()));
    let name = machines.control_name(field.title(), machine);
    let icon = matches!(field, Field::Name).then(|| IconPicker {
        machine: machine.clone(),
        icon: machines.icon(machine),
        name: machines.control_name("Icon", machine),
    });
    SettingField::render(move |options, _, cx| {
        let input = Input::new(&state).id(id.clone()).aria_label(name.clone());
        match icon.clone() {
            // `=`, which no host has, keeps it apart from another machine's.
            Some(icon) => InputGroup::new(SharedString::from(format!("{id}=group")))
                .with_size(options.size())
                .w(rems(CONTROL_REMS))
                // The fields below it are Inputs: a group is clear in light
                // mode, where an Input fills with the background.
                .bg(cx.theme().input_background())
                .addon(
                    InputGroupAddon::new("icon")
                        // 4 px from the border, beside the 3 px above and
                        // below the button; Kit's own 6 px is twice that.
                        .pl(space::PART)
                        .child(icon.render(cx)),
                )
                .input(input)
                .into_any_element(),
            None => input
                .with_size(options.size())
                .w(rems(CONTROL_REMS))
                .into_any_element(),
        }
    })
}

/// The button a machine's Name field starts with: its icon, which opens a
/// grid of every [`MachineIcon`] to choose another.
#[derive(Clone)]
struct IconPicker {
    machine: MachineId,
    icon: MachineIcon,
    /// Its accessible name, "Icon on {machine}".
    name: SharedString,
}

impl IconPicker {
    fn render(self, cx: &App) -> impl IntoElement {
        let Self {
            machine,
            icon,
            name,
        } = self;
        // The icon is a child, not `.icon()`: Kit sizes a button with an
        // icon alone square, which leaves its caret no room.
        let button = InputGroupButton::new(SharedString::from(format!("machine-icon-{machine}")))
            .child(Icon::new(icon).small())
            .dropdown_caret(true)
            .accessibility_label(name)
            .tooltip(icon.title());
        let button = if cx.theme().is_dark() {
            button.custom(ghost_in_dark(cx))
        } else {
            button
        };
        Popover::new(SharedString::from(format!("machine-icons-{machine}")))
            // Opens leftward from the field, inside the dialog.
            .anchor(Anchor::TopRight)
            .trigger(button)
            .content(move |_, _, cx| icon_grid(&machine, icon, cx))
    }
}

/// The hover and selected colors of a ghost button in dark mode, for the
/// icon picker. In an input group, Kit swaps a ghost button's own colors
/// for `muted` x 0.5 on hover and `muted` when selected (`InputGroupButton`,
/// `render_in_group`). On rho Dark, `muted` is about the field's own color,
/// so neither state showed. Light mode keeps Kit's colors, which show there.
fn ghost_in_dark(cx: &App) -> ButtonCustomVariant {
    let theme = cx.theme();
    ButtonCustomVariant::new(cx)
        .hover(theme.accent.opacity(0.5))
        .active(theme.secondary_active)
}

/// Every icon `machine` can show, in [`GROUPS`], `chosen` selected.
/// Choosing one sets it and closes the popover.
fn icon_grid(
    machine: &MachineId,
    chosen: MachineIcon,
    cx: &mut Context<'_, PopoverState>,
) -> impl IntoElement {
    let popover = cx.entity();
    let muted = cx.theme().muted_foreground;
    v_flex()
        .gap_1()
        .children(GROUPS.iter().map(|(title, icons)| {
            v_flex()
                .gap_0p5()
                .child(div().text_xs().text_color(muted).child(*title))
                .child(h_flex().gap_0p5().children(icons.iter().map(|&icon| {
                    let (machine, popover) = (machine.clone(), popover.clone());
                    // `=`, which no host has, keeps it apart from the
                    // trigger of another machine.
                    Button::new(SharedString::from(format!(
                        "machine-icon-{machine}={}",
                        icon.name()
                    )))
                    .ghost()
                    .icon(icon)
                    .selected(icon == chosen)
                    .toggled(icon == chosen)
                    .accessibility_label(icon.title())
                    .tooltip(icon.title())
                    .on_click(move |_, window, cx| {
                        set_icon(&machine, icon, cx);
                        popover.update(cx, |state, cx| state.dismiss(window, cx));
                    })
                })))
        }))
}

/// Sets the icon `machine` shows.
fn set_icon(machine: &MachineId, icon: MachineIcon, cx: &mut App) {
    update(cx, |settings| settings.set_icon(machine, icon));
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
