//! The inspector's form to add a machine: over ssh by its host, or over
//! its daemon's WebSocket bridge by its pairing string, or a token and the
//! address it needs. Once added, the machine shows in the inspector. A
//! one-time code's machine can add the machines it is linked with too
//! ([`super::join`]), as the form offers, checked.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    radio::{Radio, RadioGroup},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, WeakEntity, Window,
};
use rho_ui_core::{BridgeAddress, BridgePaste, LocalNetwork};

use super::bridge::{note_trust, pair_and_keep, read_paste, Note, Paired, Unkept};
use super::rows::section;
use super::{update, Inspected, SettingsView};
use crate::machines::{host_problem, Reach, RemoteMachine};
use crate::settings::Settings;

/// The machine being added.
pub(super) struct AddFields {
    /// How it is reached.
    adding: Adding,
    host: Entity<InputState>,
    /// A bridge's pairing string, or its token alone for a bridge run by
    /// hand, which [`Self::address`] then joins.
    paste: Entity<InputState>,
    /// Whether [`Self::paste`] held a token alone when last changed, so the
    /// keyboard moves to [`Self::address`] once as one arrives.
    token_alone: bool,
    address: Entity<InputState>,
    /// Why the machine typed can't be added, once Add was pressed, with
    /// the network to trust where a pasted code's `ws://` would cross it.
    problem: Option<Note>,
    /// The networks the user trusted for the pasted code, which the machine
    /// keeps once added.
    trusted: Vec<LocalNetwork>,
    /// A pasted code's token the keychain didn't keep.
    unkept: Unkept,
    /// Redeems a new bridge machine's code, then keeps its token in the
    /// keychain, before the machine joins the settings.
    keeping: Option<Task<()>>,
    /// A one-time code's machine adds the machines it is linked with too,
    /// as the form's option says.
    also_add: bool,
    _subscriptions: [Subscription; 3],
}

/// How the machine being added is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Adding {
    Ssh,
    Bridge,
}

impl AddFields {
    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, SettingsView>) -> Self {
        let host =
            cx.new(|cx| InputState::new(window, cx).placeholder("SSH host, such as workstation"));
        let address = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Address, such as ws://100.101.102.103:8766")
        });
        let paste = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Pairing string, rho_pair_…")
        });
        let subscriptions = [&host, &address, &paste].map(|input| {
            cx.subscribe_in(
                input,
                window,
                |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.add_machine(window, cx),
                    InputEvent::Change => {
                        let add = &mut this.machines.add;
                        add.problem = None;
                        if *input == add.paste {
                            add.trusted.clear();
                            this.pasted(window, cx);
                        }
                        cx.notify();
                    }
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            )
        });
        Self {
            adding: Adding::Ssh,
            host,
            paste,
            token_alone: false,
            address,
            problem: None,
            trusted: Vec::new(),
            unkept: Unkept::default(),
            keeping: None,
            also_add: true,
            _subscriptions: subscriptions,
        }
    }
}

impl SettingsView {
    /// Adds the machine typed, or says why it can't be one.
    fn add_machine(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        match self.machines.add.adding {
            Adding::Ssh => self.add_ssh_machine(window, cx),
            Adding::Bridge => self.add_bridge_machine(window, cx),
        }
    }

    /// Adds the typed host as a machine reached over ssh.
    fn add_ssh_machine(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        // A bridge machine being added holds the next free ID.
        if self.machines.add.keeping.is_some() {
            return;
        }
        let host = self.machines.add.host.read(cx).value().trim().to_owned();
        let settings = cx.global::<Settings>();
        let known = settings.machines.iter().any(
            |machine| matches!(&machine.reach, Reach::Ssh { host: known, .. } if *known == host),
        );
        let problem = host_problem(&host).or(known.then_some("That machine is on the list."));
        if let Some(problem) = problem {
            return self.say(problem, cx);
        }
        let id = settings.new_machine_id(&host);
        let machine = RemoteMachine {
            id: id.clone(),
            ..RemoteMachine::new(&host)
        };
        update(cx, |settings| settings.machines.push(machine));
        self.machines.add.problem = None;
        self.machines
            .add
            .host
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.inspect(Some(Inspected::Machine(id)), cx);
    }

    /// A token alone pasted for a bridge brings the address field, with
    /// the keyboard.
    fn pasted(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let add = &mut self.machines.add;
        let token_alone = matches!(read_paste(&add.paste, cx), Some(Ok(BridgePaste::Token(_))));
        if token_alone && !add.token_alone {
            add.address.update(cx, |input, cx| input.focus(window, cx));
        }
        add.token_alone = token_alone;
    }

    /// Keeps the pasted token in the keychain, then adds the machine
    /// reached over its bridge: at the pairing string's address and by its
    /// name, or at the address typed beside a token alone. A one-time code
    /// is redeemed for the token first.
    fn add_bridge_machine(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.machines.add.keeping.is_some() {
            return;
        }
        let paste = match read_paste(&self.machines.add.paste, cx) {
            None => return self.say("Paste the pairing string.", cx),
            // Already said under the field.
            Some(Err(_)) => return,
            Some(Ok(paste)) => paste,
        };
        let (address, name) = match &paste {
            BridgePaste::Pairing { address, name, .. }
            | BridgePaste::Code { address, name, .. } => (address.clone(), name.clone()),
            BridgePaste::Token(_) => {
                match BridgeAddress::parse(&self.machines.add.address.read(cx).value()) {
                    Ok(address) => (address, String::new()),
                    Err(problem) => return self.say(problem, cx),
                }
            }
        };
        if cx
            .global::<Settings>()
            .bridge_machine_at(&address)
            .is_some()
        {
            return self.say("That machine is on the list.", cx);
        }
        let base = if name.is_empty() {
            address.host()
        } else {
            name.clone()
        };
        let id = cx.global::<Settings>().new_machine_id(&base);
        let add = &mut self.machines.add;
        let join = add.also_add && matches!(paste, BridgePaste::Code { .. });
        let trusted = add.trusted.clone();
        let paired = pair_and_keep(&id, &paste, trusted.clone(), &add.unkept, cx);
        add.problem = None;
        add.keeping = Some(cx.spawn_in(window, async move |this, cx| {
            let Paired { note, unkept } = paired.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let add = &mut this.machines.add;
                add.keeping = None;
                add.unkept = unkept;
                add.problem = note;
                if add.problem.is_none() {
                    let machine = RemoteMachine {
                        label: name,
                        ..RemoteMachine::bridge(id.clone(), address, trusted)
                    };
                    update(cx, |settings| settings.machines.push(machine));
                    if join {
                        this.machine_list
                            .update(cx, |machines, cx| machines.start_join(&id, cx));
                    }
                    let add = &mut this.machines.add;
                    add.token_alone = false;
                    add.trusted.clear();
                    for input in [&add.paste, &add.address] {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    // Unless the user went on to something else meanwhile.
                    if this.machines.inspected == Some(Inspected::AddMachine) {
                        this.inspect(Some(Inspected::Machine(id)), cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The user trusts `network`, which the pasted code's `ws://` would
    /// cross: Add again, crossing it, and the machine keeps the trust.
    fn trust_for_add(
        &mut self,
        network: &LocalNetwork,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.machines.add.trusted.push(network.clone());
        self.add_bridge_machine(window, cx);
    }

    /// The person checks or clears the option to add the machines a
    /// one-time code's machine is linked with.
    fn toggle_also_add(&mut self, cx: &mut Context<'_, Self>) {
        self.machines.add.also_add = !self.machines.add.also_add;
        cx.notify();
    }

    /// Opens the form to add a machine by its bridge's pairing string, as
    /// for a machine that pairs only directly.
    pub(super) fn pair_bridge_machine(&mut self, cx: &mut Context<'_, Self>) {
        self.machines.add.adding = Adding::Bridge;
        self.machines.add.problem = None;
        self.inspect(Some(Inspected::AddMachine), cx);
    }

    /// Says `problem` under the form.
    fn say(&mut self, problem: impl Into<SharedString>, cx: &mut Context<'_, Self>) {
        self.machines.add.problem = Some(Note::says(problem));
        cx.notify();
    }

    /// The form, with why the machine typed can't be added.
    pub(super) fn add_section(&self, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let fields = &self.machines.add;
        let adding = fields.adding;
        let pasted = match adding {
            Adding::Ssh => None,
            Adding::Bridge => read_paste(&fields.paste, cx),
        };
        let problem = match &pasted {
            Some(Err(problem)) => Some(Note::says(problem.to_string())),
            _ => fields.problem.clone(),
        };
        let keeping = fields.keeping.is_some();
        let view = cx.entity().downgrade();
        let theme = cx.theme();
        let (danger, muted, foreground) = (theme.danger, theme.muted_foreground, theme.foreground);
        let add = {
            let view = view.clone();
            Button::new("add-machine")
                .primary()
                .label("Add")
                .disabled(keeping)
                .loading(keeping)
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| this.add_machine(window, cx));
                })
        };
        let field = |input: &Entity<InputState>, id: &'static str| Input::new(input).id(id);
        let form = match adding {
            Adding::Ssh => h_flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .child(field(&fields.host, "new-machine-host")),
                )
                .child(add)
                .into_any_element(),
            Adding::Bridge => {
                let paired = match &pasted {
                    Some(Ok(
                        BridgePaste::Pairing { address, name, .. }
                        | BridgePaste::Code { address, name, .. },
                    )) => Some(paired_line(name, address, foreground, muted)),
                    _ => None,
                };
                let token_alone = matches!(pasted, Some(Ok(BridgePaste::Token(_))));
                let also = match &pasted {
                    Some(Ok(BridgePaste::Code { name, .. })) => {
                        Some(also_add(fields, name, &view, cx))
                    }
                    _ => None,
                };
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .child(field(&fields.paste, "new-machine-paste").mask_toggle()),
                            )
                            .child(add),
                    )
                    .children(token_alone.then(|| field(&fields.address, "new-machine-address")))
                    .children(paired)
                    .children(also.map(|also| {
                        v_flex()
                            .pt_3()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(also)
                    }))
                    .into_any_element()
            }
        };
        let body = v_flex()
            .w_full()
            .gap_2()
            .children(reach_choice(adding, &view))
            .child(form)
            .children(problem.clone().map(|Note { text: note, .. }| {
                div()
                    .id("new-machine-note")
                    .test_support()
                    .aria_label(note.clone())
                    .text_xs()
                    .text_color(danger)
                    .child(note)
            }))
            .children(note_trust(
                "new-machine-trust".into(),
                problem.as_ref(),
                &view,
                SettingsView::trust_for_add,
            ));
        section(
            "add-machine-form",
            Some("Add machine".into()),
            [body.into_any_element()],
        )
    }
}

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
        .checked(fields.also_add)
        .label(label)
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(
                "Each of them makes its own key for this app. You can remove any of them later.",
            ),
        )
        .on_click(move |_, _, cx| {
            let _ = view.update(cx, SettingsView::toggle_also_add);
        })
        .into_any_element()
}

/// Whether the machine being added is reached over ssh or its bridge. A
/// browser offers ssh alone: it can't send a bridge its token.
fn reach_choice(adding: Adding, view: &WeakEntity<SettingsView>) -> Option<RadioGroup> {
    if cfg!(target_family = "wasm") {
        return None;
    }
    let view = view.clone();
    let selected = match adding {
        Adding::Ssh => 0,
        Adding::Bridge => 1,
    };
    Some(
        RadioGroup::horizontal("add-machine-reach")
            .selected_index(Some(selected))
            .child(Radio::new("add-machine-ssh").label("ssh"))
            .child(Radio::new("add-machine-bridge").label("WebSocket bridge"))
            .on_click(move |ix: &usize, _, cx| {
                let adding = if *ix == 1 {
                    Adding::Bridge
                } else {
                    Adding::Ssh
                };
                let _ = view.update(cx, |this, cx| {
                    this.machines.add.adding = adding;
                    this.machines.add.problem = None;
                    cx.notify();
                });
            }),
    )
}
