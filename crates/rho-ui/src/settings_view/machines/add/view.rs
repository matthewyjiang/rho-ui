//! The Connect step and its in-place recovery actions.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    clipboard::Clipboard,
    h_flex,
    input::Input,
    stepper::{Stepper, StepperItem},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
};
use rho_ui_core::{
    server::wire::{LinkedProblem, SshProblem},
    BridgeAddress, BridgePaste,
};

use super::super::{
    bridge::{note_trust, problem_note},
    rows::section,
};
use super::{read_paste, Action, AddFields, Adding, Extra, Note, Problem, SettingsView};
use crate::{code_spans, keys::in_page, machines, segmented, settings::Settings};

/// The machine a pairing string names, once read: its name, then its
/// bridge's address.
fn paired_line(
    name: &str,
    address: &BridgeAddress,
    foreground: gpui_kit::Hsla,
    muted: gpui_kit::Hsla,
) -> impl IntoElement {
    let spoken = if name.is_empty() {
        address.to_string()
    } else {
        format!("{name}, {address}")
    };
    h_flex()
        .id("new-machine-paired")
        .test_support()
        .aria_label(SharedString::from(spoken))
        .gap_1()
        .min_w_0()
        .text_sm()
        .child(Icon::new(Lucide::Globe).small().text_color(muted))
        .children((!name.is_empty()).then(|| {
            div()
                .flex_shrink_0()
                .max_w(rems(14.))
                .truncate()
                .text_color(foreground)
                .child(name.to_owned())
        }))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(muted)
                .child(address.to_string()),
        )
}

/// The option to add the machines the machine `fields` pair with, `name`,
/// is linked with, checked by default. How many there are isn't known
/// until the pairing gives this client a token there.
fn also_add(
    fields: &AddFields,
    name: &str,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> AnyElement {
    let label = if name.is_empty() {
        "Also add the machines it is linked with".to_owned()
    } else {
        format!("Also add the machines {name} is linked with")
    };
    let view = view.clone();
    Checkbox::new("new-machine-also-add")
        .disabled(fields.connecting.is_some())
        .checked(fields.also_add)
        .label(label)
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(
                    "Each of them makes its own key for Rho UI. You can remove any of them later.",
                ),
        )
        .on_click(move |_, _, cx| {
            let _ = view.update(cx, SettingsView::toggle_also_add);
        })
        .into_any_element()
}

impl SettingsView {
    pub(in crate::settings_view::machines) fn add_section(
        &self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        let fields = &self.machines.add;
        let busy = fields.connecting.is_some();
        let view = cx.entity().downgrade();
        let back = Button::new("machine-inspector-close")
            .ghost()
            .small()
            .icon(Lucide::ArrowLeft)
            .label("Add machine")
            .disabled(busy)
            .on_click(cx.listener(|this, _, _, cx| this.inspect(None, cx)));
        let choices = [
            (Adding::Ssh, "SSH", "add-machine-ssh"),
            (Adding::Pair, "Pairing code", "add-machine-bridge"),
        ];
        let reach = segmented::group(
            "add-machine-reach",
            "Connect",
            choices.map(|(kind, label, id)| {
                let pick = cx.listener(move |this, _, _, cx| this.add_over(kind, cx));
                segmented::item(
                    id,
                    label,
                    (kind, fields.adding),
                    (!busy).then_some(pick),
                    window,
                    cx,
                )
            }),
        );
        let advanced = Button::new("add-advanced")
            .small()
            .ghost()
            .label("Advanced")
            .disabled(busy)
            .on_click(cx.listener(|this, _, _, cx| {
                this.machines.add.toggle(Extra::Advanced);
                cx.notify();
            }));
        let address = Button::new("add-by-address")
            .small()
            .outline()
            .label("Add by address…")
            .disabled(busy)
            .on_click(cx.listener(|this, _, _, cx| this.add_over(Adding::Address, cx)));
        let choices = h_flex()
            .flex_wrap()
            .gap_2()
            .justify_between()
            .child(reach)
            // A page's server takes no address but a code's.
            .children((fields.adding != Adding::Address && !in_page(cx)).then_some(advanced));
        let host = fields.host.read(cx).value().trim().to_owned();
        let (mut body, note) = fields.form(&host, cx);
        if let Some(note) = &note {
            let color = if matches!(fields.problem, Some(Problem::Ssh(SshProblem::Trust(_)))) {
                cx.theme().foreground
            } else {
                cx.theme().danger
            };
            body = body
                .child(
                    div()
                        .id("new-machine-note")
                        .test_support()
                        .aria_label(code_spans::parse(&note.text).0)
                        .text_color(color)
                        .child(code_spans::line(&note.text, cx)),
                )
                .children(note_trust(
                    "new-machine-trust".into(),
                    Some(note),
                    &view,
                    Self::trust_for_add,
                ));
        }
        if matches!(fields.problem, Some(Problem::Ssh(SshProblem::Rejected))) {
            body = body
                .child(format!("Copy your key to {host}"))
                .child(command("copy-key", format!("ssh-copy-id {host}"), cx));
        }
        let action = fields.action(note.as_ref(), cx);
        v_flex()
            .gap_3()
            .w_full()
            .child(h_flex().child(back))
            .child(steps())
            .children(self.linked_sections(None, cx))
            .child(choices)
            .children(
                (fields.extra == Some(Extra::Advanced))
                    .then(|| h_flex().justify_end().child(address)),
            )
            .child(section("add-machine-form", None, [body.into_any_element()]))
            .child(action)
    }
}

impl AddFields {
    fn form(&self, host: &str, cx: &Context<'_, SettingsView>) -> (gpui_kit::Div, Option<Note>) {
        let fields = self;
        let view = cx.entity().downgrade();
        let busy = self.connecting.is_some();
        // Its server adds one machine at a time, by a code of its own.
        let on_server = in_page(cx);
        let mut body = v_flex().gap_2().text_sm();
        let mut note = fields.problem.as_ref().map(|problem| problem.note(host));
        if fields.adding == Adding::Ssh {
            body = body.child("Host").child(
                Input::new(&fields.host)
                    .id("new-machine-host")
                    .aria_label("Host")
                    .disabled(busy),
            );
            if in_page(cx) {
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "Uses the SSH keys on {}.",
                            machines::local_label(cx)
                        )),
                );
            }
            if !busy && note.is_none() {
                let query = host.to_ascii_lowercase();
                for name in &fields.suggestions {
                    if name == host
                        || !name.to_ascii_lowercase().contains(&query)
                        || super::ssh_host_problem(name, None, cx.global::<Settings>()).is_some()
                    {
                        continue;
                    }
                    let name = SharedString::from(name.clone());
                    let button = Button::new(SharedString::from(format!("suggest-{name}")))
                        .small()
                        .ghost()
                        .icon(Lucide::Server)
                        .label(name.clone())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.machines.add.host.update(cx, |input, cx| {
                                input.set_value(name.clone(), window, cx);
                                input.focus(window, cx);
                            });
                        }));
                    body = body.child(h_flex().child(button));
                }
            }
        } else {
            if fields.adding == Adding::Pair {
                body = body.child(pair_commands(fields, cx)).child("Pairing code");
            } else {
                body = body.child("Pairing string or token");
            }
            body = body.child(
                Input::new(&fields.paste)
                    .id("new-machine-paste")
                    .mask_toggle()
                    .disabled(busy),
            );
            match read_paste(&fields.paste, cx) {
                Some(Ok(BridgePaste::Pairing { .. } | BridgePaste::Token(_))) if on_server => {
                    note = Some(problem_note(&LinkedProblem::NotACode, None));
                }
                Some(Ok(BridgePaste::Token(_))) | None
                    if fields.adding == Adding::Address || fields.token_alone =>
                {
                    body = body.child(
                        Input::new(&fields.address)
                            .id("new-machine-address")
                            .disabled(busy),
                    );
                }
                Some(Ok(paste)) => {
                    if let BridgePaste::Pairing { name, address, .. }
                    | BridgePaste::Code { name, address, .. } = &paste
                    {
                        body = body.child(paired_line(
                            name,
                            address,
                            cx.theme().foreground,
                            cx.theme().muted_foreground,
                        ));
                        if matches!(paste, BridgePaste::Code { .. }) && !on_server {
                            body = body.child(also_add(fields, name, &view, cx));
                        }
                    }
                }
                Some(Err(why)) => note = Some(Note::says(why)),
                None => {}
            }
        }
        (body, note)
    }
    fn action(&self, note: Option<&Note>, cx: &Context<'_, SettingsView>) -> impl IntoElement {
        let mut row = h_flex().gap_2().flex_wrap().justify_end();
        let busy = self.connecting.is_some();
        if matches!(
            self.problem,
            Some(Problem::Ssh(SshProblem::Rejected | SshProblem::Windows))
        ) {
            row = row.child(
                Button::new("use-pairing-code")
                    .outline()
                    .label("Use pairing code")
                    .on_click(cx.listener(|this, _, _, cx| this.pair_bridge_machine(cx))),
            );
        }
        if note.is_some_and(|n| n.new_code) {
            return row.child(
                Button::new("new-code")
                    .primary()
                    .label("New code")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.machines.add.paste.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                            input.focus(window, cx);
                        });
                        this.machines.add.extra = None;
                        cx.notify();
                    })),
            );
        }
        let (label, action) = match &self.problem {
            Some(Problem::Restart(cost)) => {
                let host = self.host.read(cx).value();
                let consequence = crate::app::restart_consequence(*cost);
                let view = cx.entity().downgrade();
                return row.child(
                    Button::new("restart-before-add")
                        .primary()
                        .label("Restart…")
                        .on_click(move |_, window, cx| {
                            crate::confirm::Confirmation {
                                icon: Lucide::RotateCw,
                                stakes: crate::confirm::Stakes::Loss,
                                title: format!("Restart Rho on {host}?").into(),
                                consequence: consequence.clone().into(),
                                confirm: "Restart".into(),
                            }
                            .ask(window, cx, {
                                let (view, host) = (view.clone(), host.clone());
                                move |window, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        if this.machines.add.host.read(cx).value() == host {
                                            this.connect_machine(Action::Restart, window, cx);
                                        }
                                    });
                                }
                            });
                        }),
                );
            }
            Some(Problem::Ssh(SshProblem::Trust(key))) => ("Trust", Action::Trust(key.clone())),
            Some(Problem::Ssh(SshProblem::Changed | SshProblem::Windows)) => return row,
            Some(Problem::Setup(rho_ui_core::SshFailure::Missing(_))) => {
                ("Install", Action::Install)
            }
            Some(Problem::Setup(rho_ui_core::SshFailure::Update(_))) => ("Update", Action::Update),
            Some(_) => ("Retry", Action::Connect),
            None => ("Connect", Action::Connect),
        };
        row.child(
            Button::new("add-machine")
                .primary()
                .label(label)
                .disabled(busy)
                .loading(busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.connect_machine(action.clone(), window, cx);
                })),
        )
    }
}

/// Where adding a machine stands: at its first step here.
fn steps() -> Stepper {
    Stepper::new("add-steps")
        .small()
        .text_center(true)
        .selected_index(0)
        .items(["Connect", "Set up", "Done"].map(|title| StepperItem::new().child(title)))
}

fn pair_commands(fields: &AddFields, cx: &Context<'_, SettingsView>) -> impl IntoElement {
    let toggle = Button::new("install-command")
        .small()
        .outline()
        .label(if fields.extra == Some(Extra::Install) {
            "Pairing code"
        } else {
            "Install Rho…"
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.machines.add.toggle(Extra::Install);
            cx.notify();
        }));
    let body = v_flex().gap_2().child(
        h_flex()
            .gap_1()
            .flex_wrap()
            .justify_between()
            .child("Run on the new machine")
            .child(toggle),
    );
    if fields.extra == Some(Extra::Install) {
        body.child("macOS and Linux")
            .child(command(
                "copy-unix",
                "curl -fsSL https://matthewyjiang.github.io/rho/install.sh | sh",
                cx,
            ))
            .child("Windows")
            .child(command(
                "copy-windows",
                "irm https://matthewyjiang.github.io/rho/install.ps1 | iex",
                cx,
            ))
    } else {
        body.child(command("copy-pair", "rho machines pair", cx))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Requires Tailscale or NetBird on both machines."),
            )
    }
}

fn command(id: &'static str, text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    let text = text.into();
    let theme = cx.theme();
    h_flex()
        .gap_1()
        .px_2()
        .py_1()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .child(text.clone()),
        )
        .child(Clipboard::new(id).label("Copy").value(text))
}
