//! A server name can be free in the file but already have keys in the
//! store. Check all new slots before the first write.

use gpui_kit::{assets::IconName, Context, Window};
use rho_ui_core::{Connection, DraftSource, McpServerDraft};

use super::{settle, ServerForm, Trouble, DISCONNECTED};
use crate::confirm::{Confirmation, Stakes};

impl ServerForm {
    pub(super) fn check_keys(
        &mut self,
        draft: McpServerDraft,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.checking.is_some() {
            return;
        }
        self.blocked.clear();
        let names: Vec<_> = draft
            .new_keys()
            .map(|value| value.name.trim().to_owned())
            .collect();
        if names.is_empty() {
            self.save_checked(draft, window, cx);
            return;
        }
        let target = &self.target;
        let Some(daemon) = target
            .configured
            .read(cx)
            .mcp_daemon(&target.machine)
            .cloned()
        else {
            settle::say(self, Trouble::Refused(DISCONNECTED.into()), window, cx);
            return;
        };
        self.checking = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = daemon.stored_mcp_keys(draft.identity.trim(), names).await;
            let connection = daemon.connection();
            let _ = this.update_in(cx, |this, window, cx| {
                this.checking = None;
                cx.notify();
                let stored = match answer {
                    Ok(stored) => stored,
                    Err(error) => {
                        return settle::say(
                            this,
                            Trouble::Refused(error.to_string().into()),
                            window,
                            cx,
                        )
                    }
                };
                if stored.is_empty() {
                    this.proceed(draft, &connection, window, cx);
                    return;
                }
                this.blocked = draft
                    .new_keys()
                    .filter(|value| matches!(value.source, DraftSource::Secret(None)))
                    .map(|value| value.name.trim().to_owned())
                    .filter(|name| stored.contains(name))
                    .collect();
                if !this.blocked.is_empty() {
                    return;
                }
                let view = cx.entity().downgrade();
                replace(&draft.identity, &stored).ask(window, cx, move |window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.proceed(draft, &connection, window, cx);
                    });
                });
            });
        }));
        cx.notify();
    }

    fn proceed(
        &mut self,
        draft: McpServerDraft,
        connection: &Connection,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.exit.is_closed() || self.draft(cx) != draft {
            return;
        }
        let target = &self.target;
        let why = match target.configured.read(cx).mcp_daemon(&target.machine) {
            None => DISCONNECTED,
            Some(daemon) if connection.is_of(daemon) => {
                return self.save_checked(draft, window, cx)
            }
            Some(_) => "Rho reconnected, so nothing was saved. Save again to check the keys.",
        };
        settle::say(self, Trouble::Refused(why.into()), window, cx);
    }
}

fn replace(server: &str, keys: &[String]) -> Confirmation {
    let names = keys.join(", ");
    let (title, consequence) = if keys.len() == 1 {
        ("Replace stored key?", format!("Another config may use the key {names} already stored under {server}. Saving replaces or deletes it even if setting up the server fails, so choose another server name to keep it."))
    } else {
        ("Replace stored keys?", format!("Another config may use the keys {names} already stored under {server}. Saving replaces or deletes them even if setting up the server fails, so choose another server name to keep them."))
    };
    Confirmation {
        icon: IconName::KeyRound,
        stakes: Stakes::Loss,
        title: title.into(),
        consequence: consequence.into(),
        confirm: "Replace and save".into(),
    }
}
