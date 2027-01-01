//! Status describes the daemon's store, not necessarily the client's.

use rho_ui_core::{CredentialStoreKind, DaemonError, StoreSelectedBy};

use super::{Auths, MachineId};
use crate::auths::StoreProblem;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Store {
    pub(super) kind: Option<CredentialStoreKind>,
    pub(super) pinned: bool,
    pub(super) changeable: bool,
    unreachable: bool,
}

impl Store {
    pub(super) fn read(auths: &Auths, machine: &MachineId) -> Self {
        let client = auths
            .daemon(machine)
            .and_then(|daemon| daemon.client_store());
        let status = auths.store(machine);
        let kind = client.or_else(|| status.map(|s| s.store));
        let pinned = client.is_some()
            || status.is_some_and(|s| s.selected_by == StoreSelectedBy::Environment)
            || matches!(
                auths.store_problem(machine),
                Some(DaemonError::StoreOverridden(_))
            );
        // Only the failed probe precedes the config write. Even a generic
        // refusal can mean the choice was saved but activation failed.
        let confirmed = matches!(
            auths.store_issue(machine),
            None | Some(
                StoreProblem::Check {
                    unreachable: Some(CredentialStoreKind::Os),
                    ..
                } | StoreProblem::Selection(DaemonError::StoreUnavailable(_))
            )
        );
        let changeable = confirmed
            && !pinned
            && status.is_some_and(|s| {
                s.store == CredentialStoreKind::Os
                    && matches!(
                        s.selected_by,
                        StoreSelectedBy::Default | StoreSelectedBy::Config
                    )
            });
        Self {
            kind,
            pinned,
            changeable,
            unreachable: status.is_some_and(|s| Some(s.store) == kind && s.unreachable.is_some()),
        }
    }

    pub(super) fn unavailable(self) -> bool {
        self.kind == Some(CredentialStoreKind::Os) && self.unreachable
    }
}
