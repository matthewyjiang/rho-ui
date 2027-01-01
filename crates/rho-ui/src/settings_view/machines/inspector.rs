//! A machine in the inspector: who it is and how it is doing, how adding
//! the machines it is linked with is coming along ([`super::join`]), what
//! isn't finished of setting it up ([`super::setup`]), its
//! paired devices ([`super::devices`]), then its settings. One rho-ui can't
//! reach says why under its head, with Reconnect. Every machine has
//! a name, an icon and a clone folder; an ssh machine has its host and the
//! `rho` it runs there, and a bridge machine its address, its token and its Rho
//! ([`super::bridge`], [`super::rho`]). A remote machine ends with Remove,
//! which asks first. Each control is named for a screen reader by
//! [`Machines::control_name`], after the machine it belongs to.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex,
    input::{Input, InputGroup, InputGroupAddon, InputGroupButton, InputState},
    popover::{Popover, PopoverState},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, Size,
};
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};

use rho_ui_core::{KeyThere, SshFailure};

use super::rows::{section, Row};
use super::{
    bridge, is_bridge, list, remove_machine, rho, Field, Reached, RemoteFields, SettingsView,
    CONTROL_REMS, HIDE_ROOM,
};
use crate::{
    confirm::{Confirmation, Stakes},
    design::{problem_line, space, TOOL},
    machine_icon::{MachineIcon, GROUPS},
    machines::{self, DaemonAction, KnownDaemons, MachineId, MachineStatus, Machines, Unreached},
    menus::{fit_popover, scrolled},
    rho_install::{render_install, Offer},
    settings::{update, Settings},
    updates::UpdateRho,
};

/// The machine the inspector shows, with the fields the page keeps for it.
enum Shown<'a> {
    Local,
    Remote(&'a RemoteFields),
    /// A remote machine the page has no fields for yet: they come as the
    /// settings that add it are seen.
    Unknown,
}

impl SettingsView {
    /// What the inspector shows of machine `id`: who it is, its devices,
    /// its MCP server, then its settings, then Remove.
    pub(super) fn machine_inspector(
        &self,
        id: &MachineId,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let view = cx.entity().downgrade();
        let machines = self.machine_list.read(cx);
        let head = head(id, machines, self.machine_menu(id, cx), cx);
        let shown = if id.is_local() {
            Shown::Local
        } else {
            self.machines
                .remote
                .iter()
                .find(|fields| fields.id == *id)
                .map_or(Shown::Unknown, Shown::Remote)
        };
        let field = |field, state| field_row(field, id, state, window, cx);
        let mut rows = match shown {
            Shown::Unknown => return vec![head],
            Shown::Local => vec![
                field(Field::Name, &self.machines.local_name),
                field(Field::CloneFolder, &self.machines.local_clone_folder),
            ],
            Shown::Remote(fields) => {
                let mut rows = vec![field(Field::Name, &fields.name)];
                match &fields.reached {
                    Reached::Ssh {
                        host,
                        host_problem,
                        rho,
                    } => {
                        rows.push(reached_over(id, Lucide::Terminal, "ssh", cx));
                        rows.push(host_row(id, host, host_problem.as_ref(), cx));
                        rows.push(field(Field::Rho, rho));
                    }
                    Reached::Bridge(bridge) => {
                        rows.push(reached_over(id, Lucide::Globe, "WebSocket bridge", cx));
                        rows.push(
                            bridge::address_row(id, bridge, machines, &view, cx).into_any_element(),
                        );
                        rows.push(
                            bridge::token_row(id, bridge, machines, &view, cx).into_any_element(),
                        );
                        rows.extend(rho::rho_rows(id, machines, &self.installs, cx));
                    }
                }
                rows.push(field(Field::CloneFolder, &fields.clone_folder));
                rows
            }
        };
        // First, as its card in the graph says so.
        rows.splice(0..0, self.outdated_link_row(id, cx));
        let settings = section(
            SharedString::from(format!("machine-settings-{id}")),
            None,
            rows,
        )
        .into_any_element();
        let remove = (!id.is_local()).then(|| {
            let (remove_id, machines) = (id.clone(), self.machine_list.clone());
            let label = list::spoken_label(id, cx);
            let removing = machines::token::is_removing(id, cx);
            let (shown, said) = if removing {
                ("Removing…", format!("Removing {label}…"))
            } else {
                ("Remove machine…", format!("Remove {label}"))
            };
            h_flex()
                .child(
                    Button::new(SharedString::from(format!("remove-machine-{id}")))
                        .outline()
                        .danger()
                        .label(shown)
                        .accessibility_label(said)
                        .disabled(removing)
                        .on_click(move |_, window, cx| {
                            let status = machines.read(cx).status(&remove_id);
                            let key = machines::key_after_removal(status);
                            confirm_removal(&remove_id, key, window, cx);
                        }),
                )
                .into_any_element()
        });
        std::iter::once(head)
            .chain(self.recovery(id, window, cx))
            .chain(self.unfinished_setup(id, window, cx))
            .chain(self.join_section(id, cx))
            .chain(self.removal_section(id, cx))
            .chain(self.device_sections(id, cx))
            .chain(self.vouch_section(id, cx))
            .chain(self.mcp_section(id, cx))
            .chain([settings])
            .chain(remove)
            .collect()
    }
}

impl SettingsView {
    fn recovery(
        &self,
        id: &MachineId,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let machines = self.machine_list.read(cx);
        let status = machines.status(id)?;
        if let MachineStatus::Offline(detail) = status {
            let title = format!(
                "Can't reach {}. Check that it's awake and online.",
                machines.label(id)
            );
            return Some(self.retry(id, title, detail.clone(), None, window, cx));
        }
        if id.is_local() || is_bridge(id, cx) {
            return unreached(id, &self.machine_list, cx);
        }
        let label = machines.label(id);
        let installs = self.installs.read(cx);
        let offer = installs.offer(id, cx);
        if let Some(install) = offer
            .as_ref()
            .and_then(|offer| render_install(&self.installs, id, Some(&label), offer, TOOL, cx))
        {
            return Some(install);
        }
        let ssh = match status {
            MachineStatus::Failed(failure) => failure.ssh.as_ref(),
            _ => None,
        };
        match (status, ssh) {
            (
                _,
                Some(
                    failure @ SshFailure::KeyRejected {
                        host,
                        detail,
                        offered,
                    },
                ),
            ) => {
                let key = offered.then(|| copy_key(host, cx));
                Some(self.retry(
                    id,
                    failure.to_string(),
                    detail.clone().into(),
                    key.map(IntoElement::into_any_element),
                    window,
                    cx,
                ))
            }
            (_, Some(SshFailure::Windows)) => Some(fix(
                id,
                SshFailure::Windows.to_string(),
                Self::pair_instead(cx),
                cx,
            )),
            (_, Some(SshFailure::Missing(_))) => {
                render_install(&self.installs, id, Some(&label), &Offer::Install, TOOL, cx)
            }
            (MachineStatus::OlderDaemon { .. }, _)
                if machines.restarts_older(id) && offer.is_none() =>
            {
                Some(self.restart(id, machines::OLDER_DAEMON, cx))
            }
            (MachineStatus::NewerDaemon, _) => Some(
                problem_line("machine-newer", machines::NEWER_DAEMON.into(), cx).into_any_element(),
            ),
            (MachineStatus::Ready { version, fit, .. }, _) if offer.is_none() => {
                let installed = installs.restart_runs(id, version);
                if *fit == machines::Fit::Older && !installed.is_some_and(machines::fit::is_enough)
                {
                    let text = format!(
                        "Rho {} required. {label} has {version}.",
                        machines::fit::needed()
                    );
                    return Some(fix(id, text, UpdateRho::new("machine-behind", id), cx));
                }
                let installed = installed?;
                let text = format!("Running Rho {version}; Rho {installed} is installed.");
                Some(self.restart(id, &text, cx))
            }
            _ => rho::ssh_update(id, machines, &self.installs, cx)
                .or_else(|| unreached(id, &self.machine_list, cx)),
        }
    }

    fn restart(&self, id: &MachineId, text: &str, cx: &App) -> AnyElement {
        let machines = self.machine_list.clone();
        let action = DaemonAction::Restart(id.clone());
        let button = Button::new("machine-restart")
            .outline()
            .small()
            .label("Restart…")
            .accessibility_label(list::control_name("Restart…", id, cx))
            .on_click(move |_, _, cx| machines::ask(&machines, action.clone(), cx));
        fix(id, text.to_owned(), button, cx)
    }

    fn pair_instead(cx: &Context<'_, Self>) -> Button {
        let view = cx.entity().downgrade();
        Button::new("machine-use-code")
            .outline()
            .small()
            .label("Use pairing code")
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, Self::pair_bridge_machine);
            })
    }

    fn retry(
        &self,
        id: &MachineId,
        title: String,
        detail: SharedString,
        help: Option<AnyElement>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let machines = self.machine_list.clone();
        let action = DaemonAction::Connect(id.clone());
        let retry = Button::new(SharedString::from(format!("machine-connect-{id}")))
            .outline()
            .small()
            .label("Retry")
            .accessibility_label(list::control_name("Retry", id, cx))
            .on_click(move |_, _, cx| machines::ask(&machines, action.clone(), cx));
        let details = (detail.as_ref() != title).then(|| {
            fit_popover(Popover::new("machine-details"), window)
                .trigger(
                    Button::new("show-details")
                        .outline()
                        .small()
                        .label("Details"),
                )
                .content(move |_, _, _| {
                    scrolled(
                        div()
                            .max_w(rems(CONTROL_REMS))
                            .text_sm()
                            .child(detail.clone()),
                    )
                })
        });
        let keys = matches!(
            self.machine_list.read(cx).status(id),
            Some(MachineStatus::Failed(_))
        );
        let actions = h_flex()
            .flex_wrap()
            .gap_1()
            .children(details)
            .children(keys.then(|| Self::pair_instead(cx)))
            .child(retry);
        v_flex()
            .id(SharedString::from(format!("machine-unreached-{id}")))
            .test_support()
            .aria_label(SharedString::from(title.clone()))
            .text_sm()
            .gap_2()
            .child(div().text_color(cx.theme().warning).child(title))
            .children(help)
            .child(actions)
            .into_any_element()
    }

    /// What updates `id`'s Rho where its card says it is too old to link:
    /// the card is a drag's target, with no room for a button.
    fn outdated_link_row(&self, id: &MachineId, cx: &App) -> Option<AnyElement> {
        let links = &self.machines.links;
        let outdated = list::state(self.machine_list.read(cx), id, cx).online()
            && !links.links_machines(id, cx)
            && links.any_links_machines(cx);
        outdated.then(|| {
            Row::new("Links", UpdateRho::new("machine-links", id))
                .description(Some("Update Rho to link"))
                .into_any_element()
        })
    }
}

/// Asks before removing machine `id`, saying what goes with it, and if its
/// `key` stays there, that; Remove does it.
fn confirm_removal(id: &MachineId, key: KeyThere, window: &mut Window, cx: &mut App) {
    let bridge = is_bridge(id, cx);
    let lost = if bridge {
        "its settings, projects, drafts, unsaved file edits and pairing, and closes its \
         terminals. You'll need to pair it again to add it back"
    } else {
        "its settings, projects, drafts and unsaved file edits, and closes its terminals"
    };
    let label = list::spoken_label(id, cx);
    let mut consequence = format!("Rho UI forgets {lost}. Its sessions stay on the machine.");
    if bridge && key == KeyThere::Stays {
        consequence = format!("{consequence} {}", machines::key_stays(&label));
    }
    let id = id.clone();
    Confirmation {
        icon: Lucide::Trash,
        stakes: Stakes::Loss,
        title: format!("Remove {label}?").into(),
        consequence: consequence.into(),
        confirm: "Remove".into(),
    }
    .ask(window, cx, move |_, cx| {
        remove_machine(&id, key, cx);
    });
}

/// Machine `id`'s icon and name, with how it is doing and how it is
/// reached under them, as its row in the list says it, then its `menu`.
pub(super) fn head(
    id: &MachineId,
    machines: &Machines,
    menu: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let who = h_flex()
        .w_full()
        .pr(HIDE_ROOM)
        .gap_3()
        .child(
            cx.global::<Settings>()
                .icon(id)
                .with_status(Size::Large, list::state(machines, id, cx).color(cx)),
        )
        .child(
            v_flex()
                .min_w_0()
                .gap(space::PART)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(list::spoken_label(id, cx)),
                )
                .child(list::state_line(id, machines, "machine-head-state", cx)),
        )
        // Level with the inspector's Hide.
        .children(menu.map(|menu| div().ml_auto().self_start().child(menu)));
    who.id(SharedString::from(format!("machine-head-{id}")))
        .into_any_element()
}

fn copy_key(host: &str, cx: &App) -> impl IntoElement {
    let command = format!("ssh-copy-id '{}'", host.replace('\'', r"'\''"));
    let prompt = if cfg!(target_family = "wasm") {
        format!(
            "Copy your key to {host}. Run on {}",
            machines::local_label(cx)
        )
    } else {
        format!("Copy your key to {host}")
    };
    v_flex().gap_1().child(prompt).child(
        h_flex()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(command.clone()),
            )
            .child(
                Clipboard::new("copy-ssh-key")
                    .value(command)
                    .accessibility_label("Copy command"),
            ),
    )
}

fn fix(id: &MachineId, title: String, action: impl IntoElement, cx: &App) -> AnyElement {
    h_flex()
        .id(SharedString::from(format!("machine-unreached-{id}")))
        .test_support()
        .aria_label(SharedString::from(title.clone()))
        .gap_2()
        .flex_wrap()
        .justify_between()
        .text_sm()
        .child(div().text_color(cx.theme().warning).child(title))
        .child(action)
        .into_any_element()
}

/// Why rho-ui can't reach machine `id`, with Reconnect; `None` while it does,
/// or tries to. One asleep, as its head says, needs no reason.
pub(super) fn unreached(
    id: &MachineId,
    machines: &Entity<Machines>,
    cx: &App,
) -> Option<AnyElement> {
    let known = machines.read(cx);
    let Unreached { title, why } = known.unreached(id, cx)?;
    let asleep = known
        .presence(id, KnownDaemons::of(id, cx).as_ref())
        .is_asleep();
    let alert = (!asleep).then(|| {
        div()
            .id(SharedString::from(format!("machine-unreached-{id}")))
            .test_support()
            .aria_label(SharedString::from(format!("{title}: {why}")))
            .child(
                Alert::error(
                    SharedString::from(format!("machine-unreached-alert-{id}")),
                    why,
                )
                .title(title)
                .small(),
            )
    });
    let (label, icon) = known.connect_label(id);
    let (machines, action) = (machines.clone(), DaemonAction::Connect(id.clone()));
    let connect = Button::new(SharedString::from(format!("machine-connect-{id}")))
        .outline()
        .with_size(TOOL)
        .icon(icon)
        .label(label)
        .accessibility_label(list::control_name(label, id, cx))
        .on_click(move |_, _, cx| machines::ask(&machines, action.clone(), cx));
    Some(
        v_flex()
            .gap(space::SIBLING)
            .children(alert)
            .child(h_flex().justify_end().child(connect))
            .into_any_element(),
    )
}

/// Ssh machine `id`'s host, which applies on Enter or as it loses the
/// keyboard, with `problem`, why the one typed can't be its host.
fn host_row(
    id: &MachineId,
    host: &Entity<InputState>,
    problem: Option<&SharedString>,
    cx: &App,
) -> AnyElement {
    let control = v_flex()
        .gap_1()
        .w(rems(CONTROL_REMS))
        .max_w_full()
        .child(
            Input::new(host)
                .id(SharedString::from(format!("{}-{id}", Field::Host.id())))
                .aria_label(list::control_name(Field::Host.title(), id, cx)),
        )
        .children(
            problem
                .cloned()
                .map(|problem| problem_line("machine-host-problem", problem, cx)),
        );
    Row::new(Field::Host.title(), control).into_any_element()
}

/// What `machine` is reached over, which stays as it was added.
fn reached_over(machine: &MachineId, icon: Lucide, how: &'static str, cx: &App) -> AnyElement {
    let id = SharedString::from(format!("machine-reached-{machine}"));
    let muted = cx.theme().muted_foreground;
    let value = h_flex()
        .id(id)
        .test_support()
        .aria_label(how)
        .gap_1()
        .text_sm()
        .text_color(muted)
        .child(Icon::new(icon).small().text_color(muted))
        .child(how);
    Row::new("Reached over", value).into_any_element()
}

/// The row of `field` of `machine`, a text field the page keeps the state
/// of, so it can show a default as its placeholder. Its element ID is
/// `{field id}-{machine}`, and `machines` name it for assistive technology.
/// The Name field starts with the machine's icon, which chooses another:
/// an addon of a Kit input group, which leaves the button room in the
/// frame and starts the text after it.
fn field_row(
    field: Field,
    machine: &MachineId,
    state: &Entity<InputState>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let id = SharedString::from(format!("{}-{machine}", field.id()));
    let input = Input::new(state)
        .id(id.clone())
        .aria_label(list::control_name(field.title(), machine, cx));
    let control = match field {
        Field::Name => {
            let icon = IconPicker {
                machine: machine.clone(),
                icon: cx.global::<Settings>().icon(machine),
                name: list::control_name("Icon", machine, cx),
            };
            // `=`, which no host has, keeps it apart from another machine's.
            InputGroup::new(SharedString::from(format!("{id}=group")))
                .w(rems(CONTROL_REMS))
                .max_w_full()
                // The fields below it are Inputs: a group is clear in light
                // mode, where an Input fills with the background.
                .bg(cx.theme().input_background())
                .addon(
                    InputGroupAddon::new("icon")
                        // 4 px from the border, beside the 3 px above and
                        // below the button; Kit's own 6 px is twice that.
                        .pl(space::PART)
                        .child(icon.render(window, cx)),
                )
                .input(input)
                .into_any_element()
        }
        Field::Host | Field::Rho | Field::Address | Field::CloneFolder => {
            input.w(rems(CONTROL_REMS)).max_w_full().into_any_element()
        }
    };
    Row::new(field.title(), control).into_any_element()
}

/// The button a machine's Name field starts with: its icon, which opens a
/// grid of every [`MachineIcon`] to choose another.
struct IconPicker {
    machine: MachineId,
    icon: MachineIcon,
    /// Its accessible name, "Icon on {machine}".
    name: SharedString,
}

impl IconPicker {
    fn render(self, window: &Window, cx: &App) -> impl IntoElement {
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
        let popover = Popover::new(SharedString::from(format!("machine-icons-{machine}")));
        fit_popover(popover, window)
            // Opens leftward from the field, inside the dialog.
            .anchor(Anchor::TopRight)
            .trigger(button)
            .content(move |_, _, cx| scrolled(icon_grid(&machine, icon, cx)))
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
                        update(cx, |settings| settings.set_icon(&machine, icon));
                        popover.update(cx, |state, cx| state.dismiss(window, cx));
                    })
                })))
        }))
}
