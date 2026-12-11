//! Removing a machine from every machine at once (rho 3.19), from the
//! overflow menu of its head: a connected machine linked with it unlinks
//! it and tells each machine it is linked with to, and a machine asleep
//! unlinks it as it wakes. Until each has, the machine that sent it says
//! where it is pending.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::ButtonVariant, dialog::DialogEntrance, h_flex, menu::PopupMenuItem,
    notification::Notification, ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
};
use rho_ui_core::{Daemon, DaemonId};

use super::rows::section;
use super::words::listed;
use super::{list, SettingsView};
use crate::machines::{KnownDaemons, MachineId};

/// Removing one machine everywhere, through another.
#[derive(Clone)]
pub(super) struct Removal {
    /// The machine removed, and its daemon.
    machine: MachineId,
    daemon: DaemonId,
    /// The connected machine that removes it, linked with it, and its
    /// daemon.
    via: MachineId,
    via_daemon: Daemon,
    /// Every machine linked with it that the confirm names.
    linked: Vec<SharedString>,
}

impl SettingsView {
    /// Removing `machine` everywhere, through the first connected machine
    /// whose Rho does it and is linked with it; `None` without one.
    pub(super) fn removal(&self, machine: &MachineId, cx: &App) -> Option<Removal> {
        let daemon = KnownDaemons::of(machine, cx)?;
        let links = &self.machines.links;
        let machines = self.machine_list.read(cx);
        KnownDaemons::all(cx)
            .into_iter()
            .map(|(via, _)| via)
            .filter(|via| via != machine)
            .find_map(|via| {
                let via_daemon = links.daemon(&via, cx)?;
                let (it, others): (Vec<_>, Vec<_>) = machines
                    .live_links(&via)
                    .into_iter()
                    .partition(|link| link.machine == daemon);
                let linked = others.into_iter().map(|link| SharedString::from(link.name));
                (via_daemon.info().joins_once() && !it.is_empty()).then(|| Removal {
                    machine: machine.clone(),
                    daemon: daemon.clone(),
                    linked: std::iter::once(list::label(&via, cx))
                        .chain(linked)
                        .collect(),
                    via,
                    via_daemon,
                })
            })
    }

    /// Has `removal` done, then reads every machine's links again. On a
    /// refusal, says why. It runs on after Settings closes: the user
    /// confirmed it.
    fn remove_everywhere(removal: Removal, window: &mut Window, cx: &mut Context<'_, Self>) {
        let label = list::label(&removal.machine, cx);
        let via = list::label(&removal.via, cx);
        cx.spawn_in(window, async move |this, cx| {
            let removed = removal.via_daemon.remove_everywhere(&removal.daemon).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.read_all_links(cx);
                if let Err(why) = removed {
                    window.push_notification(
                        Notification::error(format!("{via} couldn't remove {label}: {why}")),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// Each machine that has yet to make a revoke or a removal another
    /// sent everywhere, for the mark on its node.
    pub(super) fn owing(&self, cx: &App) -> Vec<DaemonId> {
        let mut owing = self.machines.devices.owing();
        owing.extend(self.machine_list.read(cx).owing_removals());
        owing
    }

    /// The machines `machine` removed everywhere that a linked machine has
    /// yet to unlink: which, and where it is pending.
    pub(super) fn removal_section(
        &self,
        machine: &MachineId,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let machines = self.machine_list.read(cx);
        let removals = machines.removals(machine);
        if removals.is_empty() {
            return None;
        }
        let known = machines.links_of(machine).unwrap_or_default();
        let named = |daemon: &DaemonId| -> SharedString {
            known
                .iter()
                .find(|link| link.machine == *daemon)
                .map_or_else(
                    || daemon.to_string().into(),
                    |link| link.name.clone().into(),
                )
        };
        let warning = cx.theme().warning;
        let rows = removals.iter().map(|removal| {
            let pending: Vec<SharedString> = removal.pending_on.iter().map(named).collect();
            let said = format!(
                "Removing {} from all machines · pending on {}",
                removal.machine.name,
                listed(&pending)
            );
            h_flex()
                .id(SharedString::from(format!(
                    "removal-pending-{machine}={}",
                    removal.machine.id
                )))
                .test_support()
                .aria_label(SharedString::from(said.clone()))
                .w_full()
                .gap_1()
                .text_sm()
                .text_color(warning)
                .child(Icon::new(Lucide::Clock).xsmall())
                .child(div().min_w_0().truncate().child(said))
                .into_any_element()
        });
        Some(
            section(
                SharedString::from(format!("machine-removals-{machine}")),
                None,
                rows,
            )
            .into_any_element(),
        )
    }
}

/// The menu item that asks before doing `removal`.
pub(super) fn menu_item(
    removal: Removal,
    view: WeakEntity<SettingsView>,
    label: SharedString,
) -> PopupMenuItem {
    PopupMenuItem::new(format!("Remove {label} from all machines"))
        .on_click(move |_, window, cx| confirm(&removal, &label, &view, window, cx))
}

/// Asks before doing `removal`, of the machine called `label`, naming
/// every machine that unlinks it; Remove everywhere does it.
fn confirm(
    removal: &Removal,
    label: &SharedString,
    view: &WeakEntity<SettingsView>,
    window: &mut Window,
    cx: &mut App,
) {
    let (removal, label, view) = (removal.clone(), label.clone(), view.clone());
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let (removal, view) = (removal.clone(), view.clone());
        alert
            .entrance(DialogEntrance::Fade)
            .icon(Icon::new(Lucide::Unlink).text_color(cx.theme().danger))
            .title(format!("Remove {label} from all machines?"))
            .description(format!(
                "{} unlink it. A machine that's asleep unlinks it as soon as it wakes.",
                listed(&removal.linked)
            ))
            .confirm()
            .ok_text("Remove everywhere")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, window, cx| {
                let removal = removal.clone();
                let _ = view.update(cx, |_, cx| {
                    SettingsView::remove_everywhere(removal, window, cx);
                });
                true
            })
    });
}
