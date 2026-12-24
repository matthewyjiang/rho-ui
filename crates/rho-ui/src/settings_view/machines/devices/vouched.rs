//! Whether a machine accepts devices its linked machines vouch for
//! (rho 3.19), in its inspector: the switch, why turning it on is safe,
//! and the devices vouched for here, each with Revoke.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button, h_flex, switch::Switch, v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
};
use rho_ui_core::{Grant, PairedDevice, VouchSetting};

use super::{confirm_unpair, daemon_label, icon, Doing, Problem, Unpair};
use crate::design::space;
use crate::machines::{MachineId, Machines};
use crate::settings_view::machines::rows::section;
use crate::settings_view::machines::{list, SettingsView};
use crate::time;

impl SettingsView {
    /// Machine `machine`'s vouch setting and the devices vouched for
    /// there, once its Rho says whether it accepts them.
    pub(in crate::settings_view::machines) fn vouch_section(
        &self,
        machine: &MachineId,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let machines = self.machine_list.read(cx);
        let accepted = machines.vouch_accepted(machine)?;
        let view = cx.entity().downgrade();
        let muted = cx.theme().muted_foreground;
        let id = machine.clone();
        let switch = Switch::new(SharedString::from(format!("vouch-setting-{machine}")))
            .checked(accepted)
            .accessibility_label("Accept devices vouched for by linked machines")
            .on_click({
                let view = view.clone();
                move |on: &bool, _, cx| {
                    let setting = if *on {
                        VouchSetting::Accept
                    } else {
                        VouchSetting::Refuse
                    };
                    let _ = view.update(cx, |this, cx| this.set_vouch_setting(&id, setting, cx));
                }
            });
        let restricted = machines
            .live_links(machine)
            .into_iter()
            .filter(|link| accepted && link.may_here != Grant::default())
            .map(|link| {
                div().text_sm().text_color(muted).child(format!(
                    "Devices through {} aren’t accepted here. Restricted access",
                    link.name
                ))
            });
        let setting = v_flex()
            .gap(space::PART)
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .child("Accept devices vouched for by linked machines"),
                    )
                    .child(switch),
            )
            .children(restricted)
            .into_any_element();
        let label = list::label(machine, cx);
        let vouched: Vec<AnyElement> = self
            .machines
            .devices
            .listed(machine)
            .iter()
            .filter(|paired| paired.device.vouched_by.is_some())
            .map(|paired| vouched_row(machine, &label, paired, machines, &view, cx))
            .collect();
        let here = (!vouched.is_empty()).then(|| {
            v_flex()
                .gap_3()
                .pt_3()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(div().text_xs().text_color(muted).child("Vouched here"))
                .children(vouched)
                .into_any_element()
        });
        Some(
            section(
                SharedString::from(format!("machine-vouches-{machine}")),
                Some("Devices other machines vouch for".into()),
                std::iter::once(setting).chain(here),
            )
            .into_any_element(),
        )
    }

    /// Has `machine` accept vouched devices or not, as `setting` says,
    /// then reads its links again, which say what it does now.
    fn set_vouch_setting(
        &mut self,
        machine: &MachineId,
        setting: VouchSetting,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(daemon) = self.machines.devices.daemon(machine, cx) else {
            return;
        };
        if let Some(known) = self.machines.devices.machines.get_mut(machine) {
            known.failed = None;
        }
        let (id, machine_list) = (machine.clone(), self.machine_list.clone());
        cx.spawn(async move |this, cx| {
            let set = daemon.set_vouch_setting(setting).await;
            machine_list.update(cx, |machines, cx| {
                drop(machines.read_links(&id, &daemon, cx));
            });
            let Err(error) = set else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(known) = this.machines.devices.machines.get_mut(&id) {
                    let problem = Problem::Failed(error.to_string().into());
                    known.failed = Some((Doing::Vouches, problem));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// A device vouched for on `machine`, called `label`: who, which machine
/// vouched for it and when it was added, and Revoke.
fn vouched_row(
    machine: &MachineId,
    label: &SharedString,
    paired: &PairedDevice,
    machines: &Machines,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> AnyElement {
    let device = &paired.device;
    let muted = cx.theme().muted_foreground;
    let by = device
        .vouched_by
        .as_ref()
        .map(|by| daemon_label(by, machines, cx));
    let added = device.paired_at.map(|at| {
        let age = time::now_unix() - i64::try_from(at).unwrap_or(i64::MAX);
        match time::relative_age(age).as_str() {
            "now" => "added just now".to_owned(),
            age => format!("added {age} ago"),
        }
    });
    let said = by
        .map(|by| format!("via {by}"))
        .into_iter()
        .chain(added)
        .collect::<Vec<_>>()
        .join(" · ");
    let unpair = Unpair {
        machine: machine.clone(),
        machine_label: label.clone(),
        device: paired.clone(),
        revokes: true,
    };
    let view = view.clone();
    h_flex()
        .id(SharedString::from(format!(
            "vouched-{machine}={}",
            device.name
        )))
        .test_support()
        .aria_label(SharedString::from(format!("{}, {said}", device.name)))
        .w_full()
        .gap_3()
        .child(Icon::new(icon(device)).text_color(muted))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::PART)
                .child(div().min_w_0().truncate().child(device.name.clone()))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(said),
                ),
        )
        .child(
            Button::new(SharedString::from(format!(
                "vouched-revoke-{machine}={}",
                device.name
            )))
            .outline()
            .small()
            .label("Revoke…")
            .accessibility_label(format!("Revoke {}", device.name))
            .on_click(move |_, window, cx| confirm_unpair(&unpair, &view, window, cx)),
        )
        .into_any_element()
}
