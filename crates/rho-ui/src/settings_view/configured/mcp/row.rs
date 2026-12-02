//! One server's row: its name, how a session reaches it and why it stands
//! as it does, then its status, its switch and its menu.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariant, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    setting::{SettingField, SettingItem},
    spinner::Spinner,
    switch::Switch,
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    rems, Anchor, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    ConfiguredMcpServer, Enablement, McpServerDraft, McpServerSource, SessionMcpServerAnswer,
    SessionMcpStatus,
};

use super::edit::{self, Opened, Where};
use super::tested::Tested;
use super::{reach, standing, McpPage};
use crate::{
    configured::{Configured, McpChange, McpChangeState},
    design::space,
    machines::MachineId,
    settings_view::{described, status_mark, CONTROL_REMS},
};

/// One server of one machine, which its row's controls change.
#[derive(Clone)]
struct Target {
    machine: MachineId,
    /// The machine, as a sentence names it.
    place: String,
    identity: String,
    configured: Entity<Configured>,
}

impl Target {
    fn set_enabled(&self, enablement: Enablement, cx: &mut App) {
        self.configured.update(cx, |configured, cx| {
            configured.set_mcp_server_enabled(&self.machine, self.identity.clone(), enablement, cx);
        });
    }

    /// Tests the server as saved (`rho/mcp/probe`), and says how it went
    /// in a notification: the row shows how sessions found it, which a
    /// test doesn't change.
    fn test(&self, window: &mut Window, cx: &mut App) {
        let task = self.configured.update(cx, |configured, cx| {
            configured.probe_mcp_server(&self.machine, self.identity.clone(), cx)
        });
        let (identity, place) = (self.identity.clone(), self.place.clone());
        let Some(task) = task else {
            let tested = Tested::unreachable(&place);
            window.push_notification(tested.notification(&identity), cx);
            return;
        };
        window.push_notification(Tested::running(&identity), cx);
        window
            .spawn(cx, async move |cx| {
                let answer = task.await;
                let tested = Tested::of(&answer, &place);
                let _ = cx.update(|window, cx| {
                    window.push_notification(tested.notification(&identity), cx);
                });
            })
            .detach();
    }

    fn remove(&self, cx: &mut App) {
        self.configured.update(cx, |configured, cx| {
            configured.remove_mcp_server(&self.machine, self.identity.clone(), cx);
        });
    }
}

/// What Edit… opens on, for a server of `config.toml` its rho reads the
/// entry of.
#[derive(Clone)]
pub(super) struct Edit {
    pub(super) target: Where,
    pub(super) draft: McpServerDraft,
    /// The stored values a session found it lacks.
    pub(super) missing: Vec<String>,
}

impl Edit {
    fn open(&self, window: &mut Window, cx: &mut App) {
        let opened = Opened::Edit {
            draft: self.draft.clone(),
            missing: self.missing.clone(),
        };
        edit::open(self.target.clone(), opened, window, cx);
    }
}

/// `server`'s row, as `live` sees it and its latest `change` left it; its
/// controls wait while a change to any server of its machine is on its
/// way. With `edit`, its menu offers Edit…, and Add key when a session
/// found a key missing.
pub(super) fn server_item(
    server: &ConfiguredMcpServer,
    live: Option<&SessionMcpServerAnswer>,
    change: Option<&McpChangeState>,
    config: &str,
    page: &McpPage<'_>,
    edit: Option<Edit>,
) -> SettingItem {
    let standing = standing(server, live, change);
    let lines: Vec<String> = reach(server)
        .into_iter()
        .chain(standing.why.clone())
        .collect();
    let identity = server.identity.clone();
    // Only `config.toml`'s servers are the page's to change; a plugin's
    // goes with its plugin, and one whose entry doesn't load can only go.
    let own = server.source == McpServerSource::Config;
    let toggles = own && server.error.is_none();
    let target = Target {
        machine: page.shown.machine.clone(),
        place: page.shown.place(),
        identity: identity.clone(),
        configured: page.configured.clone(),
    };
    let held = page.held;
    let removal = removal(config, &page.shown.place());
    let enabled = match change {
        Some(McpChangeState::Busy(McpChange::Set(enablement))) => {
            *enablement == Enablement::Enabled
        }
        _ => server.enabled,
    };
    let needs_key =
        !standing.busy && live.is_some_and(|it| it.server.status == SessionMcpStatus::NeedsSecret);
    let add_key = edit.clone().filter(|_| needs_key);
    let field = SettingField::render(move |options, _, cx| {
        let id = |part: &str| SharedString::from(format!("mcp-{part}-{identity}"));
        let label = format!("{identity}: {}", standing.text);
        let status = if standing.busy {
            h_flex()
                .id(id("config"))
                .test_support()
                .aria_label(label)
                .gap(space::PART)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(Spinner::new().small())
                .child(standing.text.clone())
                .into_any_element()
        } else {
            h_flex()
                .gap(space::PART)
                .child(status_mark(
                    id("config"),
                    label,
                    standing.mark,
                    standing.text.clone(),
                    cx,
                ))
                .children(add_key.clone().map(|edit| {
                    Button::new(id("add-key"))
                        .ghost()
                        .xsmall()
                        .label("Add key")
                        .disabled(held)
                        .on_click(move |_, window, cx| edit.open(window, cx))
                }))
                .into_any_element()
        };
        let toggle = toggles.then(|| {
            let target = target.clone();
            Switch::new(id("enabled"))
                .accessibility_label(format!("Enable {identity}"))
                .checked(enabled)
                .with_size(options.size())
                .disabled(held)
                .on_click(move |on: &bool, _, cx| {
                    let enablement = if *on {
                        Enablement::Enabled
                    } else {
                        Enablement::Disabled
                    };
                    target.set_enabled(enablement, cx);
                })
        });
        let menu = own.then(|| {
            let button = Button::new(id("menu"))
                .ghost()
                .with_size(options.size())
                .disabled(held);
            menu(button, &identity, &target, &removal, edit.clone())
        });
        h_flex()
            .w(rems(CONTROL_REMS))
            .justify_between()
            .child(status)
            .child(h_flex().gap(space::SIBLING).children(toggle).children(menu))
    });
    described(
        SettingItem::new(server.identity.clone(), field),
        (!lines.is_empty()).then(|| lines.join("\n")),
    )
}

/// `button` as a row's … menu: Test connection, which waits while the
/// server tests; Edit…, when its rho reads the entry; and Remove….
fn menu(
    button: Button,
    identity: &str,
    target: &Target,
    removal: &SharedString,
    edit: Option<Edit>,
) -> impl IntoElement {
    let (target, removal) = (target.clone(), removal.clone());
    button
        .icon(Lucide::Ellipsis)
        .accessibility_label(format!("{identity} actions"))
        .tooltip("More actions")
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
            let (target, removal, tested) = (target.clone(), removal.clone(), target.clone());
            let testing = target
                .configured
                .read(cx)
                .mcp_testing(&target.machine, &target.identity);
            let menu = menu.item(
                PopupMenuItem::new("Test connection")
                    .disabled(testing)
                    .on_click(move |_, window, cx| tested.test(window, cx)),
            );
            let menu = match edit.clone() {
                Some(edit) => menu.item(
                    PopupMenuItem::new("Edit…")
                        .on_click(move |_, window, cx| edit.open(window, cx)),
                ),
                None => menu,
            };
            menu.item(
                PopupMenuItem::new("Remove…").on_click(move |_, window, cx| {
                    confirm_removal(&target, &removal, window, cx);
                }),
            )
        })
}

/// What removing a server of `config` on `machine` does, in the words of
/// its confirmation.
fn removal(config: &str, machine: &str) -> SharedString {
    format!(
        "Rho takes it out of {config} on {machine}, and deletes the keys stored for it there. \
         Sessions already open keep it until they reload."
    )
    .into()
}

/// Asks before removing `target`'s server; the daemon removes it only once
/// the user confirms.
fn confirm_removal(target: &Target, effect: &SharedString, window: &mut Window, cx: &mut App) {
    let (target, effect) = (target.clone(), effect.clone());
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let target = target.clone();
        alert
            .entrance(DialogEntrance::Fade)
            .icon(Icon::new(Lucide::Trash).text_color(cx.theme().danger))
            .title(format!("Remove {}?", target.identity))
            .description(effect.clone())
            .confirm()
            .ok_text("Remove")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, _, cx| {
                target.remove(cx);
                true
            })
    });
}
