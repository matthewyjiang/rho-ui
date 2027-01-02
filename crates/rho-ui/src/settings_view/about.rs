//! The About page: rho-ui's version, how its and every Rho's updates are
//! doing, with the Updates dialog a click away, its source and license,
//! then Rho on each machine: its daemon's version, with Restart and Stop, or
//! why there is none to show yet, with what would fix it, and under it an
//! install of rho it needs; then whether the sidebar warns of a development
//! build.

use crate::settings_view::{Destination, Section};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    label::Label,
    setting::{RenderOptions, SettingField, SettingItem},
    v_flex, ActiveTheme as _, AxisExt as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, prelude::FluentBuilder as _, rems, Anchor, AnyElement, App, Entity, IntoElement as _,
    ParentElement as _, Rems, SharedString, Styled as _,
};
use rho_ui_core::ReleaseChannel;

use super::{value, Tone};
use crate::design::space;
use crate::{
    machine_icon::MachineIcon,
    machines::{self, fit, DaemonAction, Fit, MachineId, MachineStatus, Machines},
    menus::{self, DropdownMenu as _},
    rho_install::{render_install, Installs, Offer},
    settings::{self, Settings},
    updates::{self, UpdateRho, Updates},
};

/// rho-ui's source, from its `Cargo.toml`.
const SOURCE: &str = env!("CARGO_PKG_REPOSITORY");

/// The Releases menu's width: the mockup's 112 px at a 16 px rem.
const RELEASES_WIDTH: Rems = rems(7.);

/// A button of a machine's row: element ID `about-{name}-{machine}`, and
/// what it asks of the machine's daemon.
struct DaemonButton {
    name: &'static str,
    label: &'static str,
    icon: Lucide,
    action: DaemonAction,
}

fn app_section(updates: &Entity<Updates>, machines: &Entity<Machines>, cx: &App) -> Section {
    let version = SettingItem::new("Version", value(env!("CARGO_PKG_VERSION"), Tone::Plain));
    let updates_item = updates_item(updates, machines, cx);
    Section::named("About").about("Rho UI").items(
        [version, updates_item, releases_item(updates, machines, cx)]
            .into_iter()
            .chain([
                SettingItem::new(
                    "Source",
                    SettingField::render(|options, _, _| {
                        Button::new("about-source")
                            .link()
                            .with_size(options.size())
                            .label(SOURCE.trim_start_matches("https://"))
                            .on_click(|_, _, cx| cx.open_url(SOURCE))
                    }),
                ),
                SettingItem::new("License", value(env!("CARGO_PKG_LICENSE"), Tone::Plain)),
            ]),
    )
}

/// The About page: rho-ui, with how `updates` are doing under its
/// version, then a row for each of `machines`, with an install of rho
/// `installs` offers under it.
pub(super) fn about_page(
    machines: &Entity<Machines>,
    installs: &Entity<Installs>,
    updates: &Entity<Updates>,
    cx: &App,
) -> Destination {
    let machines_read = machines.read(cx);
    let app = app_section(updates, machines, cx);
    let show_warning = !cx.global::<Settings>().warn_other_builds
        || machines_read.iter().any(|machine| {
            matches!(
                machines_read.status(&machine.id),
                Some(MachineStatus::Ready {
                    fit: Fit::Unordered,
                    ..
                })
            )
        });
    let rho = Section::named("Rho")
        .icon(crate::brand::mark())
        .about("About")
        .items(machines_read.iter().flat_map(|machine| {
            let label = machine.label.clone();
            let id = &machine.id;
            let row = |field, description| machine_row(machine.icon, &label, description, field);
            let restart = || DaemonButton {
                name: "restart",
                label: "Restart…",
                icon: Lucide::RotateCw,
                action: DaemonAction::Restart(id.clone()),
            };
            let item = match machines_read.status(id) {
                Some(MachineStatus::Ready { version, fit, .. }) => {
                    let stop = DaemonButton {
                        name: "stop",
                        label: "Stop…",
                        icon: Lucide::Square,
                        action: DaemonAction::Stop(id.clone()),
                    };
                    let field = controls(machines, id, "".into(), vec![restart(), stop]);
                    let rho = match fit {
                        Fit::Fits => format!("Rho {version}"),
                        Fit::Older => format!("Rho {version}, older than Rho UI needs"),
                        Fit::NewerMajor => format!("Rho {version}, newer than Rho UI"),
                        Fit::Unordered => format!("Rho {version}, another build than Rho UI's"),
                    };
                    row(field, Some(rho.into()))
                }
                Some(MachineStatus::Stopped) => {
                    let start = DaemonButton {
                        name: "start",
                        label: "Start",
                        icon: Lucide::Play,
                        action: DaemonAction::Connect(id.clone()),
                    };
                    let field = controls(machines, id, "Stopped".into(), vec![start]);
                    row(field, None)
                }
                Some(MachineStatus::OlderDaemon { .. }) => {
                    let buttons = if machines_read.restarts_older(id) {
                        vec![restart()]
                    } else {
                        Vec::new()
                    };
                    let field = controls(machines, id, "Older than Rho UI".into(), buttons);
                    row(field, Some(machines::OLDER_DAEMON.into()))
                }
                Some(MachineStatus::OlderRho) => {
                    let why = if installs.read(cx).needs_beta(id) {
                        fit::STABLE_RHO
                    } else {
                        machines::OLDER_RHO
                    };
                    row(older_rho(id), Some(why.into()))
                }
                Some(MachineStatus::NewerDaemon) => {
                    let field = controls(machines, id, "Newer than Rho UI".into(), Vec::new());
                    row(field, Some(machines::NEWER_DAEMON.into()))
                }
                None | Some(MachineStatus::Connecting) => row(muted("Connecting…"), None),
                Some(
                    MachineStatus::Offline(why)
                    | MachineStatus::Failed(crate::machines::Failure { why, .. }),
                ) => row(muted("Can't reach"), Some(why.clone())),
                Some(MachineStatus::Refused(why)) => {
                    row(muted("Can't reach"), Some(why.to_string().into()))
                }
                Some(MachineStatus::NotBack(why)) => {
                    row(muted("Didn't come back"), Some(why.clone()))
                }
            };
            std::iter::once(item).chain(install_item(installs, id, &label, cx))
        }))
        .items(show_warning.then(warn_item));
    Destination::new().group(app).group(rho)
}

/// An install of rho that `machine`, labelled `label`, needs, on a row of
/// its own under the machine's.
fn install_item(
    installs: &Entity<Installs>,
    machine: &MachineId,
    label: &SharedString,
    cx: &App,
) -> Option<SettingItem> {
    let offer = installs
        .read(cx)
        .offer(machine, cx)
        .filter(Offer::installs)?;
    let (installs, machine, label) = (installs.clone(), machine.clone(), label.clone());
    Some(SettingItem::render(move |options, _, cx| {
        render_install(
            &installs,
            &machine,
            Some(&label),
            &offer,
            options.size(),
            cx,
        )
        .map_or_else(
            || div().into_any_element(),
            |offer| div().text_sm().child(offer).into_any_element(),
        )
    }))
}

/// How `updates` are doing, as the footer's entry says, with a button that
/// opens the Updates dialog.
fn updates_item(updates: &Entity<Updates>, machines: &Entity<Machines>, cx: &App) -> SettingItem {
    let read = updates.read(cx);
    let summary =
        (read.entry(cx)).map_or_else(|| read.none_out(cx).to_owned(), |entry| entry.text());
    let (updates, machines) = (updates.clone(), machines.clone());
    SettingItem::new(
        "Updates",
        SettingField::render(move |options, _, _| {
            let (updates, machines) = (updates.clone(), machines.clone());
            Button::new("about-updates")
                .outline()
                .with_size(options.size())
                .label("Updates…")
                .on_click(move |_, window, cx| updates::open(&updates, &machines, window, cx))
        }),
    )
    .description(summary)
}

/// Which releases Rho UI follows, with a menu that switches it and Rho on
/// every machine. The choice in use opens the dialog too, as a machine may
/// have been left out. A Rho UI without a choice names none: each machine
/// has its own.
fn releases_item(updates: &Entity<Updates>, machines: &Entity<Machines>, cx: &App) -> SettingItem {
    let chooses = updates.read(cx).chooses(cx);
    let (updates, machines) = (updates.clone(), machines.clone());
    SettingItem::new(
        "Releases",
        SettingField::render(move |options, _, cx| {
            let (updates, machines) = (updates.clone(), machines.clone());
            let followed = chooses.then(|| updates::followed(cx));
            let label = followed.map_or("Switch…", updates::label);
            Button::new("about-releases")
                .outline()
                .with_size(options.size())
                .w(RELEASES_WIDTH)
                .justify_between()
                .child(label)
                .accessibility_label(format!("Releases: {label}"))
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    [ReleaseChannel::Stable, ReleaseChannel::Beta]
                        .into_iter()
                        .fold(menu, |menu, channel| {
                            let (updates, machines) = (updates.clone(), machines.clone());
                            menu.item(
                                menus::choice(updates::label(channel))
                                    .checked(Some(channel) == followed)
                                    .on_click(move |_, window, cx| {
                                        updates::open_switch(
                                            &updates, &machines, channel, window, cx,
                                        );
                                    }),
                            )
                        })
                })
        }),
    )
    .description(if chooses {
        "For Rho UI and Rho on your machines"
    } else {
        "For Rho on your machines"
    })
    .keywords(["beta"])
}

/// The switch for whether the sidebar warns of a development build of
/// either side ([`Fit::Unordered`]).
fn warn_item() -> SettingItem {
    SettingItem::new(
        "Warn about development builds",
        SettingField::switch(
            |cx: &App| cx.global::<Settings>().warn_other_builds,
            |warn: bool, cx: &mut App| {
                settings::update(cx, |settings| settings.warn_other_builds = warn);
            },
        ),
    )
    .keywords(["warn_other_builds"])
}

/// What a machine's row shows at its end.
type RenderEnd = Box<dyn Fn(&RenderOptions, &mut App) -> AnyElement>;

struct RowEnd {
    keywords: Vec<SharedString>,
    render: RenderEnd,
}

/// A machine's row, laid out as Kit's setting row is, with `icon` before
/// `label`: Kit's row titles are text alone. `end` draws the rest. Like
/// Kit's, it stacks in a narrow dialog, and search finds its label and
/// description.
fn machine_row(
    icon: MachineIcon,
    label: &SharedString,
    description: Option<SharedString>,
    end: RowEnd,
) -> SettingItem {
    let keywords = end
        .keywords
        .into_iter()
        .chain([label.clone(), "daemon".into()])
        .chain(description.clone());
    let label = label.clone();
    SettingItem::render(move |options, _, cx| {
        let muted = cx.theme().muted_foreground;
        let title = h_flex()
            .gap(space::SIBLING)
            .items_start()
            .child(Icon::new(icon).small().mt_0p5())
            .child(
                // Shrinks, so a long description wraps.
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(label.clone()).text_sm())
                    .when_some(description.clone(), |this, description| {
                        this.child(div().text_xs().text_color(muted).child(description))
                    }),
            );
        let row = if options.layout().is_vertical() {
            v_flex().child(title.w_full())
        } else {
            // What updates an older Rho goes below where it leaves too little.
            h_flex()
                .flex_wrap()
                .justify_between()
                .child(title.flex_1().min_w(rems(12.)).max_w_3_5())
        };
        row.w_full()
            .gap(space::GROUP)
            .child((end.render)(options, cx))
    })
    .keywords(keywords)
}

/// Muted `text` at a row's end, for a daemon there is none to show of yet.
fn muted(text: &'static str) -> RowEnd {
    RowEnd {
        keywords: vec![text.into()],
        render: Box::new(move |_, cx| Tone::Muted.text(text, cx).into_any_element()),
    }
}

/// That `machine`'s Rho is older than rho-ui, with what updates it.
fn older_rho(machine: &MachineId) -> RowEnd {
    let machine = machine.clone();
    let text = "Older than Rho UI";
    RowEnd {
        keywords: vec![text.into()],
        render: Box::new(move |_, _| {
            h_flex()
                .gap_2()
                .child(div().text_sm().child(text))
                .child(UpdateRho::new(&format!("about-{machine}"), &machine))
                .into_any_element()
        }),
    }
}

/// `text` about `machine`'s daemon, with a button for each of `buttons`,
/// which asks `machines` for its action. Each button is named for
/// assistive technology by [`Machines::control_name`].
fn controls(
    machines: &Entity<Machines>,
    machine: &MachineId,
    text: SharedString,
    buttons: Vec<DaemonButton>,
) -> RowEnd {
    let (machines, machine) = (machines.clone(), machine.clone());
    let mut keywords: Vec<SharedString> = buttons.iter().map(|button| button.name.into()).collect();
    keywords.push(if text.is_empty() {
        "version".into()
    } else {
        text.clone()
    });
    RowEnd {
        keywords,
        render: Box::new(move |options, cx| {
            let buttons = buttons.iter().map(|control| {
                let name = machines.read(cx).control_name(control.label, &machine);
                let (machines, action) = (machines.clone(), control.action.clone());
                Button::new(SharedString::from(format!(
                    "about-{}-{machine}",
                    control.name
                )))
                .outline()
                .with_size(options.size())
                .icon(control.icon)
                .label(control.label)
                .accessibility_label(name)
                .on_click(move |_, _, cx| machines::ask(&machines, action.clone(), cx))
            });
            h_flex()
                .gap_2()
                .when(!text.is_empty(), |row| {
                    row.child(div().text_sm().child(text.clone()))
                })
                .children(buttons)
                .into_any_element()
        }),
    }
}
