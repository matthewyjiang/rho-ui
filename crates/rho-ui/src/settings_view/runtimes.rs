//! The agents a machine offers, from the same discovery and sign-in state as setup.
mod account;
mod defaults;
pub(super) use defaults::Detail;

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    setting::{SettingField, SettingItem},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::{
    div, rems, App, Context, Entity, FontWeight, ParentElement as _, SharedString, StyleRefinement,
    Styled as _, Subscription, WeakEntity,
};
use rho_ui_core::{Runtime, RuntimeSignInState};

use super::{
    space, status_mark, unreachable_section, Destination, Mark, Section, SettingsView, Tab,
    CONTROL_REMS,
};
use crate::{
    agent_sign_in,
    machines::MachineId,
    onboarding::{
        machine::{Agent, KnownSignIn, Presence},
        Onboarding,
    },
    session_settings::{runtime_id, Attempt, InstallChanged, RuntimeInstalls},
    window_fit::Room,
};

const INTRO: &str = "A runtime is the agent that does the work in a session.";
const RHO: &str = "Our own agent, built in Rust and the best place to start.";
const FEATURES: [&str; 4] = [
    "Codemode runs many tools in one script and sends less to the model",
    "Low memory footprint, with nothing else to install",
    "Use models from any provider and switch anytime in a session",
    "Everything in Rho works: rewind, fork, hooks, context and compaction",
];
const OTHERS: &str = "Useful if you have a plan tied to their app and account. They still get most of Rho's tools, though some Rho features aren't available.";
const LINK: &str = "Looking for Claude Code or Antigravity? Open Runtimes";

pub(super) struct Runtimes {
    onboarding: Entity<Onboarding>,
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
            if matches!(self.detail, Some(super::Detail::Runtime(_))) {
                self.detail = None;
            }
            return Destination::new().group(status);
        }
        let agents = self
            .runtimes
            .onboarding
            .read(cx)
            .runtime_agents(&machine, cx);
        let agents = agents.unwrap_or_default();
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
        if let Some(super::Detail::Runtime(selected)) = &self.detail {
            if let Some(agent) = agents
                .iter()
                .find(|agent| agent.runtime == selected.runtime)
            {
                let page = self.runtime_detail(&machine, agent, cx);
                let daemon = self.rho_settings(cx).daemon(&machine);
                if let (Some(super::Detail::Runtime(detail)), Some(daemon)) =
                    (&mut self.detail, daemon)
                {
                    return page.groups(detail.defaults(agent, daemon, cx));
                }
                return page;
            }
            self.detail = None;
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
        let company = agent.company.as_ref().map_or_else(
            || {
                match runtime {
                    Runtime::ClaudeCode => "By Anthropic",
                    Runtime::Antigravity => "By Google",
                    Runtime::Devin => "By Cognition",
                    Runtime::Kiro => "By AWS",
                    Runtime::Rho => unreachable!("built in"),
                }
                .to_owned()
            },
            |company| format!("By {company}"),
        );
        let name: SharedString = agent.name.clone().into();
        let signs_in = self.providers.auths.read(cx).signs_in(machine, runtime);
        let (status, mark, action) = match &agent.presence {
            Presence::Missing { .. } => ("Not installed", Mark::Off, Some("Install…")),
            Presence::Unusable(why) => {
                return super::nothing(runtime.name()).description(why.clone())
            }
            Presence::Found if agent.sign_in == KnownSignIn::Said(RuntimeSignInState::SignedIn) => {
                (
                    "Signed in",
                    Mark::Good,
                    (agent.defaults || agent.account).then_some("Configure…"),
                )
            }
            Presence::Found => match agent.needs_sign_in() {
                Some(why) => (why, Mark::Off, signs_in.then_some("Sign in…")),
                None => (
                    "Installed",
                    Mark::Off,
                    (signs_in || agent.defaults).then_some("Configure…"),
                ),
            },
        };
        let view = cx.weak_entity();
        let mut keywords = vec![name.clone(), company.clone().into(), status.into()];
        keywords.extend(action.map(SharedString::from));
        if agent.defaults {
            keywords.extend(["New sessions".into(), "Model".into()]);
        }
        SettingItem::render(move |options, window, cx| {
            let view = view.clone();
            let id = runtime_id(runtime);
            let label = v_flex().min_w_0().child(name.clone()).child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(company.clone()),
            );
            let state = status_mark(
                format!("runtime-status-{id}").into(),
                status,
                mark,
                status,
                cx,
            );
            let button = action.map(|label| {
                Button::new(format!("runtime-open-{id}"))
                    .outline()
                    .with_size(options.size())
                    .label(label)
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.choose(Tab::Runtimes, window, cx);
                            this.detail = Some(super::Detail::Runtime(Detail::new(runtime)));
                        });
                    })
            });
            let row = h_flex()
                .w_full()
                .text_sm()
                .justify_between()
                .gap(space::GROUP);
            match Room::of(window) {
                Room::Sides => row.child(label).child(
                    h_flex()
                        .w(rems(CONTROL_REMS))
                        .justify_between()
                        .child(state)
                        .children(button),
                ),
                Room::Page => row
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .justify_between()
                            .gap_x(space::SIBLING)
                            .child(label)
                            .child(state),
                    )
                    .children(button),
            }
        })
        .keywords(keywords)
    }

    fn runtime_detail(&self, machine: &MachineId, agent: &Agent, cx: &App) -> Destination {
        let runtime = agent.runtime;
        if agent.account && agent.presence == Presence::Found {
            if let Some(account) = self.runtime_account(machine, agent, cx) {
                return Destination::new().group(Section::new().item(account));
            }
        }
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
                    h_flex().w_full().justify_end().child(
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
                            }),
                    )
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
            Presence::Found if agent.defaults && !auths.read(cx).signs_in(&machine, runtime) => {
                return Destination::new()
            }
            Presence::Found if !auths.read(cx).signs_in(&machine, runtime) => {
                super::nothing("Installed")
            }
            Presence::Found => {
                let description = match auths.read(cx).agent_status(&machine, runtime) {
                    Some(crate::auths::agents::Status::Expired(account)) if agent.account => {
                        Some(format!("{account} · Expired"))
                    }
                    _ => agent.needs_sign_in().map(str::to_owned),
                };
                let field = SettingField::<SharedString>::render(move |options, _, _| {
                    let (auths, machine) = (auths.clone(), machine.clone());
                    h_flex().w_full().justify_end().child(
                        Button::new(format!("runtime-login-{id}"))
                            .outline()
                            .with_size(options.size())
                            .label("Sign in…")
                            .on_click(move |_, window, cx| {
                                agent_sign_in::open(&auths, &machine, runtime, window, cx);
                            }),
                    )
                });
                super::described(SettingItem::new("Account", field), description)
            }
        };
        Destination::new().group(Section::new().item(item))
    }
}

fn built_in(view: WeakEntity<SettingsView>) -> Section {
    let item = SettingItem::render(move |options, _, cx| {
        let view = view.clone();
        let muted = cx.theme().muted_foreground;
        GroupBox::new()
            .id("runtime-rho")
            .outline()
            .text_sm()
            .gap_4()
            .title(div().text_color(muted).child(INTRO))
            .content_style(
                StyleRefinement::default()
                    .gap(space::SIBLING)
                    .bg(cx.theme().tokens.group_box),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .gap(space::SIBLING)
                    .child(
                        h_flex()
                            .gap(space::SIBLING)
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Rho"),
                            )
                            .child(div().text_color(cx.theme().success).child("Built in")),
                    )
                    .child(
                        Button::new("runtime-choose-models")
                            .ml_auto()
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
