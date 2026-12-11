//! The fake machine's join once beyond vouching, as rho 3.19's: revoking a
//! client on every linked machine (`rho/device/revoke_everywhere`, listed
//! by `rho/device/revokes`), linking with every machine another is linked
//! with (`rho/mesh/link_all`), and removing a machine from all of them
//! (`rho/mesh/remove_everywhere`, listed as `removals`). What a linked
//! machine that isn't connected, or whose Rho is older, is owed waits
//! until [`FakeDaemon::set_link`] shows the two online, as rho's outbox
//! holds it.

use rho_protocol::{
    DaemonId, DaemonIdentity, DeviceClientId, DeviceRevokeEverywhereParams,
    DeviceRevokeEverywhereResponse, DeviceRevokesDismissParams, DeviceRevokesDismissResponse,
    DeviceRevokesResponse, JoinOutcome, JoinedMachine, LinkState, MeshLinkAllParams,
    MeshLinkAllResponse, MeshRemoveEverywhereParams, MeshRemoveEverywhereResponse, PendingRemoval,
    PendingRevoke, PendingRevokeState, RevokePendingOn, RpcError, VouchRefusal,
};

use super::{kept, link, lock, now, online, vouch_refused, with_vouches, Fake, Shared};
use crate::fake_daemon::FakeDaemon;

/// A revoke of a client a fake machine owes the linked machines that have
/// yet to take it.
#[derive(Debug)]
pub(super) struct OwedRevoke {
    client: DeviceClientId,
    /// What this machine called the client's device, if it was paired here.
    device: Option<String>,
    at: u64,
    pending: Vec<DaemonIdentity>,
}

/// A machine a fake machine removed everywhere, which the linked machines
/// of `pending` have yet to unlink.
#[derive(Debug)]
pub(super) struct OwedRemoval {
    machine: DaemonIdentity,
    pending: Vec<DaemonId>,
}

/// Each machine `machine` is linked with: who, the machine itself, and
/// how the link is. Taken holding only `machine`'s lock.
fn links_of(machine: &Shared) -> Vec<(DaemonIdentity, Option<Shared>, LinkState)> {
    lock(machine)
        .links
        .iter()
        .map(|kept| {
            (
                kept.identity.clone(),
                kept.peer.upgrade(),
                kept.state.clone(),
            )
        })
        .collect()
}

/// Whether `peer` takes what another machine owes it now: connected, on a
/// Rho that knows join once.
fn takes_now(peer: Option<&Shared>, state: &LinkState) -> bool {
    matches!(state, LinkState::Online { .. }) && peer.is_some_and(|peer| lock(peer).joins_once)
}

/// Revokes `client` on `machine`'s bridge: the names of the devices it held.
fn revoke_on(machine: &Shared, client: &DeviceClientId) -> Vec<String> {
    let bridge = lock(machine).bridge.clone();
    bridge.map_or_else(Vec::new, |(_, tokens)| {
        crate::fake_bridge::lock(&tokens).revoke_client(client)
    })
}

/// Has `peer` unlink `removed`, as `rho/mesh/unlink_peer` does, and
/// `removed` forget `peer` in turn.
fn unlink_on(peer: &Shared, removed: &DaemonId) {
    let (peer_id, gone) = {
        let mut peer = lock(peer);
        let gone = peer
            .links
            .iter()
            .position(|kept| kept.identity.id == *removed)
            .map(|index| peer.links.remove(index));
        (peer.identity.id.clone(), gone)
    };
    if let Some(other) = gone.and_then(|gone| gone.peer.upgrade()) {
        lock(&other)
            .links
            .retain(|kept| kept.identity.id != peer_id);
    }
}

impl Fake {
    /// Answers `rho/device/revoke_everywhere` as rho 3.19 does: revokes the
    /// client here, then on each linked machine connected now, and owes
    /// the rest the revoke.
    pub(in crate::fake_daemon) fn revoke_everywhere(
        &self,
        params: &DeviceRevokeEverywhereParams,
    ) -> Result<DeviceRevokeEverywhereResponse, RpcError> {
        let machine = self
            .lock()
            .mesh
            .served(rho_protocol::DEVICE_REVOKE_EVERYWHERE)?;
        let revoked = revoke_on(&machine, &params.client_id);
        let links = links_of(&machine);
        let mut pending = Vec::new();
        for (identity, peer, state) in &links {
            match peer {
                Some(peer) if takes_now(Some(peer), state) => {
                    revoke_on(peer, &params.client_id);
                }
                _ => pending.push(identity.clone()),
            }
        }
        if !pending.is_empty() {
            lock(&machine).owed_revokes.push(OwedRevoke {
                client: params.client_id.clone(),
                device: revoked.first().cloned(),
                at: now(),
                pending,
            });
        }
        let told = links.into_iter().map(|(identity, ..)| identity).collect();
        Ok(DeviceRevokeEverywhereResponse::new(revoked, told))
    }

    /// Answers `rho/device/revokes`: each revoke owed, with why each
    /// machine has yet to take it.
    pub(in crate::fake_daemon) fn revokes(&self) -> Result<DeviceRevokesResponse, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::DEVICE_REVOKES)?;
        let links = links_of(&machine);
        let state_of = |id: &DaemonId| {
            let Some((_, peer, state)) = links.iter().find(|(identity, ..)| identity.id == *id)
            else {
                return PendingRevokeState::Unlinked { since: now() };
            };
            match state {
                LinkState::Unlinked { since } => PendingRevokeState::Unlinked { since: *since },
                _ if !peer.as_ref().is_some_and(|peer| lock(peer).joins_once) => {
                    PendingRevokeState::NeedsUpdate
                }
                link => PendingRevokeState::Waiting { link: link.clone() },
            }
        };
        let owed: Vec<_> = lock(&machine)
            .owed_revokes
            .iter()
            .map(|owed| {
                (
                    owed.client.clone(),
                    owed.device.clone(),
                    owed.at,
                    owed.pending.clone(),
                )
            })
            .collect();
        let revokes = owed
            .into_iter()
            .map(|(client, device, at, pending)| {
                let pending_on = pending
                    .into_iter()
                    .map(|machine| {
                        let state = state_of(&machine.id);
                        RevokePendingOn::new(machine, state)
                    })
                    .collect();
                PendingRevoke::new(client, at, pending_on).with_device(device)
            })
            .collect();
        Ok(DeviceRevokesResponse::new(revokes))
    }

    /// Answers `rho/device/revokes/dismiss`: forgets a revoke owed to a
    /// machine unlinked before it took it, and no other.
    pub(in crate::fake_daemon) fn dismiss_revoke(
        &self,
        params: &DeviceRevokesDismissParams,
    ) -> Result<DeviceRevokesDismissResponse, RpcError> {
        let machine = self
            .lock()
            .mesh
            .served(rho_protocol::DEVICE_REVOKES_DISMISS)?;
        let linked = links_of(&machine).into_iter().any(|(identity, _, state)| {
            identity.id == params.machine && !matches!(state, LinkState::Unlinked { .. })
        });
        if linked {
            return Ok(DeviceRevokesDismissResponse::was_not_listed());
        }
        let mut machine = lock(&machine);
        let mut dismissed = false;
        for owed in &mut machine.owed_revokes {
            if owed.client == params.client_id {
                let before = owed.pending.len();
                owed.pending.retain(|pending| pending.id != params.machine);
                dismissed |= owed.pending.len() < before;
            }
        }
        machine.owed_revokes.retain(|owed| !owed.pending.is_empty());
        Ok(if dismissed {
            DeviceRevokesDismissResponse::dismissed()
        } else {
            DeviceRevokesDismissResponse::was_not_listed()
        })
    }

    /// Answers `rho/mesh/link_all` as rho 3.19 does: the linked machine
    /// the params name vouches for this one to each machine it is linked
    /// with, and this one links with each that takes the vouch.
    pub(super) fn link_all(
        &self,
        params: &MeshLinkAllParams,
    ) -> Result<MeshLinkAllResponse, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::MESH_LINK_ALL)?;
        let (this, via, via_identity) = {
            let mut guard = lock(&machine);
            let this = guard.identity.id.clone();
            let kept = kept(&mut guard, &params.machine)?;
            (this, kept.peer.upgrade(), kept.identity.clone())
        };
        let via = via.ok_or_else(|| {
            RpcError::new(
                rho_protocol::ErrorCode::InternalError,
                "no fake daemon is that machine",
            )
        })?;
        if !lock(&via).joins_once {
            return Err(vouch_refused(
                &VouchRefusal::NeedsUpdate,
                &format!("{} needs rho 3.19 to vouch for a link", via_identity.name),
            ));
        }
        let via_id = lock(&via).identity.id.clone();
        let mine: Vec<DaemonId> = links_of(&machine)
            .into_iter()
            .map(|(identity, ..)| identity.id)
            .collect();
        let mut joined = Vec::new();
        for (identity, peer, state) in links_of(&via) {
            let asked = params
                .only
                .as_ref()
                .is_none_or(|only| only.contains(&identity.id));
            if identity.id == this || !asked {
                continue;
            }
            let refused = |refusal: VouchRefusal| JoinOutcome::Refused {
                message: format!("{} made no link code", identity.name),
                refusal,
            };
            let outcome = match peer {
                None => refused(VouchRefusal::NoAnswer),
                Some(_) if mine.contains(&identity.id) => refused(VouchRefusal::AlreadyLinked),
                Some(_) if !matches!(state, LinkState::Online { .. }) => {
                    refused(VouchRefusal::Unavailable { state })
                }
                Some(peer) if !lock(&peer).joins_once => refused(VouchRefusal::NeedsUpdate),
                Some(peer) => {
                    // Bound first: `link` takes the peer's lock again.
                    let refusal = lock(&peer).refusal_of(&via_id);
                    if let Some(refusal) = refusal {
                        refused(refusal)
                    } else {
                        link(&machine, &peer, &online());
                        let listed = lock(&machine)
                            .links
                            .iter()
                            .find(|kept| kept.identity.id == identity.id)
                            .map(|kept| (kept.listed(), std::sync::Weak::clone(&kept.peer)));
                        match listed {
                            Some(listed) => JoinOutcome::Linked {
                                link: Box::new(with_vouches(vec![listed], &this).remove(0)),
                            },
                            None => JoinOutcome::Failed {
                                message: "the link went".to_owned(),
                            },
                        }
                    }
                }
            };
            joined.push(JoinedMachine::new(identity, outcome));
        }
        Ok(MeshLinkAllResponse::new(via_identity, joined))
    }

    /// Answers `rho/mesh/remove_everywhere` as rho 3.19 does: unlinks the
    /// machine here, has each linked machine connected now unlink it too,
    /// and owes the rest the removal.
    pub(super) fn remove_everywhere(
        &self,
        params: &MeshRemoveEverywhereParams,
    ) -> Result<MeshRemoveEverywhereResponse, RpcError> {
        let machine = self
            .lock()
            .mesh
            .served(rho_protocol::MESH_REMOVE_EVERYWHERE)?;
        let (this, removed) = {
            let mut guard = lock(&machine);
            let this = guard.identity.id.clone();
            let id = kept(&mut guard, &params.machine)?.identity.id.clone();
            let index = guard
                .links
                .iter()
                .position(|kept| kept.identity.id == id)
                .expect("just found");
            (this, guard.links.remove(index))
        };
        let there = matches!(removed.state, LinkState::Online { .. });
        if let Some(peer) = removed.peer.upgrade() {
            let mut peer = lock(&peer);
            if there {
                peer.links.retain(|kept| kept.identity.id != this);
            } else if let Some(kept) = peer.links.iter_mut().find(|kept| kept.identity.id == this) {
                kept.state = LinkState::Unlinked { since: now() };
            }
        }
        let mut pending = Vec::new();
        let mut told = Vec::new();
        for (identity, peer, state) in links_of(&machine) {
            match &peer {
                Some(peer) if takes_now(Some(peer), &state) => {
                    unlink_on(peer, &removed.identity.id);
                }
                _ => pending.push(identity.id.clone()),
            }
            told.push(identity);
        }
        if !pending.is_empty() {
            lock(&machine).owed_removals.push(OwedRemoval {
                machine: removed.identity.clone(),
                pending,
            });
        }
        Ok(MeshRemoveEverywhereResponse::new(removed.identity, told).with_unlinked_there(there))
    }
}

/// Each removal `machine` owes, as `rho/mesh/list` lists them.
pub(super) fn removals(machine: &Shared) -> Vec<PendingRemoval> {
    lock(machine)
        .owed_removals
        .iter()
        .map(|owed| PendingRemoval::new(owed.machine.clone(), owed.pending.clone()))
        .collect()
}

/// Hands `to` what `from` owes it, now that the two are connected and
/// `to` knows join once: each revoke, then each removal.
pub(super) fn deliver(from: &Shared, to: &Shared) {
    if !lock(to).joins_once {
        return;
    }
    let to_id = lock(to).identity.id.clone();
    let (revokes, removals) = {
        let mut from = lock(from);
        let mut revokes = Vec::new();
        for owed in &mut from.owed_revokes {
            let before = owed.pending.len();
            owed.pending.retain(|pending| pending.id != to_id);
            if owed.pending.len() < before {
                revokes.push(owed.client.clone());
            }
        }
        from.owed_revokes.retain(|owed| !owed.pending.is_empty());
        let mut removals = Vec::new();
        for owed in &mut from.owed_removals {
            let before = owed.pending.len();
            owed.pending.retain(|pending| *pending != to_id);
            if owed.pending.len() < before {
                removals.push(owed.machine.id.clone());
            }
        }
        from.owed_removals.retain(|owed| !owed.pending.is_empty());
        (revokes, removals)
    };
    for client in &revokes {
        revoke_on(to, client);
    }
    for removed in &removals {
        unlink_on(to, removed);
    }
}

impl FakeDaemon {
    /// The names of the devices client `client` holds on this machine's
    /// bridge, as a revoke everywhere leaves them.
    pub fn devices_of(&self, client: &DeviceClientId) -> Vec<String> {
        let bridge = lock(&self.mesh_machine()).bridge.clone();
        bridge.map_or_else(Vec::new, |(_, tokens)| {
            crate::fake_bridge::lock(&tokens)
                .devices()
                .into_iter()
                .filter(|token| token.client_id.as_ref() == Some(client))
                .map(|token| token.name.clone())
                .collect()
        })
    }
}
