//! The machines a daemon is linked with (`rho/mesh/list`, rho 3.16 on), as
//! far as rho-ui needs them: which daemon each is and whether the two are
//! connected, so a machine rho-ui can't reach shows why, as asleep since a
//! time its link last said.

use rho_protocol::{methods, DaemonId, LinkState, MeshListParams};

use super::{Daemon, DaemonError};

/// A machine linked with a daemon's, as that daemon knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineLink {
    /// The linked machine's daemon.
    pub machine: DaemonId,
    /// What the daemon calls it.
    pub name: String,
    /// Whether the two are connected now, as the daemon sees it.
    pub state: LinkState,
}

impl Daemon {
    /// The machines this daemon is linked with. Empty from a daemon that
    /// doesn't link machines, which isn't asked.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn links(&self) -> Result<Vec<MachineLink>, DaemonError> {
        if !self.info.links_machines() {
            return Ok(Vec::new());
        }
        let list = self
            .client
            .request::<methods::MeshList>(&MeshListParams::default())
            .await?;
        Ok(list
            .machines
            .into_iter()
            .map(|machine| MachineLink {
                machine: machine.identity.id,
                name: machine.name,
                state: machine.state,
            })
            .collect())
    }
}
