//! The onboarding's screens: one per [`Step`], large type on an empty
//! page, a Back at the top left where the step has one, and the journey's
//! progress dots at the bottom. They draw the step and send the user's
//! events to [`Onboarding`]; they decide nothing.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex,
    input::Input,
    radio::Radio,
    spinner::Spinner,
    tab::{Tab, TabBar},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, rems, svg, AnyElement, App, ClickEvent, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use std::rc::Rc;

use rho_ui_core::{LoginPrompt, ModelRef};

use super::machine::{Event, Install, Login, Method, Provider, Save, Scope, SignIn, Step};
use super::{Choice, Onboarding};
use crate::auths::login_page;
use crate::design::space;
use crate::machines::MachineId;

/// The app's icon, in colour, as the welcome and the last step show it.
const APP_ICON: &str = "onboarding/icon.svg";

/// The bundled files the onboarding draws, by asset path: the app's icon
/// and each provider's logo (lobe-icons, MIT, `assets/logos`).
pub(crate) fn asset(path: &str) -> Option<&'static [u8]> {
    let bytes: &'static [u8] = match path {
        APP_ICON => include_bytes!("../../../../assets/icon.svg"),
        "logos/anthropic.svg" => include_bytes!("../../../../assets/logos/anthropic.svg"),
        "logos/gemini.svg" => include_bytes!("../../../../assets/logos/gemini.svg"),
        "logos/githubcopilot.svg" => include_bytes!("../../../../assets/logos/githubcopilot.svg"),
        "logos/kimi.svg" => include_bytes!("../../../../assets/logos/kimi.svg"),
        "logos/meta.svg" => include_bytes!("../../../../assets/logos/meta.svg"),
        "logos/minimax.svg" => include_bytes!("../../../../assets/logos/minimax.svg"),
        "logos/mistral.svg" => include_bytes!("../../../../assets/logos/mistral.svg"),
        "logos/moonshot.svg" => include_bytes!("../../../../assets/logos/moonshot.svg"),
        "logos/ollama.svg" => include_bytes!("../../../../assets/logos/ollama.svg"),
        "logos/openai.svg" => include_bytes!("../../../../assets/logos/openai.svg"),
        "logos/opencode.svg" => include_bytes!("../../../../assets/logos/opencode.svg"),
        "logos/openrouter.svg" => include_bytes!("../../../../assets/logos/openrouter.svg"),
        "logos/poolside.svg" => include_bytes!("../../../../assets/logos/poolside.svg"),
        "logos/qwen.svg" => include_bytes!("../../../../assets/logos/qwen.svg"),
        "logos/xai.svg" => include_bytes!("../../../../assets/logos/xai.svg"),
        _ => return None,
    };
    Some(bytes)
}

/// The logo of rho provider `id`, if one is bundled.
fn logo(id: &str) -> Option<&'static str> {
    Some(match id {
        "anthropic" => "logos/anthropic.svg",
        "openai" | "openai-codex" => "logos/openai.svg",
        "google" | "gemini" => "logos/gemini.svg",
        "github-copilot" => "logos/githubcopilot.svg",
        "kimi-code" => "logos/kimi.svg",
        "meta" => "logos/meta.svg",
        "minimax" => "logos/minimax.svg",
        "mistral" => "logos/mistral.svg",
        "moonshot" => "logos/moonshot.svg",
        "ollama" | "ollama-cloud" => "logos/ollama.svg",
        "opencode-go" => "logos/opencode.svg",
        "openrouter" => "logos/openrouter.svg",
        "poolside" => "logos/poolside.svg",
        "qwen-token-plan" => "logos/qwen.svg",
        "xai" => "logos/xai.svg",
        _ => return None,
    })
}

/// The column every step's content sits in.
const COLUMN: gpui_kit::Rems = gpui_kit::Rems(28.);

/// `machine`'s onboarding, filling its parent; nothing once it has none.
/// `chip` names a remote machine above the step.
pub(crate) fn render(
    onboarding: &Entity<Onboarding>,
    machine: &MachineId,
    chip: Option<SharedString>,
    cx: &App,
) -> Option<AnyElement> {
    let state = onboarding.read(cx);
    let journey = state.journey(machine)?;
    let step = journey.step().clone();
    let dots = journey.path().dots(&step);
    let ui = Ui {
        onboarding: onboarding.clone(),
        machine: machine.clone(),
    };
    let back = state.moves(machine, &Event::Back, cx);
    let centered = matches!(step, Step::Welcome | Step::Ready { .. });
    let body = match &step {
        Step::Welcome => ui.welcome(cx),
        Step::Install(install) => ui.install(install, cx),
        Step::Provider { .. } => ui.providers(&step, cx),
        Step::SignIn {
            provider,
            method,
            state,
        } => ui.sign_in(provider, method, state, cx),
        Step::Model {
            scope,
            picked,
            save,
        } => ui.models(scope, picked.as_ref(), save, cx),
        Step::Ready { model } => ui.ready(model, cx),
    };
    let theme = cx.theme();
    Some(
        div()
            .id("onboarding")
            .test_support()
            .relative()
            .size_full()
            .bg(theme.background)
            .child(
                v_flex()
                    .size_full()
                    .items_center()
                    .when(centered, gpui_kit::Styled::justify_center)
                    .when(!centered, |this| this.pt(rems(6.)))
                    .px(rems(2.))
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(COLUMN)
                            .gap(rems(1.25))
                            .when(centered, gpui_kit::Styled::items_center)
                            .when_some(chip, |this, chip| this.child(machine_chip(chip, cx)))
                            .child(body),
                    ),
            )
            .when(back, |this| {
                this.child(
                    div().absolute().top(rems(1.25)).left(rems(1.25)).child(
                        Button::new("onboarding-back")
                            .ghost()
                            .small()
                            .icon(Lucide::ArrowLeft)
                            .label("Back")
                            .on_click(ui.on(Event::Back)),
                    ),
                )
            })
            .child(
                h_flex()
                    .absolute()
                    .bottom(rems(1.75))
                    .w_full()
                    .justify_center()
                    .child(progress(dots, cx)),
            )
            .into_any_element(),
    )
}

/// What a pick of a row does.
type Pick = Rc<dyn Fn(&mut Window, &mut App)>;

/// What each control of one machine's step sends to.
struct Ui {
    onboarding: Entity<Onboarding>,
    machine: MachineId,
}

impl Ui {
    /// A click handler that sends `event`.
    fn on(&self, event: Event) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let send = self.send(event);
        move |_, window, cx| send(window, cx)
    }

    /// Sends `event`.
    fn send(&self, event: Event) -> Pick {
        let (onboarding, machine) = (self.onboarding.clone(), self.machine.clone());
        Rc::new(move |window, cx| {
            onboarding.update(cx, |onboarding, cx| {
                onboarding.send(&machine, event.clone(), window, cx);
            });
        })
    }

    /// The step's primary button, enabled while it moves the journey.
    fn primary(&self, label: &'static str, cx: &App) -> Button {
        let moves = self
            .onboarding
            .read(cx)
            .moves(&self.machine, &Event::Continue, cx);
        Button::new("onboarding-continue")
            .primary()
            .label(label)
            .disabled(!moves)
            .on_click(self.on(Event::Continue))
    }

    fn welcome(&self, cx: &App) -> AnyElement {
        v_flex()
            .items_center()
            .gap(rems(1.5))
            .child(app_icon(rems(4.5)))
            .child(heading("Welcome to Rho"))
            .child(
                self.primary("Get started", cx)
                    .child(Icon::new(Lucide::ArrowRight).small()),
            )
            .into_any_element()
    }

    fn install(&self, install: &Install, cx: &App) -> AnyElement {
        let (label, busy) = match install {
            Install::Offered => ("Install", false),
            Install::Running => ("Installing…", true),
            Install::Installed => ("Continue", false),
            Install::Failed(_) => ("Try again", false),
        };
        v_flex()
            .gap(rems(1.25))
            .child(heading("Install Rho"))
            .when_some(
                match install {
                    Install::Failed(why) => Some(why.clone()),
                    _ => None,
                },
                |this, why| this.child(problem(why, cx)),
            )
            .child(actions().child(self.primary(label, cx).when(busy, busy_button)))
            .into_any_element()
    }

    fn providers(&self, step: &Step, cx: &App) -> AnyElement {
        let Step::Provider { more, picked } = step else {
            return gpui_kit::Empty.into_any_element();
        };
        let (more, picked) = (*more, picked.as_ref());
        let choices = self.onboarding.read(cx).providers(&self.machine, cx);
        let others = choices.iter().any(|choice| !choice.popular);
        let rows = choices
            .into_iter()
            .filter(|choice| more || choice.popular)
            .enumerate()
            .map(|(ix, Choice { provider, .. })| {
                let mark = if picked.is_some_and(|picked| picked.id == provider.id) {
                    Mark::Picked
                } else {
                    Mark::Unpicked
                };
                let subtitle = methods_line(&provider);
                let logo = logo_tile(&provider.id, &provider.name, cx);
                let event = Event::PickProvider(provider.clone());
                option_row(
                    ("onboarding-provider", ix),
                    mark,
                    h_flex().gap(rems(0.75)).child(logo).child(
                        v_flex()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(SharedString::from(provider.name)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(subtitle),
                            ),
                    ),
                    self.send(event),
                    cx,
                )
            });
        v_flex()
            .gap(rems(1.25))
            .child(heading("Choose a provider"))
            .child(v_flex().gap(space::SIBLING).children(rows))
            .when(others, |this| {
                this.child(
                    h_flex().child(
                        Button::new("onboarding-more")
                            .ghost()
                            .small()
                            .label(if more {
                                "Fewer providers"
                            } else {
                                "More providers"
                            })
                            .icon(if more {
                                Lucide::ChevronUp
                            } else {
                                Lucide::ChevronDown
                            })
                            .on_click(self.on(Event::ToggleMore)),
                    ),
                )
            })
            .child(actions().child(self.primary("Continue", cx)))
            .into_any_element()
    }

    fn sign_in(
        &self,
        provider: &Provider,
        method: &Method,
        state: &SignIn,
        cx: &App,
    ) -> AnyElement {
        let methods: Vec<&Method> = provider.methods().collect();
        let tabs = (methods.len() > 1).then(|| {
            let selected = methods.iter().position(|m| m.auth == method.auth);
            let (onboarding, machine) = (self.onboarding.clone(), self.machine.clone());
            let picks: Vec<Method> = methods.iter().map(|m| (*m).clone()).collect();
            h_flex().child(
                TabBar::new("onboarding-method")
                    .segmented()
                    .selected_index(selected.unwrap_or(0))
                    .children(
                        methods
                            .iter()
                            .map(|m| Tab::new().label(SharedString::from(m.label.clone()))),
                    )
                    .on_click(move |ix: &usize, window, cx| {
                        if let Some(method) = picks.get(*ix).cloned() {
                            onboarding.update(cx, |onboarding, cx| {
                                onboarding.send(&machine, Event::PickMethod(method), window, cx);
                            });
                        }
                    }),
            )
        });
        let body = match state {
            SignIn::Key { .. } | SignIn::Saving => self.key(state, cx),
            SignIn::Login(Login::Idle { failed }) => v_flex()
                .gap(rems(1.25))
                .when_some(failed.clone(), |this, why| this.child(problem(why, cx)))
                .child(
                    actions().child(
                        self.primary("Continue in browser", cx)
                            .child(Icon::new(Lucide::ArrowUpRight).small()),
                    ),
                )
                .into_any_element(),
            SignIn::Login(Login::Starting) => waiting("Starting…", cx).into_any_element(),
            SignIn::Login(Login::Prompted(prompt)) => login_prompt(prompt, cx),
        };
        v_flex()
            .gap(rems(1.25))
            .child(heading(format!("Sign in to {}", provider.name)))
            .children(tabs)
            .child(body)
            .into_any_element()
    }

    /// The key box and its Continue: the provider's refusal under it, and
    /// Continue busy while the key is on its way.
    fn key(&self, state: &SignIn, cx: &App) -> AnyElement {
        let saving = *state == SignIn::Saving;
        let refused = match state {
            SignIn::Key { refused } => refused.as_deref(),
            SignIn::Saving | SignIn::Login(_) => None,
        };
        let onboarding = self.onboarding.read(cx);
        let Some(key) = onboarding.key(&self.machine) else {
            return gpui_kit::Empty.into_any_element();
        };
        let empty = key.read(cx).value().trim().is_empty();
        v_flex()
            .gap(space::GROUP)
            .child(
                Input::new(key)
                    .id("onboarding-key")
                    .large()
                    .mask_toggle()
                    .disabled(saving),
            )
            .when_some(refused, |this, why| this.child(problem(why.to_owned(), cx)))
            .child(
                actions().child(
                    self.primary("Continue", cx)
                        .when(empty, |button| button.disabled(true))
                        .when(saving, busy_button),
                ),
            )
            .into_any_element()
    }

    fn models(
        &self,
        scope: &Scope,
        picked: Option<&ModelRef>,
        save: &Save,
        cx: &App,
    ) -> AnyElement {
        let onboarding = self.onboarding.read(cx);
        let saving = *save == Save::Saving;
        let models = onboarding.models(&self.machine, scope, cx);
        let rows = models.into_iter().enumerate().map(|(ix, (model, label))| {
            let mark = if picked == Some(&model) {
                Mark::Picked
            } else {
                Mark::Unpicked
            };
            let id = SharedString::from(model.model().to_owned());
            option_row(
                ("onboarding-model", ix),
                mark,
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .justify_between()
                    .gap(space::GROUP)
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(SharedString::from(label)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(id),
                    ),
                self.send(Event::PickModel(model)),
                cx,
            )
        });
        let rows: Vec<AnyElement> = rows.collect();
        v_flex()
            .gap(rems(1.25))
            .child(heading("Choose a model"))
            .when(rows.is_empty(), |this| {
                this.child(waiting("Loading models…", cx))
            })
            .child(v_flex().gap(space::SIBLING).children(rows))
            .when_some(
                match save {
                    Save::Failed(why) => Some(why.clone()),
                    Save::Idle | Save::Saving => None,
                },
                |this, why| this.child(problem(why, cx)),
            )
            .child(actions().child(self.primary("Continue", cx).when(saving, busy_button)))
            .into_any_element()
    }

    fn ready(&self, model: &ModelRef, cx: &App) -> AnyElement {
        let label = self
            .onboarding
            .read(cx)
            .model_label(&self.machine, model, cx);
        v_flex()
            .items_center()
            .gap(rems(1.25))
            .child(app_icon(rems(3.75)))
            .child(heading("You're set"))
            .child(
                h_flex()
                    .id("onboarding-model")
                    .test_support()
                    .gap(space::SIBLING)
                    .text_color(cx.theme().muted_foreground)
                    .when_some(logo(model.provider()), |this, logo| {
                        this.child(
                            svg()
                                .path(logo)
                                .size(rems(1.))
                                .text_color(cx.theme().foreground),
                        )
                    })
                    .child(SharedString::from(label)),
            )
            .child(self.primary("Done", cx))
            .into_any_element()
    }
}

/// A primary button whose request is on its way.
fn busy_button(button: Button) -> Button {
    button.loading(true).disabled(true)
}

/// A step's heading.
fn heading(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_3xl()
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
}

/// The app's icon at `size`.
fn app_icon(size: gpui_kit::Rems) -> impl IntoElement {
    img(APP_ICON).size(size)
}

/// The row a step's primary button sits in, at the column's right.
fn actions() -> gpui_kit::Div {
    h_flex().justify_end().gap(space::SIBLING)
}

/// Why the last attempt failed, in the daemon's words.
fn problem(why: String, cx: &App) -> impl IntoElement {
    h_flex()
        .id("onboarding-problem")
        .test_support()
        .items_start()
        .gap(space::SIBLING)
        .text_sm()
        .text_color(cx.theme().danger)
        .child(Icon::new(Lucide::CircleX).small().mt(rems(0.125)))
        .child(div().min_w_0().child(why))
}

/// A spinner and what is under way.
fn waiting(text: &'static str, cx: &App) -> impl IntoElement {
    h_flex()
        .gap(space::SIBLING)
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(Spinner::new().small())
        .child(text)
}

/// The ways to sign in to `provider`, as one line: "Account or API key".
fn methods_line(provider: &Provider) -> SharedString {
    let labels: Vec<&str> = provider.methods().map(|m| m.label.as_str()).collect();
    SharedString::from(labels.join(" or "))
}

/// A provider's logo on a tile, or its initial where none is bundled.
fn logo_tile(id: &str, name: &str, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let tile = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(rems(2.))
        .rounded(theme.radius)
        .bg(theme.muted)
        .text_color(theme.foreground);
    match logo(id) {
        Some(path) => tile.child(
            svg()
                .path(path)
                .size(rems(1.125))
                .text_color(theme.foreground),
        ),
        None => tile
            .font_weight(FontWeight::SEMIBOLD)
            .child(SharedString::from(
                name.chars().next().map(String::from).unwrap_or_default(),
            )),
    }
}

/// Whether a row is the one picked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Picked,
    Unpicked,
}

/// One choice of a list, picked with a click anywhere on it. Kit has no
/// selectable card, so this frames its [`Radio`].
fn option_row(
    id: (&'static str, usize),
    mark: Mark,
    content: impl IntoElement,
    pick: Pick,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let checked = mark == Mark::Picked;
    let row_pick = Rc::clone(&pick);
    let id = ElementId::NamedInteger(id.0.into(), u64::try_from(id.1).unwrap_or_default());
    h_flex()
        .id(id.clone())
        .test_support()
        .gap(space::GROUP)
        .px(rems(0.875))
        .py(rems(0.625))
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(if checked { theme.ring } else { theme.border })
        .when(checked, |this| this.bg(theme.secondary))
        .cursor_pointer()
        .on_click(move |_, window, cx| row_pick(window, cx))
        .child(div().flex_1().min_w_0().child(content))
        .child(
            Radio::new(ElementId::Name(format!("{id}-radio").into()))
                .checked(checked)
                .on_click(move |_, window, cx| pick(window, cx)),
        )
        .into_any_element()
}

/// What a login asks: the code to enter and where, or the page to finish
/// on, with a button that opens it again, while it waits.
fn login_prompt(prompt: &LoginPrompt, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let page = SharedString::from(login_page(prompt).to_owned());
    let host = host(&prompt.url);
    let open = {
        let page = page.clone();
        Button::new("onboarding-open-page")
            .outline()
            .label(format!("Open {host}"))
            .child(Icon::new(Lucide::ArrowUpRight).small())
            .on_click(move |_, _, cx| cx.open_url(&page))
    };
    v_flex()
        .gap(rems(1.))
        .map(|this| match prompt.user_code.clone() {
            Some(code) => {
                let code = SharedString::from(code);
                this.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("Enter this code at {}", shown_url(&prompt.url))),
                )
                .child(
                    h_flex()
                        .gap(space::GROUP)
                        .child(
                            div()
                                .id("onboarding-code")
                                .test_support()
                                .text_3xl()
                                .font_weight(FontWeight::BOLD)
                                .font_family(theme.mono_font_family.clone())
                                .child(code.clone()),
                        )
                        .child(
                            Clipboard::new("onboarding-copy-code")
                                .value(code)
                                .tooltip("Copy the code"),
                        ),
                )
            }
            None => this.child(
                h_flex()
                    .gap(space::SIBLING)
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(div().min_w_0().truncate().child(shown_url(&prompt.url)))
                    .child(
                        Clipboard::new("onboarding-copy-page")
                            .value(page.clone())
                            .tooltip("Copy the page's address"),
                    ),
            ),
        })
        .child(
            h_flex()
                .gap(rems(1.))
                .child(open)
                .child(waiting("Waiting for the browser…", cx)),
        )
        .into_any_element()
}

/// `url` as a person reads it: no scheme.
fn shown_url(url: &str) -> SharedString {
    let bare = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    SharedString::from(bare.to_owned())
}

/// The host `url` names, for "Open github.com".
fn host(url: &str) -> SharedString {
    let bare = shown_url(url);
    let host = bare.split('/').next().unwrap_or_default();
    SharedString::from(host.to_owned())
}

/// The progress dots: `count` steps, the one at `at` drawn long.
fn progress((count, at): (usize, usize), cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .id("onboarding-dots")
        .test_support()
        .gap(rems(0.375))
        .children((0..count).map(|ix| {
            let dot = div().h(rems(0.3125)).rounded_full();
            if ix == at {
                dot.w(rems(1.125)).bg(theme.foreground)
            } else {
                dot.w(rems(0.3125))
                    .bg(theme.muted_foreground)
                    .opacity(if ix < at { 0.9 } else { 0.4 })
            }
        }))
}

/// The remote machine a step sets up, above it.
fn machine_chip(name: SharedString, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    h_flex().child(
        h_flex()
            .id("onboarding-machine")
            .test_support()
            .gap(space::PART)
            .px(space::SIBLING)
            .py(rems(0.125))
            .rounded_full()
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(Icon::new(Lucide::Server).xsmall())
            .child(name),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every logo a provider maps to is bundled: one left out draws an
    /// empty tile, without a word.
    #[test]
    fn every_logo_is_bundled() {
        let ids = [
            "anthropic",
            "openai",
            "openai-codex",
            "google",
            "github-copilot",
            "kimi-code",
            "meta",
            "minimax",
            "mistral",
            "moonshot",
            "ollama",
            "opencode-go",
            "openrouter",
            "poolside",
            "qwen-token-plan",
            "xai",
        ];
        for id in ids {
            let path = logo(id).expect("a logo");
            assert!(asset(path).is_some(), "{id}'s {path} is bundled");
        }
        assert!(asset(APP_ICON).is_some());
    }
}
