//! Signing an MCP server in with OAuth, as a person asks from its row, an
//! Add server… whose test found it needs a sign-in, or a session's MCP
//! list: a dialog over the window that starts the sign-in
//! ([`Auths::sign_in_mcp`]) and shows its page as Settings → Providers
//! shows a login's, until it ends. It closes once it ends: signed in, it
//! runs what the caller asked, as to read the servers again; failed, it
//! says why in a notification. Closing it cancels the sign-in.
//!
//! In a page, which can't listen for the browser's return, the dialog hears
//! it from the tab the browser came back in, or takes its address pasted
//! (`mcp_return.rs`), for its own sign-in and only while it is open.

use std::cell::Cell;

use futures::StreamExt as _;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    dialog::DialogEntrance,
    input::{Input, InputEvent, InputState},
    v_flex, ActiveTheme as _, Size, WindowExt as _,
};
use gpui_kit::{
    div, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, Styled as _, Subscription, Task, Window,
};
use rho_ui_core::{LoginPrompt, McpReturn};

use crate::{
    auths::{Auths, AuthsEvent, Ended, LoginOf},
    design::space,
    failure,
    machines::MachineId,
    mcp_return::{Device, Lands, ReturnPage},
    sign_in::{key_box, login_progress},
};

/// The dialog's width, in rems so it follows the UI scale: room for the
/// start of the page's address and its copy button.
const WIDTH_REMS: f32 = 28.;

/// What the dialog's elements' IDs start with.
const IDS: &str = "mcp-login";

/// Why a phone's sign-in ended with its connection: the daemon ends one
/// whose connection closes, and a phone may close it while the person
/// approves in another tab.
const LOST_ON_PHONE: &str =
    "Your phone closed the connection while you were signing in. Finish this on a computer.";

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
    /// In a page, how the browser's return gets here; until it ended.
    page: Option<PageReturn>,
    _subscriptions: [Subscription; 2],
}

/// How a page's sign-in gets the address its browser came back to.
struct PageReturn {
    page: ReturnPage,
    /// Takes the address pasted, and is emptied at once: it holds a code.
    pasted: Entity<InputState>,
    /// Whether the last address pasted wasn't this sign-in's.
    refused: bool,
    /// Hears the tabs the browser came back in.
    _listening: Task<()>,
    _taking: Subscription,
}

impl PageReturn {
    fn new(page: ReturnPage, window: &mut Window, cx: &mut Context<'_, McpSignIn>) -> Self {
        let pasted = key_box("Paste the address", window, cx);
        let taking = cx.subscribe_in(&pasted, window, |this, pasted, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                let address = pasted.read(cx).value();
                if !address.is_empty() {
                    pasted.update(cx, |pasted, cx| pasted.set_value("", window, cx));
                    this.paste(&address, cx);
                }
            }
        });
        let mut returns = (page.listen)();
        let listening = cx.spawn(async move |this, cx| {
            while let Some(returned) = returns.next().await {
                let handed = this.update(cx, |this, cx| this.hand_over(&returned.address, cx));
                let Ok(handed) = handed else {
                    return;
                };
                // On its own, as the sign-in may end, and this with it,
                // before the daemon's answer is here. Another tab's address
                // gets no answer: that tab may have one.
                if let Some(handed) = handed {
                    cx.spawn(async move |_| {
                        if handed.await {
                            (returned.taken)();
                        }
                    })
                    .detach();
                }
            }
        });
        Self {
            page,
            pasted,
            refused: false,
            _listening: listening,
            _taking: taking,
        }
    }

    /// What to do once approved, before the person goes to do it.
    fn hint(&self) -> &'static str {
        match (self.page.lands, self.page.device) {
            (Lands::Here, _) => {
                "If this doesn't close by itself after you approve, copy the address of the tab \
                 you land on, and paste it here."
            }
            (Lands::Elsewhere, Device::Computer) => {
                "After you approve, copy the address of the tab you land on, whatever it shows, \
                 and paste it here."
            }
            (Lands::Elsewhere, Device::Phone) => {
                "After you approve, copy the address of the tab you land on, whatever it shows, \
                 and paste it here. If your phone closes the connection meanwhile, finish on a \
                 computer."
            }
        }
    }

    fn render(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .gap(space::SIBLING)
            .text_sm()
            .child(div().text_color(theme.muted_foreground).child(self.hint()))
            .child(Input::new(&self.pasted).id("mcp-login-return"))
            .children(self.refused.then(|| {
                div()
                    .id("mcp-login-refused")
                    .test_support()
                    .text_color(theme.danger)
                    .child("That isn't the address of this sign-in. Copy the whole address.")
            }))
    }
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
    let scroll = ScrollHandle::new();
    crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            focus.focus(window, cx);
        }
        let (content, closing) = (view.clone(), view.downgrade());
        let dialog = dialog
            .entrance(DialogEntrance::Fade)
            .title(title.clone())
            .w(window.rem_size() * WIDTH_REMS)
            .on_close(move |_, _, cx| {
                let _ = closing.update(cx, McpSignIn::cancel);
            });
        crate::confirm::holding_form(dialog, content, scroll.clone())
    });
    // Subscribed first, so a sign-in refused at once still closes it.
    let back = match cx.try_global::<ReturnPage>() {
        Some(page) => McpReturn::Address(page.address.clone()),
        #[cfg(not(target_family = "wasm"))]
        None => McpReturn::Listener,
        #[cfg(target_family = "wasm")]
        None => unreachable!("a page sets its `ReturnPage` before its window opens"),
    };
    auths.update(cx, |auths, cx| {
        auths.sign_in_mcp(machine, identity, back, cx);
    });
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
            let page = this.page.take();
            window.close_dialog(cx);
            match ended {
                Ok(()) => after(window, cx),
                Err(Ended::Cancelled) => {}
                Err(ended) => {
                    let on_phone = page.is_some_and(|it| it.page.device == Device::Phone);
                    let why = match ended {
                        Ended::Lost if on_phone => LOST_ON_PHONE.into(),
                        ended => ended.message(),
                    };
                    let title = format!("Couldn't sign in to {identity}");
                    failure::tell(title, why, window, cx);
                }
            }
        });
        let page = cx.try_global::<ReturnPage>().cloned();
        let page = page.map(|page| PageReturn::new(page, window, cx));
        Self {
            auths: auths.clone(),
            machine: machine.clone(),
            identity: identity.to_owned(),
            ended: false,
            focus: cx.focus_handle(),
            page,
            _subscriptions: [cx.observe(auths, |_, _, cx| cx.notify()), ends],
        }
    }

    /// The dialog closed: stops the sign-in, unless it ended, and heeds
    /// its end no more, as there is no dialog left to close.
    fn cancel(&mut self, cx: &mut Context<'_, Self>) {
        self.page = None;
        if !std::mem::replace(&mut self.ended, true) {
            let machine = self.machine.clone();
            self.auths
                .update(cx, |auths, cx| auths.cancel_login(&machine, cx));
        }
    }

    /// Hands the daemon `address`, if it is this sign-in's.
    fn hand_over(&self, address: &str, cx: &App) -> Option<Task<bool>> {
        let auths = self.auths.read(cx);
        if self.ended {
            return None;
        }
        auths.complete_mcp(&self.machine, &self.identity, address, cx)
    }

    /// The person pasted `address`. Taken, the sign-in's end closes this.
    fn paste(&mut self, address: &str, cx: &mut Context<'_, Self>) {
        let handed = self.hand_over(address, cx);
        if let Some(page) = &mut self.page {
            page.refused = handed.is_none();
            cx.notify();
        }
        let Some(handed) = handed else {
            return;
        };
        cx.spawn(async move |this, cx| {
            if handed.await {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(page) = &mut this.page {
                    page.refused = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for McpSignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let auths = self.auths.read(cx);
        let login = auths
            .login(&self.machine)
            .filter(|login| login.mcp_server() == Some(self.identity.as_str()));
        let Some(login) = login else {
            return v_flex().track_focus(&self.focus);
        };
        // The title names the server, which the daemon's words repeat.
        let prompt = login.prompt().map(|prompt| LoginPrompt {
            instruction: "Finish signing in in your browser.".to_owned(),
            ..prompt.clone()
        });
        let progress = login_progress(
            IDS,
            &self.auths,
            &self.machine,
            prompt.as_ref(),
            None,
            Size::Medium,
            cx,
        );
        let page = self.page.as_ref().filter(|_| prompt.is_some());
        v_flex()
            .track_focus(&self.focus)
            .w_full()
            .gap(space::PART)
            .child(progress)
            .children(page.map(|page| page.render(cx)))
    }
}
