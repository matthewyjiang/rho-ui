//! A bridge machine's Rho row in the Machines page's inspector: the version
//! its daemon runs, with Update, unless its check found nothing newer, or
//! failed: then why, and Retry. Update has the daemon update rho itself
//! ([`Installs::update`]), as the machine has no ssh to run `rho update`
//! over. The update's progress, failure and the daemon's restart into the
//! new rho show in the row, in the Updates dialog's words. A daemon too old
//! to update itself (before rho 3.11) says so, and offers nothing.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert, button::Button, h_flex, spinner::Spinner, v_flex, ActiveTheme as _, Icon,
    Sizable as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
};

use super::rows::Row;
use super::{list, CONTROL_REMS};
use crate::{
    design::space,
    machines::{MachineId, MachineStatus, Machines, Serves},
    rho_install::{
        last_lines, render_by_hand, render_check_failed, render_said, Change, Installs, Offer,
        Progress,
    },
    updates::UpdateRho,
    words::when_tasks_end,
};

/// What a bridge machine's Rho row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shown {
    /// A daemon before rho 3.11, `version`: its sessions alone, and no
    /// update rho-ui can run.
    SessionsOnly {
        version: SharedString,
    },
    /// Rho `version`, which the last check found the newest if
    /// `up_to_date`: Update, if `update`.
    Runs {
        version: SharedString,
        up_to_date: bool,
        update: bool,
    },
    /// The daemon refused rho-ui for being older: Update, if a newer rho
    /// may be out.
    Older {
        update: bool,
    },
    /// It runs the newest Stable, which is too old: a switch to the beta.
    NeedsBeta,
    Required,
    Available {
        latest: SharedString,
    },
    /// The daemon is updating rho, its updater's newest line `said`.
    Updating {
        said: Option<SharedString>,
    },
    /// The update failed, `why`: Retry.
    Failed {
        why: SharedString,
    },
    /// The daemon restarts into rho `version` once `tasks` end, or now.
    Restarts {
        version: SharedString,
        tasks: u64,
    },
    /// A newer rho is out, which `command` installs in a terminal there.
    InTerminal {
        command: SharedString,
    },
}

/// What `machine`'s Rho row shows, if anything: a change under way or
/// failed first, then the restart its daemon waits to run, then what the
/// last update found, then its connection.
fn shown(machine: &MachineId, machines: &Machines, installs: &Installs, cx: &App) -> Option<Shown> {
    let updates = installs.updates_through_daemon(machine, cx);
    Some(
        match (installs.offer(machine, cx), machines.status(machine)) {
            (Some(Offer::Changing(Change::Update { .. })), _) => match installs.progress(machine) {
                Some(Progress::Restarts {
                    version,
                    waiting_for,
                }) => Shown::Restarts {
                    version: version.clone(),
                    tasks: *waiting_for,
                },
                Some(Progress::Said(said)) => Shown::Updating {
                    said: Some(said.clone()),
                },
                None => Shown::Updating { said: None },
            },
            (
                Some(Offer::Failed {
                    change: Change::Update { .. },
                    why,
                }),
                _,
            ) => Shown::Failed { why },
            (
                Some(Offer::Restart {
                    version,
                    waiting_for,
                }),
                _,
            ) => Shown::Restarts {
                version,
                tasks: waiting_for,
            },
            (_, Some(MachineStatus::OlderRho { needs_beta: true })) => Shown::NeedsBeta,
            (Some(Offer::InTerminal { command, .. }), _) => Shown::InTerminal { command },
            (_, Some(MachineStatus::OlderRho { .. })) if !updates => Shown::Required,
            (_, Some(MachineStatus::Failed(failure)))
                if matches!(failure.ssh, Some(rho_ui_core::SshFailure::Update(_))) =>
            {
                Shown::Required
            }
            (
                Some(Offer::Update { latest }),
                Some(MachineStatus::Ready { .. } | MachineStatus::OlderDaemon { .. }),
            ) if !updates => Shown::Available { latest },
            (
                _,
                Some(MachineStatus::Ready {
                    version,
                    serves: Serves::SessionsOnly,
                    ..
                }),
            ) if !updates => Shown::SessionsOnly {
                version: version.clone(),
            },
            (_, Some(MachineStatus::Ready { version, .. })) if updates => Shown::Runs {
                version: version.clone(),
                up_to_date: installs.newest(machine) == Some(version.as_ref()),
                update: installs.offers_daemon_update(machine, cx),
            },
            (_, Some(MachineStatus::OlderDaemon { .. } | MachineStatus::OlderRho { .. }))
                if updates =>
            {
                Shown::Older {
                    update: installs.offers_daemon_update(machine, cx),
                }
            }
            _ => return None,
        },
    )
}

pub(super) fn ssh_update(
    machine: &MachineId,
    machines: &Machines,
    installs: &Entity<Installs>,
    cx: &App,
) -> Option<AnyElement> {
    let rows = rho_rows(machine, machines, installs, cx);
    (!rows.is_empty()).then(|| v_flex().gap_2().children(rows).into_any_element())
}

/// `machine`'s Rho row and, after a failed update or check, why, each
/// control named after the machine as `machines` call it.
pub(super) fn rho_rows(
    machine: &MachineId,
    machines: &Machines,
    installs: &Entity<Installs>,
    cx: &App,
) -> Vec<AnyElement> {
    let Some(shown) = shown(machine, machines, installs.read(cx), cx) else {
        return Vec::new();
    };
    let names = Names {
        update: list::control_name("Update", machine, cx),
        retry: list::control_name("Retry", machine, cx),
        copy: list::control_name("Copy", machine, cx),
    };
    let title = match &shown {
        Shown::Required => format!("Rho update required on {}", machines.label(machine)),
        Shown::Available { latest } => format!("Rho {latest}"),
        _ => "Rho".to_owned(),
    };
    let unchecked = installs.read(cx).check_failure(machine).map(|why| {
        let label = machines.label(machine);
        render_check_failed(installs, machine, &label, why, names.retry.clone(), cx)
            .id("machine-rho-unchecked")
            .test_support()
    });
    let (control, failure) = match (&shown, unchecked) {
        (Shown::Failed { why }, _) => (None, Some(failure(machine, why))),
        // In place of Update, which would fail as the check did.
        (Shown::Required, Some(unchecked)) => {
            let unchecked = unchecked.w(rems(CONTROL_REMS)).max_w_full();
            (Some(unchecked.into_any_element()), None)
        }
        (Shown::Runs { .. } | Shown::Older { .. }, Some(unchecked)) => {
            (None, Some(unchecked.into_any_element()))
        }
        _ => (None, None),
    };
    let control = control.unwrap_or_else(|| render(&shown, machine, installs, &names, cx));
    let row = Row::new(title, control);
    std::iter::once(row.into_any_element())
        .chain(failure)
        .collect()
}

/// The accessible names of a row's controls.
struct Names {
    update: SharedString,
    retry: SharedString,
    copy: SharedString,
}

/// What the row says, after `lead`: an icon or a spinner.
fn line(id: String, lead: Option<AnyElement>, text: SharedString, color: Hsla) -> impl IntoElement {
    h_flex()
        .id(SharedString::from(id))
        .test_support()
        .aria_label(text.clone())
        .gap_1()
        .text_sm()
        .text_color(color)
        .children(lead)
        .child(text)
}

/// What the row says of a daemon that refused rho-ui for being older.
const OLDER: &str = "Older than Rho UI";

fn render(
    shown: &Shown,
    machine: &MachineId,
    installs: &Entity<Installs>,
    names: &Names,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, warning, danger) = (theme.muted_foreground, theme.warning, theme.danger);
    let update = |id: &str, label: &'static str, icon: Lucide, name: &SharedString| {
        let (installs, machine) = (installs.clone(), machine.clone());
        Button::new(SharedString::from(format!("machine-rho-{id}-{machine}")))
            .outline()
            .icon(icon)
            .label(label)
            .accessibility_label(name.clone())
            .on_click(move |_, _, cx| {
                installs.update(cx, |installs, cx| installs.update(&machine, cx));
            })
    };
    let id = if super::is_bridge(machine, cx) {
        format!("machine-rho-{machine}")
    } else {
        format!("machine-update-status-{machine}")
    };
    let status = |icon: Option<Lucide>, text: SharedString, color: Hsla| {
        let icon = icon.map(|icon| Icon::new(icon).small().text_color(color).into_any_element());
        line(id.clone(), icon, text, color)
    };
    let working = |text: &'static str| {
        let spinner = Spinner::new().small().into_any_element();
        line(id.clone(), Some(spinner), text.into(), muted)
    };
    let older = || status(Some(Lucide::TriangleAlert), OLDER.into(), warning);
    let with = |shown: AnyElement, button: Option<Button>| {
        h_flex()
            .gap(space::SIBLING)
            .child(shown)
            .children(button)
            .into_any_element()
    };
    match shown {
        // As it showed before rho-ui could update rho over a bridge.
        Shown::SessionsOnly { version } => {
            let icon = Icon::new(Lucide::TriangleAlert).small().text_color(muted);
            let text = format!("{version}, sessions only").into();
            line(
                format!("{id}-sessions-only"),
                Some(icon.into_any_element()),
                text,
                muted,
            )
            .into_any_element()
        }
        Shown::Runs {
            version,
            up_to_date,
            update: offered,
        } => {
            let (icon, text) = if *up_to_date {
                (
                    Some(Lucide::CircleCheck),
                    format!("{version}, up to date").into(),
                )
            } else {
                (None, version.clone())
            };
            let button =
                offered.then(|| update("update", "Update", Lucide::ArrowDown, &names.update));
            with(status(icon, text, muted).into_any_element(), button)
        }
        Shown::Required | Shown::Available { .. } => {
            update("update", "Update", Lucide::ArrowDown, &names.update).into_any_element()
        }
        Shown::NeedsBeta => h_flex()
            .gap(space::SIBLING)
            .child(older())
            .child(UpdateRho::new(&format!("machine-rho-{machine}"), machine))
            .into_any_element(),
        Shown::Older { update: offered } => {
            let button =
                offered.then(|| update("update", "Update", Lucide::ArrowDown, &names.update));
            with(older().into_any_element(), button)
        }
        Shown::Updating { said: None } => working("Updating…").into_any_element(),
        // The line keeps the row's width, so the row holds still as the
        // updater prints.
        Shown::Updating { said: Some(said) } => v_flex()
            .items_end()
            .w(rems(CONTROL_REMS))
            .max_w_full()
            .gap(space::PART)
            .child(working("Updating…"))
            .child(render_said("machine-rho", machine, said, cx))
            .into_any_element(),
        Shown::Failed { .. } => {
            let shown = status(Some(Lucide::CircleX), "Couldn't update".into(), danger);
            let button = update("retry", "Retry", Lucide::RotateCw, &names.retry);
            with(shown.into_any_element(), Some(button))
        }
        Shown::Restarts { tasks: 0, .. } => working("Restarting…").into_any_element(),
        Shown::Restarts { version, tasks: n } => {
            let text = format!("{version} · restarts {}", when_tasks_end(*n)).into();
            status(Some(Lucide::Clock), text, muted).into_any_element()
        }
        Shown::InTerminal { command } => render_by_hand(machine, command, names.copy.clone(), cx)
            .w(rems(CONTROL_REMS))
            .max_w_full()
            .into_any_element(),
    }
}

/// The end of what a failed update of `machine` said, under its row.
fn failure(machine: &MachineId, why: &SharedString) -> AnyElement {
    let id = SharedString::from(format!("machine-rho-failed-{machine}"));
    div()
        .id(SharedString::from(format!("{id}-notice")))
        .test_support()
        .w_full()
        .child(Alert::error(id, last_lines(why)).small())
        .into_any_element()
}
