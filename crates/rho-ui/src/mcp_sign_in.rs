//! Signing an MCP server in with OAuth, as a person asks from its row, an
//! Add server… whose test found it needs a sign-in, or a session's MCP
//! list: a dialog over the window that starts the sign-in
//! ([`Auths::sign_in_mcp`]) and shows its page as Settings → Providers
//! shows a login's, until it ends. It closes once it ends: signed in, it
//! runs what the caller asked, as to read the servers again; failed, it
//! says why in a notification. Closing it cancels the sign-in.

use gpui_kit::component::{
    dialog::DialogEntrance, notification::Notification, Size, WindowExt as _,
};
use std::cell::Cell;

use gpui_kit::{
    div, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Window,
};
use rho_ui_core::LoginPrompt;

use crate::{
    auths::{Auths, AuthsEvent, Ended, LoginOf},
    machines::MachineId,
    sign_in::{daemon_elsewhere, login_progress},
};

/// The dialog's width, in rems so it follows the UI scale: room for the
/// start of the page's address and its copy button.
const WIDTH_REMS: f32 = 28.;

/// What the dialog's elements' IDs start with.
const IDS: &str = "mcp-login";

/// What a signed-in server's caller does next.
type After = Box<dyn Fn(&mut Window, &mut App)>;

/// The dialog's content: the sign-in under way.
struct McpSignIn {
    auths: Entity<Auths>,
    machine: MachineId,
    identity: String,
    /// Whether it ended, so closing the dialog cancels nothing.
    ended: bool,
    /// Taken as it opens, so Escape closes it.
    focus: FocusHandle,
    _subscriptions: [Subscription; 2],
}

/// Starts server `identity`'s sign-in on `machine` and opens its dialog;
/// once signed in, runs `after`.
pub(crate) fn open(
    auths: &Entity<Auths>,
    machine: &MachineId,
    identity: &str,
    after: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let after: After = Box::new(after);
    let view = cx.new(|cx| McpSignIn::new(auths, machine, identity, after, window, cx));
    let title = format!("Sign in to {identity}");
    let focus = view.read(cx).focus.clone();
    let initial_focus = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            focus.focus(window, cx);
        }
        let (content, closing) = (view.clone(), view.downgrade());
        dialog
            .entrance(DialogEntrance::Fade)
            .title(title.clone())
            .w(window.rem_size() * WIDTH_REMS)
            .on_close(move |_, _, cx| {
                let _ = closing.update(cx, McpSignIn::cancel);
            })
            .content(move |body, _, _| body.child(content.clone()))
    });
    // Subscribed first, so a sign-in refused at once still closes it.
    auths.update(cx, |auths, cx| auths.sign_in_mcp(machine, identity, cx));
}

impl McpSignIn {
    fn new(
        auths: &Entity<Auths>,
        machine: &MachineId,
        identity: &str,
        after: After,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let ends = cx.subscribe_in(auths, window, move |this, _, event, window, cx| {
            let AuthsEvent::LoginEnded {
                machine,
                of: LoginOf::McpServer(identity),
                ended,
            } = event
            else {
                return;
            };
            if *machine != this.machine || *identity != this.identity || this.ended {
                return;
            }
            this.ended = true;
            window.close_dialog(cx);
            match ended {
                Ok(()) => after(window, cx),
                Err(Ended::Cancelled) => {}
                Err(Ended::Failed(why)) => {
                    let failed = Notification::error(why.clone())
                        .title(format!("Couldn't sign in to {identity}"));
                    window.push_notification(failed, cx);
                }
            }
        });
        Self {
            auths: auths.clone(),
            machine: machine.clone(),
            identity: identity.to_owned(),
            ended: false,
            focus: cx.focus_handle(),
            _subscriptions: [cx.observe(auths, |_, _, cx| cx.notify()), ends],
        }
    }

    /// The dialog closed: stops the sign-in, unless it ended, and heeds
    /// its end no more, as there is no dialog left to close.
    fn cancel(&mut self, cx: &mut Context<'_, Self>) {
        if !std::mem::replace(&mut self.ended, true) {
            let machine = self.machine.clone();
            self.auths
                .update(cx, |auths, cx| auths.cancel_login(&machine, cx));
        }
    }
}

impl Render for McpSignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let auths = self.auths.read(cx);
        let login = auths
            .login(&self.machine)
            .filter(|login| login.mcp_server() == Some(self.identity.as_str()));
        let Some(login) = login else {
            return div().track_focus(&self.focus);
        };
        // The title names the server, which the daemon's words repeat.
        let prompt = login.prompt().map(|prompt| LoginPrompt {
            instruction: "Finish signing in in your browser.".to_owned(),
            ..prompt.clone()
        });
        // On the desktop the browser comes back to rho-ui, wherever the
        // daemon is; in a browser, where rho-ui can't listen, to the
        // daemon's machine.
        let elsewhere = if cfg!(target_family = "wasm") {
            daemon_elsewhere(&self.machine)
                .map(|on| format!("Only a browser on {on} can finish this sign-in."))
        } else {
            None
        };
        let progress = login_progress(
            IDS,
            &self.auths,
            &self.machine,
            prompt.as_ref(),
            elsewhere,
            Size::Medium,
            cx,
        );
        div().track_focus(&self.focus).w_full().child(progress)
    }
}
