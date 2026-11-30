//! The About page: rho-ui's version, with a newer one to update to, its
//! source and license, then Rho on each machine: its daemon's version and
//! process ID, with Restart and Stop, or why there is none to show yet,
//! with what would fix it, and under it what its rho needs: installing,
//! updating, or a restart into the newer one; then whether the sidebar
//! warns of a daemon of another build.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    label::Label,
    setting::{RenderOptions, SettingField, SettingGroup, SettingItem, SettingPage},
    v_flex, AxisExt as _, Icon, IconName, Sizable as _,
};
use gpui_kit::{
    div, prelude::FluentBuilder as _, AnyElement, App, Entity, IntoElement as _,
    ParentElement as _, SharedString, Styled as _,
};

use super::{page_header, value, Tone};
use crate::{
    app_update::{render_offer as render_app_offer, AppUpdate},
    machine_icon::MachineIcon,
    machines::{self, DaemonAction, MachineId, MachineStatus, Machines},
    rho_install::{render_offer, Installs},
    settings::{self, Settings},
};

/// rho-ui's source, from its `Cargo.toml`.
const SOURCE: &str = env!("CARGO_PKG_REPOSITORY");

/// A button of a machine's row: element ID `about-{name}-{machine}`, and
/// what it asks of the machine's daemon.
struct DaemonButton {
    name: &'static str,
    label: &'static str,
    icon: Lucide,
    action: DaemonAction,
}

/// The About page: rho-ui, with what `app_update` offers under its
/// version, then a row for each of `machines`, with what `installs` offers
/// for its rho under it.
pub(super) fn about_page(
    machines: &Entity<Machines>,
    installs: &Entity<Installs>,
    app_update: &Entity<AppUpdate>,
    cx: &App,
) -> SettingPage {
    let machines_read = machines.read(cx);
    let update = app_update.read(cx).offer().cloned().map(|offer| {
        let app_update = app_update.clone();
        SettingItem::render(move |_, _, cx| render_app_offer(&app_update, &offer, cx))
    });
    let version = SettingItem::new("Version", value(env!("CARGO_PKG_VERSION"), Tone::Plain));
    let app = SettingGroup::new().items(std::iter::once(version).chain(update).chain([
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
    ]));
    let rho = SettingGroup::new()
        .title("Rho")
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
                Some(MachineStatus::Ready {
                    version,
                    pid,
                    another_build,
                }) => {
                    let stop = DaemonButton {
                        name: "stop",
                        label: "Stop…",
                        icon: Lucide::Square,
                        action: DaemonAction::Stop(id.clone()),
                    };
                    let text = format!("Rho {version}").into();
                    let field = controls(machines, id, text, vec![restart(), stop]);
                    let pid = if *another_build {
                        format!("Process {pid}, another build than rho-ui's")
                    } else {
                        format!("Process {pid}")
                    };
                    row(field, Some(pid.into()))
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
                    let field = controls(machines, id, "Older than rho-ui".into(), buttons);
                    row(field, Some(machines::OLDER_DAEMON.into()))
                }
                Some(MachineStatus::OlderRho) => {
                    let field = controls(machines, id, "Older than rho-ui".into(), Vec::new());
                    row(field, Some(machines::OLDER_RHO.into()))
                }
                Some(MachineStatus::NewerDaemon) => {
                    let field = controls(machines, id, "Newer than rho-ui".into(), Vec::new());
                    row(field, Some(machines::NEWER_DAEMON.into()))
                }
                None | Some(MachineStatus::Connecting) => row(muted("Connecting…"), None),
                Some(MachineStatus::Failed(why)) => row(muted("Can't reach"), Some(why.clone())),
                Some(MachineStatus::NotBack(why)) => {
                    row(muted("Didn't come back"), Some(why.clone()))
                }
            };
            // What its rho needs, on a row of its own under it.
            let offer = installs.read(cx).offer(id, cx).map(|offer| {
                let (installs, id) = (installs.clone(), id.clone());
                SettingItem::render(move |_, _, cx| {
                    render_offer(&installs, &id, Some(&label), &offer, cx)
                })
            });
            std::iter::once(item).chain(offer)
        }))
        .item(warn_item());
    SettingPage::new("About")
        .icon(IconName::Info)
        .header_style(&page_header())
        .group(app)
        .group(rho)
}

/// The switch for whether the sidebar warns of a daemon of another build.
fn warn_item() -> SettingItem {
    SettingItem::new(
        "Warn about other builds",
        SettingField::switch(
            |cx: &App| cx.global::<Settings>().warn_other_builds,
            |warn: bool, cx: &mut App| {
                settings::update(cx, |settings| settings.warn_other_builds = warn);
            },
        ),
    )
    .description(
        "Warn in the sidebar when a daemon is another build than rho-ui's, so some \
         requests may fail.",
    )
}

/// What a machine's row shows at its end.
type RowEnd = Box<dyn Fn(&RenderOptions, &mut App) -> AnyElement>;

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
    let keywords: Vec<SharedString> = std::iter::once(label.clone())
        .chain(description.clone())
        .collect();
    let label = label.clone();
    SettingItem::render(move |options, _, cx| {
        let title = h_flex()
            .gap_2()
            .items_start()
            .child(Icon::new(icon).small().mt_0p5())
            .child(
                // Shrinks, so a long description wraps.
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(label.clone()).text_sm())
                    .when_some(description.clone(), |this, description| {
                        this.child(Tone::Muted.text(description, cx))
                    }),
            );
        let row = if options.layout().is_vertical() {
            v_flex().child(title.w_full())
        } else {
            h_flex().justify_between().child(title.flex_1().max_w_3_5())
        };
        row.w_full().gap_3().child(end(options, cx))
    })
    .keywords(keywords)
}

/// Muted `text` at a row's end, for a daemon there is none to show of yet.
fn muted(text: &'static str) -> RowEnd {
    Box::new(move |_, cx| Tone::Muted.text(text, cx).into_any_element())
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
    Box::new(move |options, cx| {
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
            .child(div().text_sm().child(text.clone()))
            .children(buttons)
            .into_any_element()
    })
}
