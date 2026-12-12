//! Revoking a device on every machine at once (rho 3.19): a device row's
//! Revoke ▾ offers Revoke on this machine and Revoke everywhere…, the row
//! says where else its client is paired, and the revokes linked machines
//! have yet to make stay on the machine that sent them, until each makes
//! it or, unlinked first, a person dismisses it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariant},
    dialog::DialogEntrance,
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex, ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, Anchor, AnyElement, App, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
    Window,
};
use rho_ui_core::{
    DeviceClientId, PairedDevice, PendingRevoke, PendingRevokeState, RevokePendingOn,
};

use super::{confirm_unpair, daemon_label, DeviceFields, Doing, Unpair};
use crate::design::space;
use crate::machines::{MachineId, Machines, Presence};
use crate::settings_view::machines::words::{self, listed};
use crate::settings_view::machines::{list, SettingsView};

/// What Revoke everywhere… needs to ask before it revokes a client.
#[derive(Clone)]
pub(super) struct Everywhere {
    machine: MachineId,
    client: DeviceClientId,
    device: String,
    /// The machine asked, then each machine linked with it, which all
    /// revoke the client.
    reaches: Vec<SharedString>,
    /// The client is this Rho UI, which loses every machine it reaches.
    this_device: bool,
}

impl Everywhere {
    /// Revoking `paired`'s client everywhere from `machine`, through its
    /// `daemon`, which is linked with `linked`; `None` for a device that
    /// named no client as it paired, a machine linked with none, or one
    /// whose Rho can't.
    pub(super) fn of(
        machine: &MachineId,
        paired: &PairedDevice,
        linked: Vec<SharedString>,
        daemon: Option<&rho_ui_core::Daemon>,
        cx: &App,
    ) -> Option<Self> {
        if linked.is_empty() || !daemon.is_some_and(|daemon| daemon.info().joins_once()) {
            return None;
        }
        let client = paired.device.client_id.clone()?;
        Some(Self {
            machine: machine.clone(),
            client,
            device: paired.device.name.clone(),
            reaches: std::iter::once(list::label(machine, cx))
                .chain(linked)
                .collect(),
            this_device: paired.this_device,
        })
    }

    /// What the confirm says revoking it everywhere does.
    fn effect(&self) -> String {
        let mut effect = format!(
            "It stops reaching {}. A machine that's asleep revokes it as soon as it wakes.",
            listed(&self.reaches)
        );
        if self.this_device {
            effect.push_str(" Rho UI loses every one of them, and needs a new pairing string from each to reach it again.");
        }
        effect
    }
}

impl DeviceFields {
    /// Each machine that has yet to make a revoke a connected machine sent
    /// everywhere, and is still linked with it.
    pub(in crate::settings_view::machines) fn owing(&self) -> Vec<rho_ui_core::DaemonId> {
        self.machines
            .values()
            .flat_map(|known| &known.revokes)
            .flat_map(|revoke| &revoke.pending_on)
            .filter(|on| !matches!(on.state, PendingRevokeState::Unlinked { .. }))
            .map(|on| on.machine.id.clone())
            .collect()
    }
}

/// Which machine vouched for `paired`, on `machine`, and where else its
/// client is paired, as its row's last line says: "Via workstation · also
/// on mac and lab-gpu-1"; nothing for a device paired here alone.
pub(super) fn origin(
    machine: &MachineId,
    paired: &PairedDevice,
    devices: &DeviceFields,
    machines: &Machines,
    cx: &App,
) -> Option<String> {
    let client = paired.device.client_id.as_ref()?;
    let came = (paired.device.vouched_by.as_ref())
        .map(|by| format!("Via {}", daemon_label(by, machines, cx)));
    let also: Vec<SharedString> = devices
        .machines
        .keys()
        .filter(|other| *other != machine)
        .filter(|other| {
            devices
                .listed(other)
                .iter()
                .any(|device| device.device.client_id.as_ref() == Some(client))
        })
        .map(|other| list::label(other, cx))
        .collect();
    let also = (!also.is_empty()).then(|| format!("also on {}", listed(&also)));
    let said: Vec<String> = came.into_iter().chain(also).collect();
    // "Also on mac" leads a line on its own.
    (!said.is_empty()).then(|| words::leading(&said.join(" · ")))
}

/// The row's Revoke ▾: Revoke on the machine, which asks as Unpair did,
/// and Revoke everywhere…, which asks first too. Where `everywhere` can't,
/// Revoke alone, on the machine.
pub(super) fn revoke_button(
    unpair: Unpair,
    everywhere: Option<Everywhere>,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> AnyElement {
    let (machine, name) = (&unpair.machine, &unpair.device.device.name);
    let here = format!("Revoke on {}", unpair.machine_label);
    let view = view.clone();
    let button = Button::new(SharedString::from(format!("revoke-{machine}={name}")))
        .outline()
        .small()
        .label("Revoke")
        .accessibility_label(format!(
            "Revoke {name} from {}",
            list::spoken_label(machine, cx)
        ));
    let Some(everywhere) = everywhere else {
        return button
            .on_click(move |_, window, cx| confirm_unpair(&unpair, &view, window, cx))
            .into_any_element();
    };
    button
        .dropdown_caret(true)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let (unpair, view_here) = (unpair.clone(), view.clone());
            let (everywhere, view) = (everywhere.clone(), view.clone());
            menu.item(
                PopupMenuItem::new(here.clone())
                    .on_click(move |_, window, cx| confirm_unpair(&unpair, &view_here, window, cx)),
            )
            .item(
                PopupMenuItem::new("Revoke everywhere…").on_click(move |_, window, cx| {
                    confirm_everywhere(&everywhere, &view, window, cx);
                }),
            )
        })
        .into_any_element()
}

/// Asks before revoking `everywhere`'s client on every machine, naming
/// each; Revoke everywhere does it.
fn confirm_everywhere(
    everywhere: &Everywhere,
    view: &WeakEntity<SettingsView>,
    window: &mut Window,
    cx: &mut App,
) {
    let (everywhere, view) = (everywhere.clone(), view.clone());
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let (everywhere, view) = (everywhere.clone(), view.clone());
        alert
            .entrance(DialogEntrance::Fade)
            .icon(Icon::new(Lucide::Unlink).text_color(cx.theme().danger))
            .title(format!("Revoke {} everywhere?", everywhere.device))
            .description(everywhere.effect())
            .confirm()
            .ok_text("Revoke everywhere")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, _, cx| {
                let (machine, client) = (everywhere.machine.clone(), everywhere.client.clone());
                let device = everywhere.device.clone();
                let _ = view.update(cx, |this, cx| {
                    this.revoke_everywhere(&machine, client, device, cx);
                });
                true
            })
    });
}

impl SettingsView {
    /// Revokes `client`, whose device on `machine` is `device`, on every
    /// machine through `machine`'s daemon, then reads every machine's
    /// devices again. It runs on after Settings closes: the user confirmed
    /// it.
    fn revoke_everywhere(
        &mut self,
        machine: &MachineId,
        client: DeviceClientId,
        device: String,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(daemon) = self.machines.devices.daemon(machine, cx) else {
            return;
        };
        if let Some(known) = self.machines.devices.machines.get_mut(machine) {
            known.failed = None;
        }
        let id = machine.clone();
        cx.spawn(async move |this, cx| {
            let revoked = daemon.revoke_everywhere(&client).await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = revoked {
                    if let Some(known) = this.machines.devices.machines.get_mut(&id) {
                        known.failed = Some((Doing::RevokeEverywhere(device), error.into()));
                    }
                }
                let read: Vec<MachineId> = this.machines.devices.machines.keys().cloned().collect();
                for machine in &read {
                    this.read_devices(machine, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Forgets the revoke of `client`, device `device`, owed to
    /// `unlinked`, a machine unlinked before it made it, through
    /// `machine`'s daemon; says why where it can't.
    fn dismiss_revoke(
        &mut self,
        machine: &MachineId,
        client: DeviceClientId,
        device: String,
        unlinked: rho_ui_core::DaemonId,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(daemon) = self.machines.devices.daemon(machine, cx) else {
            return;
        };
        if let Some(known) = self.machines.devices.machines.get_mut(machine) {
            known.failed = None;
        }
        let id = machine.clone();
        cx.spawn(async move |this, cx| {
            let dismissed = daemon.dismiss_revoke(&client, &unlinked).await;
            let _ = this.update(cx, |this, cx| {
                if let (Err(error), Some(known)) =
                    (dismissed, this.machines.devices.machines.get_mut(&id))
                {
                    known.failed = Some((Doing::Dismiss(device), error.into()));
                }
                this.read_devices(&id, cx);
            });
        })
        .detach();
    }
}

/// Why a machine has yet to make a revoke, for its row: "asleep since
/// 01:12".
fn why(on: &RevokePendingOn) -> Option<String> {
    match &on.state {
        PendingRevokeState::Waiting { link } => Presence::of_link(link)
            .and_then(Presence::words)
            .map(|words| words::following(&words)),
        PendingRevokeState::NeedsUpdate => Some("needs Rho 3.19".to_owned()),
        PendingRevokeState::Refused { .. } => Some("refused, tried again soon".to_owned()),
        _ => None,
    }
}

/// The rows of the revokes `machine` sent that linked machines have yet to
/// make: the device muted, with where it is revoked and where it is
/// pending, in warning; then a row for each machine unlinked before it
/// made one, with Dismiss. `linked` names each machine linked with
/// `machine`, by daemon.
pub(super) fn pending_rows(
    machine: &MachineId,
    revokes: &[PendingRevoke],
    linked: &[(rho_ui_core::DaemonId, SharedString)],
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    for revoke in revokes {
        let device = revoke
            .device
            .clone()
            .unwrap_or_else(|| "A device".to_owned());
        let (unlinked, waiting): (Vec<&RevokePendingOn>, Vec<&RevokePendingOn>) = revoke
            .pending_on
            .iter()
            .partition(|on| matches!(on.state, PendingRevokeState::Unlinked { .. }));
        if !waiting.is_empty() {
            rows.push(waiting_row(machine, revoke, &device, &waiting, linked, cx));
        }
        for on in unlinked {
            rows.push(unlinked_row(machine, revoke, &device, on, view, cx));
        }
    }
    rows
}

/// `revoke`'s row while the machines of `waiting` have yet to make it.
fn waiting_row(
    machine: &MachineId,
    revoke: &PendingRevoke,
    device: &str,
    waiting: &[&RevokePendingOn],
    linked: &[(rho_ui_core::DaemonId, SharedString)],
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let done_on: Vec<SharedString> = std::iter::once(list::label(machine, cx))
        .chain(
            linked
                .iter()
                .filter(|(id, _)| !waiting.iter().any(|on| on.machine.id == *id))
                .map(|(_, name)| name.clone()),
        )
        .collect();
    let pending: Vec<SharedString> = waiting
        .iter()
        .map(|on| match why(on) {
            Some(why) => format!("{} ({why})", on.machine.name).into(),
            None => on.machine.name.clone().into(),
        })
        .collect();
    let said = format!(
        "Revoked on {} · pending on {}",
        listed(&done_on),
        listed(&pending)
    );
    h_flex()
        .id(SharedString::from(format!(
            "revoke-pending-{machine}={}",
            revoke.client_id
        )))
        .test_support()
        .aria_label(SharedString::from(format!("{device}: {said}")))
        .w_full()
        .gap_3()
        .child(Icon::new(Lucide::Smartphone).text_color(theme.muted_foreground))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::PART)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.muted_foreground)
                        .child(device.to_owned()),
                )
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_1()
                        .text_sm()
                        .text_color(theme.warning)
                        .child(Icon::new(Lucide::Clock).xsmall())
                        .child(div().min_w_0().truncate().child(said)),
                ),
        )
        .into_any_element()
}

/// The row of machine `on`, unlinked before it made `revoke`, with Dismiss.
fn unlinked_row(
    machine: &MachineId,
    revoke: &PendingRevoke,
    device: &str,
    on: &RevokePendingOn,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let name = &on.machine.name;
    let said =
        format!("{name} was unlinked before it revoked {device}; revoke it on {name} directly");
    let (view, id) = (view.clone(), machine.clone());
    let (client, gone) = (revoke.client_id.clone(), on.machine.id.clone());
    let named = device.to_owned();
    h_flex()
        .id(SharedString::from(format!(
            "revoke-unlinked-{machine}={}={}",
            revoke.client_id, on.machine.id
        )))
        .test_support()
        .aria_label(SharedString::from(said.clone()))
        .w_full()
        .gap_3()
        .child(Icon::new(Lucide::TriangleAlert).text_color(theme.warning))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .text_color(theme.warning)
                .child(said),
        )
        .child(
            Button::new(SharedString::from(format!(
                "revoke-dismiss-{machine}={}={}",
                revoke.client_id, on.machine.id
            )))
            .outline()
            .small()
            .label("Dismiss")
            .on_click(move |_, _, cx| {
                let (client, named, gone) = (client.clone(), named.clone(), gone.clone());
                let _ = view.update(cx, |this, cx| {
                    this.dismiss_revoke(&id, client, named, gone, cx);
                });
            }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Revoking this Rho UI everywhere says it loses every machine.
    #[test]
    fn revoking_this_device_everywhere_says_it_loses_every_machine() {
        let everywhere = |this_device| Everywhere {
            machine: MachineId::local(),
            client: DeviceClientId::new("laptop").expect("a client id"),
            device: "laptop".to_owned(),
            reaches: vec!["workstation".into(), "mac".into()],
            this_device,
        };
        let reaches = "It stops reaching workstation and mac. \
                       A machine that's asleep revokes it as soon as it wakes.";
        assert_eq!(everywhere(false).effect(), reaches);
        assert_eq!(
            everywhere(true).effect(),
            format!(
                "{reaches} Rho UI loses every one of them, \
                 and needs a new pairing string from each to reach it again."
            )
        );
    }
}
