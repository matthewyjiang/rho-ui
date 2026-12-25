//! Connect in Add machine. The typed fields stay here through any failure;
//! only a successful handshake and (for a bridge) keychain write leave it.

mod connect;
mod view;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Task, Window};
use rho_ui_core::{
    server::wire::{LinkedDone, LinkedProblem},
    BridgePaste, LocalNetwork,
};

use self::connect::{Action, Found, Problem};
use super::bridge::{linked_note, problem_note, read_paste, Note};
use super::{ssh_host_problem, Inspected, SettingsView};
use crate::keys::in_page;
use crate::machines::{
    keychain_note, AddError, MachineId, MachineWork, Machines, PageServer, Setups,
};
use crate::sign_in::key_box;

pub(super) struct AddFields {
    adding: Adding,
    host: Entity<InputState>,
    paste: Entity<InputState>,
    address: Entity<InputState>,
    token_alone: bool,
    problem: Option<Problem>,
    trusted: Vec<LocalNetwork>,
    connecting: Option<Task<()>>,
    also_add: bool,
    extra: Option<Extra>,
    suggestions: Vec<String>,
    _subscriptions: [Subscription; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Adding {
    Ssh,
    Pair,
    Address,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Extra {
    Install,
    Advanced,
}

impl AddFields {
    fn toggle(&mut self, extra: Extra) {
        self.extra = (self.extra != Some(extra)).then_some(extra);
    }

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
                        this.connect_machine(Action::Connect, window, cx);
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
                            // A page takes no token alone, so it asks for no address.
                            if token && !add.token_alone && !in_page(cx) {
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
            connecting: None,
            also_add: true,
            extra: None,
            suggestions: Vec::new(),
            _subscriptions: subscriptions,
        }
    }
}

impl SettingsView {
    pub(super) fn suggest_hosts(&mut self, cx: &mut Context<'_, Self>) {
        self.machines.add.suggestions.clear();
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
        let machines = self.machine_list.clone();
        let work = MachineWork::begin(cx);
        add.connecting = Some(cx.spawn_in(window, async move |this, cx| {
            let result = match probe.await {
                Err(problem) => Err(problem),
                Ok(Found::OnServer(asked)) => match asked.await {
                    Ok(LinkedDone { id, .. }) => {
                        let Ok(listed) = cx.update(|_, cx| {
                            let id = id.clone();
                            PageServer::heard(move |it| it.machine(id.as_str()).is_some(), cx)
                        }) else {
                            return;
                        };
                        listed.await;
                        Ok(id)
                    }
                    Err(why) => {
                        let Ok(note) = cx.update(|_, cx| linked_note(&why, cx)) else {
                            return;
                        };
                        Err(note.into())
                    }
                },
                Ok(Found::Here(candidate)) => {
                    let join = candidate.join.then_some(machines);
                    let Ok(save) = cx.update(|_, cx| candidate.verified.save(join, cx)) else {
                        return;
                    };
                    save.await.map_err(|why| match why {
                        AddError::Duplicate(there) => {
                            problem_note(&LinkedProblem::Duplicate(there), None).into()
                        }
                        AddError::Keychain(why) => Note::says(keychain_note(&why, None)).into(),
                    })
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let add = &mut this.machines.add;
                add.connecting = None;
                match result {
                    Err(problem) => add.problem = Some(problem),
                    Ok(id) => this.connected(id, window, cx),
                }
                cx.notify();
            });
            drop(work);
        }));
        cx.notify();
    }

    fn connected(&mut self, id: MachineId, window: &mut Window, cx: &mut Context<'_, Self>) {
        let begun = Setups::shared(cx)
            .is_some_and(|setups| setups.update(cx, |setups, cx| setups.begin(&id, cx)));
        self.machines.add = AddFields::new(window, cx);
        if self.machines.inspected == Some(Inspected::AddMachine) {
            let next = if begun {
                Inspected::SetUp(id)
            } else {
                Inspected::Machine(id)
            };
            self.inspect(Some(next), cx);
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
        if self.machines.add.connecting.is_some() {
            return;
        }
        self.machines.add.also_add = !self.machines.add.also_add;
        cx.notify();
    }

    /// The page's Add machine: the form as it was left, but for one by
    /// address, which has its own way in.
    pub(super) fn add_machine(&mut self, cx: &mut Context<'_, Self>) {
        let add = &mut self.machines.add;
        if add.adding == Adding::Address && add.connecting.is_none() {
            add.adding = Adding::Ssh;
            add.problem = None;
        }
        self.machine_list.update(cx, Machines::refresh_join_choices);
        self.inspect(Some(Inspected::AddMachine), cx);
    }

    /// The Advanced menu's Add by address….
    pub(super) fn add_by_address(&mut self, cx: &mut Context<'_, Self>) {
        self.machine_list.update(cx, Machines::refresh_join_choices);
        self.add_over(Adding::Address, cx);
    }

    pub(super) fn pair_bridge_machine(&mut self, cx: &mut Context<'_, Self>) {
        self.add_over(Adding::Pair, cx);
    }

    fn add_over(&mut self, adding: Adding, cx: &mut Context<'_, Self>) {
        if self.machines.add.connecting.is_some() {
            return;
        }
        let add = &mut self.machines.add;
        add.adding = adding;
        add.problem = None;
        add.extra = None;
        self.inspect(Some(Inspected::AddMachine), cx);
        cx.notify();
    }
}
