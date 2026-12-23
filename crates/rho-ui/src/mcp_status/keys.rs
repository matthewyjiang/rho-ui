//! The key fields of the MCP mark's list: a masked box and Save for each
//! stored secret a server waits for, as the daemon names them
//! (`missing_secrets`), with where the value goes, an `env` variable or a
//! `header`. Save stores the value on the daemon (`rho/mcp/secret/set`),
//! empties the box, and reloads the session's servers, so the server
//! starts with it. The box stays empty when the daemon refuses the value,
//! which the field says. Closing the list empties every box, so a secret
//! never lingers there.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Context, Entity, EntityId, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    WeakEntity, Window,
};
use rho_ui_core::{DaemonError, McpSecretKind, McpSecretSlot};

use super::McpStatus;
use crate::design::{space, TOOL};
use crate::keys::raises_keyboard;
use crate::sign_in::key_box;

/// Why Save waits: the reload after it waits for the turn's end.
const SAVE_WAITS: &str = "Save once the turn ends";

/// One stored secret a server waits for, and its box, which also names it:
/// its entity's ID tells the fields apart.
pub(super) struct KeyField {
    /// The server's identity, which the secret is stored under.
    server: String,
    slot: McpSecretSlot,
    input: Entity<InputState>,
    /// The value is on its way to the daemon.
    saving: bool,
    /// Why the daemon refused the last value.
    refused: Option<SharedString>,
    _enter: Subscription,
}

impl KeyField {
    /// A field for `slot` of `server`, which Enter saves.
    fn new(
        server: String,
        slot: McpSecretSlot,
        window: &mut Window,
        cx: &mut Context<'_, McpStatus>,
    ) -> Self {
        let input = key_box(slot.name.clone(), window, cx);
        let id = input.entity_id();
        let enter = cx.subscribe_in(&input, window, move |this, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.save_key(id, window, cx);
            }
        });
        Self {
            server,
            slot,
            input,
            saving: false,
            refused: None,
            _enter: enter,
        }
    }
}

impl McpStatus {
    /// Keeps one field for each secret the servers wait for, in their
    /// order: a field already there keeps what is typed in it.
    pub(super) fn sync_key_fields(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let wanted: Vec<(String, McpSecretSlot)> = self
            .servers
            .iter()
            .flat_map(|server| {
                let identity = &server.server.identity;
                server
                    .missing_secrets
                    .iter()
                    .map(|slot| (identity.clone(), slot.clone()))
            })
            .collect();
        let mut old = std::mem::take(&mut self.key_fields);
        self.key_fields = wanted
            .into_iter()
            .map(|(server, slot)| {
                match old
                    .iter()
                    .position(|field| field.server == server && field.slot == slot)
                {
                    Some(ix) => old.swap_remove(ix),
                    None => KeyField::new(server, slot, window, cx),
                }
            })
            .collect();
    }

    /// The field whose box is `id`.
    fn key_field_mut(&mut self, id: EntityId) -> Option<&mut KeyField> {
        self.key_fields
            .iter_mut()
            .find(|field| field.input.entity_id() == id)
    }

    /// Stores what is typed in field `id`, trimmed, unless nothing is, a
    /// value is on its way, or a turn runs; then reloads.
    fn save_key(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.turn_running {
            return;
        }
        let (daemon, focus) = (self.daemon.clone(), self.focus.clone());
        let Some(field) = self.key_field_mut(id) else {
            return;
        };
        let value = field.input.read(cx).value().trim().to_owned();
        if value.is_empty() || field.saving {
            return;
        }
        field
            .input
            .update(cx, |input, cx| input.set_value("", window, cx));
        field.saving = true;
        field.refused = None;
        let (server, name) = (field.server.clone(), field.slot.name.clone());
        // Not the field's: a read that drops the field meanwhile leaves the
        // value stored, and the reload after it still goes.
        cx.spawn(async move |this, cx| {
            let result = daemon.set_mcp_secret(&server, &name, &value).await;
            let _ = this.update(cx, |this, cx| this.key_saved(id, result, cx));
        })
        .detach();
        // The list takes the keyboard back, so Escape still closes it once
        // the field goes with the need.
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Takes in the daemon's answer to a stored secret: a refusal shows in
    /// its field; once stored, the servers reload, so the server starts.
    fn key_saved(
        &mut self,
        id: EntityId,
        result: Result<(), DaemonError>,
        cx: &mut Context<'_, Self>,
    ) {
        let refused = result
            .err()
            .map(|error| SharedString::from(format!("Not saved: {error}")));
        let stored = refused.is_none();
        if let Some(field) = self.key_field_mut(id) {
            field.saving = false;
            field.refused = refused;
        }
        if stored {
            self.reload_servers(cx);
        }
        cx.notify();
    }

    /// Empties every box, as the list closes. Kit has given the keyboard
    /// back to the message by now: after a tap in a page the rest of a
    /// half-typed key would go on in it, so then nothing has the keyboard.
    pub(super) fn clear_key_fields(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let typed = |field: &KeyField| !field.input.read(cx).value().is_empty();
        if self.key_fields.iter().any(typed) && raises_keyboard(window, cx) {
            window.blur(cx);
        }
        for field in &mut self.key_fields {
            field
                .input
                .update(cx, |input, cx| input.set_value("", window, cx));
            field.refused = None;
        }
    }
}

/// The fields of `server`'s secrets: each one's name and where it goes, its
/// box, and Save, which waits while a turn runs.
pub(super) fn render_key_fields(
    this: &WeakEntity<McpStatus>,
    status: &McpStatus,
    server: &str,
    cx: &App,
) -> Vec<AnyElement> {
    status
        .key_fields
        .iter()
        .filter(|field| field.server == server)
        .map(|field| render_key_field(this, status, field, cx))
        .collect()
}

fn render_key_field(
    this: &WeakEntity<McpStatus>,
    status: &McpStatus,
    field: &KeyField,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let turn_running = status.turn_running;
    let ids = format!("mcp-key-{}-{}", field.server, field.slot.name);
    let kind = match field.slot.kind {
        McpSecretKind::Env => Some("env"),
        McpSecretKind::Header => Some("header"),
        _ => None,
    };
    let save = {
        let (this, id) = (this.clone(), field.input.entity_id());
        Button::new(SharedString::from(format!("{ids}-save")))
            .with_size(TOOL)
            .primary()
            .label("Save")
            .loading(field.saving)
            .disabled(field.saving || turn_running)
            .when(turn_running, |button| button.tooltip(SAVE_WAITS))
            .on_click(move |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.save_key(id, window, cx));
            })
    };
    v_flex()
        .gap(space::PART)
        .child(
            h_flex()
                .gap(space::PART)
                .children(kind.map(|kind| div().text_color(theme.muted_foreground).child(kind)))
                .child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .child(field.slot.name.clone()),
                ),
        )
        .child(
            h_flex()
                .gap(space::SIBLING)
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&field.input)
                            .id(SharedString::from(ids.clone()))
                            .with_size(TOOL)
                            .mask_toggle(),
                    ),
                )
                .child(save),
        )
        .children(field.refused.clone().map(|refused| {
            div()
                .id(SharedString::from(format!("{ids}-refused")))
                .test_support()
                .aria_label(refused.clone())
                .text_color(theme.danger)
                .child(refused)
        }))
        .into_any_element()
}
