//! The onboarding's screens: one per [`Step`], large type on an empty
//! page, a Back at the top left where the step has one, and the journey's
//! progress dots at the bottom. A step's list scrolls in what the window
//! leaves it, between the title and the step's buttons; in a window too
//! short for that, the provider step scrolls whole, and an agent's sign-in
//! in any it doesn't fit. They draw the step and send the user's events to
//! [`Onboarding`]; they decide nothing.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    form::Field,
    h_flex,
    input::{Input, InputGroup, InputState},
    radio::Radio,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, svg, AnyElement, App, ClickEvent, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use std::rc::Rc;

use rho_ui_core::{provider_mark, AuthKind, Mark as Logo, ModelRef, PermissionMode, Runtime};

use super::machine::{
    Agent, Connect, ConnectFailed, Event, Install, Login, Method, MethodKind, Picked, Presence,
    Provider, Save, Scope, SignIn, Step,
};
use super::{Choice, Listing, Onboarding};
mod recovery;
use crate::bedrock_form;
use crate::design::space;
use crate::logos;
use crate::machines::{self, DaemonAction, MachineId};
use crate::segmented;
use crate::session_settings::{failure_buttons, runtime_id, Attempt};
use crate::sign_in::{browser_elsewhere, prompt_details};

/// The column every step's content sits in.
const COLUMN: gpui_kit::Rems = gpui_kit::Rems(28.);

/// The window height under which the provider step scrolls whole: its title,
/// machine chip, buttons and dots take up to 25.5rem, with the title on two
/// lines, and a row 4.4rem. The smallest window is 30rem tall unscaled.
const SHORT: gpui_kit::Rems = gpui_kit::Rems(30.);

/// `machine`'s onboarding, filling its parent; nothing once it has none.
/// `chip` names a remote machine above the step.
pub(crate) fn render(
    onboarding: &Entity<Onboarding>,
    machine: &MachineId,
    chip: Option<SharedString>,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    let state = onboarding.read(cx);
    let journey = state.journey(machine)?;
    let step = journey.step().clone();
    let dots = journey.path().dots(&step);
    let ui = Ui {
        form: state.key(machine)?.entity_id(),
        onboarding: onboarding.clone(),
        machine: machine.clone(),
    };
    let back = state.moves(machine, &Event::Back, cx);
    let centered = matches!(step, Step::Welcome | Step::Install(_) | Step::Ready { .. });
    let short = step.chooses_store()
        || matches!(step, Step::Provider { .. } | Step::AgentSignIn(_))
            && window.viewport_size().height < SHORT.to_pixels(window.rem_size());
    let body = match &step {
        Step::Welcome => ui.welcome(cx),
        Step::Restoring { .. } => pending(None, cx),
        Step::Install(install) => ui.install(install, cx),
        Step::Provider {
            more,
            picked,
            asked,
        } => ui.providers(*more, picked.as_ref(), *asked, cx),
        Step::AgentSignIn(runtime) => ui.agent_sign_in(*runtime, cx),
        Step::SignIn {
            provider,
            method,
            state,
            entry: _,
        } => ui.sign_in(provider, method, state, cx),
        Step::Model {
            scope,
            picked,
            save,
        } => ui.models(scope, picked.as_ref(), save, cx),
        Step::Ready { model } => ui.ready(model, cx),
    };
    let column = v_flex()
        .w_full()
        .max_w(COLUMN)
        .min_h_0()
        .gap(rems(1.25))
        .when(centered, gpui_kit::Styled::items_center)
        .when_some(chip, |this, chip| this.child(machine_chip(chip, cx)))
        .child(body);
    // An agent's sign-in can overflow a window taller than `SHORT` too.
    let column = if short || matches!(step, Step::AgentSignIn(_)) {
        column
            .overflow_y_scrollbar()
            .id(SharedString::from(format!("onboarding-short-{machine}")))
            .into_any_element()
    } else {
        column.into_any_element()
    };
    let theme = cx.theme();
    Some(
        // The step takes what the dots leave it, so a list's rows scroll
        // above them.
        v_flex()
            .id("onboarding")
            .test_support()
            .relative()
            .size_full()
            .bg(theme.background)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .when(centered, gpui_kit::Styled::justify_center)
                    .when(!centered, |this| {
                        this.pt(rems(if short { 3.5 } else { 6. }))
                    })
                    .px(rems(2.))
                    .child(column),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .justify_center()
                    .pt(rems(1.25))
                    .pb(rems(1.75))
                    .child(progress(dots, cx)),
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
            .into_any_element(),
    )
}

/// A sign-in form's state: open, with why the last try failed, if it
/// did, and whether its address was to blame, or busy while what it took
/// is on its way.
#[derive(Clone, Copy)]
enum Form<'a> {
    Open(Option<&'a str>),
    AddressRefused(&'a str),
    Busy,
}

impl<'a> Form<'a> {
    fn failed(self) -> Option<&'a str> {
        match self {
            Self::Open(failed) => failed,
            Self::AddressRefused(why) => Some(why),
            Self::Busy => None,
        }
    }
}

/// What a pick of a row does.
type Pick = Rc<dyn Fn(&mut Window, &mut App)>;

/// What each control of one machine's step sends to.
struct Ui {
    form: gpui_kit::EntityId,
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
        let dispatch = self.dispatch();
        Rc::new(move |window, cx| dispatch(event.clone(), window, cx))
    }

    fn dispatch(&self) -> impl Fn(Event, &mut Window, &mut App) + 'static {
        let (onboarding, machine, form) =
            (self.onboarding.clone(), self.machine.clone(), self.form);
        move |event, window, cx| {
            onboarding.update(cx, |onboarding, cx| {
                if onboarding
                    .key(&machine)
                    .is_some_and(|key| key.entity_id() == form)
                {
                    onboarding.send(&machine, event, window, cx);
                }
            });
        }
    }

    /// The step's primary button, enabled while it moves the journey.
    fn primary(&self, label: impl Into<SharedString>, cx: &App) -> Button {
        Button::new("onboarding-continue")
            .primary()
            .label(label)
            .disabled(!self.moves_on(cx))
            .on_click(self.on(Event::Continue))
    }

    /// Whether the step takes [`Event::Continue`] now.
    fn moves_on(&self, cx: &App) -> bool {
        self.onboarding
            .read(cx)
            .moves(&self.machine, &Event::Continue, cx)
    }

    fn welcome(&self, cx: &App) -> AnyElement {
        v_flex()
            .items_center()
            .gap(rems(1.5))
            .child(crate::brand::icon(rems(4.5), cx))
            .child(heading("Welcome to Rho"))
            .child(
                self.or_unreachable(
                    self.primary("Get started", cx)
                        .child(Icon::new(Lucide::ArrowRight).small()),
                    cx,
                ),
            )
            .into_any_element()
    }

    /// `primary`, unless the machine's daemon doesn't answer though rho is
    /// there: then why, and what connects it again.
    fn or_unreachable(&self, primary: Button, cx: &App) -> AnyElement {
        let onboarding = self.onboarding.read(cx);
        let Some((why, action)) = onboarding.unreachable(&self.machine, cx) else {
            return primary.into_any_element();
        };
        let machines = onboarding.machines.clone();
        let (connect, _) = machines.read(cx).connect_label(&self.machine);
        v_flex()
            .items_center()
            .gap(rems(1.25))
            .child(problem(why, cx))
            .when_some(action, |this, action| {
                let label = match action {
                    DaemonAction::Restart(_) => "Restart Rho…",
                    _ => connect,
                };
                this.child(
                    Button::new("onboarding-retry")
                        .primary()
                        .label(label)
                        .on_click(move |_, _, cx| machines::ask(&machines, action.clone(), cx)),
                )
            })
            .into_any_element()
    }

    fn install(&self, install: &Install, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let installs = self.onboarding.read(cx).installs.read(cx);
        let step = v_flex().items_center().gap(rems(1.25));
        let step = match install {
            Install::Offered | Install::Running => {
                let running = matches!(install, Install::Running);
                let label = if running { "Installing…" } else { "Install" };
                step.child(heading("Install Rho"))
                    .when_some(installs.install_dir(&self.machine, cx), |this, dir| {
                        this.child(
                            h_flex()
                                .gap(rems(0.25))
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("Installs to")
                                .child(
                                    div().font_family(theme.mono_font_family.clone()).child(dir),
                                ),
                        )
                    })
                    .child(
                        self.or_unreachable(self.primary(label, cx).when(running, busy_button), cx),
                    )
            }
            Install::Installed => {
                let title = installs.installed(&self.machine).map_or_else(
                    || "Rho is installed".to_owned(),
                    |version| format!("Rho {version} is installed"),
                );
                // A check in a tinted circle; Kit has no such mark.
                step.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(rems(3.))
                        .rounded_full()
                        .bg(theme.green.opacity(0.15))
                        .child(Icon::new(Lucide::Check).text_color(theme.green)),
                )
                .child(heading(title))
                .child(self.or_unreachable(self.primary("Continue", cx), cx))
            }
            Install::Failed(output) => step
                .child(heading("Couldn't install Rho"))
                .child(
                    div()
                        .id("onboarding-problem")
                        .test_support()
                        .w_full()
                        .child(
                            Alert::error(
                                "onboarding-install-output",
                                SharedString::from(output.clone()),
                            )
                            .small(),
                        ),
                )
                .child(self.primary("Retry", cx)),
        };
        step.into_any_element()
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "`more` and `asked` are the step's own fields, drawn as they are"
    )]
    fn providers(&self, more: bool, picked: Option<&Picked>, asked: bool, cx: &App) -> AnyElement {
        let onboarding = self.onboarding.read(cx);
        let facts = onboarding.facts(&self.machine, cx);
        let agent = match picked {
            Some(Picked::Agent(runtime)) => facts.agents().iter().find(|a| a.runtime == *runtime),
            Some(Picked::Provider(_)) | None => None,
        };
        // Why the one picked didn't install goes under its row, where it
        // scrolls with the list: it takes no room from the buttons.
        let mut agents: Vec<AnyElement> = Vec::new();
        for listed in facts.agents() {
            agents.push(self.agent_row(listed, facts.mode, picked, cx));
            if agent == Some(listed) {
                agents.extend(install_failed(listed, cx));
            }
        }
        let title = if agents.is_empty() {
            "Choose a provider"
        } else {
            "Choose an agent or provider"
        };
        // With no provider listed, what stands in for them.
        let (choices, notice, retry) = match onboarding.providers(&self.machine, cx) {
            Listing::Ready(choices) if choices.is_empty() => {
                let none = "Rho has no provider to sign in to.".into();
                (choices, Some(pending(Some(none), cx)), None)
            }
            Listing::Ready(choices) => (choices, None, None),
            Listing::Reading => (Vec::new(), Some(pending(None, cx)), None),
            Listing::Failed(why) => {
                let notice = pending(Some(why), cx);
                (
                    Vec::new(),
                    Some(notice),
                    Some(self.read_providers_again(cx)),
                )
            }
        };
        let notice = match notice {
            Some(notice) if agents.is_empty() => return unlisted(title, notice, retry),
            notice => notice,
        };
        let others = choices.iter().any(|choice| !choice.popular);
        let rows = choices
            .into_iter()
            .filter(|choice| more || choice.popular)
            .enumerate()
            .map(|(ix, Choice { provider, .. })| {
                let mark = match picked {
                    Some(Picked::Provider(picked)) if *picked == provider => Mark::Picked,
                    _ => Mark::Unpicked,
                };
                let subtitle = methods_line(&provider);
                let logo = logo_tile(provider_mark(&provider.id, &[]), &provider.name, cx);
                let event = Event::PickProvider(provider.clone());
                option_row(
                    SharedString::from(format!("onboarding-provider-{ix}")),
                    mark,
                    named(logo, provider.name, subtitle, cx),
                    self.send(event),
                    cx,
                )
            });
        list_step(
            title,
            "onboarding-providers",
            &self.machine,
            agents.into_iter().chain(rows),
        )
        .children(notice)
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
        .child(
            actions()
                .children(retry.map(Button::outline))
                .children(agent.and_then(|agent| self.anyway(agent)))
                .child(self.proceed(agent, cx).when(asked, busy_button)),
        )
        .into_any_element()
    }

    /// The provider step's primary button, for the `agent` picked, if one
    /// is: installs it where it is missing.
    fn proceed(&self, agent: Option<&Agent>, cx: &App) -> Button {
        let Some(agent) = agent else {
            return self.primary("Continue", cx);
        };
        let name = agent.runtime.name();
        match &agent.presence {
            Presence::Missing { attempt, .. } => {
                let running = matches!(attempt, Some(Attempt::Running));
                self.primary(Attempt::says(attempt.as_ref(), name), cx)
                    .when(running, busy_button)
            }
            Presence::Found if agent.needs_sign_in().is_some() => {
                self.primary(format!("Sign in to {name}"), cx)
            }
            Presence::Found | Presence::Unusable(_) => {
                self.primary(format!("Continue with {name}"), cx)
            }
        }
    }

    /// Goes on with `agent`, there but said not to be signed in, as that
    /// can be wrong.
    fn anyway(&self, agent: &Agent) -> Option<Button> {
        (agent.presence == Presence::Found && agent.needs_sign_in().is_some()).then(|| {
            Button::new("onboarding-anyway")
                .ghost()
                .label("Continue anyway")
                .on_click(self.on(Event::ContinueAnyway))
        })
    }

    /// Signing `runtime`'s agent in.
    fn agent_sign_in(&self, runtime: Runtime, cx: &App) -> AnyElement {
        let sign_in = self.onboarding.read(cx).agent_sign_in(&self.machine);
        v_flex()
            .gap(rems(1.25))
            .child(heading(format!("Sign in to {}", runtime.name())))
            .children(sign_in.cloned())
            .into_any_element()
    }

    /// Reads the providers again, after a list that failed.
    fn read_providers_again(&self, cx: &App) -> Button {
        let (auths, machine) = (self.onboarding.read(cx).auths.clone(), self.machine.clone());
        retry_list().on_click(move |_, _, cx| {
            auths.update(cx, |auths, cx| {
                auths.read_providers(&machine, cx);
                // What fails one read, as a broken config, fails both.
                auths.refresh(&machine, cx);
            });
        })
    }

    /// The row of an agent, which can't be picked where it can't run or new
    /// sessions open in a `mode` it doesn't take.
    fn agent_row(
        &self,
        agent: &Agent,
        mode: Option<PermissionMode>,
        picked: Option<&Picked>,
        cx: &App,
    ) -> AnyElement {
        let runtime = agent.runtime;
        let mark = match picked {
            _ if !agent.is_pickable(mode) => Mark::Blocked,
            Some(Picked::Agent(picked)) if *picked == runtime => Mark::Picked,
            _ => Mark::Unpicked,
        };
        option_row(
            SharedString::from(format!("onboarding-agent-{}", runtime_id(runtime))),
            mark,
            named(
                div()
                    .when(mark == Mark::Blocked, |this| this.opacity(0.5))
                    .child(logo_tile(runtime.mark(), runtime.name(), cx)),
                runtime.name(),
                div()
                    .when(
                        mark != Mark::Blocked && agent.needs_sign_in().is_some(),
                        |this| this.text_color(cx.theme().warning),
                    )
                    .child(agent_line(agent, mode)),
                cx,
            ),
            self.send(Event::PickAgent(runtime)),
            cx,
        )
    }

    /// The provider's ways to sign in, `method` picked; none
    /// for a provider with one.
    fn method_choice(&self, provider: &Provider, method: &Method) -> Option<impl IntoElement> {
        (provider.methods().count() > 1).then(|| {
            let dispatch = self.dispatch();
            segmented::choices(
                "onboarding-method",
                "Sign in with",
                (provider.methods()).map(|method| (method.clone(), method.label.clone())),
                method,
                move |method, window, cx| {
                    dispatch(Event::PickMethod(method.clone()), window, cx);
                },
            )
        })
    }

    fn sign_in(
        &self,
        provider: &Provider,
        method: &Method,
        state: &SignIn,
        cx: &App,
    ) -> AnyElement {
        let methods = self.method_choice(provider, method);
        let body = match state {
            SignIn::Store(failure) => return self.storage(*failure, cx),
            SignIn::Key { refused } => self.form(method, Form::Open(refused.as_deref()), cx),
            SignIn::Endpoint(Connect::Idle { failed }) => {
                let form = match failed {
                    Some(ConnectFailed::Address(why)) => Form::AddressRefused(why),
                    other => Form::Open(other.as_ref().map(ConnectFailed::why)),
                };
                self.form(method, form, cx)
            }
            SignIn::Saving | SignIn::Endpoint(Connect::Connecting) => {
                self.form(method, Form::Busy, cx)
            }
            SignIn::Login(Login::Idle { failed }) => v_flex()
                .gap(rems(1.25))
                .children(self.aws_boxes(method, AuthKind::Login, Form::Open(None), cx))
                .when_some(failed.clone(), |this, why| this.child(problem(why, cx)))
                .child(actions().child(if method.asks_region() {
                    // It needs no browser while the AWS CLI is signed in.
                    self.primary("Continue", cx)
                        .when(self.lacks_region(method, cx), |button| {
                            button.disabled(true)
                        })
                } else {
                    self.primary("Continue in browser", cx)
                        .child(Icon::new(Lucide::ArrowUpRight).small())
                }))
                .into_any_element(),
            SignIn::Login(Login::Starting) => waiting("Starting…", cx).into_any_element(),
            SignIn::Login(Login::Prompted(prompt)) => v_flex()
                .gap(rems(1.25))
                .child(prompt_details(
                    "onboarding",
                    browser_elsewhere(&self.machine, prompt),
                    prompt,
                    Size::Large,
                    cx,
                ))
                .child(waiting("Waiting for the browser…", cx))
                .into_any_element(),
        };
        let title = match method.kind {
            MethodKind::Endpoint { .. } => format!("Connect to {}", provider.name),
            MethodKind::Key | MethodKind::Login => format!("Sign in to {}", provider.name),
        };
        v_flex()
            .gap(rems(1.25))
            .child(heading(title))
            .children(methods)
            .child(body)
            .into_any_element()
    }

    /// The boxes for Bedrock's region, and the profile of an AWS login, if
    /// `method` is one of its ways to sign in.
    fn aws_boxes(&self, method: &Method, kind: AuthKind, form: Form<'_>, cx: &App) -> Vec<Field> {
        let aws = self.onboarding.read(cx).aws(&self.machine);
        let Some(aws) = aws.filter(|_| method.asks_region()) else {
            return Vec::new();
        };
        let boxes = aws.read(cx).boxes("onboarding", kind, Size::Large);
        boxes
            .into_iter()
            .map(|(input, name)| {
                bedrock_form::named(name, input.disabled(matches!(form, Form::Busy)))
            })
            .collect()
    }

    /// Whether `method` needs a region that isn't there.
    fn lacks_region(&self, method: &Method, cx: &App) -> bool {
        let aws = self.onboarding.read(cx).aws(&self.machine);
        method.asks_region()
            && aws.is_none_or(|aws| aws.read(cx).setup(AuthKind::Login, cx).is_none())
    }

    /// The boxes `method` takes, a server's address or a region and then a key, with
    /// why the last try failed under them, and Continue, busy while they
    /// are on their way.
    fn form(&self, method: &Method, form: Form<'_>, cx: &App) -> AnyElement {
        let busy = matches!(form, Form::Busy);
        let onboarding = self.onboarding.read(cx);
        let (Some(address), Some(key)) = (
            onboarding.address(&self.machine),
            onboarding.key(&self.machine),
        ) else {
            return gpui_kit::Empty.into_any_element();
        };
        let takes_address = matches!(method.kind, MethodKind::Endpoint { .. });
        let takes_key = method.takes_key();
        let blank = |input: &Entity<InputState>| input.read(cx).value().trim().is_empty();
        let empty = (takes_address && blank(address))
            || (takes_key && blank(key))
            || self.lacks_region(method, cx);
        v_flex()
            .gap(space::GROUP)
            .when(takes_address, |this| {
                // An address to blame takes Kit's invalid frame, which only
                // a group has.
                this.child(
                    InputGroup::new("onboarding-address-group")
                        .large()
                        .invalid(matches!(form, Form::AddressRefused(_)))
                        .disabled(busy)
                        .input(Input::new(address).id("onboarding-address")),
                )
            })
            .children(self.aws_boxes(method, AuthKind::ApiKey, form, cx))
            .when(takes_key, |this| {
                let key = Input::new(key)
                    .id("onboarding-key")
                    .large()
                    .mask_toggle()
                    .disabled(busy);
                // Named as the region above it is.
                if method.asks_region() {
                    this.child(bedrock_form::named("API key", key))
                } else {
                    this.child(key)
                }
            })
            .when_some(form.failed(), |this, why| {
                this.child(problem(why.to_owned(), cx))
            })
            .child(
                actions().child(
                    self.primary("Continue", cx)
                        .when(empty, |button| button.disabled(true))
                        .when(busy, busy_button),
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
        let title = "Choose a model";
        let models = match onboarding.models(&self.machine, scope, cx) {
            Listing::Ready(models) if models.is_empty() => {
                let none = "This provider lists no models.".into();
                return unlisted(title, pending(Some(none), cx), None);
            }
            Listing::Ready(models) => models,
            Listing::Reading => return unlisted(title, pending(None, cx), None),
            Listing::Failed(why) => {
                let retry = retry_list().on_click(self.on(Event::Continue));
                return unlisted(title, pending(Some(why), cx), Some(retry));
            }
        };
        let rows = models.into_iter().enumerate().map(|(ix, (model, label))| {
            let mark = if picked == Some(&model) {
                Mark::Picked
            } else {
                Mark::Unpicked
            };
            // The ID, unless it is the label, as a host's model's is.
            let id = (model.model() != label).then(|| SharedString::from(model.model().to_owned()));
            option_row(
                SharedString::from(format!("onboarding-model-{ix}")),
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
                    .when_some(id, |this, id| {
                        this.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(id),
                        )
                    }),
                self.send(Event::PickModel(model)),
                cx,
            )
        });
        list_step(title, "onboarding-models", &self.machine, rows)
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
            .child(crate::brand::icon(rems(3.75), cx))
            .child(heading("You're set"))
            .child(
                h_flex()
                    .id("onboarding-model")
                    .test_support()
                    .gap(space::SIBLING)
                    .text_color(cx.theme().muted_foreground)
                    .when_some(provider_mark(model.provider(), &[]), |this, mark| {
                        this.child(
                            svg()
                                .path(logos::path(mark))
                                .size(rems(1.))
                                .text_color(cx.theme().foreground),
                        )
                    })
                    .child(SharedString::from(label)),
            )
            .child(self.primary("Done", cx))
            .when(self.machine.is_local(), |this| {
                let (onboarding, machine) = (self.onboarding.clone(), self.machine.clone());
                this.child(
                    Button::new("onboarding-add-machine")
                        .ghost()
                        .label("Add machine")
                        .disabled(!self.moves_on(cx))
                        .on_click(move |_, window, cx| {
                            onboarding.update(cx, |onboarding, cx| {
                                onboarding.finish_and_add_machine(&machine, window, cx);
                            });
                        }),
                )
            })
            .into_any_element()
    }
}

/// Asks again for a list that failed.
fn retry_list() -> Button {
    Button::new("onboarding-retry").label("Retry")
}

/// A step with nothing to list: the [`pending`] `notice` why, and `retry`
/// where asking again can help.
fn unlisted(title: &'static str, notice: AnyElement, retry: Option<Button>) -> AnyElement {
    v_flex()
        .gap(rems(1.25))
        .child(heading(title))
        .child(notice)
        .children(retry.map(|retry| actions().child(retry.primary())))
        .into_any_element()
}

/// What stands in for a list the daemon hasn't given: a spinner while it
/// reads, else why it couldn't.
fn pending(failed: Option<SharedString>, cx: &App) -> AnyElement {
    match failed {
        Some(why) => problem(why.to_string(), cx).into_any_element(),
        None => waiting("Loading…", cx).into_any_element(),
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

/// Where installing `agent` failed: why, the command that does it by hand,
/// and what the installer printed, which opens over the step: it can be long.
fn install_failed(agent: &Agent, cx: &App) -> Option<AnyElement> {
    let Presence::Missing {
        command,
        attempt: Some(Attempt::Failed(failure)),
    } = &agent.presence
    else {
        return None;
    };
    let step = v_flex()
        .flex_shrink_0()
        .gap(space::SIBLING)
        .child(problem(failure.why.to_string(), cx))
        .child(failure_buttons(
            "onboarding",
            &command.clone().into(),
            failure,
        ))
        .into_any_element();
    Some(step)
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

/// What a person should know of `agent` before picking it: only what the
/// daemon says and where it signs in and runs, or that it needs signing in;
/// for one missing, how installing it goes. Where the session would open in
/// a `mode` it doesn't take, why it can't be picked.
fn agent_line(agent: &Agent, mode: Option<PermissionMode>) -> SharedString {
    let modes = agent.modes.as_deref().unwrap_or_default();
    let labels: Vec<&str> = modes.iter().map(|mode| mode.label()).collect();
    let named = match labels.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => labels.concat(),
    };
    if let (false, Some(mode)) = (agent.takes(mode), mode) {
        let mode = mode.label();
        return format!("Runs only in {named}; the session would open in {mode}").into();
    }
    match &agent.presence {
        Presence::Found => {
            if let Some(needs) = agent.needs_sign_in() {
                return needs.into();
            }
        }
        Presence::Missing { attempt, .. } => {
            return match attempt {
                None => "Not installed",
                Some(Attempt::Running) => "Installing…",
                Some(Attempt::Failed(_)) => "Couldn't install",
            }
            .into()
        }
        Presence::Unusable(why) => return why.clone().into(),
    }
    let devin = agent.runtime == Runtime::Devin;
    let facts = [
        agent.preview.then(|| "Preview".to_owned()),
        (!devin).then(|| "Uses its own sign-in".to_owned()),
        // One or two of rho's five modes is a limit worth knowing here.
        (1..=2)
            .contains(&modes.len())
            .then(|| format!("{named} only")),
        devin.then(|| "runs in Devin Cloud".to_owned()),
    ];
    let facts: Vec<String> = facts.into_iter().flatten().collect();
    facts.join(" · ").into()
}

/// A row's `logo`, `name` and the line under it.
fn named(
    logo: impl IntoElement,
    name: impl Into<SharedString>,
    subtitle: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    h_flex().gap(rems(0.75)).child(logo).child(
        v_flex()
            .min_w_0()
            .child(div().font_weight(FontWeight::MEDIUM).child(name.into()))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(subtitle),
            ),
    )
}

/// The `mark` of a provider or agent on a tile, or its initial where none
/// is bundled.
fn logo_tile(mark: Option<Logo>, name: &str, cx: &App) -> impl IntoElement {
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
    match mark {
        Some(mark) => tile.child(
            svg()
                .path(logos::path(mark))
                .size(rems(1.125))
                .text_color(theme.foreground),
        ),
        None => tile
            .font_weight(FontWeight::SEMIBOLD)
            .child(SharedString::from(
                name.chars().next().map_or_default(String::from),
            )),
    }
}

/// A step of `title` and its `rows`, which scroll in the height the title
/// and what the caller adds under them leave. It may shrink below its
/// content (`min_h_0`), as must every flex item around it, or the rows
/// push the buttons out of the window instead of scrolling. The rows keep
/// their scroll by `list` and its machine, so each machine's list has its
/// own.
fn list_step(
    title: &'static str,
    list: &'static str,
    machine: &MachineId,
    rows: impl IntoIterator<Item = AnyElement>,
) -> gpui_kit::Div {
    let id = SharedString::from(format!("{list}-{machine}"));
    v_flex()
        .min_h_0()
        .gap(rems(1.25))
        .child(heading(title))
        .child(
            v_flex()
                .gap(space::SIBLING)
                .children(rows)
                .overflow_y_scrollbar()
                .id(id),
        )
}

/// Whether a row is the one picked, or can't be.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Picked,
    Unpicked,
    Blocked,
}

/// One choice of a list, picked with a click anywhere on it. Kit has no
/// selectable card, so this frames its [`Radio`].
fn option_row(
    id: SharedString,
    mark: Mark,
    content: impl IntoElement,
    pick: Pick,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let checked = mark == Mark::Picked;
    let blocked = mark == Mark::Blocked;
    let row_pick = Rc::clone(&pick);
    let radio = SharedString::from(format!("{id}-radio"));
    h_flex()
        .id(id)
        .test_support()
        .gap(space::GROUP)
        .px(rems(0.875))
        .py(rems(0.625))
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(if checked { theme.ring } else { theme.border })
        .when(checked, |this| this.bg(theme.secondary))
        .when(!blocked, |this| {
            this.cursor_pointer()
                .on_click(move |_, window, cx| row_pick(window, cx))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(blocked, |this| this.text_color(theme.muted_foreground))
                .child(content),
        )
        .child(
            Radio::new(radio)
                .checked(checked)
                .disabled(blocked)
                .on_click(move |_, window, cx| pick(window, cx)),
        )
        .into_any_element()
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
