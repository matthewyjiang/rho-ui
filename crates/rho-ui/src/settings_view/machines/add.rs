//! Connect in Add machine. The typed fields stay here through any failure;
//! only a successful handshake and (for a bridge) keychain write leave it.

mod connect;
mod view;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Task, Window};
use rho_ui_core::{BridgePaste, LocalNetwork};

use self::connect::{Action, Candidate, Problem};
use super::bridge::{keychain_note, read_paste, Note, Unkept};
use super::{ssh_host_problem, update, Inspected, SettingsView};
use crate::machines::KnownDaemons;
use crate::sign_in::key_box;
use crate::web_gaps::Gap;

pub(super) struct AddFields {
    adding: Adding,
    host: Entity<InputState>,
    paste: Entity<InputState>,
    address: Entity<InputState>,
    token_alone: bool,
    problem: Option<Problem>,
    trusted: Vec<LocalNetwork>,
    unkept: Unkept,
    connecting: Option<Task<()>>,
    also_add: bool,
    install: bool,
    advanced: bool,
    suggestions: Vec<String>,
    _subscriptions: [Subscription; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Adding {
    Ssh,
    Pair,
    Address,
}

impl AddFields {
    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, SettingsView>) -> Self {
        let host = cx.new(|cx| InputState::new(window, cx));
        let address = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Address, such as ws://100.101.102.103:8766")
        });
        let paste = key_box("", window, cx);
        let subscriptions = [&host, &address, &paste].map(|input| {
            cx.subscribe_in(
                input,
                window,
                |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        this.connect_machine(Action::Connect, window, cx)
                    }
                    InputEvent::Change => {
                        let add = &mut this.machines.add;
                        add.problem = None;
                        if *input == add.paste {
                            add.trusted.clear();
                            let token = matches!(
                                read_paste(&add.paste, cx),
                                Some(Ok(BridgePaste::Token(_)))
                            );
                            if token && !add.token_alone {
                                add.address.update(cx, |input, cx| input.focus(window, cx));
                            }
                            add.token_alone = token;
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
            address,
            token_alone: false,
            problem: None,
            trusted: Vec::new(),
            unkept: Unkept::default(),
            connecting: None,
            also_add: true,
            install: false,
            advanced: false,
            suggestions: Vec::new(),
            _subscriptions: subscriptions,
        }
    }
}

impl SettingsView {
    pub(super) fn suggest_hosts(&self, cx: &mut Context<'_, Self>) {
        #[cfg(test)]
        let suggestions = Task::ready(Vec::<String>::new());
        #[cfg(all(not(test), not(target_family = "wasm")))]
        let suggestions = cx.background_spawn(async { rho_ui_core::SshTarget::suggestions() });
        #[cfg(target_family = "wasm")]
        let suggestions = {
            let Some(rho_ui_core::DaemonTarget::Server(server)) =
                self.machine_list.read(cx).iter().next().map(|m| &m.target)
            else {
                return;
            };
            let server = server.clone();
            cx.background_spawn(async move { server.ssh(None).await.unwrap_or_default() })
        };
        cx.spawn(async move |this, cx| {
            let hosts = suggestions.await;
            let _ = this.update(cx, |this, cx| {
                this.machines.add.suggestions = hosts;
                cx.notify();
            });
        })
        .detach();
    }

    fn connect_machine(&mut self, action: Action, window: &mut Window, cx: &mut Context<'_, Self>) {
        let add = &mut self.machines.add;
        if add.connecting.is_some() || self.machines.inspected != Some(Inspected::AddMachine) {
            return;
        }
        let probe = match add.probe(action, cx) {
            Ok(probe) => probe,
            Err(problem) => {
                add.problem = Some(problem);
                cx.notify();
                return;
            }
        };
        add.problem = None;
        add.connecting = Some(cx.spawn_in(window, async move |this, cx| {
            let (answer, unkept) = probe.await;
            let result = async {
                let candidate = answer?;
                let keep = cx
                    .update(|_, cx| candidate.keep(cx))
                    .map_err(|_| Note::says("Window closed"))??;
                keep.await.map_err(|why| Note::says(keychain_note(&why)))?;
                Ok::<_, Problem>(candidate)
            }
            .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let add = &mut this.machines.add;
                add.connecting = None;
                match result.and_then(|candidate| candidate.available(cx).map(|()| candidate)) {
                    Err(problem) => {
                        add.unkept = unkept;
                        add.problem = Some(problem);
                    }
                    Ok(candidate) => this.connected(candidate, window, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn connected(&mut self, candidate: Candidate, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Candidate {
            machine,
            daemon,
            join,
            ..
        } = candidate;
        let id = machine.id();
        update(cx, |settings| settings.machines.push(machine));
        KnownDaemons::set(&id, daemon.as_ref(), cx);
        if join {
            self.machine_list
                .update(cx, |machines, cx| machines.start_join(&id, cx));
        }
        self.machines.add = AddFields::new(window, cx);
        if self.machines.inspected == Some(Inspected::AddMachine) {
            self.inspect(Some(Inspected::Machine(id)), cx);
        }
    }

    fn trust_for_add(
        &mut self,
        network: &LocalNetwork,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.machines.add.trusted.push(network.clone());
        self.connect_machine(Action::Connect, window, cx);
    }

    fn toggle_also_add(&mut self, cx: &mut Context<'_, Self>) {
        self.machines.add.also_add = !self.machines.add.also_add;
        cx.notify();
    }

    pub(super) fn pair_bridge_machine(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.add_over(Adding::Pair, window, cx);
    }

    fn add_over(&mut self, adding: Adding, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.machines.add.connecting.is_some()
            || (adding != Adding::Ssh && Gap::Bridge.stops(window, cx))
        {
            return;
        }
        let add = &mut self.machines.add;
        add.adding = adding;
        add.problem = None;
        add.advanced = false;
        add.install = false;
        self.inspect(Some(Inspected::AddMachine), cx);
        cx.notify();
    }
}
