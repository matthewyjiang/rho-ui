//! A bridge machine's Rho row on the Machines page: the version its daemon
//! runs, with Update unless its check found nothing newer. Update has the
//! daemon update rho itself
//! ([`Installs::update`]), as the machine has no ssh to run `rho update`
//! over. The update's progress, failure and the daemon's restart into the
//! new rho show in the row, in the Updates dialog's words. A daemon too old
//! to update itself (before rho 3.11) says so, and offers nothing.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::Button,
    h_flex,
    setting::{SettingField, SettingItem},
    spinner::Spinner,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
};

use super::CONTROL_REMS;
use crate::{
    design::space,
    machines::{MachineId, MachineStatus, Machines, Serves},
    rho_install::{last_lines, render_command, Change, Installs, Offer, Progress},
    updates::tasks,
};

/// What a bridge machine's Rho row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shown {
    /// A daemon before rho 3.11, `version`: its sessions alone, and no
    /// update rho-ui can run.
    SessionsOnly { version: SharedString },
    /// Rho `version`, which the last check found the newest if
    /// `up_to_date`: Update, if `update`.
    Runs {
        version: SharedString,
        up_to_date: bool,
        update: bool,
    },
    /// The daemon refused rho-ui for being older: Update, if a newer rho
    /// may be out.
    Older { update: bool },
    /// The daemon is updating rho, its updater's newest line `said`.
    Updating { said: Option<SharedString> },
    /// The update failed, `why`: Try again.
    Failed { why: SharedString },
    /// The daemon restarts into rho `version` once `tasks` end, or now.
    Restarts { version: SharedString, tasks: u64 },
    /// A newer rho is out, which `command` installs in a terminal there.
    InTerminal { command: SharedString },
}

/// What `machine`'s Rho row shows, if anything: a change under way or
/// failed first, then the restart its daemon waits to run, then what the
/// last update found, then its connection.
fn shown(machine: &MachineId, machines: &Machines, installs: &Installs, cx: &App) -> Option<Shown> {
    let updates = installs.updates_through_daemon(machine, cx);
    Some(
        match (installs.offer(machine, cx), machines.status(machine)) {
            (Some(Offer::Changing(Change::Update)), _) => match installs.progress(machine) {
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
                    change: Change::Update,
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
            (Some(Offer::InTerminal { command, .. }), _) => Shown::InTerminal { command },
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
            (_, Some(MachineStatus::OlderDaemon { .. } | MachineStatus::OlderRho)) if updates => {
                Shown::Older {
                    update: installs.offers_daemon_update(machine, cx),
                }
            }
            _ => return None,
        },
    )
}

/// `machine`'s Rho row and, after a failed update, what it said, each
/// control named after the machine as `machines` call it.
pub(super) fn rho_items(
    machine: &MachineId,
    machines: &Machines,
    installs: &Entity<Installs>,
    cx: &App,
) -> Vec<SettingItem> {
    let Some(shown) = shown(machine, machines, installs.read(cx), cx) else {
        return Vec::new();
    };
    let failure = match &shown {
        Shown::Failed { why } => Some(failure(machine, why)),
        _ => None,
    };
    let names = Names {
        update: machines.control_name("Update", machine),
        retry: machines.control_name("Try again", machine),
        copy: machines.control_name("Copy", machine),
    };
    let (machine, installs) = (machine.clone(), installs.clone());
    let row = SettingItem::new(
        "Rho",
        SettingField::render(move |options, _, cx| {
            render(&shown, &machine, &installs, &names, options.size(), cx)
        }),
    );
    std::iter::once(row).chain(failure).collect()
}

/// The accessible names of a row's controls.
struct Names {
    update: SharedString,
    retry: SharedString,
    copy: SharedString,
}

fn render(
    shown: &Shown,
    machine: &MachineId,
    installs: &Entity<Installs>,
    names: &Names,
    size: gpui_kit::component::Size,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, warning, danger) = (theme.muted_foreground, theme.warning, theme.danger);
    let update = |id: &str, label: &'static str, icon: Lucide, name: &SharedString| {
        let (installs, machine) = (installs.clone(), machine.clone());
        Button::new(SharedString::from(format!("machine-rho-{id}-{machine}")))
            .outline()
            .with_size(size)
            .icon(icon)
            .label(label)
            .accessibility_label(name.clone())
            .on_click(move |_, _, cx| {
                installs.update(cx, |installs, cx| installs.update(&machine, cx));
            })
    };
    // What the row says, after `lead`: an icon or a spinner.
    let line = |id: String, lead: Option<AnyElement>, text: SharedString, color: Hsla| {
        h_flex()
            .id(SharedString::from(id))
            .test_support()
            .aria_label(text.clone())
            .gap_1()
            .text_sm()
            .text_color(color)
            .children(lead)
            .child(text)
    };
    let id = format!("machine-rho-{machine}");
    let status = |icon: Option<Lucide>, text: SharedString, color: Hsla| {
        let icon = icon.map(|icon| Icon::new(icon).small().text_color(color).into_any_element());
        line(id.clone(), icon, text, color)
    };
    let working = |text: &'static str| {
        let spinner = Spinner::new().small().into_any_element();
        line(id.clone(), Some(spinner), text.into(), muted)
    };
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
        Shown::Older { update: offered } => {
            let text = "Older than rho-ui".into();
            let shown = status(Some(Lucide::TriangleAlert), text, warning).into_any_element();
            let button =
                offered.then(|| update("update", "Update", Lucide::ArrowDown, &names.update));
            with(shown, button)
        }
        Shown::Updating { said: None } => working("Updating…").into_any_element(),
        // The line keeps the row's width, so the row holds still as the
        // updater prints.
        Shown::Updating { said: Some(said) } => v_flex()
            .items_end()
            .w(rems(CONTROL_REMS))
            .gap(space::PART)
            .child(working("Updating…"))
            .child(progress(machine, said, cx))
            .into_any_element(),
        Shown::Failed { .. } => {
            let shown = status(Some(Lucide::CircleX), "Couldn't update".into(), danger);
            let button = update("retry", "Try again", Lucide::RotateCw, &names.retry);
            with(shown.into_any_element(), Some(button))
        }
        Shown::Restarts { tasks: 0, .. } => working("Restarting…").into_any_element(),
        Shown::Restarts { version, tasks: n } => {
            let text = format!("{version} · restarts when {} end", tasks(*n)).into();
            status(Some(Lucide::Clock), text, muted).into_any_element()
        }
        Shown::InTerminal { command } => {
            in_terminal(machine, command, names.copy.clone(), cx).into_any_element()
        }
    }
}

/// `command`, which updates rho on `machine` in a terminal there, as the
/// Updates dialog shows it, with Copy, named `copy`.
fn in_terminal(
    machine: &MachineId,
    command: &SharedString,
    copy: SharedString,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .w(rems(CONTROL_REMS))
        .gap_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child("Update it in a terminal there:")
        .child(render_command(machine, command, copy, cx))
}

/// The updater's newest line, `said`, on one line under Updating.
fn progress(machine: &MachineId, said: &SharedString, cx: &App) -> impl IntoElement {
    div()
        .id(SharedString::from(format!(
            "machine-rho-progress-{machine}"
        )))
        .test_support()
        .aria_label(said.clone())
        .w_full()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .font_family(cx.theme().mono_font_family.clone())
        .truncate()
        .child(said.clone())
}

/// The end of what a failed update of `machine` said, under its row.
fn failure(machine: &MachineId, why: &SharedString) -> SettingItem {
    let (id, why) = (
        SharedString::from(format!("machine-rho-failed-{machine}")),
        last_lines(why),
    );
    SettingItem::render(move |_, _, _| {
        div()
            .id(SharedString::from(format!("{id}-notice")))
            .test_support()
            .w_full()
            .child(Alert::error(id.clone(), why.clone()).small())
    })
}
