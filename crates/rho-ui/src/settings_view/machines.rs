//! The Machines page: this machine's name, icon and clone folder, then each
//! remote machine rho-ui reaches over SSH, with its name and icon, the `rho` it runs
//! there, its clone folder, and Remove, then a field to add one, and last
//! settings sync between two machines ([`super::sync`]). Adding a machine
//! connects to it at once; removing one drops its sessions from the
//! sidebar, and they stay on the machine.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputGroup, InputGroupAddon, InputGroupButton, InputState},
    popover::{Popover, PopoverState},
    setting::{SettingField, SettingGroup, SettingItem, SettingPage},
    v_flex, ActiveTheme as _, Icon, Selectable as _, Sizable as _,
};
use gpui_kit::{
    div, rems, Anchor, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window,
};

use super::{update, SettingsView, CONTROL_REMS};
use crate::{
    design::space,
    machine_icon::{MachineIcon, GROUPS},
    machines::{self, host_problem, MachineId, Machines, RemoteMachine, DEFAULT_REMOTE_RHO},
    settings::Settings,
};

/// The page's own state: this machine's name and clone folder, the host
/// being typed, and each remote machine's fields. This machine's name and
/// clone folder apply as typed, and follow the settings when another
/// window changes them.
pub(super) struct MachineFields {
    local_name: Entity<InputState>,
    local_clone_folder: Entity<InputState>,
    new_host: Entity<InputState>,
    /// Why the typed host can't be added, once Add was pressed.
    problem: Option<SharedString>,
    remote: Vec<RemoteFields>,
    _subscriptions: [Subscription; 4],
}

/// One remote machine's fields. Its name shows the host while empty and
/// applies as typed, as does its clone folder; its `rho` program applies
/// on Enter or when it loses the keyboard, as a change reconnects to the
/// machine.
struct RemoteFields {
    host: String,
    name: Entity<InputState>,
    rho: Entity<InputState>,
    clone_folder: Entity<InputState>,
    _subscriptions: [Subscription; 3],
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
        let subscription = cx.subscribe_in(
            &new_host,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.add_machine(window, cx),
                InputEvent::Change => {
                    if this.machines.problem.take().is_some() {
                        cx.notify();
                    }
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );
        // Machines come and go from this page, or from another window's.
        let machines = cx.observe_global_in::<Settings>(window, |this, window, cx| {
            this.sync_local_name(window, cx);
            this.sync_local_clone_folder(window, cx);
            this.sync_machine_fields(window, cx);
        });
        Self {
            local_name,
            local_clone_folder,
            new_host,
            problem: None,
            remote: Vec::new(),
            _subscriptions: [local_name_typed, local_folder_typed, subscription, machines],
        }
    }
}

impl SettingsView {
    /// Adds the typed host as a machine, or says why it can't be one.
    fn add_machine(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let host = self.machines.new_host.read(cx).value().trim().to_owned();
        let known = cx.global::<Settings>().machine(&host).is_some();
        let problem = host_problem(&host).or(known.then_some("That machine is on the list"));
        if let Some(problem) = problem {
            self.machines.problem = Some(problem.into());
            cx.notify();
            return;
        }
        update(cx, |settings| {
            settings.machines.push(RemoteMachine::new(&host));
        });
        self.machines.problem = None;
        self.machines
            .new_host
            .update(cx, |input, cx| input.set_value("", window, cx));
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

    /// Gives each remote machine its fields, and drops the fields of
    /// machines that are gone.
    pub(super) fn sync_machine_fields(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let machines = cx.global::<Settings>().machines.clone();
        self.machines
            .remote
            .retain(|fields| machines.iter().any(|machine| machine.host == fields.host));
        for machine in machines {
            if self
                .machines
                .remote
                .iter()
                .any(|fields| fields.host == machine.host)
            {
                continue;
            }
            let name = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(machine.host.clone())
                    .default_value(machine.label.clone())
            });
            let rho = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(DEFAULT_REMOTE_RHO)
                    .default_value(machine.rho.clone())
            });
            let clone_folder = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(DEFAULT_CLONE_FOLDER)
                    .default_value(machine.clone_folder.clone())
            });
            let name_host = machine.host.clone();
            let rho_host = machine.host.clone();
            let folder_host = machine.host.clone();
            let subscriptions = [
                cx.subscribe_in(&name, window, move |_, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        let label = input.read(cx).value().trim().to_owned();
                        set_label(&name_host, label, cx);
                    }
                }),
                cx.subscribe_in(&rho, window, move |_, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        let rho = input.read(cx).value().trim().to_owned();
                        set_rho(&rho_host, rho, cx);
                    }
                }),
                cx.subscribe_in(
                    &clone_folder,
                    window,
                    move |_, input, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Change) {
                            let folder = input.read(cx).value().trim().to_owned();
                            set_clone_folder(&folder_host, folder, cx);
                        }
                    },
                ),
            ];
            self.machines.remote.push(RemoteFields {
                host: machine.host,
                name,
                rho,
                clone_folder,
                _subscriptions: subscriptions,
            });
        }
    }

    /// The Machines page. Each machine's controls are named for a screen
    /// reader by [`Machines::control_name`].
    pub(super) fn machines_page(&self, cx: &mut Context<'_, Self>) -> SettingPage {
        let machines = self.machine_list.read(cx);
        let local = MachineId::local();
        let remote: Vec<SettingGroup> = self
            .machines
            .remote
            .iter()
            .map(|fields| machine_group(fields, machines))
            .collect();
        let this_machine = SettingGroup::new()
            .title("This machine")
            .item(
                SettingItem::new(
                    Field::Name.title(),
                    field_input(Field::Name, &local, machines, &self.machines.local_name),
                )
                .description(NAME_NOTE),
            )
            .item(
                SettingItem::new(
                    Field::CloneFolder.title(),
                    field_input(
                        Field::CloneFolder,
                        &local,
                        machines,
                        &self.machines.local_clone_folder,
                    ),
                )
                .description(CLONE_FOLDER_NOTE),
            );
        SettingPage::new("Machines")
            .icon(Lucide::Server)
            .header_style(&super::page_header())
            .group(this_machine)
            .groups(remote)
            .group(self.add_group(cx))
            .groups(self.sync_groups(cx))
    }

    /// The field to add a machine by its SSH host, with a note that says
    /// which hosts work, or why the typed one can't be added.
    fn add_group(&self, cx: &mut Context<'_, Self>) -> SettingGroup {
        let input = self.machines.new_host.clone();
        let problem = self.machines.problem.clone();
        let view = cx.entity().downgrade();
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        SettingGroup::new()
            .title("Add machine")
            .item(SettingItem::render(move |options, _, _| {
                let view = view.clone();
                let note: SharedString = problem
                    .clone()
                    .unwrap_or_else(|| "Any host ssh reaches without a password prompt.".into());
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div().flex_1().child(
                                    Input::new(&input)
                                        .id("new-machine-host")
                                        .with_size(options.size()),
                                ),
                            )
                            .child(
                                Button::new("add-machine")
                                    .primary()
                                    .with_size(options.size())
                                    .label("Add")
                                    .on_click(move |_, window, cx| {
                                        let _ = view
                                            .update(cx, |this, cx| this.add_machine(window, cx));
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("new-machine-note")
                            .test_support()
                            .aria_label(note.clone())
                            .text_xs()
                            .text_color(if problem.is_some() { danger } else { muted })
                            .child(note),
                    )
            }))
    }
}

/// One remote machine, titled by its host: its name, its `rho` program,
/// its clone folder, and Remove, each named after it as `machines` call it.
fn machine_group(fields: &RemoteFields, machines: &Machines) -> SettingGroup {
    let host = fields.host.clone();
    let id = MachineId::remote(&host);
    let remove_host = host.clone();
    let remove_name = SharedString::from(format!("Remove {}", machines.spoken_label(&id)));
    SettingGroup::new()
        .title(host.clone())
        .item(
            SettingItem::new(
                Field::Name.title(),
                field_input(Field::Name, &id, machines, &fields.name),
            )
            .description(NAME_NOTE),
        )
        .item(
            SettingItem::new(
                Field::Rho.title(),
                field_input(Field::Rho, &id, machines, &fields.rho),
            )
            .description("Use an absolute path if ssh can't find it."),
        )
        .item(
            SettingItem::new(
                Field::CloneFolder.title(),
                field_input(Field::CloneFolder, &id, machines, &fields.clone_folder),
            )
            .description(CLONE_FOLDER_NOTE),
        )
        .item(
            SettingItem::new(
                "Remove machine",
                SettingField::render(move |options, _, _| {
                    let host = remove_host.clone();
                    Button::new(SharedString::from(format!("remove-machine-{host}")))
                        .outline()
                        .with_size(options.size())
                        .label("Remove")
                        .accessibility_label(remove_name.clone())
                        .on_click(move |_, _, cx| {
                            let host = host.clone();
                            update(cx, |settings| {
                                settings.machines.retain(|machine| machine.host != host);
                            });
                        })
                }),
            )
            .description(format!("Its sessions stay on {host}.")),
        )
}

/// A text field a machine has on the page.
#[derive(Clone, Copy)]
enum Field {
    Name,
    Rho,
    CloneFolder,
}

impl Field {
    /// What its row says, which begins its accessible name.
    fn title(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Rho => "Rho path",
            Self::CloneFolder => "Clone folder",
        }
    }

    /// What its element ID begins with; the machine's ID ends it.
    fn id(self) -> &'static str {
        match self {
            Self::Name => "machine-name",
            Self::Rho => "machine-rho",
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
            // Over the row's description, inside the dialog.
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

/// What a Name field says under it.
const NAME_NOTE: &str = "Shown, with its icon, beside what runs on it.";

/// What a clone folder field says under it; the field shows the default.
const CLONE_FOLDER_NOTE: &str = "Where the project list clones repositories.";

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

/// Sets the clone folder of the machine at `host`.
fn set_clone_folder(host: &str, folder: String, cx: &mut App) {
    let unchanged = cx
        .global::<Settings>()
        .machine(host)
        .is_some_and(|machine| machine.clone_folder == folder);
    if unchanged {
        return;
    }
    update(cx, |settings| {
        if let Some(machine) = settings.machine_mut(host) {
            machine.clone_folder = folder;
        }
    });
}

/// Sets the label of the machine at `host`; empty shows the host.
fn set_label(host: &str, label: String, cx: &mut App) {
    let unchanged = cx
        .global::<Settings>()
        .machine(host)
        .is_some_and(|machine| machine.label == label);
    if unchanged {
        return;
    }
    update(cx, |settings| {
        if let Some(machine) = settings.machine_mut(host) {
            machine.label = label;
        }
    });
}

/// Sets the `rho` program of the machine at `host`; empty means
/// [`DEFAULT_REMOTE_RHO`].
fn set_rho(host: &str, rho: String, cx: &mut App) {
    let rho = if rho.is_empty() {
        DEFAULT_REMOTE_RHO.to_owned()
    } else {
        rho
    };
    let unchanged = cx
        .global::<Settings>()
        .machine(host)
        .is_some_and(|machine| machine.rho == rho);
    if unchanged {
        return;
    }
    update(cx, |settings| {
        if let Some(machine) = settings.machine_mut(host) {
            machine.rho = rho;
        }
    });
}
