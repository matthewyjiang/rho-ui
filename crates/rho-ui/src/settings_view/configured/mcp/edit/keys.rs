//! A server name can be free in the file but already have keys in the
//! store. Check all new slots before the first write or a probe that
//! would borrow a value the user didn't type.

use gpui_kit::{assets::IconName, App, Context, Window};
use rho_ui_core::{Connection, Daemon, DaemonError, DraftSource, McpProbeError, McpServerDraft};

use super::{settle, ServerForm, Test, Tested, Trouble, DISCONNECTED};
use crate::confirm::{Confirmation, Stakes};

#[derive(Clone, Copy)]
pub(super) enum Action {
    Save,
    Test,
}

impl ServerForm {
    fn daemon(&self, cx: &App) -> Option<Daemon> {
        let target = &self.target;
        target
            .configured
            .read(cx)
            .mcp_daemon(&target.machine)
            .cloned()
    }

    pub(super) fn check_keys(
        &mut self,
        draft: McpServerDraft,
        action: Action,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.checking.is_some() {
            return;
        }
        self.blocked.clear();
        let Some(daemon) = self.daemon(cx) else {
            self.failed(
                action,
                DaemonError::Unreachable(DISCONNECTED.into()),
                window,
                cx,
            );
            return;
        };
        let names: Vec<_> = draft
            .new_keys()
            .filter(|value| {
                matches!(action, Action::Save) || matches!(value.source, DraftSource::Secret(None))
            })
            .map(|value| value.name.trim().to_owned())
            .collect();
        let connection = daemon.connection();
        if names.is_empty() {
            self.proceed(action, draft, &connection, window, cx);
            return;
        }
        let task = cx.spawn_in(window, async move |this, cx| {
            let answer = daemon.stored_mcp_keys(draft.identity.trim(), names).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.checking = None;
                cx.notify();
                let stored = match answer {
                    Ok(stored) => stored,
                    Err(error) => return this.failed(action, error, window, cx),
                };
                if stored.is_empty() {
                    this.proceed(action, draft, &connection, window, cx);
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
                        this.proceed(action, draft, &connection, window, cx);
                    });
                });
            });
        });
        self.checking = Some((action, task));
        cx.notify();
    }

    fn failed(
        &mut self,
        action: Action,
        error: DaemonError,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match action {
            Action::Save => {
                settle::say(self, Trouble::Refused(error.to_string().into()), window, cx);
            }
            Action::Test => {
                let why = Err(McpProbeError::Daemon(error));
                self.test = Test::Said(Tested::of(&why, &self.target.machine, &self.target.place));
                cx.notify();
            }
        }
    }

    fn proceed(
        &mut self,
        action: Action,
        draft: McpServerDraft,
        connection: &Connection,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.exit.is_closed() || self.draft(cx) != draft {
            return;
        }
        let Some(daemon) = self.daemon(cx).filter(|daemon| connection.is_of(daemon)) else {
            self.failed(
                action,
                DaemonError::Unreachable(DISCONNECTED.into()),
                window,
                cx,
            );
            return;
        };
        match action {
            Action::Save => self.save_checked(draft, window, cx),
            Action::Test => self.probe(daemon, draft, cx),
        }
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
