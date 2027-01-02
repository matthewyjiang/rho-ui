//! Signing in to an auth profile, wherever one is needed: the controls a
//! row of Settings → Providers shows, and the card a session's view shows
//! above its composer while its model's profile is signed out
//! ([`SignInSlot`]), so the user signs in without leaving the session.
//!
//! An API-key profile takes its key in a masked box, saved with Save or
//! Enter; the box empties as it goes, so the key doesn't linger on screen.
//! A login profile has Sign in, which starts the daemon's login: rho-ui
//! opens its page in the browser and, until the login ends, shows the page
//! and any code to enter there, both to copy, with Cancel.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex,
    input::{Input, InputEvent, InputState},
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, Styled as _, Subscription, Window,
};
use rho_ui_core::{is_aws_login, AuthKind, AuthStatus, AuthSummary, LoginPrompt, BEDROCK};

use crate::design::{ghost_on_secondary, space, TOOL};
use crate::{
    auths::{login_page, opens_in_browser, Auths, AwsSignIns, Note, Providers},
    machines::MachineId,
    provider_form,
    view_focus::guard_secret,
    workspaces,
};

/// A masked box for a key or other secret, with `placeholder` naming it.
pub(crate) fn key_box(
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    let key = cx.new(|cx| {
        InputState::new(window, cx)
            .masked(true)
            .placeholder(placeholder)
    });
    guard_secret(&key, window, cx);
    key
}

/// Saves the key in `key` for `auth` on `machine`, and empties the box;
/// unless the box is empty, or a request for `auth` is on its way, which
/// leaves the box as it is and says why.
pub(crate) fn save_key(
    auths: &Entity<Auths>,
    machine: &MachineId,
    auth: &str,
    key: &Entity<InputState>,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), &'static str> {
    // Trimmed, as a pasted key often ends in a space.
    let text = key.read(cx).value().trim().to_owned();
    if text.is_empty() {
        return Err("Enter a key.");
    }
    if auths.read(cx).is_busy(machine, auth) {
        return Err("A sign-in to this provider is under way. Try again.");
    }
    key.update(cx, |key, cx| key.set_value("", window, cx));
    auths.update(cx, |auths, cx| {
        auths.save_key(machine, auth, text, cx);
    });
    Ok(())
}

/// The controls that sign `profile` in on `machine`, by its kind: `key`
/// and Save for an API key, or Sign in for a login, which gives way to
/// the login's page and code while it waits. One that asks for more
/// has a button that opens its form ([`provider_form`]); an AWS login that
/// may have expired has Sign in again. `ids` starts each element's
/// ID, so two places that show one profile tell theirs apart. They take
/// `size`: a Settings page's, or the sign-in card's.
pub(crate) fn controls(
    ids: &str,
    auths: &Entity<Auths>,
    machine: &MachineId,
    profile: &AuthSummary,
    key: Option<&Entity<InputState>>,
    size: Size,
    cx: &App,
) -> AnyElement {
    if asks_region(profile) {
        return form_button(ids, auths, machine, &profile.auth, size, cx);
    }
    let state = auths.read(cx);
    let busy = state.is_busy(machine, &profile.auth);
    let auth = profile.auth.clone();
    match (profile.kind, key) {
        (AuthKind::ApiKey, Some(key)) => {
            let (auths, machine, key_state) = (auths.clone(), machine.clone(), key.clone());
            h_flex()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(key)
                            .id(SharedString::from(format!("{ids}-key")))
                            .with_size(size)
                            .mask_toggle(),
                    ),
                )
                .child(
                    Button::new(SharedString::from(format!("{ids}-save")))
                        .primary()
                        .with_size(size)
                        .label("Save")
                        .disabled(busy)
                        .loading(busy)
                        .on_click(move |_, window, cx| {
                            // The disabled button and the empty box say why.
                            let _ = save_key(&auths, &machine, &auth, &key_state, window, cx);
                        }),
                )
                .into_any_element()
        }
        (AuthKind::Login, _) => login_under_way(ids, auths, machine, profile, size, cx)
            .unwrap_or_else(|| {
                login_button(ids, auths, machine, profile, cx)
                    .primary()
                    .with_size(size)
                    .into_any_element()
            }),
        _ => gpui_kit::Empty.into_any_element(),
    }
}

/// The button that opens the form of profile `auth`. The form comes with
/// `machine`'s providers, so the button waits for them, and one that
/// couldn't be read has why, and Retry.
fn form_button(
    ids: &str,
    auths: &Entity<Auths>,
    machine: &MachineId,
    auth: &str,
    size: Size,
    cx: &App,
) -> AnyElement {
    let providers = auths.read(cx).providers(machine);
    let reading = matches!(providers, None | Some(Providers::Reading));
    let failed = match providers {
        Some(Providers::Failed(why)) => Some(why.clone()),
        None | Some(Providers::Reading | Providers::Ready(_)) => None,
    };
    let (auths, machine, auth) = (auths.clone(), machine.clone(), auth.to_owned());
    let Some(why) = failed else {
        return h_flex()
            .child(
                Button::new(SharedString::from(format!("{ids}-form")))
                    .primary()
                    .with_size(size)
                    .label("Sign in…")
                    .loading(reading)
                    .disabled(reading)
                    .on_click(move |_, window, cx| {
                        provider_form::open_for(&auths, &machine, &auth, window, cx);
                    }),
            )
            .into_any_element();
    };
    let why = Note::Failed(format!("Couldn't load providers: {why}").into());
    v_flex()
        .gap(space::PART)
        .child(note_line(&format!("{ids}-providers"), &why, cx))
        .child(
            h_flex().child(
                Button::new(SharedString::from(format!("{ids}-retry")))
                    .outline()
                    .with_size(size)
                    .label("Retry")
                    .on_click(move |_, _, cx| {
                        auths.update(cx, |auths, cx| auths.read_providers(&machine, cx));
                    }),
            ),
        )
        .into_any_element()
}

/// Whether signing `profile` in asks for the AWS region first. An AWS login
/// that expired doesn't: it signs in again to what is set.
pub(crate) fn asks_region(profile: &AuthSummary) -> bool {
    profile.provider == BEDROCK && profile.status != AuthStatus::SignedIn
}

/// The button that starts `profile`'s login on `machine`.
pub(crate) fn login_button(
    ids: &str,
    auths: &Entity<Auths>,
    machine: &MachineId,
    profile: &AuthSummary,
    cx: &App,
) -> Button {
    let another = auths.read(cx).login(machine).is_some();
    let (auths, machine, auth) = (auths.clone(), machine.clone(), profile.auth.clone());
    Button::new(SharedString::from(format!("{ids}-login")))
        .label(if profile.status == AuthStatus::SignedIn {
            "Sign in again"
        } else {
            "Sign in"
        })
        // One login at a time per machine.
        .disabled(another)
        .on_click(move |_, _, cx| {
            auths.update(cx, |auths, cx| auths.login_to(&machine, &auth, cx));
        })
}

/// [`login_progress`] of `profile`'s login, while it is under way on
/// `machine`.
pub(crate) fn login_under_way(
    ids: &str,
    auths: &Entity<Auths>,
    machine: &MachineId,
    profile: &AuthSummary,
    size: Size,
    cx: &App,
) -> Option<AnyElement> {
    let login = auths.read(cx).login(machine)?;
    if login.auth() != Some(profile.auth.as_str()) {
        return None;
    }
    let prompt = login.prompt();
    let elsewhere = prompt.and_then(|prompt| browser_elsewhere(machine, prompt));
    Some(login_progress(
        ids, auths, machine, prompt, elsewhere, size, cx,
    ))
}

/// Why provider login `prompt`, without a device code, may not finish, for
/// `machine`'s daemon reached through a link, a remote one or in a browser
/// this machine's: it signs in with a device code where the provider has
/// one (`Daemon::login`), and a provider without sends the browser back to
/// the daemon's own machine, which a browser elsewhere can't reach. `None`
/// for a daemon rho-ui reaches here.
pub(crate) fn browser_elsewhere(machine: &MachineId, prompt: &LoginPrompt) -> Option<String> {
    if prompt.user_code.is_some() {
        return None;
    }
    let on = daemon_elsewhere(machine)?;
    Some(format!(
        "If browser sign-in fails, use an API key (this provider only redirects to {on})."
    ))
}

/// The machine `machine`'s daemon runs on, as a sentence names it, when
/// rho-ui reaches it from elsewhere: through a link, on a remote machine,
/// or in a browser.
pub(crate) fn daemon_elsewhere(machine: &MachineId) -> Option<String> {
    if workspaces::reads_here(machine) {
        return None;
    }
    Some(if machine.is_local() {
        "the machine rho-ui serve runs on".to_owned()
    } else {
        machine.to_string()
    })
}

/// The page link or text of `prompt`, beside a button that copies its address.
fn login_page_row(ids: &str, prompt: &LoginPrompt, size: Size) -> impl IntoElement {
    let page = SharedString::from(login_page(prompt).to_owned());
    let shown = SharedString::from(prompt.url.clone());
    // Only a web page opens from here; anything else is there to copy.
    let link = if opens_in_browser(&page) {
        let page = page.clone();
        Button::new(SharedString::from(format!("{ids}-page")))
            .link()
            .with_size(size)
            .label(shown)
            .tooltip("Open the page again")
            .on_click(move |_, _, cx| cx.open_url(&page))
            .into_any_element()
    } else {
        div()
            .min_w_0()
            .truncate()
            .text_sm()
            .child(shown)
            .into_any_element()
    };
    h_flex()
        .gap(space::PART)
        .min_w_0()
        .child(div().min_w_0().overflow_hidden().child(link))
        .child(
            Clipboard::new(SharedString::from(format!("{ids}-copy-page")))
                .value(page)
                .tooltip("Copy the page's address"),
        )
}

/// A login under way: until its prompt arrives, that it is starting;
/// then what to do, the page with a button to copy it, any code to enter
/// there, also to copy, why a browser here may not finish it
/// (`elsewhere`), and a spinner while it waits. Cancel stops it. Its
/// buttons take `size`.
pub(crate) fn login_progress(
    ids: &str,
    auths: &Entity<Auths>,
    machine: &MachineId,
    prompt: Option<&LoginPrompt>,
    elsewhere: Option<String>,
    size: Size,
    cx: &App,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let cancel = {
        let (auths, machine) = (auths.clone(), machine.clone());
        Button::new(SharedString::from(format!("{ids}-cancel")))
            .custom(ghost_on_secondary(cx))
            .with_size(size)
            .label("Cancel")
            .flex_none()
            .on_click(move |_, _, cx| {
                auths.update(cx, |auths, cx| auths.cancel_login(&machine, cx));
            })
    };
    let waiting = |text: &'static str| {
        // Wraps in a narrow window, which leaves Cancel its room.
        h_flex()
            .min_w_0()
            .gap(space::SIBLING)
            .text_sm()
            .text_color(muted)
            .child(Spinner::new().small())
            .child(div().min_w_0().child(text))
    };
    let Some(prompt) = prompt else {
        return h_flex()
            .gap(space::SIBLING)
            .justify_between()
            .child(waiting("Starting the sign-in…"))
            .child(cancel)
            .into_any_element();
    };
    prompt_details(ids, elsewhere, prompt, size, cx)
        .child(
            h_flex()
                .gap(space::SIBLING)
                .justify_between()
                .child(waiting("Waiting for you to finish in the browser…"))
                .child(cancel),
        )
        .into_any_element()
}

/// What a login's `prompt` asks: what to do, the page with a button to
/// copy it, any code to enter there, also to copy, and why a browser here
/// may not finish it (`elsewhere`). Its buttons take `size`, and a large
/// one draws the code large.
pub(crate) fn prompt_details(
    ids: &str,
    elsewhere: Option<String>,
    prompt: &LoginPrompt,
    size: Size,
    cx: &App,
) -> impl gpui_kit::ParentElement + IntoElement {
    let muted = cx.theme().muted_foreground;
    v_flex()
        .id(SharedString::from(format!("{ids}-prompt")))
        .test_support()
        .gap(space::SIBLING)
        .child(
            div()
                .text_sm()
                .text_color(muted)
                .child(SharedString::from(prompt.instruction.clone())),
        )
        .child(login_page_row(ids, prompt, size))
        .when_some(prompt.user_code.clone(), |this, code| {
            let code = SharedString::from(code);
            this.child(
                h_flex()
                    .gap(space::SIBLING)
                    .child(
                        div()
                            .id(SharedString::from(format!("{ids}-code")))
                            .test_support()
                            .map(|code| {
                                if size == Size::Large {
                                    code.text_3xl()
                                } else {
                                    code.text_lg()
                                }
                            })
                            .font_weight(FontWeight::SEMIBOLD)
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(code.clone()),
                    )
                    .child(
                        Clipboard::new(SharedString::from(format!("{ids}-copy-code")))
                            .value(code)
                            .tooltip("Copy the code"),
                    ),
            )
        })
        .when_some(elsewhere, |this, elsewhere| {
            this.child(div().text_sm().text_color(muted).child(elsewhere))
        })
}

/// What came of the user's last request for a profile, on one line.
pub(crate) fn note_line(ids: &str, note: &Note, cx: &App) -> AnyElement {
    let (text, color) = match note {
        Note::Failed(why) => (why.clone(), cx.theme().danger),
        Note::Unchecked(why) => (why.clone(), cx.theme().warning),
    };
    div()
        .id(SharedString::from(format!("{ids}-note")))
        .test_support()
        .text_xs()
        .text_color(color)
        .child(text)
        .into_any_element()
}

/// What a session's view keeps to offer the sign-in its model needs: the
/// key box, and what keeps the view drawn as the sign-ins change. The view
/// names its model's auth profile each time it asks, so nothing here
/// follows the model.
pub(crate) struct SignInSlot {
    auths: Entity<Auths>,
    machine: MachineId,
    key: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

impl SignInSlot {
    /// The slot of a view of type `V` on `machine`, whose model's auth
    /// profile `auth` reads, for Enter in the key box.
    pub(crate) fn new<V: 'static>(
        auths: Entity<Auths>,
        machine: MachineId,
        auth: fn(&V) -> Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, V>,
    ) -> Self {
        let key = key_box("API key", window, cx);
        let (saved_auths, saved_machine) = (auths.clone(), machine.clone());
        let subscriptions = [
            cx.observe(&auths, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &key,
                window,
                move |view, key, event: &InputEvent, window, cx| {
                    if let (InputEvent::PressEnter { .. }, Some(auth)) = (event, auth(view)) {
                        let auth = auth.to_owned();
                        let _ = save_key(&saved_auths, &saved_machine, &auth, key, window, cx);
                    }
                },
            ),
        ];
        Self {
            auths,
            machine,
            key,
            _subscriptions: subscriptions,
        }
    }

    /// Whether a key is typed and not saved.
    pub(crate) fn has_key(&self, cx: &App) -> bool {
        !self.key.read(cx).value().is_empty()
    }

    /// The sign-ins it offers, and the machine it offers them on.
    pub(crate) fn auths(&self) -> (&Entity<Auths>, &MachineId) {
        (&self.auths, &self.machine)
    }

    /// Reads whether the profiles are signed in again, as after a turn
    /// failed, which a sign-out elsewhere makes them do.
    pub(crate) fn refresh(&self, cx: &mut App) {
        self.auths
            .update(cx, |auths, cx| auths.refresh(&self.machine, cx));
    }

    /// The card for auth profile `auth`, while it needs the user: signed
    /// out, an AWS login not made since a turn failed for want of a sign-in
    /// at `failed`, or signed in but not checked, which the card says until
    /// dismissed, as the key or the region may be wrong.
    pub(crate) fn card(
        &self,
        auth: Option<&str>,
        failed: Option<AwsSignIns>,
        cx: &App,
    ) -> Option<AnyElement> {
        let auths = self.auths.read(cx);
        let profile = auths.profile(&self.machine, auth?)?;
        let note = auths.note(&self.machine, &profile.auth).cloned();
        let unchecked = matches!(note, Some(Note::Unchecked(_)));
        let expired = is_aws_login(profile) && failed == Some(auths.aws_sign_ins(&self.machine));
        if profile.status != AuthStatus::SignedOut && !unchecked && !expired {
            return None;
        }
        // "AWS login" is no provider's name.
        let name = if is_aws_login(profile) {
            "AWS Bedrock"
        } else {
            profile.label.as_str()
        };
        let title = if unchecked {
            format!("Signed in to {name} (unchecked)")
        } else {
            format!("Not signed in to {name}")
        };
        let dismiss = unchecked.then(|| {
            let (auths, machine, auth) = (
                self.auths.clone(),
                self.machine.clone(),
                profile.auth.clone(),
            );
            Button::new("sign-in-dismiss")
                .outline()
                .with_size(TOOL)
                .label("Dismiss")
                .on_click(move |_, _, cx| {
                    auths.update(cx, |auths, cx| auths.dismiss(&machine, &auth, cx));
                })
        });
        let theme = cx.theme();
        Some(
            v_flex()
                .id("sign-in-card")
                .test_support()
                .w_full()
                .gap(space::SIBLING)
                .p_3()
                .rounded(theme.radius_lg)
                .border_1()
                .border_color(theme.warning)
                .bg(theme.secondary)
                .child(
                    h_flex()
                        .gap(space::SIBLING)
                        .justify_between()
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap(space::SIBLING)
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(
                                    Icon::new(Lucide::KeyRound)
                                        .small()
                                        .flex_shrink_0()
                                        .text_color(theme.warning),
                                )
                                .child(div().min_w_0().child(SharedString::from(title))),
                        )
                        .children(dismiss),
                )
                .child(controls(
                    "sign-in",
                    &self.auths,
                    &self.machine,
                    profile,
                    Some(&self.key),
                    // A card above the composer keeps its controls small.
                    TOOL,
                    cx,
                ))
                .when_some(note, |this, note| {
                    this.child(note_line("sign-in", &note, cx))
                })
                .into_any_element(),
        )
    }
}
