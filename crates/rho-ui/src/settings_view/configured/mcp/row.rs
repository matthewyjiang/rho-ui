//! One server's row: its name, how a session reaches it and why it stands
//! as it does, then its status, Add key or Sign in when it waits for one,
//! its switch and its menu.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    setting::{RenderOptions, SettingItem},
    spinner::Spinner,
    switch::Switch,
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    rems, Anchor, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{ConfiguredMcpServer, Enablement, McpServerDraft, McpServerSource};

use super::edit::{self, Opened, Where};
use super::standing::{Standing, WaitsFor};
use super::tested::Tested;
use super::{reach, McpPage};
use crate::settings_view::configured::form::confirm_removal;
use crate::{
    configured::{ChangeState, Configured, McpChange},
    design::space,
    machines::MachineId,
    settings_view::{detailed::DetailedRow, status_mark, CONTROL_REMS},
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

impl Standing {
    fn render(&self, id: SharedString, identity: &str, cx: &App) -> gpui_kit::AnyElement {
        let label = format!("{identity}: {}", self.text);
        if self.busy {
            h_flex()
                .id(id)
                .test_support()
                .aria_label(label)
                .gap(space::PART)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(Spinner::new().small())
                .child(self.text.clone())
                .into_any_element()
        } else {
            status_mark(id, label, self.mark, self.text.clone(), cx).into_any_element()
        }
    }
}

/// `server`'s row, `standing` as a session found it and its latest
/// `change` left it; its controls wait while a change to any server of its
/// machine is on its way. With `edit`, the row offers Edit…, and when a
/// session found a key missing, an Add key button before its switch opens
/// the same on that key, or when it found a sign-in missing, a Sign in
/// button there starts one.
pub(super) fn server_item(
    server: &ConfiguredMcpServer,
    standing: Standing,
    change: Option<&ChangeState<McpChange>>,
    config: &str,
    page: &McpPage<'_>,
    edit: Option<Edit>,
) -> SettingItem {
    let why = standing.why.clone();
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
        Some(ChangeState::Busy(McpChange::Set(enablement))) => *enablement == Enablement::Enabled,
        _ => server.enabled,
    };
    let details = SharedString::from(format!("mcp-details-{identity}"));
    let controls = move |options: &RenderOptions, _: &mut Window, cx: &mut App| {
        let id = |part: &str| SharedString::from(format!("mcp-{part}-{identity}"));
        let status = standing.render(id("config"), &identity, cx);
        // An icon, as the menu's: with a label, "Needs a key" and the
        // controls outgrow their `CONTROL_REMS` column and push its switch
        // out of line with the other rows' (the `configured-mcp-seen`
        // shots).
        let action = edit.clone().map(|edit| {
            let button = match standing.waits_for {
                Some(waits_for) => fix_button(edit, waits_for, &identity),
                None => Button::new(id("edit"))
                    .ghost()
                    .icon(Lucide::Pencil)
                    .accessibility_label(format!("Edit {identity}"))
                    .tooltip("Edit server")
                    .on_click(move |_, window, cx| edit.open(window, cx)),
            };
            button.with_size(options.size()).disabled(held)
        });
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
            menu(
                button,
                &identity,
                &target,
                &removal,
                standing.waits_for.and(edit.clone()),
            )
        });
        h_flex()
            .w(rems(CONTROL_REMS))
            .justify_between()
            .child(gpui_kit::div().flex_1().min_w_0().child(status))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(space::PART)
                    .children(action)
                    .children(toggle)
                    .children(menu),
            )
    };
    DetailedRow::new(
        details,
        server.identity.clone(),
        why,
        reach(server),
        controls,
    )
    .item()
}

/// What a row offers for what its server `waits_for`: Add key, which
/// opens `edit` on the key, or Sign in.
fn fix_button(edit: Edit, waits_for: WaitsFor, identity: &str) -> Button {
    let id = |part: &str| SharedString::from(format!("mcp-{part}-{identity}"));
    let button = match waits_for {
        WaitsFor::Key => Button::new(id("add-key"))
            .icon(Lucide::KeyRound)
            .accessibility_label(format!("Add a key for {identity}"))
            .tooltip("Add key"),
        WaitsFor::SignIn => Button::new(id("sign-in"))
            .icon(Lucide::LogIn)
            .accessibility_label(format!("Sign in to {identity}"))
            .tooltip("Sign in"),
    };
    let identity = identity.to_owned();
    button
        .ghost()
        .on_click(move |_, window, cx| match waits_for {
            WaitsFor::Key => edit.open(window, cx),
            WaitsFor::SignIn => edit.target.sign_in(&identity, window, cx),
        })
}

/// `button` as a row's … menu: Test connection, which waits while the
/// server tests; Edit… when recovery occupies the edit slot; and Remove….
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
                    let removed = target.clone();
                    confirm_removal(
                        &target.identity,
                        &removal,
                        move |cx| removed.remove(cx),
                        window,
                        cx,
                    );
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
