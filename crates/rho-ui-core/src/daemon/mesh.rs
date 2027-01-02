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
    methods, ClientError, DaemonId, ErrorCode, LinkGrant, LinkGrantFolders, LinkState,
    LinkedMachine, MeshGrantSetParams, MeshGrantUpdateParams, MeshLinkCodeParams, MeshLinkParams,
    MeshListParams, MeshListenParams, MeshListenResponse, MeshRenameParams, MeshUnlinkParams,
    VouchRefusal,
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
    /// A machine made no pairing or link for a vouch (`VouchRefused`, rho
    /// 3.19 on), as `refusal` says, in the daemon's `message`.
    #[error("{message}")]
    Refused {
        /// Why.
        refusal: VouchRefusal,
        /// Why, in the daemon's words.
        message: String,
    },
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
        if let Some(why) = VouchRefusal::of(refusal) {
            return Self::Refused {
                refusal: why,
                message,
            };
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
    /// leaves it as it is.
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

/// A change to some parts of a [`Grant`]: each part it names is set, and
/// the rest stay as the machine that keeps the grant has them, a part Rho
/// UI doesn't know included.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrantChange {
    /// Sets [`Grant::sessions`].
    pub sessions: Option<bool>,
    /// Sets [`Grant::up_to`].
    pub up_to: Option<PermissionMode>,
    /// Sets [`Grant::folders`]. `Only` must name at least one folder: Rho
    /// keeps no grant of none.
    pub folders: Option<Folders>,
}

impl GrantChange {
    /// This change, then `later`: each part `later` names wins.
    #[must_use]
    pub fn then(self, later: Self) -> Self {
        Self {
            sessions: later.sessions.or(self.sessions),
            up_to: later.up_to.or(self.up_to),
            folders: later.folders.or(self.folders),
        }
    }

    /// `grant` with this change made.
    #[must_use]
    pub fn applied_to(&self, grant: &Grant) -> Grant {
        Grant {
            sessions: self.sessions.unwrap_or(grant.sessions),
            up_to: self.up_to.or(grant.up_to),
            folders: self
                .folders
                .clone()
                .unwrap_or_else(|| grant.folders.clone()),
        }
    }

    /// This change without the parts `landed` names, as once it set them
    /// again.
    #[must_use]
    pub fn without(self, landed: &Self) -> Self {
        Self {
            sessions: self.sessions.filter(|_| landed.sessions.is_none()),
            up_to: self.up_to.filter(|_| landed.up_to.is_none()),
            folders: self.folders.filter(|_| landed.folders.is_none()),
        }
    }

    /// The change `update` asks for; a part of a kind this crate doesn't
    /// know reads as not named, which a daemon refuses before it changes
    /// anything. The fake daemon records what it took with it.
    #[cfg(all(feature = "test-support", local))]
    pub(crate) fn from_wire(update: &MeshGrantUpdateParams) -> Self {
        Self {
            sessions: update.sessions,
            up_to: update
                .max_permission_mode
                .and_then(PermissionMode::from_wire),
            folders: match &update.folders {
                Some(LinkGrantFolders::Any) => Some(Folders::Any),
                Some(LinkGrantFolders::Only { folders }) => Some(Folders::Only(folders.clone())),
                _ => None,
            },
        }
    }

    /// The `rho/mesh/grant/update` that makes this change to what
    /// `machine` may do: only the parts it names.
    fn to_wire(&self, machine: &DaemonId) -> MeshGrantUpdateParams {
        let Self {
            sessions,
            up_to,
            folders,
        } = self;
        let mut update = MeshGrantUpdateParams::new(machine.as_str());
        if let Some(sessions) = sessions {
            update = update.with_sessions(*sessions);
        }
        if let Some(mode) = up_to {
            update = update.with_max_permission_mode(mode.to_wire());
        }
        if let Some(folders) = folders {
            update = update.with_folders(match folders {
                Folders::Any => LinkGrantFolders::Any,
                Folders::Only(folders) => LinkGrantFolders::Only {
                    folders: folders.clone(),
                },
            });
        }
        update
    }
}

/// A machine linked with a daemon's, as that daemon knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineLink {
    /// The linked machine's daemon.
    pub machine: DaemonId,
    /// What the daemon calls it, which [`Daemon::unlink_machine`] takes.
    pub name: String,
    /// Whether the two are connected now, as the daemon sees it.
    pub state: LinkState,
    /// Whether the daemon itself needs the update in
    /// [`LinkState::NeedsUpdate`], its Rho being the older of the two.
    pub update_here: bool,
    /// How their connection crosses the network, when the overlay said.
    pub path: Option<LinkPath>,
    /// What it may do on the listing machine, which that one keeps.
    pub may_here: Grant,
    /// What the listing machine may do on it, as it last reported; `None`
    /// until it has.
    pub may_there: Option<Grant>,
    /// Whether it accepts a device the listing machine vouches for, as it
    /// last reported; `None` until it has, as a Rho before 3.19 never does.
    pub vouch_accepted: Option<bool>,
}

impl MachineLink {
    /// `machine` as the daemon on rho `version` lists it.
    pub(super) fn from_wire(machine: LinkedMachine, version: &str) -> Self {
        let parsed = |version: &str| semver::Version::parse(version).ok();
        let update_here = match &machine.state {
            LinkState::NeedsUpdate { version: there } => parsed(there)
                .zip(parsed(version))
                .is_some_and(|(there, here)| there > here),
            _ => false,
        };
        Self {
            update_here,
            machine: machine.identity.id,
            name: machine.name,
            state: machine.state,
            path: machine.path,
            may_here: Grant::from_wire(machine.may_here),
            may_there: machine.may_there.map(Grant::from_wire),
            vouch_accepted: machine.vouch_accepted,
        }
    }
}

/// A daemon's machines, as `rho/mesh/list` lists them: its links, where
/// its own bridge is, whether it accepts devices they vouch for, and the
/// machines it removed that linked machines have yet to unlink.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mesh {
    /// The machines it is linked with.
    pub links: Vec<MachineLink>,
    /// Where others reach its bridge, as set up there, whether or not the
    /// bridge runs now; `None` while none is set up.
    pub url: Option<String>,
    /// Whether it accepts devices its linked machines vouch for (rho 3.19
    /// on); `None` from an older daemon.
    pub vouch_accepted: Option<bool>,
    /// Each machine removed everywhere that some linked machines have yet
    /// to unlink (rho 3.19 on).
    pub removals: Vec<rho_protocol::PendingRemoval>,
}

impl Daemon {
    /// The machines this daemon is linked with. Empty from a daemon that
    /// doesn't link machines, which isn't asked.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn links(&self) -> Result<Vec<MachineLink>, DaemonError> {
        Ok(self.mesh().await?.links)
    }

    /// This daemon's machines, as [`Mesh`] says. Empty from a daemon that
    /// doesn't link machines, which isn't asked.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request or the connection is gone.
    pub async fn mesh(&self) -> Result<Mesh, DaemonError> {
        if !self.info.links_machines() {
            return Ok(Mesh::default());
        }
        let list = self
            .client
            .request::<methods::MeshList>(&MeshListParams::default())
            .await?;
        Ok(Mesh {
            links: list
                .machines
                .into_iter()
                .map(|machine| MachineLink::from_wire(machine, self.info.version()))
                .collect(),
            url: list.url,
            vouch_accepted: list.vouch_accepted,
            removals: list.removals,
        })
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

    /// Makes `change` to what machine `link` may do on this one, and
    /// answers the grant kept. Where the daemon updates grants (rho 3.17
    /// on), it sends only the parts `change` names, naming the machine by
    /// its daemon's id, so a rename meanwhile doesn't matter; from rho
    /// 3.16, it sets the whole grant, `change` made to the one last read,
    /// by the name `link` has.
    ///
    /// # Errors
    ///
    /// [`MeshError::NotLinked`] when it is no longer linked;
    /// [`MeshError::NeedsUpdate`], sending nothing, when the daemon sets
    /// only whole grants and the grant's mode is one a newer Rho named,
    /// which Rho UI can't send back; else as [`MeshError`] says.
    pub async fn change_grant(
        &self,
        link: &MachineLink,
        change: &GrantChange,
    ) -> Result<Grant, MeshError> {
        let kept = if self.info.updates_grants() {
            self.client
                .request::<methods::MeshGrantUpdate>(&change.to_wire(&link.machine))
                .await?
        } else {
            let grant = change.applied_to(&link.may_here);
            if grant.up_to.is_none() {
                return Err(MeshError::NeedsUpdate(
                    "its Rho can't keep a mode a newer Rho set; update Rho there".to_owned(),
                ));
            }
            let grant = grant.to_wire();
            self.client
                .request::<methods::MeshGrantSet>(&MeshGrantSetParams::new(&link.name, grant))
                .await?
        };
        Ok(Grant::from_wire(kept.grant))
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

    /// Turns this machine's bridge on, unless it listens already: a
    /// network listener that stays on across reboots, so ask a person
    /// first. It listens where [`Mesh::url`] says it was set up, or else on
    /// the machine's Tailscale or `NetBird` address, port 8766. Answers where
    /// others reach it, and `notes` to show the person. Rho has no call to
    /// turn it off: `rho daemon bridge remove` there does.
    ///
    /// # Errors
    ///
    /// [`MeshError::CannotListen`] when a person must enable something on
    /// the machine first, else as [`MeshError`] says.
    pub async fn listen(&self) -> Result<MeshListenResponse, MeshError> {
        Ok(self.listen_reply().await?)
    }

    async fn listen_reply(&self) -> Result<MeshListenResponse, ClientError> {
        self.client
            .request::<methods::MeshListen>(&MeshListenParams::default())
            .await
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
    from.link_with_listen(to, |_, _| {}).await
}

impl Daemon {
    /// Like [`link_machines`], with this machine issuing the code. Reports
    /// each bridge's reply as it arrives: a bridge stays on and its notes
    /// still matter if the next step fails.
    ///
    /// # Errors
    ///
    /// As for [`link_machines`]. A structured listen refusal is also
    /// reported to `listen` before returning the error.
    pub async fn link_with_listen(
        &self,
        to: &Self,
        listen: impl FnMut(LinkSide, Result<MeshListenResponse, ListenRefusal>),
    ) -> Result<MachineLink, LinkError> {
        link(self, to, listen).await
    }
}

async fn link(
    from: &Daemon,
    to: &Daemon,
    mut report: impl FnMut(LinkSide, Result<MeshListenResponse, ListenRefusal>),
) -> Result<MachineLink, LinkError> {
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
        let reply = daemon.listen_reply().await.map_err(|error| {
            if let ClientError::Rpc { error: rpc, .. } = &error {
                if let Some(refusal) = ListenRefusal::of(rpc) {
                    report(side, Err(refusal));
                }
            }
            on(side)(error.into())
        })?;
        report(side, Ok(reply));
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
    Ok(MachineLink::from_wire(linked.machine, to.info.version()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn machine() -> DaemonId {
        DaemonId::new("00000000-0000-4000-8000-000000000001").expect("a hyphenated UUID")
    }

    /// The update a change sends, as JSON.
    fn sent(change: &GrantChange) -> serde_json::Value {
        serde_json::to_value(change.to_wire(&machine())).expect("an update serializes")
    }

    /// Each edit sends its own part alone, naming the machine by its id,
    /// so a part another client changed, or one Rho UI doesn't know, stays
    /// as the keeper has it.
    #[test]
    fn an_update_names_only_the_part_changed() {
        let id = machine().to_string();
        let sessions = GrantChange {
            sessions: Some(false),
            ..GrantChange::default()
        };
        assert_eq!(sent(&sessions), json!({"machine": id, "sessions": false}));
        let mode = GrantChange {
            up_to: Some(PermissionMode::AllowEdits),
            ..GrantChange::default()
        };
        assert_eq!(
            sent(&mode),
            json!({"machine": id, "max_permission_mode": "allow_edits"})
        );
        let only = GrantChange {
            folders: Some(Folders::Only(vec!["/srv/src".into()])),
            ..GrantChange::default()
        };
        assert_eq!(
            sent(&only),
            json!({"machine": id, "folders": {"kind": "only", "folders": ["/srv/src"]}})
        );
        let any = GrantChange {
            folders: Some(Folders::Any),
            ..GrantChange::default()
        };
        assert_eq!(
            sent(&any),
            json!({"machine": id, "folders": {"kind": "any"}})
        );
    }

    /// A failure stands until each part it named lands again, one change
    /// at a time or together.
    #[test]
    fn a_landed_change_leaves_the_parts_it_didnt_name() {
        let failed = GrantChange {
            sessions: Some(false),
            up_to: Some(PermissionMode::Plan),
            ..GrantChange::default()
        };
        let switch = GrantChange {
            sessions: Some(true),
            ..GrantChange::default()
        };
        let mode = GrantChange {
            up_to: Some(PermissionMode::Auto),
            ..GrantChange::default()
        };
        let left = failed.without(&switch);
        assert_eq!(
            left,
            GrantChange {
                up_to: Some(PermissionMode::Plan),
                ..GrantChange::default()
            }
        );
        assert_eq!(left.without(&mode), GrantChange::default());
    }

    /// Changes asked of one link while another is on its way go as one,
    /// the later winning each part both name.
    #[test]
    fn a_later_change_wins_the_parts_both_name() {
        let first = GrantChange {
            sessions: Some(false),
            up_to: Some(PermissionMode::Plan),
            ..GrantChange::default()
        };
        let later = GrantChange {
            up_to: Some(PermissionMode::Auto),
            folders: Some(Folders::Any),
            ..GrantChange::default()
        };
        assert_eq!(
            first.then(later),
            GrantChange {
                sessions: Some(false),
                up_to: Some(PermissionMode::Auto),
                folders: Some(Folders::Any),
            }
        );
    }
}
