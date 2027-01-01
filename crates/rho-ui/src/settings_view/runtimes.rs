//! The agents a machine offers, from the same discovery and sign-in state as setup.
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{SettingField, SettingItem},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::{
    div, rems, App, Context, Entity, ParentElement as _, SharedString, Styled as _, Subscription,
    WeakEntity,
};
use rho_ui_core::{Runtime, RuntimeSignInState};

use super::{
    space, status_mark, unreachable_section, Destination, Mark, Section, SettingsView, Tab,
    CONTROL_REMS,
};
use crate::{
    agent_sign_in, experimental,
    machines::MachineId,
    onboarding::{
        machine::{Agent, KnownSignIn, Presence},
        Onboarding,
    },
    previews,
    session_settings::{runtime_id, Attempt, InstallChanged, RuntimeInstalls},
};

const INTRO: &str = "A runtime is the agent that does the work in a session.";
const RHO: &str = "Our own agent, and the best place to start.";
const FEATURES: [&str; 3] = [
    "Works with models from any provider, and you can switch anytime",
    "Everything in Rho works: rewind, fork, hooks, context and compaction",
    "Nothing else to install",
];
const OTHERS: &str = "Useful if you have a plan that only works in their app. They use that app and your account, so some Rho features aren't available.";
const LINK: &str = "Looking for Claude Code or Antigravity? Open Runtimes";

pub(super) struct Runtimes {
    onboarding: Entity<Onboarding>,
    pub(super) detail: Option<Runtime>,
    _subscriptions: [Subscription; 2],
}

impl Runtimes {
    pub(super) fn new(onboarding: Entity<Onboarding>, cx: &mut Context<'_, SettingsView>) -> Self {
        let installs = RuntimeInstalls::shared(cx);
        let subscriptions = [
            cx.observe(&onboarding, |_, _, cx| cx.notify()),
            cx.subscribe(&installs, |_, _, _: &InstallChanged, cx| cx.notify()),
        ];
        Self {
            onboarding,
            detail: None,
            _subscriptions: subscriptions,
        }
    }
}

impl SettingsView {
    pub(super) fn runtimes_link(cx: &Context<'_, Self>) -> Section {
        let view = cx.weak_entity();
        Section::new().item(
            SettingItem::render(move |_, _, cx| {
                let view = view.clone();
                h_flex()
                    .flex_wrap()
                    .gap(space::PART)
                    .text_sm()
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child("Looking for Claude Code or Antigravity?"),
                    )
                    .child(
                        Button::new("open-runtimes")
                            .link()
                            .label("Open Runtimes")
                            .on_click(move |_, window, cx| {
                                let _ = view
                                    .update(cx, |this, cx| this.choose(Tab::Runtimes, window, cx));
                            }),
                    )
            })
            .keywords([LINK]),
        )
    }

    pub(super) fn runtimes_page(&mut self, cx: &mut Context<'_, Self>) -> Destination {
        let machine = self.machine(cx);
        if let Some(status) = unreachable_section(self.machine_list.read(cx), &machine) {
            self.runtimes.detail = None;
            return Destination::new().group(status);
        }
        let agents = self
            .runtimes
            .onboarding
            .read(cx)
            .runtime_agents(&machine, cx);
        let mut agents = agents.unwrap_or_default();
        agents.retain(|agent| experimental::offers(agent.runtime, cx));
        agents.sort_by_key(|agent| match agent.runtime {
            Runtime::Rho | Runtime::ClaudeCode => 0,
            Runtime::Antigravity => 1,
            Runtime::Devin => 2,
            Runtime::Kiro => 3,
        });
        if Tab::selected(&self.panel, cx) == Tab::Runtimes {
            let auths = &self.providers.auths;
            let unchecked = agents
                .iter()
                .filter(|agent| {
                    agent.presence == Presence::Found
                        && auths
                            .read(cx)
                            .agent_state(&machine, agent.runtime)
                            .is_none()
                })
                .map(|agent| agent.runtime)
                .collect::<Vec<_>>();
            if !unchecked.is_empty() {
                auths.update(cx, |state, cx| state.check_listed(&machine, unchecked, cx));
            }
        }
        if let Some(selected) = self.runtimes.detail {
            if let Some(agent) = agents.iter().find(|agent| agent.runtime == selected) {
                return self.runtime_detail(&machine, agent, cx);
            }
            self.runtimes.detail = None;
        }
        let mut page = Destination::new().group(built_in(cx.weak_entity()));
        if !agents.is_empty() {
            let rows = agents
                .iter()
                .map(|agent| self.agent_row(agent, &machine, cx));
            let intro = SettingItem::render(|_, _, cx| {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(OTHERS)
            })
            .keywords([OTHERS]);
            page = page.group(
                Section::named("Agents from other companies")
                    .item(intro)
                    .items(rows),
            );
        }
        page
    }

    fn agent_row(&self, agent: &Agent, machine: &MachineId, cx: &Context<'_, Self>) -> SettingItem {
        let runtime = agent.runtime;
        let company = match runtime {
            Runtime::ClaudeCode => "By Anthropic",
            Runtime::Antigravity => "By Google",
            Runtime::Devin => "By Cognition",
            Runtime::Kiro => "By AWS",
            Runtime::Rho => unreachable!("built in"),
        };
        let signs_in = self.providers.auths.read(cx).signs_in(machine, runtime);
        let (status, action) = match &agent.presence {
            Presence::Missing { .. } => (Some(("Not installed", Mark::Off)), Some("Install…")),
            Presence::Unusable(why) => {
                return super::nothing(previews::label(runtime, cx)).description(why.clone())
            }
            Presence::Found if agent.sign_in == KnownSignIn::Said(RuntimeSignInState::SignedIn) => {
                (Some(("Signed in", Mark::Good)), None)
            }
            Presence::Found => (
                agent.needs_sign_in().map(|why| (why, Mark::Off)),
                signs_in.then_some(if agent.needs_sign_in().is_some() {
                    "Sign in…"
                } else {
                    "Configure…"
                }),
            ),
        };
        let view = cx.weak_entity();
        let field = SettingField::<SharedString>::render(move |options, _, cx| {
            let view = view.clone();
            let id = runtime_id(runtime);
            h_flex()
                .w(rems(CONTROL_REMS))
                .max_w_full()
                .justify_between()
                .gap(space::PART)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .children(status.map(|(text, mark)| {
                            status_mark(format!("runtime-status-{id}").into(), text, mark, text, cx)
                        })),
                )
                .children(action.map(|label| {
                    Button::new(format!("runtime-open-{id}"))
                        .outline()
                        .with_size(options.size())
                        .label(label)
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.choose(Tab::Runtimes, window, cx);
                                this.runtimes.detail = Some(runtime);
                            });
                        })
                }))
        });
        SettingItem::new(previews::label(runtime, cx), field)
            .description(company)
            .keywords(action.into_iter().chain(status.map(|(text, _)| text)))
    }

    fn runtime_detail(&self, machine: &MachineId, agent: &Agent, cx: &App) -> Destination {
        let runtime = agent.runtime;
        let id = runtime_id(runtime);
        let auths = self.providers.auths.clone();
        let machine = machine.clone();
        let item = match &agent.presence {
            Presence::Missing { attempt, .. } => {
                let label = Attempt::says(attempt.as_ref(), runtime.name());
                let running = matches!(attempt, Some(Attempt::Running));
                let failure = match attempt {
                    Some(Attempt::Failed(error)) => Some(error.why.to_string()),
                    _ => None,
                };
                let daemon = self.rho_settings(cx).daemon(&machine);
                let field = SettingField::<SharedString>::render(move |options, _, _| {
                    let daemon = daemon.clone();
                    Button::new(format!("runtime-install-{id}"))
                        .outline()
                        .with_size(options.size())
                        .label(label.clone())
                        .loading(running)
                        .disabled(running || daemon.is_none())
                        .on_click(move |_, _, cx| {
                            if let Some(daemon) = &daemon {
                                RuntimeInstalls::shared(cx).update(cx, |installs, cx| {
                                    installs.start(runtime, daemon.clone(), cx);
                                });
                            }
                        })
                });
                super::described(SettingItem::new("Not installed", field), failure)
            }
            Presence::Unusable(why) => super::nothing(why.clone()),
            Presence::Found if agent.sign_in == KnownSignIn::Said(RuntimeSignInState::SignedIn) => {
                SettingItem::new(
                    "Account",
                    super::status_field(
                        format!("runtime-status-{id}"),
                        "Signed in",
                        Mark::Good,
                        "Signed in",
                    ),
                )
            }
            Presence::Found => {
                let field = SettingField::<SharedString>::render(move |options, _, _| {
                    let (auths, machine) = (auths.clone(), machine.clone());
                    Button::new(format!("runtime-login-{id}"))
                        .outline()
                        .with_size(options.size())
                        .label("Sign in…")
                        .on_click(move |_, window, cx| {
                            agent_sign_in::open(&auths, &machine, runtime, window, cx)
                        })
                });
                super::described(
                    SettingItem::new("Account", field),
                    agent.needs_sign_in().map(str::to_owned),
                )
            }
        };
        Destination::new().group(Section::new().item(item))
    }
}

fn built_in(view: WeakEntity<SettingsView>) -> Section {
    let item = SettingItem::render(move |options, _, cx| {
        let view = view.clone();
        let muted = cx.theme().muted_foreground;
        v_flex()
            .w_full()
            .gap(space::SIBLING)
            .text_sm()
            .child(div().text_color(muted).child(INTRO))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .gap(space::SIBLING)
                    .child(
                        h_flex()
                            .gap(space::SIBLING)
                            .child("Rho")
                            .child(div().text_color(cx.theme().success).child("Built in")),
                    )
                    .child(
                        Button::new("runtime-choose-models")
                            .outline()
                            .with_size(options.size())
                            .label("Choose models…")
                            .on_click(move |_, window, cx| {
                                let _ = view
                                    .update(cx, |this, cx| this.choose(Tab::Defaults, window, cx));
                            }),
                    ),
            )
            .child(RHO)
            .children(FEATURES.map(|text| {
                h_flex()
                    .items_start()
                    .gap(space::SIBLING)
                    .text_color(muted)
                    .child("•")
                    .child(div().flex_1().min_w_0().child(text))
            }))
    })
    .keywords(
        [INTRO, RHO, "Built in", "Choose models", "Rho"]
            .into_iter()
            .chain(FEATURES),
    );
    Section::new().item(item)
}
