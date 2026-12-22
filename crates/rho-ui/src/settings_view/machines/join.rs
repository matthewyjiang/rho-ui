//! Adding the machines a bridge machine is linked with, as this client
//! pairs with it (rho 3.19), as the add form offers: in that machine's
//! inspector, how each machine is coming along ([`ViaJoin`]), with Try
//! again or Pair… where a person can help.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button, h_flex, progress::Progress, v_flex, ActiveTheme as _, Icon, Sizable as _, Size,
};
use gpui_kit::{
    div, AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
};
use rho_ui_core::{Folders, JoinRow, JoinStep, LinkState, MachineLink, NotAdded};

use super::rows::section;
use super::{list, SettingsView};
use crate::design::space;
use crate::machine_icon::MachineIcon;
use crate::machines::{MachineId, Presence, ViaJoin};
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
            ViaJoin::Running(join) => {
                let links = machines.links_of(via).unwrap_or_default();
                let added = join.added() + 1;
                let total = join.rows().len() + 1;
                std::iter::once(progress(via, Some((added, total))))
                    .chain([via_row(via, &label, cx)])
                    .chain(join.rows().iter().map(|row| {
                        let link = links.iter().find(|link| link.machine == row.machine.id);
                        divided(machine_row(via, &label, row, link, &view, cx), cx)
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
        (icon, label.clone(), Some("Paired with Rho UI".into())),
        status,
        None,
        cx,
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
    /// Pair with it directly, by its own pairing string.
    Pair,
}

/// The row of `row`'s machine, which `via`, called `label`, lists as
/// `link`: who it is, how it is coming along, and what a person can do.
fn machine_row(
    via: &MachineId,
    label: &SharedString,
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
    let (subtitle, status, help) = said(row, label, link, presence, cx);
    let view = view.clone();
    let action = help.map(|help| match help {
        Help::Retry => {
            let (via, machine) = (via.clone(), daemon.clone());
            Button::new(SharedString::from(format!("join-retry-{daemon}")))
                .outline()
                .small()
                .label("Retry")
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        let Some(through) = this.machines.links.daemon(&via, cx) else {
                            return;
                        };
                        this.machine_list.update(cx, |machines, cx| {
                            machines.retry_join(&via, &machine, &through, cx);
                        });
                    });
                })
                .into_any_element()
        }
        Help::Pair => Button::new(SharedString::from(format!("join-pair-{daemon}")))
            .outline()
            .small()
            .label("Pair manually…")
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| this.pair_bridge_machine(window, cx));
            })
            .into_any_element(),
    });
    join_row(
        SharedString::from(format!("join-row-{daemon}")),
        (icon, row.machine.name.clone().into(), subtitle),
        status,
        action,
        cx,
    )
}

/// What `row`'s row says under its machine's name, how it is coming along,
/// and what a person can do, its machine `presence` as `via`, called
/// `label`, lists it as `link` (the design's §6 words).
fn said(
    row: &JoinRow,
    label: &SharedString,
    link: Option<&MachineLink>,
    presence: Option<Presence>,
    cx: &App,
) -> (Option<SharedString>, Status, Option<Help>) {
    let theme = cx.theme();
    let name = &row.machine.name;
    let away = presence.and_then(Presence::words).map(SharedString::from);
    let status = |icon, text: String, color| Status {
        icon,
        text: text.into(),
        color,
    };
    match &row.step {
        JoinStep::Pending | JoinStep::Adding => (
            away,
            status(
                Lucide::LoaderCircle,
                "Adding…".to_owned(),
                theme.muted_foreground,
            ),
            None,
        ),
        JoinStep::Added => (
            Some(format!("{label} vouched for Rho UI · {name} made its own key").into()),
            status(Lucide::CircleCheck, "Added".to_owned(), theme.success),
            None,
        ),
        JoinStep::NotAdded(NotAdded::Asleep) => (
            away,
            status(
                Lucide::Moon,
                "Asleep. Adds when it wakes".to_owned(),
                theme.muted_foreground,
            ),
            None,
        ),
        JoinStep::NotAdded(NotAdded::NeedsUpdate) => (
            link.and_then(|link| match &link.state {
                LinkState::NeedsUpdate { version } => Some(format!("Rho {version}").into()),
                _ => None,
            }),
            status(
                Lucide::TriangleAlert,
                // Not in Rho UI, so nothing here can update it.
                format!("Needs Rho 3.19. Run rho update on {name}"),
                theme.warning,
            ),
            None,
        ),
        JoinStep::NotAdded(NotAdded::VouchBlocked | NotAdded::StaleAcceptance) => {
            let why = match link.and_then(|link| link.may_there.as_ref()) {
                Some(grant) if matches!(grant.folders, Folders::Only(_)) => {
                    format!("{label} has limited folder access here")
                }
                _ => format!("Devices through {label} aren’t accepted here"),
            };
            (
                Some(why.into()),
                status(
                    Lucide::Info,
                    "Auto-pairing blocked".to_owned(),
                    theme.warning,
                ),
                Some(Help::Pair),
            )
        }
        JoinStep::NotAdded(NotAdded::PairDirectly) => (
            None,
            status(
                Lucide::Info,
                format!("Pair directly on {name}"),
                theme.muted_foreground,
            ),
            Some(Help::Pair),
        ),
        JoinStep::NotAdded(NotAdded::Unreachable { address, why }) => (
            Some(format!("{name}'s bridge at {address}: {why}").into()),
            status(
                Lucide::TriangleAlert,
                format!("Can't reach {name} from here"),
                theme.danger,
            ),
            Some(Help::Retry),
        ),
        JoinStep::NotAdded(NotAdded::Expired) => (
            None,
            status(
                Lucide::TriangleAlert,
                "Its code expired".to_owned(),
                theme.danger,
            ),
            Some(Help::Retry),
        ),
        JoinStep::NotAdded(NotAdded::Failed(why)) => (
            Some(why.clone().into()),
            status(
                Lucide::TriangleAlert,
                format!("Couldn't add {name}"),
                theme.danger,
            ),
            Some(Help::Retry),
        ),
    }
}

/// One machine's row: its `icon`, `name` and `subtitle`, then its
/// `status` and the `action` a person can take, named `id` with what it
/// says for assistive technology and the UI tests.
fn join_row(
    id: SharedString,
    (icon, name, subtitle): (AnyElement, SharedString, Option<SharedString>),
    status: Status,
    action: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let spoken = match &subtitle {
        Some(subtitle) => format!("{name}, {subtitle}: {}", status.text),
        None => format!("{name}: {}", status.text),
    };
    h_flex()
        .id(id)
        .test_support()
        .aria_label(SharedString::from(spoken))
        .w_full()
        .gap_3()
        .child(icon)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::PART)
                .child(div().min_w_0().truncate().text_sm().child(name))
                .children(subtitle.map(|subtitle| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(subtitle)
                })),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap_1()
                .text_xs()
                .text_color(status.color)
                .child(Icon::new(status.icon).xsmall().text_color(status.color))
                .child(status.text),
        )
        .children(action)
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
