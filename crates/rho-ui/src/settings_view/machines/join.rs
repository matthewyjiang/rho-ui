//! Progress and recovery for adding linked machines.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button, h_flex, progress::Progress, v_flex, ActiveTheme as _, Icon, Sizable as _, Size,
};
use gpui_kit::{
    div, AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
};
use rho_ui_core::{Grant, JoinRow, JoinStep, LinkState, MachineLink, NotAdded};

use super::rows::section;
use super::{list, SettingsView};
use crate::machine_icon::MachineIcon;
use crate::machines::{JoinIssue, MachineId, Presence, ViaJoin};
use crate::settings::Settings;
use crate::updates::UpdateRho;

impl SettingsView {
    /// How adding the machines `via` is linked with is coming along, while
    /// a join through it is under way or was this run.
    pub(super) fn join_section(
        &self,
        via: &MachineId,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let machines = self.machine_list.read(cx);
        let join = machines.join_through(via)?;
        let label = list::label(via, cx);
        let view = cx.entity().downgrade();
        let warning = cx.theme().warning;
        let title = SharedString::from(format!("Adding the machines {label} is linked with"));
        let id = SharedString::from(format!("join-{via}"));
        let rows: Vec<AnyElement> = match join {
            ViaJoin::Starting => vec![progress(via, None), via_row(via, &label, cx)],
            ViaJoin::NeedsUpdate => vec![
                line(
                    SharedString::from(format!("join-note-{via}")),
                    format!("Update Rho on {label} to add the machines it is linked with."),
                    warning,
                ),
                UpdateRho::new("join", via).into_any_element(),
            ],
            ViaJoin::Running(join, _) => {
                let links = machines.links_of(via).unwrap_or_default();
                let added = join.added() + 1;
                let total = join.rows().len() + 1;
                std::iter::once(progress(via, Some((added, total))))
                    .chain([via_row(via, &label, cx)])
                    .chain(join.rows().iter().map(|row| {
                        let link = links.iter().find(|link| link.machine == row.machine.id);
                        divided(machine_row(via, machines, row, link, &view, cx), cx)
                    }))
                    .collect()
            }
        };
        Some(section(id, Some(title), rows).into_any_element())
    }
}

/// The bar of how many of `total` machines are `added`, the one paired
/// with among them; moving while the links aren't read yet (`None`).
fn progress(via: &MachineId, counted: Option<(usize, usize)>) -> AnyElement {
    let bar = Progress::new(SharedString::from(format!("join-progress-{via}")));
    let (bar, said) = match counted {
        Some((added, total)) => {
            let count = |n: usize| f32::from(u16::try_from(n).unwrap_or(u16::MAX));
            let share = count(added) / count(total).max(1.) * 100.;
            (bar.value(share), Some(format!("{added} of {total} added")))
        }
        None => (bar.loading(true), None),
    };
    let said_id = SharedString::from(format!("join-count-{via}"));
    h_flex()
        .w_full()
        .gap_3()
        .child(div().flex_1().child(bar.small()))
        .children(said.map(|said| {
            div()
                .id(said_id)
                .test_support()
                .aria_label(SharedString::from(said.clone()))
                .flex_shrink_0()
                .text_xs()
                .child(said)
        }))
        .into_any_element()
}

/// `row` under a rule, as the machines' rows sit under the one paired with.
fn divided(row: AnyElement, cx: &App) -> AnyElement {
    div()
        .w_full()
        .pt_3()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(row)
        .into_any_element()
}

/// The machine paired with, which is added already.
fn via_row(via: &MachineId, label: &SharedString, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let icon = cx
        .global::<Settings>()
        .icon(via)
        .with_status(Size::Medium, theme.success)
        .into_any_element();
    let status = Status {
        icon: Lucide::CircleCheck,
        text: "Added".into(),
        color: theme.success,
    };
    join_row(
        SharedString::from(format!("join-row-{via}")),
        icon,
        label.clone(),
        status,
        None,
    )
}

/// What a machine's row says it is doing, on its trailing side.
struct Status {
    icon: Lucide,
    text: SharedString,
    color: Hsla,
}

/// What a person can do for a machine not added.
enum Help {
    /// Retry, as after its code expired or its bridge couldn't be
    /// reached.
    Retry,
    Update,
    /// Pair with it directly, by its own pairing string.
    Pair,
}

/// The row of `row`'s machine, which `via`, called `label`, lists as
/// `link`: who it is, how it is coming along, and what a person can do.
pub(super) fn machine_row(
    via: &MachineId,
    machines: &crate::machines::Machines,
    row: &JoinRow,
    link: Option<&MachineLink>,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> AnyElement {
    let daemon = &row.machine.id;
    let presence = link.and_then(|link| Presence::of_link(&link.state));
    // A machine online but on a Rho too old: the warning, not online's
    // green.
    let dot = match &row.step {
        JoinStep::NotAdded(NotAdded::NeedsUpdate) => cx.theme().warning,
        _ => presence.map_or(cx.theme().muted_foreground, |presence| presence.color(cx)),
    };
    let icon = MachineIcon::Server
        .with_status(Size::Medium, dot)
        .into_any_element();
    let label = list::label(via, cx);
    let (mut status, mut help) = said(row, via, &label, link, presence, cx);
    let mut trust = None;
    match (
        machines
            .join_through(via)
            .and_then(|join| join.issue(daemon)),
        &row.step,
    ) {
        (
            Some(JoinIssue::Network(refusal)),
            JoinStep::NotAdded(NotAdded::Unreachable { address, .. }),
        ) => {
            if let Some(why) = super::bridge::refusal_note(refusal) {
                status.text = format!("{address}: {why}").into();
            }
            if let rho_ui_core::BridgeRefusal::Untrusted { network, .. } = refusal {
                trust.clone_from(network);
            }
        }
        (Some(JoinIssue::HostOff), JoinStep::NotAdded(_)) => {
            status.text = format!("{label} isn't accepting connections").into();
            let action = super::devices::pairing::turn_on_for_join(via, daemon, machines, view, cx);
            return join_row(
                SharedString::from(format!("join-row-{daemon}")),
                icon,
                row.machine.name.clone().into(),
                status,
                action.map(gpui_kit::IntoElement::into_any_element),
            );
        }
        (Some(JoinIssue::PeerOff), JoinStep::NotAdded(_)) => {
            status.text = format!("{} isn't accepting connections", row.machine.name).into();
            help = None;
        }
        _ => {}
    }
    let view = view.clone();
    let action = help.map(|help| match help {
        Help::Update => {
            let via = via.clone();
            Button::new(SharedString::from(format!("join-update-{daemon}")))
                .outline()
                .small()
                .label("Update")
                .on_click(move |_, window, cx| crate::updates::open_on(&via, window, cx))
                .into_any_element()
        }
        Help::Retry => retry(via, daemon, view, trust).into_any_element(),
        Help::Pair => Button::new(SharedString::from(format!("join-pair-{daemon}")))
            .outline()
            .small()
            .label("Use pairing code")
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, SettingsView::pair_bridge_machine);
            })
            .into_any_element(),
    });
    join_row(
        SharedString::from(format!("join-row-{daemon}")),
        icon,
        row.machine.name.clone().into(),
        status,
        action,
    )
}

fn retry(
    via: &MachineId,
    daemon: &rho_ui_core::DaemonId,
    view: WeakEntity<SettingsView>,
    trust: Option<rho_ui_core::LocalNetwork>,
) -> Button {
    let (via, machine) = (via.clone(), daemon.clone());
    let asks = trust.is_some();
    let retry = move |_: &mut gpui_kit::Window, cx: &mut App| {
        let _ = view.update(cx, |this, cx| {
            let Some(through) = this.machines.links.daemon(&via, cx) else {
                return;
            };
            this.machine_list.update(cx, |machines, cx| {
                machines.retry_join(&via, &machine, trust.clone(), &through, cx);
            });
        });
    };
    let id = SharedString::from(format!("join-retry-{daemon}"));
    if asks {
        super::bridge::trust_button(id, retry).small()
    } else {
        Button::new(id)
            .outline()
            .small()
            .label("Retry")
            .on_click(move |_, window, cx| retry(window, cx))
    }
}

/// What `row`'s row says under its machine's name, how it is coming along,
/// and what a person can do, its machine `presence` as `via`, called
/// `label`, lists it as `link` (the design's §6 words).
fn said(
    row: &JoinRow,
    via: &MachineId,
    label: &SharedString,
    link: Option<&MachineLink>,
    presence: Option<Presence>,
    cx: &App,
) -> (Status, Option<Help>) {
    let theme = cx.theme();
    let name = &row.machine.name;
    let status = |icon, text: String, color| Status {
        icon,
        text: text.into(),
        color,
    };
    match &row.step {
        JoinStep::Pending | JoinStep::Adding => (
            status(
                Lucide::LoaderCircle,
                "Adding…".to_owned(),
                theme.muted_foreground,
            ),
            None,
        ),
        JoinStep::Added => (
            status(Lucide::CircleCheck, "Added".to_owned(), theme.success),
            None,
        ),
        JoinStep::NotAdded(NotAdded::Asleep) => {
            let (icon, words) = if matches!(presence, Some(Presence::Asleep(_))) {
                (Lucide::Moon, "Asleep")
            } else if matches!(link.map(|link| &link.state), Some(LinkState::Connecting)) {
                (Lucide::LoaderCircle, "Connecting")
            } else {
                (Lucide::TriangleAlert, "Unreachable")
            };
            (status(icon, words.to_owned(), theme.muted_foreground), None)
        }
        JoinStep::NotAdded(NotAdded::NeedsUpdate) => (
            status(
                Lucide::TriangleAlert,
                if link.is_some_and(|link| link.update_here) {
                    format!("Update Rho on {label}")
                } else {
                    "Rho update required".to_owned()
                },
                theme.warning,
            ),
            None,
        ),
        JoinStep::NotAdded(NotAdded::VouchBlocked | NotAdded::StaleAcceptance) => {
            let why = match link.and_then(|link| link.may_there.as_ref()) {
                Some(grant) if *grant != Grant::default() => "Restricted access".to_owned(),
                _ => "Doesn't accept linked devices".to_owned(),
            };
            (status(Lucide::Info, why, theme.warning), Some(Help::Pair))
        }
        JoinStep::NotAdded(NotAdded::PairDirectly) if !super::is_bridge(via, cx) => (
            status(
                Lucide::TriangleAlert,
                format!("Update Rho on {label}"),
                theme.warning,
            ),
            Some(Help::Update),
        ),
        JoinStep::NotAdded(NotAdded::PairDirectly) => (
            status(
                Lucide::Info,
                "Doesn't accept linked devices".to_owned(),
                theme.muted_foreground,
            ),
            Some(Help::Pair),
        ),
        JoinStep::NotAdded(NotAdded::Unreachable { address, .. }) => (
            status(
                Lucide::TriangleAlert,
                format!("Can't reach {name} at {address}"),
                theme.danger,
            ),
            Some(Help::Retry),
        ),
        JoinStep::NotAdded(NotAdded::Expired) => (
            status(
                Lucide::TriangleAlert,
                "Its code expired".to_owned(),
                theme.danger,
            ),
            Some(Help::Retry),
        ),
        JoinStep::NotAdded(NotAdded::Failed(why)) => (
            status(Lucide::TriangleAlert, why.clone(), theme.danger),
            Some(Help::Retry),
        ),
    }
}

fn join_row(
    id: SharedString,
    icon: AnyElement,
    name: SharedString,
    status: Status,
    action: Option<AnyElement>,
) -> AnyElement {
    let spoken = format!("{name}: {}", status.text);
    v_flex()
        .id(id)
        .test_support()
        .aria_label(SharedString::from(spoken))
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .child(icon)
                .child(div().flex_1().min_w_0().truncate().text_sm().child(name)),
        )
        .child(
            h_flex()
                .items_start()
                .gap_1()
                .text_xs()
                .text_color(status.color)
                .child(
                    Icon::new(status.icon)
                        .xsmall()
                        .flex_shrink_0()
                        .mt_0p5()
                        .text_color(status.color),
                )
                .child(div().flex_1().min_w_0().child(status.text)),
        )
        .children(action.map(|action| h_flex().child(action)))
        .into_any_element()
}

/// One line of `text`, in `color`, named `id`.
fn line(id: SharedString, text: String, color: Hsla) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .aria_label(SharedString::from(text.clone()))
        .text_sm()
        .text_color(color)
        .child(text)
        .into_any_element()
}
