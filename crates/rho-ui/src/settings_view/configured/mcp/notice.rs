//! The notice that heads the MCP servers group once a change lands: what
//! it did, what it means for sessions opened from then on, and, with the
//! session on screen on the machine shown, Reload, which brings that
//! session's servers in line with `config.toml`; then what the reload did.
//! It stays until closed, or until the next change replaces it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::SettingItem,
    spinner::Spinner,
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _,
};

use super::McpPage;
use crate::{
    configured::{Configured, McpChange, McpNotice, McpOutcome},
    design::space,
    machines::MachineId,
    mcp_status::{McpStatus, RELOAD_WAITS},
};
use rho_ui_core::{Enablement, McpSave};

/// Where a reload asked from the notice stands.
#[derive(Clone)]
enum Reload {
    /// Not asked: Reload is offered, unless a turn runs.
    Offered {
        waits: bool,
    },
    Running,
    Did(String),
}

/// The notice of the machine's latest change, unless it failed, which its
/// row says, or the user closed it.
pub(super) fn item(state: &Configured, page: &McpPage<'_>, cx: &App) -> Option<SettingItem> {
    let settled = state.settled_mcp_change(page.shown.machine)?;
    let McpOutcome::Done(left) = settled.outcome else {
        return None;
    };
    if settled.notice == McpNotice::Closed {
        return None;
    }
    let (did, effect) = said(settled.change);
    let mut text = format!(
        "{did} {}. New sessions on {} {effect}.",
        settled.identity,
        page.shown.place()
    );
    if let Some(left) = &left {
        text = format!("{text} {left}");
    }
    let session = page.session.cloned();
    let reload = session.as_ref().map(|session| {
        let session = session.read(cx);
        match settled.notice {
            McpNotice::Reloaded if session.reloading() => Reload::Running,
            McpNotice::Reloaded => Reload::Did(session.unseen_reload().map_or_else(
                || "Reloaded the session on screen.".to_owned(),
                ToString::to_string,
            )),
            _ => Reload::Offered {
                waits: session.turn_running() || session.reloading(),
            },
        }
    });
    match &reload {
        Some(Reload::Offered { .. }) => {
            text.push_str(" The session on screen keeps its servers until it reloads.");
        }
        Some(Reload::Did(said)) => text = format!("{text} {said}"),
        Some(Reload::Running) | None => {}
    }
    let mark = Mark {
        machine: page.shown.machine.clone(),
        id: settled.id,
        configured: page.configured.clone(),
    };
    let warn = left.is_some();
    Some(SettingItem::render(move |_, _, cx| {
        let theme = cx.theme();
        let (color, icon) = if warn {
            (theme.warning, Lucide::TriangleAlert)
        } else {
            (theme.success, Lucide::CircleCheck)
        };
        let action = match (&reload, &session) {
            (Some(Reload::Offered { waits }), Some(session)) => {
                let (session, mark) = (session.clone(), mark.clone());
                let button = Button::new("mcp-notice-reload")
                    .outline()
                    .small()
                    .icon(Lucide::RotateCw)
                    .label("Reload it")
                    .disabled(*waits)
                    .when(*waits, |button| button.tooltip(RELOAD_WAITS))
                    .on_click(move |_, _, cx| {
                        session.update(cx, McpStatus::reload_servers);
                        mark.set(McpNotice::Reloaded, cx);
                    });
                Some(button.into_any_element())
            }
            (Some(Reload::Running), _) => Some(Spinner::new().small().into_any_element()),
            _ => None,
        };
        let close = mark.clone();
        // Kit's Alert takes no actions beside its close, so this draws one
        // with the same tint.
        h_flex()
            .id("mcp-notice")
            .test_support()
            .aria_label(text.clone())
            .w_full()
            .min_w_0()
            .gap(space::SIBLING)
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .border_1()
            .border_color(color.opacity(0.35))
            .bg(color.opacity(0.08))
            .child(Icon::new(icon).small().flex_shrink_0().text_color(color))
            .child(div().flex_1().min_w_0().text_sm().child(text.clone()))
            .children(action)
            .child(
                Button::new("mcp-notice-close")
                    .ghost()
                    .xsmall()
                    .icon(Lucide::X)
                    .accessibility_label("Close")
                    .on_click(move |_, _, cx| close.set(McpNotice::Closed, cx)),
            )
    }))
}

/// What `change` did, and what that means for new sessions.
fn said(change: McpChange) -> (&'static str, &'static str) {
    match change {
        McpChange::Set(Enablement::Enabled) => ("Turned on", "start it"),
        McpChange::Set(Enablement::Disabled) => ("Turned off", "don't start it"),
        McpChange::Remove => ("Removed", "don't have it"),
        McpChange::Save(McpSave::Add) => ("Added", "start it"),
        McpChange::Save(McpSave::Edit) => ("Saved", "start it as it is now"),
    }
}

/// The notice of one change, which its buttons mark.
#[derive(Clone)]
struct Mark {
    machine: MachineId,
    id: u64,
    configured: Entity<Configured>,
}

impl Mark {
    fn set(&self, notice: McpNotice, cx: &mut App) {
        self.configured.update(cx, |configured, cx| {
            configured.mark_mcp_notice(&self.machine, self.id, notice, cx);
        });
    }
}
