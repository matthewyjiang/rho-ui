//! Machines linked with one another (`rho/mesh/*`, rho 3.16 on): what a
//! machine's daemon lists of its links, so a machine rho-ui can't reach
//! shows why, as asleep since a time its link last said; linking two
//! machines both ways, changing what a linked machine may do on this one,
//! unlinking, and renaming a machine.
//!
//! A link joins two machines a person reaches, and [`link_machines`] makes
//! one in a single action: both machines listen for the other, one mints a
//! one-time link code and the other redeems it. Each machine then keeps
//! what the other may do on it, a [`Grant`], and enforces it.

use std::path::PathBuf;

use rho_protocol::{
    methods, ClientError, DaemonId, ErrorCode, LinkGrant, LinkState, LinkedMachine,
    MeshGrantSetParams, MeshLinkCodeParams, MeshLinkParams, MeshListParams, MeshListenParams,
    MeshRenameParams, MeshUnlinkParams,
};

pub use rho_protocol::{LinkPath, ListenRefusal};

use super::{Daemon, DaemonError};
use crate::PermissionMode;

/// Why a machine did not do what a `rho/mesh/*` call asked.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MeshError {
    /// Its Rho is from before linked machines (`MethodNotFound`, or no
    /// [`rho_protocol::DaemonFeature::Mesh`]), or the far machine's is
    /// (`MachineNeedsUpdate`): update Rho there. Holds the daemon's
    /// message, which names the machine.
    #[error("{0}")]
    NeedsUpdate(String),
    /// Linking reached no bridge of the other machine, or it refused the
    /// code (`LinkFailed`): nothing was kept. Holds the daemon's message.
    #[error("{0}")]
    LinkFailed(String),
    /// The machine could not turn its bridge on (`CannotListen`), for
    /// something a person must enable there. Holds the daemon's message,
    /// which says what.
    #[error("{0}")]
    CannotListen(String),
    /// The two machines are linked already, if only one keeps the other:
    /// linking them again would give each a new link's grant.
    #[error("linked already")]
    AlreadyLinked,
    /// The two machines are one, as one added over ssh and its bridge.
    #[error("one machine")]
    SameMachine,
    /// No machine linked with it has that name (`MachineNotLinked`), as
    /// after the other side unlinked.
    #[error("{0}")]
    NotLinked(String),
    /// Any other failure, such as the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

impl From<ClientError> for MeshError {
    fn from(error: ClientError) -> Self {
        let ClientError::Rpc { error: refusal, .. } = &error else {
            return Self::Daemon(error.into());
        };
        let message = refusal.message.clone();
        if ListenRefusal::of(refusal).is_some() {
            return Self::CannotListen(message);
        }
        match refusal.error_code() {
            Some(ErrorCode::MethodNotFound | ErrorCode::MachineNeedsUpdate) => {
                Self::NeedsUpdate(message)
            }
            Some(ErrorCode::LinkFailed) => Self::LinkFailed(message),
            Some(ErrorCode::MachineNotLinked) => Self::NotLinked(message),
            _ => Self::Daemon(error.into()),
        }
    }
}

/// What a linked machine may do on the machine that keeps it, which
/// enforces it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    /// It may start, prompt, steer, cancel and answer sessions there;
    /// without it, only list, read and wait for them.
    pub sessions: bool,
    /// The most permissive mode a session it starts there runs in. `None`
    /// for a mode a newer Rho names, which can't be sent back: Rho UI
    /// changes no grant that has one.
    pub up_to: Option<PermissionMode>,
    /// The folders, on the machine that keeps it, its sessions may work
    /// in.
    pub folders: Folders,
}

/// Where a linked machine's sessions may work on the machine that keeps
/// its grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folders {
    /// Any folder.
    Any,
    /// Only in these, each with everything under it; empty for none.
    Only(Vec<PathBuf>),
}

impl Default for Grant {
    /// What a new link may do: start sessions, up to Bypass, in any folder.
    fn default() -> Self {
        Self::from_wire(LinkGrant::default())
    }
}

impl Grant {
    pub(crate) fn from_wire(grant: LinkGrant) -> Self {
        Self {
            sessions: grant.sessions,
            up_to: PermissionMode::from_wire(grant.max_permission_mode),
            folders: grant.folders.map_or(Folders::Any, Folders::Only),
        }
    }

    pub(crate) fn to_wire(&self) -> LinkGrant {
        let mode = self.up_to.unwrap_or(PermissionMode::Plan).to_wire();
        let grant = LinkGrant::default().up_to(mode);
        let grant = match &self.folders {
            Folders::Only(folders) => grant.in_folders(folders.clone()),
            Folders::Any => grant,
        };
        if self.sessions {
            grant
        } else {
            grant.without_sessions()
        }
    }
}

/// A machine linked with a daemon's, as that daemon knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineLink {
    /// The linked machine's daemon.
    pub machine: DaemonId,
    /// What the daemon calls it, which [`Daemon::unlink_machine`] and
    /// [`Daemon::set_grant`] take.
    pub name: String,
    /// Whether the two are connected now, as the daemon sees it.
    pub state: LinkState,
    /// How their connection crosses the network, when the overlay said.
    pub path: Option<LinkPath>,
    /// What it may do on the listing machine, which that one keeps.
    pub may_here: Grant,
    /// What the listing machine may do on it, as it last reported; `None`
    /// until it has.
    pub may_there: Option<Grant>,
}

impl MachineLink {
    fn from_wire(machine: LinkedMachine) -> Self {
        Self {
            machine: machine.identity.id,
            name: machine.name,
            state: machine.state,
            path: machine.path,
            may_here: Grant::from_wire(machine.may_here),
            may_there: machine.may_there.map(Grant::from_wire),
        }
    }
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
            .map(MachineLink::from_wire)
            .collect())
    }

    /// Unlinks machine `name`, as [`MachineLink::name`] says it, on both
    /// sides while the two are connected; the other side learns later
    /// otherwise. Returns whether it was linked: `false` is no error.
    ///
    /// # Errors
    ///
    /// As [`MeshError`] says.
    pub async fn unlink_machine(&self, name: &str) -> Result<bool, MeshError> {
        let unlinked = self
            .client
            .request::<methods::MeshUnlink>(&MeshUnlinkParams::new(name))
            .await?;
        Ok(unlinked.unlinked)
    }

    /// Lets machine `name`, as [`MachineLink::name`] says it, do `grant`
    /// on this machine from now on, and answers the grant kept.
    ///
    /// # Errors
    ///
    /// [`MeshError::NotLinked`] when it is no longer linked, else as
    /// [`MeshError`] says.
    pub async fn set_grant(&self, name: &str, grant: &Grant) -> Result<Grant, MeshError> {
        let set = self
            .client
            .request::<methods::MeshGrantSet>(&MeshGrantSetParams::new(name, grant.to_wire()))
            .await?;
        Ok(Grant::from_wire(set.grant))
    }

    /// Renames this machine `name`, and answers the name kept. Machines
    /// linked with it already keep the name they know it by; those it
    /// links with later get the new one.
    ///
    /// # Errors
    ///
    /// As [`MeshError`] says; a name the daemon refuses is
    /// [`MeshError::Daemon`].
    pub async fn rename_machine(&self, name: &str) -> Result<String, MeshError> {
        let renamed = self
            .client
            .request::<methods::MeshRename>(&MeshRenameParams::new(name))
            .await?;
        Ok(renamed.this_machine.name)
    }

    /// Turns this machine's bridge on, unless it listens already.
    async fn listen(&self) -> Result<(), MeshError> {
        self.client
            .request::<methods::MeshListen>(&MeshListenParams::default())
            .await?;
        Ok(())
    }
}

/// Which of the two machines [`link_machines`] was linking failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkSide {
    /// The machine whose link code the other redeems.
    From,
    /// The machine that redeems it.
    To,
    /// Either: redeeming the code needed a newer Rho on one of them, and
    /// the daemon's message names which.
    Either,
}

/// Why [`link_machines`] linked nothing: on which machine, and why.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{error}")]
pub struct LinkError {
    /// The machine that failed.
    pub side: LinkSide,
    /// Why.
    pub error: MeshError,
}

/// Links machines `from` and `to` both ways, in the one action a person
/// takes: each turns its bridge on unless it listens already, so either
/// can reach the other; `from` mints a one-time link code, and `to`
/// redeems it, so each keeps the other with a default [`Grant`]. Answers
/// `from` as `to` now lists it.
///
/// # Errors
///
/// The first machine that failed, and why: [`MeshError::NeedsUpdate`]
/// when a Rho can't link, [`MeshError::SameMachine`] when both are one,
/// [`MeshError::AlreadyLinked`] when either lists the other already,
/// [`MeshError::CannotListen`] when a bridge could not be turned on,
/// [`MeshError::LinkFailed`] when `to` reached no bridge of `from`.
/// Nothing is linked then.
pub async fn link_machines(from: &Daemon, to: &Daemon) -> Result<MachineLink, LinkError> {
    let on = |side| move |error| LinkError { side, error };
    // A Rho that links machines names its daemon in its hello.
    let id_of = |daemon: &Daemon, side| match daemon.info().identity() {
        Some(identity) if daemon.info().links_machines() => Ok(identity.id.clone()),
        _ => Err(on(side)(MeshError::NeedsUpdate(
            "its Rho can't link machines".to_owned(),
        ))),
    };
    let (from_id, to_id) = (id_of(from, LinkSide::From)?, id_of(to, LinkSide::To)?);
    if from_id == to_id {
        return Err(on(LinkSide::To)(MeshError::SameMachine));
    }
    // Linking again would reset what each lets the other do; a half an
    // unlink on one side only left counts too.
    for (daemon, other, side) in [(to, &from_id, LinkSide::To), (from, &to_id, LinkSide::From)] {
        let listed = daemon
            .links()
            .await
            .map_err(|error| on(side)(error.into()))?;
        if listed.iter().any(|link| link.machine == *other) {
            return Err(on(side)(MeshError::AlreadyLinked));
        }
    }
    for (daemon, side) in [(from, LinkSide::From), (to, LinkSide::To)] {
        daemon.listen().await.map_err(on(side))?;
    }
    let code = from
        .client
        .request::<methods::MeshLinkCode>(&MeshLinkCodeParams::default())
        .await
        .map_err(|error| on(LinkSide::From)(error.into()))?;
    let linked = to
        .client
        .request::<methods::MeshLink>(&MeshLinkParams::new(code.pairing))
        .await
        .map_err(|error| match MeshError::from(error) {
            error @ MeshError::NeedsUpdate(_) => on(LinkSide::Either)(error),
            error => on(LinkSide::To)(error),
        })?;
    Ok(MachineLink::from_wire(linked.machine))
}
