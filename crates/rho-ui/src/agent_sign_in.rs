//! Signing Claude Code or Antigravity in on the machine its sessions run
//! on: the page to open in any browser, the code it gives, and the command
//! that does the same in a terminal there. First-run setup shows it as a
//! step ([`crate::onboarding`]), the model picker and a failed turn as a
//! dialog ([`open`]).
//!
//! [`Auths`] keeps the sign-in under way and what is known of the agent,
//! one per machine, so every place shows the same. [`AgentSignIn`] starts
//! the sign-in as it is made, and stops it as it goes.

use std::cell::Cell;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    dialog::DialogEntrance,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _, Size, StyledExt as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window,
};
use rho_ui_core::{Runtime, RuntimeSignInState};

use crate::auths::{login_page, opens_in_browser, Auths, AuthsEvent, CodeTry, Ended, LoginOf};
use crate::design::{problem_line, space};
use crate::keys;
use crate::machines::MachineId;
use crate::sign_in::daemon_elsewhere;
use crate::view_focus::{guard_secret, secret_over};

/// The dialog's width, in rems so it follows the UI scale: setup's column,
/// with the dialog's own padding.
const WIDTH_REMS: f32 = 30.;

/// What to say of an agent that needs signing in, as `state` says; `None`
/// where it may be signed in.
pub(crate) fn needs(state: RuntimeSignInState) -> Option<&'static str> {
    match state {
        RuntimeSignInState::SignedOut => Some("Signed out"),
        RuntimeSignInState::Expired => Some("Sign-in may have expired"),
        _ => None,
    }
}

/// Why an [`AgentSignIn`] is over.
pub(crate) enum Over {
    /// The agent is signed in now.
    SignedIn,
    /// Its connection is gone, and the sign-in with it. The app says how to
    /// get it back.
    Disconnected,
}

/// What the user asked for that waits on a check of the agent. One found
/// signed in ends the [`AgentSignIn`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// Check again, which then says how the agent is.
    Check,
    /// Retry after another client's sign-in was under way, which may have
    /// signed it in: only otherwise does another start.
    Retry,
}

/// The sign-in of `runtime`'s agent on `machine`.
pub(crate) struct AgentSignIn {
    auths: Entity<Auths>,
    machine: MachineId,
    runtime: Runtime,
    /// Emptied as its code goes, and on Retry. Not as a sign-in fails: the
    /// user may be typing on ([`guard_secret`]).
    code: Entity<InputState>,
    /// Why the last sign-in failed, until the next starts.
    failed: Option<Ended>,
    /// What the user asked since the last sign-in started.
    asked: Option<Asked>,
    focus: FocusHandle,
    _subscriptions: [Subscription; 4],
}

impl EventEmitter<Over> for AgentSignIn {}

/// Signs `runtime`'s agent in on `machine` in a dialog, which closes once
/// it is, or once the connection is gone.
pub(crate) fn open(
    auths: &Entity<Auths>,
    machine: &MachineId,
    runtime: Runtime,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| AgentSignIn::new(auths, machine, runtime, window, cx));
    let signs_in = view.clone();
    let title = format!("Sign in to {}", runtime.name());
    let initial_focus = Cell::new(true);
    let dialog = crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            let focus = view.read(cx).first_focus(window, cx);
            focus.focus(window, cx);
        }
        let content = view.clone();
        dialog
            .entrance(DialogEntrance::Fade)
            .title(title.clone())
            .w(window.rem_size() * WIDTH_REMS)
            .content(move |body, _, _| body.child(content.clone()))
    });
    window
        .subscribe(&signs_in, cx, move |_, _: &Over, window, cx| {
            window.close_dialog_by_id(dialog, cx);
        })
        .detach();
}

impl AgentSignIn {
    pub(crate) fn new(
        auths: &Entity<Auths>,
        machine: &MachineId,
        runtime: Runtime,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("Code"));
        guard_secret(&code, window, cx);
        let subscriptions = [
            cx.observe_in(auths, window, |this, _, window, cx| {
                this.on_change(window, cx);
            }),
            cx.subscribe_in(auths, window, Self::on_auths),
            cx.subscribe_in(&code, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.send(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.on_release(|this, cx| {
                let (machine, runtime) = (this.machine.clone(), this.runtime);
                this.auths.update(cx, |auths, cx| {
                    auths.cancel_agent_login(&machine, runtime, cx);
                });
            }),
        ];
        let mut this = Self {
            auths: auths.clone(),
            machine: machine.clone(),
            runtime,
            code,
            failed: None,
            asked: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.start(cx);
        this
    }

    /// What takes the keyboard as it shows: the code box, where there is a
    /// keyboard to type with.
    pub(crate) fn first_focus(&self, window: &Window, cx: &App) -> FocusHandle {
        let code = self.code.read(cx).focus_handle(cx);
        keys::field_or_view(code, &self.focus, window, cx)
    }

    fn start(&mut self, cx: &mut Context<'_, Self>) {
        self.failed = None;
        self.asked = None;
        let (machine, runtime) = (&self.machine, self.runtime);
        self.auths.update(cx, |auths, cx| {
            auths.sign_in_agent(machine, runtime, cx);
            // For its command, unless an earlier check gave it.
            if auths.agent_command(machine, runtime).is_none() {
                auths.check_agent(machine, runtime, cx);
            }
        });
        cx.notify();
    }

    /// What is known of the agent changed: goes on with what the user asked.
    fn on_change(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        cx.notify();
        let auths = self.auths.read(cx);
        let (machine, runtime) = (&self.machine, self.runtime);
        if self.asked.is_none() || auths.is_checking(machine, runtime) {
            return;
        }
        if auths.agent_state(machine, runtime) == Some(RuntimeSignInState::SignedIn) {
            self.asked = None;
            self.auths.update(cx, |auths, cx| {
                auths.found_signed_in(machine, runtime, cx);
            });
            cx.emit(Over::SignedIn);
        } else if self.asked == Some(Asked::Retry) {
            // The user may be typing elsewhere by now.
            if self.focus.contains_focused(window, cx) {
                self.start_over(window, cx);
            } else {
                self.start(cx);
            }
        }
    }

    /// Starts another sign-in, with the keyboard where its code goes.
    fn start_over(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.start(cx);
        self.first_focus(window, cx).focus(window, cx);
    }

    fn retry(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.code
            .update(cx, |code, cx| code.set_value("", window, cx));
        if !matches!(self.failed, Some(Ended::Busy)) {
            self.start_over(window, cx);
            return;
        }
        self.asked = Some(Asked::Retry);
        // Its button, disabled meanwhile, can't keep the keyboard.
        self.focus.focus(window, cx);
        let (machine, runtime) = (&self.machine, self.runtime);
        self.auths
            .update(cx, |auths, cx| auths.check_afresh(machine, runtime, cx));
        cx.notify();
    }

    fn on_auths(
        &mut self,
        _: &Entity<Auths>,
        event: &AuthsEvent,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let (machine, runtime, ended) = match event {
            AuthsEvent::LoginEnded {
                machine,
                of: LoginOf::Agent(runtime),
                ended,
            } => (machine, runtime, ended),
            AuthsEvent::Disconnected { machine } => {
                if *machine == self.machine {
                    // Its check went too, and answers nothing.
                    self.asked = None;
                    cx.emit(Over::Disconnected);
                }
                return;
            }
            _ => return,
        };
        if *machine != self.machine || *runtime != self.runtime {
            return;
        }
        match ended {
            Ok(()) => {
                self.asked = None;
                cx.emit(Over::SignedIn);
            }
            // One a view closed before this one opened, which it found
            // still ending.
            Err(Ended::Cancelled) => self.start(cx),
            Err(failed) => {
                self.failed = Some(failed.clone());
                cx.notify();
            }
        }
    }

    fn check_again(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        // They signed in elsewhere, so a code half typed here has no rest.
        self.focus.focus(window, cx);
        secret_over(cx);
        self.asked = Some(Asked::Check);
        let (machine, runtime) = (&self.machine, self.runtime);
        self.auths
            .update(cx, |auths, cx| auths.check_agent(machine, runtime, cx));
        cx.notify();
    }

    /// What is typed, without the spaces and line break a copy may add.
    fn typed(&self, cx: &App) -> String {
        self.code.read(cx).value().trim().to_owned()
    }

    /// Whether the sign-in waits for a code.
    fn takes_code(&self, cx: &App) -> bool {
        (self.auths.read(cx))
            .agent_login(&self.machine, self.runtime)
            .is_some_and(|login| {
                login.prompt().is_some() && login.code() != Some(&CodeTry::Checking)
            })
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let typed = self.typed(cx);
        if typed.is_empty() || !self.takes_code(cx) {
            return;
        }
        self.code
            .update(cx, |code, cx| code.set_value("", window, cx));
        let machine = &self.machine;
        self.auths
            .update(cx, |auths, cx| auths.send_code(machine, typed, cx));
    }

    /// The page to open, then the code it gives.
    fn steps(&self, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let login = self.auths.read(cx).agent_login(&self.machine, self.runtime);
        let page = login
            .and_then(|login| login.prompt())
            .map(|prompt| SharedString::from(login_page(prompt).to_owned()));
        let code = login.and_then(|login| login.code()).cloned();
        let checking = code == Some(CodeTry::Checking);
        let service = match self.runtime {
            Runtime::Antigravity => "Google",
            _ => "Claude",
        };
        let opens = page.clone().filter(|page| opens_in_browser(page));
        let open = Button::new("agent-sign-in-open")
            .primary()
            .label("Open sign-in page")
            .loading(page.is_none())
            .disabled(opens.is_none())
            .on_click(move |_, _, cx| {
                if let Some(page) = &opens {
                    cx.open_url(page);
                }
            });
        let copy = match page {
            Some(page) => Clipboard::new("agent-sign-in-copy-link")
                .with_size(Size::Medium)
                .label("Copy link")
                .value(page)
                .into_any_element(),
            None => Button::new("agent-sign-in-copy-link")
                .outline()
                .label("Copy link")
                .disabled(true)
                .into_any_element(),
        };
        let blank = self.typed(cx).is_empty();
        let send = Button::new("agent-sign-in-send")
            .primary()
            .label("Sign in")
            .loading(checking)
            .disabled(blank || !self.takes_code(cx))
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let again = match code {
            Some(CodeTry::Again(why)) => Some(problem_line("agent-sign-in-again", why, cx)),
            Some(CodeTry::Checking) | None => None,
        };
        v_flex()
            .gap(rems(1.25))
            .child(step(
                "1",
                format!("Sign in on {service}'s page, in any browser."),
                h_flex()
                    .flex_wrap()
                    .gap(space::SIBLING)
                    .child(open)
                    .child(copy),
                cx,
            ))
            .child(step(
                "2",
                "Paste the code it gives you.",
                v_flex()
                    .gap(space::SIBLING)
                    .child(Input::new(&self.code).id("agent-sign-in-code"))
                    .children(again)
                    .child(h_flex().justify_end().child(send)),
                cx,
            ))
    }

    /// Why the last sign-in failed, and another try.
    fn failure(&self, why: SharedString, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let checking = self.asked == Some(Asked::Retry);
        v_flex()
            .gap(space::GROUP)
            .child(problem_line("agent-sign-in-failed", why, cx))
            .child(
                h_flex().justify_end().child(
                    Button::new("agent-sign-in-retry")
                        .primary()
                        .label("Retry")
                        .loading(checking)
                        .disabled(checking)
                        .on_click(cx.listener(|this, _, window, cx| this.retry(window, cx))),
                ),
            )
    }

    /// The command that signs it in by hand, unless the failure shown names
    /// it, and whether it did.
    fn by_hand(&self, command: SharedString, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = cx.theme();
        let auths = self.auths.read(cx);
        let checked = self.asked == Some(Asked::Check);
        let asking = checked && auths.is_checking(&self.machine, self.runtime);
        let state = auths.agent_state(&self.machine, self.runtime);
        let said = match state.filter(|_| checked && !asking) {
            Some(RuntimeSignInState::SignedOut) => Some("Still signed out"),
            Some(RuntimeSignInState::Expired) => Some("Sign-in may have expired"),
            Some(RuntimeSignInState::Unknown) => Some("Rho can't tell whether it's signed in"),
            _ => None,
        };
        let named =
            (self.failed.as_ref()).is_some_and(|why| why.message().contains(command.as_ref()));
        v_flex()
            .gap(space::SIBLING)
            .pt(space::GROUP)
            .border_t_1()
            .border_color(theme.border)
            .text_sm()
            .when(!named, |this| {
                this.child(match daemon_elsewhere(&self.machine) {
                    None => h_flex().child("Or run this in a terminal:"),
                    Some(on) => h_flex()
                        .flex_wrap()
                        .child("Or run this in a terminal on\u{a0}")
                        .child(div().font_medium().child(format!("{on}:"))),
                })
                .child(
                    div()
                        .id("agent-sign-in-command")
                        .test_support()
                        .w_full()
                        .px(space::SIBLING)
                        .py(space::PART)
                        .rounded(theme.radius)
                        .bg(theme.muted)
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .child(command.clone()),
                )
            })
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::SIBLING)
                    .child(
                        Clipboard::new("agent-sign-in-copy-command")
                            .with_size(Size::Medium)
                            .label("Copy command")
                            .value(command),
                    )
                    .child(
                        Button::new("agent-sign-in-check")
                            .outline()
                            .label("Check again")
                            .loading(asking)
                            .disabled(asking || self.asked == Some(Asked::Retry))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.check_again(window, cx)),
                            ),
                    )
                    .children(said.map(|said| {
                        div()
                            .id("agent-sign-in-checked")
                            .test_support()
                            .text_color(theme.muted_foreground)
                            .child(said)
                    })),
            )
    }
}

/// One numbered step: what to do, and `content` to do it with.
fn step(
    number: &'static str,
    text: impl Into<SharedString>,
    content: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .items_start()
        .gap(space::GROUP)
        .text_sm()
        .child(
            div()
                .flex_shrink_0()
                .text_color(cx.theme().muted_foreground)
                .child(number),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::SIBLING)
                .child(text.into())
                .child(content),
        )
}

impl Render for AgentSignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let command = self
            .auths
            .read(cx)
            .agent_command(&self.machine, self.runtime);
        v_flex()
            .id("agent-sign-in")
            .test_support()
            .track_focus(&self.focus)
            .w_full()
            .gap(rems(1.25))
            .map(|this| match &self.failed {
                Some(why) => this.child(self.failure(why.message(), cx)),
                None => this.child(self.steps(cx)),
            })
            .children(command.map(|command| self.by_hand(command, cx)))
    }
}
