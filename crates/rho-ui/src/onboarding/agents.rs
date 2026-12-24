//! The agent each machine's onboarding ended with, remembered across runs,
//! and what a machine's new sessions start on ([`starts_on`]): rho has no
//! setting for that, so rho-ui keeps it.

use std::collections::BTreeMap;

use gpui_kit::{App, BorrowAppContext as _, Global};
use rho_ui_core::Runtime;

use crate::machines::MachineId;
use crate::rho_settings::{Model, RhoSettings};
use crate::session_settings::runtime_id;
use crate::store::{Key, StateDb};

/// The agent remembered for each machine, kept under [`Key::SetupAgents`] as
/// a line per machine, `machine` then a tab then the runtime's id. A
/// global, loaded at start.
#[derive(Debug)]
pub(crate) struct SetupAgents {
    by_machine: BTreeMap<MachineId, Runtime>,
    db: StateDb,
}

impl Global for SetupAgents {}

impl SetupAgents {
    pub(crate) fn load(db: &StateDb) -> Self {
        let agents = [
            Runtime::ClaudeCode,
            Runtime::Antigravity,
            Runtime::Devin,
            Runtime::Kiro,
        ];
        let by_machine = db
            .get(Key::SetupAgents)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let (machine, id) = line.split_once('\t')?;
                let agent = agents.into_iter().find(|agent| runtime_id(*agent) == id)?;
                Some((MachineId::remote(machine), agent))
            })
            .collect();
        Self {
            by_machine,
            db: db.clone(),
        }
    }

    /// The agent remembered for `machine`, if its onboarding ended with one.
    pub(crate) fn of(machine: &MachineId, cx: &App) -> Option<Runtime> {
        cx.try_global::<Self>()?.by_machine.get(machine).copied()
    }

    /// Remembers `agent` for `machine`, or forgets its with `None`, as when
    /// the machine is gone from the settings.
    pub(crate) fn set(machine: &MachineId, agent: Option<Runtime>, cx: &mut App) {
        if Self::of(machine, cx) == agent || !cx.has_global::<Self>() {
            return;
        }
        cx.update_global(|this: &mut Self, _| {
            match agent {
                Some(agent) => this.by_machine.insert(machine.clone(), agent),
                None => this.by_machine.remove(machine),
            };
            let lines: Vec<String> = this
                .by_machine
                .iter()
                .map(|(machine, agent)| format!("{machine}\t{}", runtime_id(*agent)))
                .collect();
            this.db.set(Key::SetupAgents, &lines.join("\n"));
        });
    }
}

/// What a new session on `machine` starts on when no one picked a runtime:
/// the agent remembered for it while its rho has no model, else rho's own
/// loop.
pub(crate) fn starts_on(machine: &MachineId, settings: &RhoSettings, cx: &App) -> Runtime {
    match settings.conversation_model(machine) {
        Model::Unchosen => SetupAgents::of(machine, cx).unwrap_or_default(),
        Model::Unread | Model::Chosen => Runtime::Rho,
    }
}
