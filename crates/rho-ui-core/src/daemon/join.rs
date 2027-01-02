//! Joining once (rho 3.19 on, `join_once`): a machine vouches for a device
//! paired with it to the machines linked with it, revokes a device on every
//! machine at once, links a new machine with every machine one is linked
//! with, and removes a machine from every machine. Each call is a person's,
//! and each machine still keeps and enforces its own tokens and links.
//! [`crate::join`] drives a client's join, one machine at a time.

use rho_protocol::{
    methods, DaemonFeature, DaemonId, DaemonIdentity, DeviceClientId, DeviceRevokeEverywhereParams,
    DeviceRevokesDismissParams, DeviceRevokesParams, DeviceVouchParams, JoinOutcome, JoinedMachine,
    MeshAcceptVouchedParams, MeshLinkAllParams, MeshRemoveEverywhereParams, PendingRevoke,
    VouchedPairing,
};

use super::{Daemon, DaemonInfo, DeviceError, MachineLink, MeshError};

impl DaemonInfo {
    /// Whether it vouches for devices and takes vouches, revokes a device
    /// everywhere, and links or removes a machine everywhere (`join_once`,
    /// rho 3.19 on).
    pub fn joins_once(&self) -> bool {
        self.features.contains(&DaemonFeature::JoinOnce)
    }
}

/// Whether a machine accepts devices the machines linked with it vouch
/// for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VouchSetting {
    /// It accepts them, as by default.
    Accept,
    /// It refuses them: each pairs with it directly.
    Refuse,
}

/// What revoking a client everywhere did at once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevokedEverywhere {
    /// The client's devices revoked on the machine asked, by name.
    pub revoked: Vec<String>,
    /// Each linked machine owed the revoke, which revokes the client once
    /// it gets it; [`Daemon::revokes`] lists those yet to.
    pub owed: Vec<DaemonIdentity>,
}

/// What came of linking with one machine in [`Daemon::link_all`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedWith {
    /// The machine, as it names itself.
    pub machine: DaemonIdentity,
    /// The link made, or why none was.
    pub outcome: LinkAllOutcome,
}

/// How linking with one machine in [`Daemon::link_all`] ended. Nothing of
/// a link is made but in [`Self::Linked`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkAllOutcome {
    /// Linked now, as the machine asked lists it.
    Linked(Box<MachineLink>),
    /// It made no link code.
    Refused {
        /// Why.
        refusal: rho_protocol::VouchRefusal,
        /// Why, in the daemon's words.
        message: String,
    },
    /// Linking failed otherwise, as the daemon's `message` says.
    Failed(String),
}

impl LinkedWith {
    fn from_wire(joined: JoinedMachine, version: &str) -> Self {
        let outcome = match joined.outcome {
            JoinOutcome::Linked { link } => {
                LinkAllOutcome::Linked(Box::new(MachineLink::from_wire(*link, version)))
            }
            JoinOutcome::Refused { refusal, message } => {
                LinkAllOutcome::Refused { refusal, message }
            }
            JoinOutcome::Failed { message } => LinkAllOutcome::Failed(message),
            _ => LinkAllOutcome::Failed("an outcome a newer Rho named".to_owned()),
        };
        Self {
            machine: joined.machine,
            outcome,
        }
    }
}

impl Daemon {
    /// Asks this machine to vouch for `client`, paired with it directly, to
    /// the linked machine `machine`, which mints a one-time pairing for it.
    /// Redeem it at that machine's bridge before its `expires_at`.
    ///
    /// # Errors
    ///
    /// [`MeshError::Refused`] with why the machine made no pairing;
    /// [`MeshError::NotLinked`]; else as [`MeshError`] says.
    pub async fn vouch(
        &self,
        machine: &DaemonId,
        client: &DeviceClientId,
    ) -> Result<VouchedPairing, MeshError> {
        Ok(self.request_vouch(machine, client).await?)
    }

    pub(crate) async fn request_vouch(
        &self,
        machine: &DaemonId,
        client: &DeviceClientId,
    ) -> Result<VouchedPairing, rho_protocol::ClientError> {
        let params = DeviceVouchParams::new(machine.as_str(), client.clone());
        self.client.request::<methods::DeviceVouch>(&params).await
    }

    /// Sets whether this machine accepts devices the machines linked with
    /// it vouch for, and answers the setting kept.
    ///
    /// # Errors
    ///
    /// As [`MeshError`] says.
    pub async fn set_vouch_setting(
        &self,
        setting: VouchSetting,
    ) -> Result<VouchSetting, MeshError> {
        let params = MeshAcceptVouchedParams::new(setting == VouchSetting::Accept);
        let kept = self
            .client
            .request::<methods::MeshAcceptVouched>(&params)
            .await?;
        Ok(if kept.accept {
            VouchSetting::Accept
        } else {
            VouchSetting::Refuse
        })
    }

    /// Revokes every device of `client` on this machine, and has each
    /// linked machine revoke it too, as each is reached.
    ///
    /// # Errors
    ///
    /// As [`DeviceError`] says.
    pub async fn revoke_everywhere(
        &self,
        client: &DeviceClientId,
    ) -> Result<RevokedEverywhere, DeviceError> {
        let params = DeviceRevokeEverywhereParams::new(client.clone());
        let revoked = self
            .client
            .request::<methods::DeviceRevokeEverywhere>(&params)
            .await?;
        Ok(RevokedEverywhere {
            revoked: revoked.revoked,
            owed: revoked.machines,
        })
    }

    /// Each client revoked everywhere from this machine that some linked
    /// machines have yet to revoke, oldest first, with why for each.
    ///
    /// # Errors
    ///
    /// As [`DeviceError`] says.
    pub async fn revokes(&self) -> Result<Vec<PendingRevoke>, DeviceError> {
        let listed = self
            .client
            .request::<methods::DeviceRevokes>(&DeviceRevokesParams::default())
            .await?;
        Ok(listed.revokes)
    }

    /// Dismisses the revoke of `client` owed to `machine`, unlinked before
    /// it revoked it, once a person saw it. Answers whether one was listed.
    ///
    /// # Errors
    ///
    /// As [`DeviceError`] says.
    pub async fn dismiss_revoke(
        &self,
        client: &DeviceClientId,
        machine: &DaemonId,
    ) -> Result<bool, DeviceError> {
        let params = DeviceRevokesDismissParams::new(client.clone(), machine.clone());
        let dismissed = self
            .client
            .request::<methods::DeviceRevokesDismiss>(&params)
            .await?;
        Ok(dismissed.dismissed)
    }

    /// Links this machine with every machine the linked machine `machine`
    /// is linked with, or only those of `only`, as each allows, and answers
    /// what came of each.
    ///
    /// # Errors
    ///
    /// [`MeshError::NotLinked`]; else as [`MeshError`] says. A machine that
    /// made no link is no error: its [`LinkedWith::outcome`] says why.
    pub async fn link_all(
        &self,
        machine: &DaemonId,
        only: Option<Vec<DaemonId>>,
    ) -> Result<Vec<LinkedWith>, MeshError> {
        let params = MeshLinkAllParams::new(machine.as_str());
        let params = match only {
            Some(only) => params.with_only(only),
            None => params,
        };
        let joined = self.client.request::<methods::MeshLinkAll>(&params).await?;
        Ok(joined
            .machines
            .into_iter()
            .map(|joined| LinkedWith::from_wire(joined, self.info.version()))
            .collect())
    }

    /// Unlinks `machine` here and has every machine linked with this one
    /// unlink it too, as each is reached. Answers the machines told.
    ///
    /// # Errors
    ///
    /// [`MeshError::NotLinked`]; else as [`MeshError`] says.
    pub async fn remove_everywhere(
        &self,
        machine: &DaemonId,
    ) -> Result<Vec<DaemonIdentity>, MeshError> {
        let params = MeshRemoveEverywhereParams::new(machine.as_str());
        let removed = self
            .client
            .request::<methods::MeshRemoveEverywhere>(&params)
            .await?;
        Ok(removed.told)
    }
}
