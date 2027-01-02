//! Adding linked machines through one machine the client reaches.
//!
//! On machine A's socket or paired with A by code, the client asks A to vouch for
//! it to each machine A's links list ([`Daemon::vouch`]). A asks that
//! machine, B, which mints an ordinary one-time pairing, and the client
//! redeems it directly at B's bridge, under its own [`DeviceClientId`],
//! for a token of B's own ([`add_through`]). The token never passes
//! through A, and A keeps nothing of the join: a [`Join`] is the client's
//! own record of it, which says which machines to try when
//! ([`Join::due`]). A machine asleep or unreachable is tried again once
//! A's links show it online, and one whose Rho takes no vouch once they
//! show it reports whether it accepts one, as a Rho 3.19 does. A code that
//! expires before the client redeems it is asked for again, once.

use rho_protocol::{DaemonId, DaemonIdentity, DeviceClientId, LinkState, VouchRefusal};

use crate::bridge::shown_name;
use crate::{
    BridgeAddress, BridgePaste, BridgeRefusal, BridgeToken, Daemon, LocalNetwork, MachineLink,
    MeshError,
};

/// A machine added through another: who it is, where its bridge is, and
/// the token it made for this client. Keep it as any bridge machine's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    /// The machine, as it names itself.
    pub machine: DaemonIdentity,
    /// Its bridge's address.
    pub address: BridgeAddress,
    /// Its token for this client: a secret.
    pub token: BridgeToken,
}

/// Why a machine wasn't added through another (the design's §6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotAdded {
    /// It is asleep or unreachable from the machine vouching, or not
    /// connected to it yet: tried again once it is online.
    Asleep,
    /// Its Rho takes no vouch: tried again once it reports that it does,
    /// as after an update to 3.19.
    NeedsUpdate,
    /// The link reports that it won't accept a vouch. Retry only when
    /// it explicitly reports that it will.
    VouchBlocked,
    /// A policy refusal contradicted the last acceptance report. Wait for
    /// that stale report to clear before trusting acceptance again.
    StaleAcceptance,
    /// A vouch was refused for this device. Pair with it directly.
    PairDirectly,
    /// It minted a pairing, but its bridge couldn't be reached from here:
    /// it made no token.
    Unreachable {
        /// Its bridge's address.
        address: BridgeAddress,
        /// Why, for people.
        why: String,
    },
    /// Its codes expired before they were redeemed, twice.
    Expired,
    /// Anything else, as `why` says, such as the connection to the machine
    /// vouching went.
    Failed(String),
}

/// Adds machine `link`, which `via` lists among its links, through `via`,
/// for this client, `client`, called `device_name` there: `via` vouches for
/// it, and the pairing that machine mints is redeemed at its bridge, its
/// `ws://` crossing the private networks `trusted`. A code that expired is
/// asked for again, once. Nothing is asked of a machine whose link isn't
/// online, or that said it accepts no vouch.
///
/// # Errors
///
/// Why the machine wasn't added, as [`NotAdded`] says.
pub async fn add_through(
    via: &Daemon,
    link: &MachineLink,
    client: &DeviceClientId,
    device_name: &str,
    trusted: &[LocalNetwork],
) -> Result<Added, NotAdded> {
    add_through_checked(via, link, client, device_name, trusted, &[])
        .await
        .map_err(AddFailure::reason)
}

/// A join failure with the network decision intact for interactive clients.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddFailure {
    /// Before socket introductions, the missing listener can be on the first machine.
    NoBridge(String),
    /// The destination's pairing service needs an update.
    TooOld(String),
    /// This address is already registered. No code was redeemed.
    Registered(BridgeAddress),
    /// The machine refused the connection, or it needs explicit network trust.
    Refused(Box<BridgeAddress>, BridgeRefusal),
    /// Other join outcomes.
    Other(NotAdded),
}

impl AddFailure {
    /// The outcome for [`Join::finish`].
    pub fn reason(self) -> NotAdded {
        match self {
            Self::NoBridge(message) | Self::TooOld(message) => NotAdded::Failed(message),
            Self::Registered(address) => {
                NotAdded::Failed(format!("{address} is already registered"))
            }
            Self::Refused(address, refusal) => NotAdded::Unreachable {
                address: *address,
                why: refusal.to_string(),
            },
            Self::Other(why) => why,
        }
    }
}

impl From<NotAdded> for AddFailure {
    fn from(why: NotAdded) -> Self {
        Self::Other(why)
    }
}

/// Like [`add_through`], retaining a refusal so the client can offer network trust.
///
/// # Errors
/// Returns the refusal or the reason the join failed.
pub async fn add_through_checked(
    via: &Daemon,
    link: &MachineLink,
    client: &DeviceClientId,
    device_name: &str,
    trusted: &[LocalNetwork],
    registered: &[BridgeAddress],
) -> Result<Added, AddFailure> {
    match link.state {
        LinkState::Online { .. } => {}
        LinkState::NeedsUpdate { .. } => return Err(NotAdded::NeedsUpdate.into()),
        _ => return Err(NotAdded::Asleep.into()),
    }
    if link.vouch_accepted == Some(false) {
        return Err(NotAdded::VouchBlocked.into());
    }
    let mut expired = false;
    loop {
        let pairing =
            via.request_vouch(&link.machine, client)
                .await
                .map_err(|error| match error {
                    rho_protocol::ClientError::Rpc { error, .. }
                        if error.error_code() == Some(rho_protocol::ErrorCode::BridgeNotSetUp) =>
                    {
                        AddFailure::NoBridge(error.message)
                    }
                    other => not_vouched(&other.into(), link).into(),
                })?;
        if pairing.machine.id != link.machine {
            return Err(NotAdded::Failed("pairing for a different machine".to_owned()).into());
        }
        let Ok(BridgePaste::Code { address, code, .. }) = BridgePaste::read(&pairing.pairing)
        else {
            return Err(NotAdded::Failed(format!(
                "{} sent a pairing that isn't a one-time code",
                link.name
            ))
            .into());
        };
        if registered.contains(&address) {
            return Err(AddFailure::Registered(address));
        }
        match redeem(&address, code, device_name, client, trusted).await {
            Ok(token) => {
                // The name goes in the settings, so is cleaned as a pasted
                // one is.
                let name = shown_name(&pairing.machine.name);
                return Ok(Added {
                    machine: DaemonIdentity::new(pairing.machine.id, name),
                    address,
                    token,
                });
            }
            Err(Redeemed::Expired) if !expired => expired = true,
            Err(Redeemed::Expired) => return Err(NotAdded::Expired.into()),
            Err(Redeemed::Refused(refusal)) => {
                return Err(AddFailure::Refused(Box::new(address), refusal))
            }
            Err(Redeemed::TooOld(why)) => return Err(AddFailure::TooOld(why)),
            Err(Redeemed::Unreachable(why)) => {
                return Err(NotAdded::Unreachable { address, why }.into());
            }
            Err(Redeemed::Failed(why)) => return Err(NotAdded::Failed(why).into()),
        }
    }
}

/// What a vouch's refusal, or failure, means for the machine.
fn not_vouched(error: &MeshError, link: &MachineLink) -> NotAdded {
    match error {
        MeshError::Refused { refusal, message } => match refusal {
            VouchRefusal::Unavailable { .. } | VouchRefusal::NoAnswer => NotAdded::Asleep,
            VouchRefusal::NeedsUpdate => NotAdded::NeedsUpdate,
            VouchRefusal::NotAccepted | VouchRefusal::GrantLowered => {
                if link.vouch_accepted == Some(true) {
                    NotAdded::StaleAcceptance
                } else {
                    NotAdded::VouchBlocked
                }
            }
            // A client the machine vouching doesn't know, as one paired with
            // a token rather than a code, or one vouched to it, pairs there
            // itself.
            VouchRefusal::UnknownClient | VouchRefusal::VouchedDevice { .. } => {
                NotAdded::PairDirectly
            }
            _ => NotAdded::Failed(message.clone()),
        },
        MeshError::NeedsUpdate(_) => NotAdded::NeedsUpdate,
        other => NotAdded::Failed(other.to_string()),
    }
}

/// Why a vouched code got no token.
#[cfg_attr(
    target_family = "wasm",
    expect(dead_code, reason = "a browser redeems nothing, so only fails")
)]
enum Redeemed {
    Expired,
    TooOld(String),
    Refused(BridgeRefusal),
    /// The bridge couldn't be reached, or refused the connection: why.
    Unreachable(String),
    Failed(String),
}

/// Redeems `code` at the bridge at `address`, as [`crate::redeem`] does.
#[cfg(not(target_family = "wasm"))]
async fn redeem(
    address: &BridgeAddress,
    code: crate::PairingCode,
    device_name: &str,
    client: &DeviceClientId,
    trusted: &[LocalNetwork],
) -> Result<BridgeToken, Redeemed> {
    use crate::PairError;

    let route = crate::BridgeRoute::new(address.clone());
    #[cfg(lan_trust)]
    let route = route.trusting(trusted.to_vec());
    #[cfg(not(lan_trust))]
    let _ = trusted;
    crate::redeem(route, code, device_name.to_owned(), client.clone())
        .await
        .map_err(|error| match error {
            PairError::Expired => Redeemed::Expired,
            PairError::Refused(refusal) => Redeemed::Refused(refusal),
            PairError::Failed(why) => Redeemed::Unreachable(why.to_string()),
            error @ PairError::TooOld => Redeemed::TooOld(error.to_string()),
            error @ PairError::Unknown => Redeemed::Failed(error.to_string()),
        })
}

/// A page redeems no code: its server does ([`crate::server::wire::LINKED`]).
#[cfg(target_family = "wasm")]
#[expect(clippy::unused_async, reason = "awaited as the native redeem is")]
async fn redeem(
    _: &BridgeAddress,
    _: crate::PairingCode,
    _: &str,
    _: &DeviceClientId,
    _: &[LocalNetwork],
) -> Result<BridgeToken, Redeemed> {
    Err(Redeemed::Failed("a page redeems no code itself".to_owned()))
}

/// Where one machine of a [`Join`] is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinStep {
    /// Not tried yet.
    Pending,
    /// Being added now.
    Adding,
    /// Added.
    Added,
    /// Not added, as it says.
    NotAdded(NotAdded),
}

/// One machine of a [`Join`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinRow {
    /// The machine, as the machine vouching calls it.
    pub machine: DaemonIdentity,
    /// Where it is.
    pub step: JoinStep,
}

/// A client's record of adding the machines one machine is linked with
/// through it, one row each. It holds no connection: its owner calls
/// [`add_through`] for each machine [`Self::due`] names, as the machine
/// vouching's links are read, and says how each went ([`Self::finish`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Join {
    rows: Vec<JoinRow>,
}

impl Join {
    /// A join of each machine of `links` but those `skip` names, as ones
    /// this client reaches already, and those unlinked.
    pub fn new(links: &[MachineLink], skip: &[DaemonId]) -> Self {
        let rows = links
            .iter()
            .filter(|link| !skip.contains(&link.machine))
            .filter(|link| !matches!(link.state, LinkState::Unlinked { .. }))
            .map(|link| JoinRow {
                machine: DaemonIdentity::new(link.machine.clone(), shown_name(&link.name)),
                step: JoinStep::Pending,
            })
            .collect();
        Self { rows }
    }

    /// A join of `machines`, each not tried yet, as one taken up again
    /// after a restart.
    pub fn resume(machines: Vec<DaemonIdentity>) -> Self {
        let rows = machines
            .into_iter()
            .map(|machine| JoinRow {
                machine: DaemonIdentity::new(machine.id, shown_name(&machine.name)),
                step: JoinStep::Pending,
            })
            .collect();
        Self { rows }
    }

    /// Add another selection without restarting work or losing waiting machines.
    /// An explicit selection can add a machine removed since an earlier join.
    pub fn include(&mut self, machines: Vec<DaemonIdentity>) {
        for selected in Self::resume(machines).rows {
            match self.row_mut(&selected.machine.id) {
                Some(row) if row.step == JoinStep::Adding => {}
                Some(row) => *row = selected,
                None => self.rows.push(selected),
            }
        }
    }

    /// Retire a pending or failed attempt after the machine was added another way.
    pub fn retire(&mut self, machine: &DaemonId) {
        self.rows.retain(|row| {
            row.machine.id != *machine || matches!(row.step, JoinStep::Added | JoinStep::Adding)
        });
    }

    /// Each machine, in selection order.
    pub fn rows(&self) -> &[JoinRow] {
        &self.rows
    }

    /// How many machines were added.
    pub fn added(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| row.step == JoinStep::Added)
            .count()
    }

    /// The machines to resume after a restart: each not tried
    /// yet or being added, each asleep, and each whose Rho needs an update.
    /// Policy refusals are reconsidered only in the current run.
    pub fn waiting(&self) -> Vec<DaemonIdentity> {
        self.rows
            .iter()
            .filter(|row| Self::waits(&row.step))
            .map(|row| row.machine.clone())
            .collect()
    }

    /// Whether to save a machine at `step` for the next run.
    fn waits(step: &JoinStep) -> bool {
        matches!(
            step,
            JoinStep::Pending
                | JoinStep::Adding
                | JoinStep::NotAdded(NotAdded::Asleep | NotAdded::NeedsUpdate)
        )
    }

    /// The links of `links` to try now, each marked as being added: each
    /// machine not tried yet, each asleep that is online now, and each
    /// whose Rho needed an update that now reports whether it accepts a
    /// vouch, and each blocked link now accepting vouches. A waiting machine
    /// that `links` no longer lists,
    /// or lists unlinked, or that `known` names, as one this client reaches
    /// already, leaves the join.
    pub fn due(&mut self, links: &[MachineLink], known: &[DaemonId]) -> Vec<MachineLink> {
        self.due_except(links, known, &[])
    }

    /// Like [`Self::due`], but defer (don't forget) machines being added by another route.
    pub fn due_except(
        &mut self,
        links: &[MachineLink],
        known: &[DaemonId],
        busy: &[DaemonId],
    ) -> Vec<MachineLink> {
        let listed = |id: &DaemonId| {
            links.iter().find(|link| {
                link.machine == *id && !matches!(link.state, LinkState::Unlinked { .. })
            })
        };
        self.rows.retain(|row| {
            let idle = (Self::waits(&row.step) && row.step != JoinStep::Adding)
                || matches!(
                    row.step,
                    JoinStep::NotAdded(NotAdded::VouchBlocked | NotAdded::StaleAcceptance)
                );
            !idle || (listed(&row.machine.id).is_some() && !known.contains(&row.machine.id))
        });
        let mut due = Vec::new();
        for row in &mut self.rows {
            let Some(link) = listed(&row.machine.id) else {
                continue;
            };
            let online = matches!(link.state, LinkState::Online { .. });
            if row.step == JoinStep::NotAdded(NotAdded::StaleAcceptance)
                && link.vouch_accepted != Some(true)
            {
                row.step = JoinStep::NotAdded(NotAdded::VouchBlocked);
            }
            let now = match &row.step {
                JoinStep::Pending => true,
                JoinStep::NotAdded(NotAdded::Asleep) => online,
                JoinStep::NotAdded(NotAdded::VouchBlocked) => {
                    online && link.vouch_accepted == Some(true)
                }
                JoinStep::NotAdded(NotAdded::NeedsUpdate) => {
                    online && link.vouch_accepted.is_some()
                }
                JoinStep::Adding | JoinStep::Added | JoinStep::NotAdded(_) => false,
            };
            if now && !busy.contains(&row.machine.id) {
                row.step = JoinStep::Adding;
                due.push(link.clone());
            }
        }
        due
    }

    /// Says how adding `machine` went.
    pub fn finish(&mut self, machine: &DaemonId, outcome: Result<(), NotAdded>) {
        if let Some(row) = self.row_mut(machine) {
            row.step = match outcome {
                Ok(()) => JoinStep::Added,
                Err(why) => JoinStep::NotAdded(why),
            };
        }
    }

    /// A person asks to try `machine` again, as after its code expired or
    /// its bridge couldn't be reached: it is tried as the links are next
    /// read.
    pub fn try_again(&mut self, machine: &DaemonId) {
        if let Some(row) = self.row_mut(machine) {
            if matches!(row.step, JoinStep::NotAdded(_)) {
                row.step = JoinStep::Pending;
            }
        }
    }

    fn row_mut(&mut self, machine: &DaemonId) -> Option<&mut JoinRow> {
        self.rows.iter_mut().find(|row| row.machine.id == *machine)
    }
}

#[cfg(test)]
mod tests {
    use rho_protocol::AwayReason;

    use super::*;
    use crate::Grant;

    fn id(n: u8) -> DaemonId {
        DaemonId::new(format!("00000000-0000-4000-8000-0000000000{n:02x}")).expect("a UUID")
    }

    fn link(n: u8, state: LinkState, vouch_accepted: Option<bool>) -> MachineLink {
        MachineLink {
            machine: id(n),
            name: format!("m{n}"),
            state,
            update_here: false,
            path: None,
            may_here: Grant::default(),
            may_there: None,
            vouch_accepted,
        }
    }

    fn online() -> LinkState {
        LinkState::Online {
            since: 1,
            rtt_ms: None,
        }
    }

    fn asleep() -> LinkState {
        LinkState::Asleep {
            since: 1,
            reason: AwayReason::Sleep,
        }
    }

    fn names(due: &[MachineLink]) -> Vec<&str> {
        due.iter().map(|link| link.name.as_str()).collect()
    }

    /// Each machine is tried once as the join starts; one asleep is tried
    /// again only once it shows online, one needing an update only once it
    /// reports on vouches, and none while it is being added.
    #[test]
    fn a_machine_is_tried_again_only_when_its_link_says_it_can_be() {
        let mut join = Join::new(
            &[
                link(1, asleep(), None),
                link(2, online(), None),
                link(3, online(), Some(true)),
            ],
            &[id(3)],
        );
        let links = [link(1, asleep(), None), link(2, online(), None)];
        assert_eq!(names(&join.due(&links, &[])), ["m1", "m2"]);
        assert!(
            join.due(&links, &[]).is_empty(),
            "nothing twice while adding"
        );
        join.finish(&id(1), Err(NotAdded::Asleep));
        join.finish(&id(2), Err(NotAdded::NeedsUpdate));
        assert!(
            join.due(&links, &[]).is_empty(),
            "both wait for their links"
        );
        assert_eq!(join.waiting().len(), 2);

        let woke = [link(1, online(), Some(true)), link(2, online(), None)];
        assert!(
            join.due_except(&woke, &[], &[id(1)]).is_empty(),
            "another route is trying m1"
        );
        assert_eq!(join.waiting().len(), 2);
        assert_eq!(names(&join.due(&woke, &[])), ["m1"]);
        join.finish(&id(1), Ok(()));
        let updated = [link(1, online(), Some(true)), link(2, online(), Some(true))];
        assert_eq!(names(&join.due(&updated, &[])), ["m2"]);
        join.finish(&id(2), Err(NotAdded::PairDirectly));
        assert!(
            join.due(&updated, &[]).is_empty(),
            "a refusal waits for a person"
        );
        assert_eq!(join.added(), 1);
        assert_eq!(join.waiting(), Vec::<DaemonIdentity>::new());
    }

    /// A machine waiting leaves the join once the machine vouching stops
    /// listing it or lists it unlinked, or once this client reaches it
    /// another way; one added stays.
    #[test]
    fn a_machine_no_longer_to_add_leaves_the_join() {
        let links = [
            link(1, asleep(), None),
            link(2, asleep(), None),
            link(3, online(), None),
            link(4, online(), None),
        ];
        let mut join = Join::new(&links, &[]);
        join.due(&links, &[]);
        join.finish(&id(1), Err(NotAdded::Asleep));
        join.finish(&id(2), Err(NotAdded::Asleep));
        join.finish(&id(3), Err(NotAdded::Asleep));
        join.finish(&id(4), Ok(()));
        let unlinked = LinkState::Unlinked { since: 2 };
        let now = [
            link(2, unlinked, None),
            link(3, online(), None),
            link(4, online(), None),
        ];
        assert!(join.due(&now, &[id(3), id(4)]).is_empty(), "nothing is due");
        let left: Vec<&str> = join
            .rows()
            .iter()
            .map(|row| row.machine.name.as_str())
            .collect();
        assert_eq!(left, ["m4"]);
    }

    /// A later selection leaves other waiting and in-flight machines alone.
    #[test]
    fn try_again_retries_a_failure_but_not_an_added_machine() {
        let links = [
            link(1, online(), None),
            link(2, online(), None),
            link(3, online(), None),
            link(4, asleep(), None),
            link(5, online(), None),
        ];
        let mut join = Join::new(&links[..4], &[]);
        join.due(&links, &[]);
        join.finish(&id(1), Err(NotAdded::Expired));
        join.finish(&id(2), Ok(()));
        join.finish(&id(4), Err(NotAdded::Asleep));
        join.include(vec![
            DaemonIdentity::new(id(3), "m3"),
            DaemonIdentity::new(id(5), "m5"),
        ]);
        join.try_again(&id(1));
        join.try_again(&id(2));
        assert_eq!(names(&join.due(&links, &[])), ["m1", "m5"]);
        assert_eq!(join.waiting().len(), 4);
    }
}
