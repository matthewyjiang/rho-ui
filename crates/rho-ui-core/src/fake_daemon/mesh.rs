//! The fake daemon's machine and the machines linked with it,
//! `rho/mesh/*`, as rho keeps them: each fake daemon is a machine with a
//! name and an id of its own, and two fake daemons in one test process
//! link as two rho daemons do. One mints a link code, the other redeems
//! it, and each then keeps the other, with what it may do there. A grant
//! one changes, the other sees as it would over their live link, and an
//! unlink while the two are online forgets both halves; otherwise the
//! other side shows the link as unlinked. A grant changes as rho 3.17
//! changes one: `rho/mesh/grant/update` sets only the parts it names, and
//! `grant/set` as the update naming every part; each call is recorded
//! ([`FakeDaemon::grant_calls`]).
//!
//! A machine must listen before another can redeem its code, as rho's
//! bridge must run: `rho/mesh/listen` turns it on, which sets up the bridge
//! [`crate::fake_bridge::FakeBridge::set_up_by_listen`] kept for it, or
//! refuses as [`FakeDaemon::refuse_listen`] says. With [`super::Script::mesh`]
//! [`MeshMethods::Missing`], the default, the daemon is from before linked
//! machines: it names no identity nor [`rho_protocol::DaemonFeature::Mesh`],
//! and answers each call `MethodNotFound`, until a test names it
//! ([`FakeDaemon::set_identity`]). [`MeshMethods::SetOnly`] is rho 3.16,
//! which changes a grant with `grant/set` alone. A test lays out a mesh at once with
//! [`FakeDaemon::link_with`] and [`FakeDaemon::set_link`], or lists links
//! to machines no fake daemon is ([`FakeDaemon::set_links`]).
//!
//! With [`MeshMethods::JoinOnce`], rho 3.19, it also vouches for a device
//! paired with its bridge directly by a client that sent its id, to a
//! linked fake machine that names `join_once` too (`rho/device/vouch`):
//! that machine mints a code on the bridge set up for it, as
//! `rho/mesh/device/mint` does, as its own rules allow: it accepts
//! vouches ([`FakeDaemon::accept_vouched`], or `rho/mesh/accept_vouched`)
//! and lets the vouching machine do all a new link may. Its links report
//! whether each accepts a vouch, as rho's do.
//!
//! The first page of `rho/session/list_detailed` lists the sessions its
//! own started on linked machines ([`FakeDaemon::hear_of`]), and a session
//! another machine's started here ([`FakeDaemon::start_from`]) is listed,
//! and its job, with that one as its parent.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, LazyLock, Mutex, Weak,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use rho_protocol::{
    Caller, DaemonId, DaemonIdentity, DeviceVouchParams, ErrorCode, HolderRemoteSession, LinkGrant,
    LinkGrantFolders, LinkPath, LinkState, LinkedMachine, ListenRefusal, MachineStarter,
    MeshAcceptVouchedParams, MeshAcceptVouchedResponse, MeshGrantGetParams, MeshGrantResponse,
    MeshGrantSetParams, MeshGrantUpdateParams, MeshLinkCodeParams, MeshLinkCodeResponse,
    MeshLinkParams, MeshLinkResponse, MeshListParams, MeshListResponse, MeshListenParams,
    MeshListenResponse, MeshRenameParams, MeshRenameResponse, MeshService, MeshUnlinkParams,
    MeshUnlinkResponse, RemoteSessionSummary, RpcError, SessionAddress, SessionId, VouchRefusal,
    VouchedPairing,
};

use super::{
    hold::{self, Answers},
    service::Fake,
    FakeDaemon, Started,
};
use crate::{Grant, GrantChange};

mod everywhere;

/// Whether the fake daemon links machines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeshMethods {
    /// As a daemon from before linked machines.
    #[default]
    Missing,
    /// As rho 3.17: it names itself, `mesh` and `grant_updates`, and
    /// serves `rho/mesh/*`.
    Served,
    /// As rho 3.16: it names itself and `mesh`, and serves `rho/mesh/*`
    /// but `grant/update`, which it answers `MethodNotFound`.
    SetOnly,
    /// As rho 3.19: as [`Self::Served`], and it names `join_once`, vouches
    /// for devices and takes vouches.
    JoinOnce,
}

/// A change to what a linked machine may do on a fake machine, as the
/// fake daemon took it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrantCall {
    /// `rho/mesh/grant/set`.
    Set {
        /// The machine, by its name or id.
        machine: String,
        /// The whole grant.
        grant: Grant,
    },
    /// `rho/mesh/grant/update`.
    Update {
        /// The machine, by its name or id.
        machine: String,
        /// Only the parts it names.
        change: GrantChange,
    },
}

/// One fake machine, shared with the machines linked with it.
type Shared = Arc<Mutex<Machine>>;

/// The link codes minted and not yet redeemed, in every fake daemon of the
/// process, and the machine each links with.
static CODES: LazyLock<Mutex<HashMap<String, Weak<Mutex<Machine>>>>> =
    LazyLock::new(Mutex::default);

/// What tells machines, and codes, apart.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The fake daemon's machine, and what it knows of the others.
#[derive(Debug)]
pub(super) struct FakeMesh {
    pub(super) methods: MeshMethods,
    machine: Shared,
    /// The sessions its own started on linked machines.
    pub(super) remote: Vec<RemoteSessionSummary>,
    /// The sessions its outside agents started on linked machines.
    pub(super) by_holder: Vec<HolderRemoteSession>,
    /// It is from before rho 3.18, so it neither names the machine that
    /// started a session for an outside agent nor lists
    /// [`Self::by_holder`] ([`FakeDaemon::predate_machine_starters`]).
    pub(super) before_machine_starters: bool,
    /// Each grant change it took, in order.
    grant_calls: Vec<GrantCall>,
}

/// A fake machine: who it is, whether it listens, its links, and what it
/// does with vouches.
#[derive(Debug)]
struct Machine {
    identity: DaemonIdentity,
    /// It vouches and takes vouches, as rho 3.19's does.
    joins_once: bool,
    socket_vouches: bool,
    /// It accepts devices the machines linked with it vouch for.
    accepts_vouched: bool,
    /// The bridge set up for it, where it mints a vouched device's code:
    /// its address, as a pairing string says it, and its tokens.
    bridge: Option<(String, crate::fake_bridge::SharedTokens)>,
    /// Where it listens, once it does.
    url: Option<String>,
    /// Why a listen is refused, and the daemon's words, until the test
    /// says otherwise.
    refusal: Option<(ListenRefusal, String)>,
    links: Vec<Kept>,
    /// The revokes it owes linked machines not yet connected.
    owed_revokes: Vec<everywhere::OwedRevoke>,
    /// The machines it removed that linked machines have yet to unlink.
    owed_removals: Vec<everywhere::OwedRemoval>,
}

/// A machine linked with a fake machine, as that one keeps it.
#[derive(Debug)]
struct Kept {
    peer: Weak<Mutex<Machine>>,
    identity: DaemonIdentity,
    state: LinkState,
    path: Option<LinkPath>,
    may_here: LinkGrant,
    may_there: LinkGrant,
}

impl Kept {
    /// The link as `rho/mesh/list` lists it, but whether the machine at
    /// its other end accepts a vouch, which [`vouch_accepted`] says.
    fn listed(&self) -> LinkedMachine {
        LinkedMachine::new(
            self.identity.clone(),
            self.identity.name.clone(),
            self.may_here.clone(),
            0,
        )
        .with_state(self.state.clone())
        .with_path(self.path)
        .with_may_there(Some(self.may_there.clone()))
    }
}

/// `listed`, each link with whether the machine at its other end, of
/// `peers`, accepts a vouch from `by`, once that one names `join_once`.
/// Called holding no machine's lock, as it takes each peer's.
fn with_vouches(
    listed: Vec<(LinkedMachine, Weak<Mutex<Machine>>)>,
    by: &DaemonId,
) -> Vec<LinkedMachine> {
    listed
        .into_iter()
        .map(|(link, peer)| {
            let accepted = peer.upgrade().and_then(|peer| {
                let peer = lock(&peer);
                peer.joins_once.then(|| peer.refusal_of(by).is_none())
            });
            link.with_vouch_accepted(accepted)
        })
        .collect()
}

impl Machine {
    /// Why this machine takes no vouch from linked machine `by`, by its own
    /// rules: its setting is off, or it lets `by` do less than a new link
    /// may.
    fn refusal_of(&self, by: &DaemonId) -> Option<VouchRefusal> {
        if !self.accepts_vouched {
            return Some(VouchRefusal::NotAccepted);
        }
        let full = self
            .links
            .iter()
            .any(|kept| kept.identity.id == *by && kept.may_here == LinkGrant::default());
        (!full).then_some(VouchRefusal::GrantLowered)
    }
}

/// `refusal`, as rho words a vouch's.
fn vouch_refused(refusal: &VouchRefusal, message: &str) -> RpcError {
    let data = serde_json::to_value(refusal).expect("a refusal serializes");
    RpcError::new(ErrorCode::VouchRefused, message).with_data(data)
}

/// Now, in Unix seconds.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn lock(machine: &Mutex<Machine>) -> std::sync::MutexGuard<'_, Machine> {
    machine
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl FakeMesh {
    /// The machine of a daemon that serves `methods`, named `machine-N`.
    pub(super) fn new(methods: MeshMethods) -> Self {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let id =
            DaemonId::new(format!("00000000-0000-4000-8000-{n:012x}")).expect("a hyphenated UUID");
        let machine = Machine {
            identity: DaemonIdentity::new(id, format!("machine-{n}")),
            joins_once: methods == MeshMethods::JoinOnce,
            socket_vouches: false,
            accepts_vouched: true,
            bridge: None,
            url: None,
            refusal: None,
            links: Vec::new(),
            owed_revokes: Vec::new(),
            owed_removals: Vec::new(),
        };
        Self {
            methods,
            machine: Arc::new(Mutex::new(machine)),
            remote: Vec::new(),
            by_holder: Vec::new(),
            before_machine_starters: false,
            grant_calls: Vec::new(),
        }
    }

    /// Who the machine is, while it links machines.
    pub(super) fn identity(&self) -> Option<DaemonIdentity> {
        (self.methods != MeshMethods::Missing).then(|| lock(&self.machine).identity.clone())
    }

    /// Whether it changes only the parts of a grant an update names.
    pub(super) fn updates_grants(&self) -> bool {
        matches!(self.methods, MeshMethods::Served | MeshMethods::JoinOnce)
    }

    /// Whether it vouches for devices and takes vouches.
    pub(super) fn joins_once(&self) -> bool {
        self.methods == MeshMethods::JoinOnce
    }

    /// The machine, or why `method` is refused.
    fn served(&self, method: &str) -> Result<Shared, RpcError> {
        let joining = [
            rho_protocol::DEVICE_VOUCH,
            rho_protocol::MESH_ACCEPT_VOUCHED,
            rho_protocol::DEVICE_REVOKE_EVERYWHERE,
            rho_protocol::DEVICE_REVOKES,
            rho_protocol::DEVICE_REVOKES_DISMISS,
            rho_protocol::MESH_LINK_ALL,
            rho_protocol::MESH_REMOVE_EVERYWHERE,
        ]
        .contains(&method);
        let missing = match self.methods {
            MeshMethods::Missing => true,
            MeshMethods::SetOnly => method == rho_protocol::MESH_GRANT_UPDATE || joining,
            MeshMethods::Served => joining,
            MeshMethods::JoinOnce => false,
        };
        if missing {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                format!("unknown method {method}"),
            ));
        }
        Ok(Arc::clone(&self.machine))
    }
}

/// Links `a` and `b` both ways, each with what a new link may do, in
/// `state`, unless they are already.
fn link(a: &Shared, b: &Shared, state: &LinkState) {
    for (this, other) in [(a, b), (b, a)] {
        let identity = lock(other).identity.clone();
        let mut this = lock(this);
        if this
            .links
            .iter()
            .any(|kept| kept.identity.id == identity.id)
        {
            continue;
        }
        this.links.push(Kept {
            peer: Arc::downgrade(other),
            identity,
            state: state.clone(),
            path: None,
            may_here: LinkGrant::default(),
            may_there: LinkGrant::default(),
        });
    }
}

/// A link's state as the two machines see it once they connect.
fn online() -> LinkState {
    LinkState::Online {
        since: now(),
        rtt_ms: Some(1),
    }
}

/// The machine kept by `machine` as `name`, its name or its id.
fn kept<'a>(machine: &'a mut Machine, name: &str) -> Result<&'a mut Kept, RpcError> {
    machine
        .links
        .iter_mut()
        .find(|kept| kept.identity.name == name || kept.identity.id.as_str() == name)
        .ok_or_else(|| {
            RpcError::new(
                ErrorCode::MachineNotLinked,
                format!("no machine named {name} is linked"),
            )
        })
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the trait's methods return futures; the state answers at once"
)]
impl MeshService for Fake {
    async fn link_code(
        &self,
        _: Caller,
        _: MeshLinkCodeParams,
    ) -> Result<MeshLinkCodeResponse, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::MESH_LINK_CODE)?;
        let code = format!("rho_pair_2_fake{}", NEXT.fetch_add(1, Ordering::Relaxed));
        CODES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(code.clone(), Arc::downgrade(&machine));
        Ok(MeshLinkCodeResponse::new(code, now() + 600))
    }

    async fn link(&self, _: Caller, params: MeshLinkParams) -> Result<MeshLinkResponse, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::MESH_LINK)?;
        let other = CODES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&params.pairing)
            .and_then(|other| other.upgrade())
            .ok_or_else(|| RpcError::new(ErrorCode::LinkFailed, "the link code was refused"))?;
        if lock(&other).url.is_none() {
            return Err(RpcError::new(
                ErrorCode::LinkFailed,
                "couldn't reach the other machine's bridge",
            ));
        }
        link(&machine, &other, &online());
        let id = lock(&other).identity.id.clone();
        let (this, listed) = {
            let machine = lock(&machine);
            let listed = machine
                .links
                .iter()
                .find(|kept| kept.identity.id == id)
                .map(|kept| (kept.listed(), Weak::clone(&kept.peer)))
                .ok_or_else(|| RpcError::new(ErrorCode::InternalError, "the link went"))?;
            (machine.identity.id.clone(), listed)
        };
        let listed = with_vouches(vec![listed], &this).remove(0);
        Ok(MeshLinkResponse::new(listed))
    }

    async fn list(&self, _: Caller, _: MeshListParams) -> Result<MeshListResponse, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::MESH_LIST)?;
        let (identity, url, accepts, links) = {
            let machine = lock(&machine);
            let links: Vec<_> = machine
                .links
                .iter()
                .map(|kept| (kept.listed(), Weak::clone(&kept.peer)))
                .collect();
            let accepts = machine.joins_once.then_some(machine.accepts_vouched);
            (
                machine.identity.clone(),
                machine.url.clone(),
                accepts,
                links,
            )
        };
        let mut links = with_vouches(links, &identity.id);
        links.sort_by(|a, b| a.name.cmp(&b.name));
        let listed = MeshListResponse::new(identity, links)
            .with_url(url)
            .with_removals(everywhere::removals(&machine));
        let listed = match accepts {
            Some(accepts) => listed.with_vouch_accepted(accepts),
            None => listed,
        };
        let wait = self.lock().answer_holds.of(Answers::MeshLists).arrive();
        hold::released(wait).await?;
        Ok(listed)
    }

    async fn unlink(
        &self,
        _: Caller,
        params: MeshUnlinkParams,
    ) -> Result<MeshUnlinkResponse, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::MESH_UNLINK)?;
        let (gone, id) = {
            let mut machine = lock(&machine);
            let Ok(kept) = kept(&mut machine, &params.machine) else {
                return Ok(MeshUnlinkResponse::was_not_linked());
            };
            let gone_id = kept.identity.id.clone();
            let index = machine
                .links
                .iter()
                .position(|kept| kept.identity.id == gone_id)
                .expect("just found");
            (machine.links.remove(index), machine.identity.id.clone())
        };
        let Some(peer) = gone.peer.upgrade() else {
            return Ok(MeshUnlinkResponse::unlinked());
        };
        let there = matches!(gone.state, LinkState::Online { .. });
        let mut peer = lock(&peer);
        if there {
            peer.links.retain(|kept| kept.identity.id != id);
        } else if let Some(kept) = peer.links.iter_mut().find(|kept| kept.identity.id == id) {
            kept.state = LinkState::Unlinked { since: now() };
        }
        Ok(MeshUnlinkResponse::unlinked().with_unlinked_there(there))
    }

    async fn grant_get(
        &self,
        _: Caller,
        params: MeshGrantGetParams,
    ) -> Result<MeshGrantResponse, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::MESH_GRANT_GET)?;
        let mut machine = lock(&machine);
        let kept = kept(&mut machine, &params.machine)?;
        Ok(MeshGrantResponse::new(kept.may_here.clone()))
    }

    async fn grant_set(
        &self,
        _: Caller,
        params: MeshGrantSetParams,
    ) -> Result<MeshGrantResponse, RpcError> {
        let call = GrantCall::Set {
            machine: params.machine.clone(),
            grant: Grant::from_wire(params.grant.clone()),
        };
        // A set is the update naming every part, as in rho.
        self.change_grant(rho_protocol::MESH_GRANT_SET, params.into(), call)
            .await
    }

    async fn grant_update(
        &self,
        _: Caller,
        params: MeshGrantUpdateParams,
    ) -> Result<MeshGrantResponse, RpcError> {
        let call = GrantCall::Update {
            machine: params.machine.clone(),
            change: GrantChange::from_wire(&params),
        };
        self.change_grant(rho_protocol::MESH_GRANT_UPDATE, params, call)
            .await
    }

    async fn listen(&self, _: Caller, _: MeshListenParams) -> Result<MeshListenResponse, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::MESH_LISTEN)?;
        {
            let machine = lock(&machine);
            if let Some((refusal, message)) = &machine.refusal {
                let data = serde_json::to_value(refusal).expect("a refusal serializes");
                return Err(RpcError::new(ErrorCode::CannotListen, message.clone()).with_data(data));
            }
            if let Some(url) = &machine.url {
                return Ok(MeshListenResponse::already(url.clone()));
            }
        }
        // Holding no machine's lock, as others take the daemon's first.
        let kept = self.lock().devices.turn_on_bridge();
        let mut machine = lock(&machine);
        let url = kept.unwrap_or_else(|| format!("http://{}.fake:7777", machine.identity.name));
        machine.url = Some(url.clone());
        Ok(MeshListenResponse::started(url)
            .with_notes(vec!["turned on systemd linger for this user".to_owned()]))
    }

    async fn accept_vouched(
        &self,
        _: Caller,
        params: MeshAcceptVouchedParams,
    ) -> Result<MeshAcceptVouchedResponse, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::MESH_ACCEPT_VOUCHED)?;
        lock(&machine).accepts_vouched = params.accept;
        Ok(MeshAcceptVouchedResponse::new(params.accept))
    }

    async fn link_all(
        &self,
        _: Caller,
        params: rho_protocol::MeshLinkAllParams,
    ) -> Result<rho_protocol::MeshLinkAllResponse, RpcError> {
        Fake::link_all(self, &params)
    }

    async fn remove_everywhere(
        &self,
        _: Caller,
        params: rho_protocol::MeshRemoveEverywhereParams,
    ) -> Result<rho_protocol::MeshRemoveEverywhereResponse, RpcError> {
        Fake::remove_everywhere(self, &params)
    }

    async fn rename(
        &self,
        _: Caller,
        params: MeshRenameParams,
    ) -> Result<MeshRenameResponse, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::MESH_RENAME)?;
        let name = params.name.trim().to_owned();
        if name.is_empty() {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "a name can't be blank",
            ));
        }
        // As rho 3.16 does, the machines linked with it keep the name it
        // gave itself when they linked.
        let mut machine = lock(&machine);
        machine.identity = DaemonIdentity::new(machine.identity.id.clone(), name);
        Ok(MeshRenameResponse::new(machine.identity.clone()))
    }
}

impl Fake {
    /// Answers `rho/device/vouch` as rho 3.19 does: vouches for the client,
    /// which a person paired with this machine directly, to the linked
    /// machine the params name, which mints a code for it on its bridge as
    /// its own rules allow.
    pub(super) fn vouch(&self, params: &DeviceVouchParams) -> Result<VouchedPairing, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::DEVICE_VOUCH)?;
        let (id, peer, state) = {
            let mut machine = lock(&machine);
            if machine.socket_vouches && machine.bridge.is_none() && machine.url.is_none() {
                return Err(RpcError::new(ErrorCode::BridgeNotSetUp, "no listener"));
            }
            let direct = machine.bridge.as_ref().is_some_and(|(_, tokens)| {
                crate::fake_bridge::lock(tokens).paired_directly(&params.client_id)
            });
            if !direct && !machine.socket_vouches {
                return Err(vouch_refused(
                    &VouchRefusal::UnknownClient,
                    "no device paired here sent that client id",
                ));
            }
            let id = machine.identity.id.clone();
            let kept = kept(&mut machine, &params.machine)?;
            (id, kept.peer.upgrade(), kept.state.clone())
        };
        if !matches!(state, LinkState::Online { .. }) {
            return Err(vouch_refused(
                &VouchRefusal::Unavailable { state },
                &format!("{} is not connected", params.machine),
            ));
        }
        let peer = peer.ok_or_else(|| {
            RpcError::new(ErrorCode::InternalError, "no fake daemon is that machine")
        })?;
        let peer = lock(&peer);
        if !peer.joins_once {
            return Err(vouch_refused(
                &VouchRefusal::NeedsUpdate,
                &format!("{} needs rho 3.19 to take a vouch", peer.identity.name),
            ));
        }
        if let Some(refusal) = peer.refusal_of(&id) {
            return Err(vouch_refused(
                &refusal,
                &format!("{} accepts no device vouched for here", peer.identity.name),
            ));
        }
        let (address, tokens) = peer
            .bridge
            .as_ref()
            .ok_or_else(|| RpcError::new(ErrorCode::BridgeNotSetUp, "no bridge is set up there"))?;
        let minted = crate::fake_bridge::lock(tokens).mint_vouched(
            address,
            &peer.identity.name,
            (id, params.client_id.clone()),
        );
        Ok(VouchedPairing::new(
            minted.pairing,
            minted.expires_at,
            peer.identity.clone(),
        ))
    }

    /// Changes what a linked machine may do here as `update` says, once
    /// released ([`Answers::GrantChanges`]), and records `call`: each part
    /// checked as rho checks it (`app/mesh/grants.rs`), the rest kept as
    /// they were, and the grant kept reported over a live link.
    async fn change_grant(
        &self,
        method: &str,
        update: MeshGrantUpdateParams,
        call: GrantCall,
    ) -> Result<MeshGrantResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::GrantChanges).arrive();
        hold::released(wait).await?;
        let machine = self.lock().mesh.served(method)?;
        let refused = |why: String| {
            RpcError::new(
                ErrorCode::InvalidParams,
                format!("{}: {why}", update.machine),
            )
        };
        if update.max_permission_mode == Some(rho_protocol::PermissionMode::Unknown) {
            return Err(refused(
                "unknown mode; use plan, supervised, allow_edits, auto or bypass".to_owned(),
            ));
        }
        // Each part is checked before the link is looked up, as rho does.
        match &update.folders {
            Some(LinkGrantFolders::Only { folders }) if folders.is_empty() => {
                return Err(refused(
                    "name at least one folder, or allow any folder".to_owned(),
                ));
            }
            Some(LinkGrantFolders::Only { folders }) => {
                if let Some(folder) = folders.iter().find(|folder| !folder.is_absolute()) {
                    return Err(refused(format!(
                        "{} is not an absolute path on this machine",
                        folder.display()
                    )));
                }
            }
            None | Some(LinkGrantFolders::Any) => {}
            Some(_) => {
                return Err(refused(
                    "folders of a kind this rho does not know".to_owned(),
                ));
            }
        }
        let (grant, peer, id, online) = {
            let mut machine = lock(&machine);
            let id = machine.identity.id.clone();
            let kept = kept(&mut machine, &update.machine)?;
            let grant = update
                .applied_to(&kept.may_here)
                .ok_or_else(|| refused("folders of a kind this rho does not know".to_owned()))?;
            // A kept grant of no folder, as one rho couldn't read, stays
            // refused until a change names folders.
            if grant.folders.as_ref().is_some_and(Vec::is_empty) {
                return Err(refused(
                    "name at least one folder, or allow any folder".to_owned(),
                ));
            }
            kept.may_here = grant.clone();
            let online = matches!(kept.state, LinkState::Online { .. });
            (grant, kept.peer.upgrade(), id, online)
        };
        self.lock().mesh.grant_calls.push(call);
        // Reported over their live link, as rho mirrors it.
        if let (Some(peer), true) = (peer, online) {
            if let Some(kept) = lock(&peer)
                .links
                .iter_mut()
                .find(|kept| kept.identity.id == id)
            {
                kept.may_there = grant.clone();
            }
        }
        Ok(MeshGrantResponse::new(grant))
    }
}

impl FakeDaemon {
    /// Script a Rho reached over its own socket that can vouch without pairing.
    pub fn vouch_on_socket(&self) {
        lock(&self.mesh_machine()).socket_vouches = true;
    }

    /// Names the daemon `identity`, from the next hello on, as a Rho that
    /// links machines names itself: one from before links machines from
    /// then on, as [`MeshMethods::Served`]; a [`MeshMethods::SetOnly`] one
    /// stays so.
    pub fn set_identity(&self, identity: DaemonIdentity) {
        let mut state = self.service.lock();
        if state.mesh.methods == MeshMethods::Missing {
            state.mesh.methods = MeshMethods::Served;
        }
        lock(&state.mesh.machine).identity = identity;
    }

    /// Has `rho/mesh/list` list `links`: each machine linked with this
    /// one, which no fake daemon is, called by the name it gave itself, in
    /// its state.
    pub fn set_links(&self, links: Vec<(DaemonIdentity, LinkState)>) {
        let state = self.service.lock();
        lock(&state.mesh.machine).links = links
            .into_iter()
            .map(|(identity, state)| Kept {
                peer: Weak::new(),
                identity,
                state,
                path: None,
                may_here: LinkGrant::default(),
                may_there: LinkGrant::default(),
            })
            .collect();
    }

    /// Has the first page of `rho/session/list_detailed` list that this
    /// daemon's session `parent` started session `id` on `machine`, in its
    /// home, titled `title`, last heard of at `heard_at`, and hears no more
    /// of it since `detached_since`, if set.
    pub fn hear_of(
        &self,
        machine: &DaemonIdentity,
        (id, parent): (&str, &str),
        title: &str,
        heard_at: u64,
        detached_since: Option<u64>,
    ) {
        let summary = RemoteSessionSummary::new(
            SessionAddress::new(machine.id.clone(), SessionId::new(id)),
            machine.name.clone(),
            SessionId::new(parent),
            "~".into(),
            heard_at,
        )
        .heard(Some(title.to_owned()), None)
        .detached_since(detached_since);
        self.service.lock().mesh.remote.push(summary);
    }

    /// Has session `parent` of daemon `machine` start session `id` here
    /// through session control, titled `title` and doing what `started`
    /// says, in this daemon's "s1"'s workspace: the list and its job name
    /// that one as the session that started it.
    pub fn start_from(
        &self,
        (machine, parent): (&DaemonId, &str),
        id: &str,
        title: &str,
        started: Started,
    ) {
        let mut state = self.service.lock();
        let session = state.start_session("s1", id, title, started);
        session.parent = None;
        session.parent_address = Some(SessionAddress::new(machine.clone(), SessionId::new(parent)));
    }

    /// Has the first page of `rho/session/list_detailed` list that an
    /// outside agent of this daemon's, calling with MCP server token
    /// `holder`, started session `id` on `machine`, in its home, titled
    /// `title`, last heard of at `heard_at`.
    pub fn hear_of_held(
        &self,
        machine: &DaemonIdentity,
        (id, holder): (&str, &str),
        title: &str,
        heard_at: u64,
    ) {
        let summary = HolderRemoteSession::new(
            SessionAddress::new(machine.id.clone(), SessionId::new(id)),
            machine.name.clone(),
            holder,
            "~".into(),
            heard_at,
        )
        .heard(Some(title.to_owned()), None);
        self.service.lock().mesh.by_holder.push(summary);
    }

    /// Has daemon `machine` start session `id` here through session
    /// control for an outside agent there, with no session of its own,
    /// calling through `via`, titled `title` and doing what `started` says,
    /// in this daemon's "s1"'s workspace: the list and its job name that
    /// machine as what started it.
    pub fn start_for(&self, machine: MachineStarter, id: &str, title: &str, started: Started) {
        let mut state = self.service.lock();
        let session = state.start_session("s1", id, title, started);
        session.parent = None;
        session.started_by_machine = Some(machine);
    }

    /// Answers from now on as a daemon from before rho 3.18 does: what
    /// [`Self::start_for`] and [`Self::hear_of_held`] set up runs and is
    /// saved, but nothing on the wire names a machine as a session's
    /// starter, and the session list lists no holder's sessions.
    pub fn predate_machine_starters(&self) {
        self.service.lock().mesh.before_machine_starters = true;
    }

    /// Names this daemon's machine `name`, as rho takes its host's name.
    pub fn name_machine(&self, name: &str) {
        let machine = Arc::clone(&self.service.lock().mesh.machine);
        let mut machine = lock(&machine);
        machine.identity = DaemonIdentity::new(machine.identity.id.clone(), name);
    }

    /// This daemon's machine's name, as it names itself.
    pub fn machine_name(&self) -> String {
        let machine = Arc::clone(&self.service.lock().mesh.machine);
        let name = lock(&machine).identity.name.clone();
        name
    }

    /// The id of this daemon's machine.
    pub fn daemon_id(&self) -> DaemonId {
        let machine = self.mesh_machine();
        let id = lock(&machine).identity.id.clone();
        id
    }

    /// Has this machine accept devices linked machines vouch for, or not,
    /// as a person's `rho/mesh/accept_vouched` would.
    pub fn set_vouch_setting(&self, setting: crate::VouchSetting) {
        lock(&self.mesh_machine()).accepts_vouched = setting == crate::VouchSetting::Accept;
    }

    /// Mints vouched devices' codes on the bridge at `address`, whose
    /// tokens are `tokens`, as the one set up for this daemon.
    pub(crate) fn mint_on(&self, address: String, tokens: crate::fake_bridge::SharedTokens) {
        lock(&self.mesh_machine()).bridge = Some((address, tokens));
    }

    /// Refuses `rho/mesh/listen` for `refusal`, in the daemon's `words`,
    /// as rho does when a person must enable something first.
    pub fn refuse_listen(&self, refusal: ListenRefusal, words: &str) {
        let machine = Arc::clone(&self.service.lock().mesh.machine);
        lock(&machine).refusal = Some((refusal, words.to_owned()));
    }

    /// Has `rho/mesh/list` say a bridge is set up at `url`, though none
    /// runs, as after one stopped.
    pub fn set_stopped_bridge(&self, url: &str) {
        lock(&self.mesh_machine()).url = Some(url.to_owned());
    }

    /// Links this daemon's machine with `other`'s both ways, as if a person
    /// had, connected now.
    pub fn link_with(&self, other: &Self) {
        let (a, b) = (self.mesh_machine(), other.mesh_machine());
        link(&a, &b, &online());
    }

    /// Listens for others from now on, as when its bridge came up without
    /// the call that asked for it hearing so.
    pub fn listen_unheard(&self) {
        let machine = self.mesh_machine();
        let mut machine = lock(&machine);
        machine.refusal = None;
        machine.url = Some(format!("http://{}.fake:7777", machine.identity.name));
    }

    /// Unlinks this daemon's machine and `other`'s on both sides, as if a
    /// person had.
    pub fn unlink_from(&self, other: &Self) {
        let (a, b) = (self.mesh_machine(), other.mesh_machine());
        for (this, other) in [(&a, &b), (&b, &a)] {
            let id = lock(other).identity.id.clone();
            lock(this).links.retain(|kept| kept.identity.id != id);
        }
        self.forget_shared_of(other);
        other.forget_shared_of(self);
    }

    /// Shows the link with `other`'s machine as `state` and `path`, on
    /// both sides.
    pub fn set_link(&self, other: &Self, state: &LinkState, path: Option<LinkPath>) {
        let (a, b) = (self.mesh_machine(), other.mesh_machine());
        for (this, other) in [(&a, &b), (&b, &a)] {
            let id = lock(other).identity.id.clone();
            if let Some(kept) = lock(this)
                .links
                .iter_mut()
                .find(|kept| kept.identity.id == id)
            {
                kept.state = state.clone();
                kept.path = path;
            }
        }
        // Connected, each hands the other what it owes it.
        if matches!(state, LinkState::Online { .. }) {
            everywhere::deliver(&a, &b);
            everywhere::deliver(&b, &a);
        }
    }

    /// What `other`'s machine may do on this one now, if they are linked.
    pub fn grant_to(&self, other: &Self) -> Option<Grant> {
        let (a, b) = (self.mesh_machine(), other.mesh_machine());
        let id = lock(&b).identity.id.clone();
        let machine = lock(&a);
        machine
            .links
            .iter()
            .find(|kept| kept.identity.id == id)
            .map(|kept| Grant::from_wire(kept.may_here.clone()))
    }

    /// Lets `other`'s machine do `grant` on this one, as another client
    /// of this daemon might have: a grant [`Grant::up_to`] `None` is of a
    /// mode a newer Rho names.
    pub fn allow(&self, other: &Self, grant: &Grant) {
        let mut wire = grant.to_wire();
        if grant.up_to.is_none() {
            wire = wire.up_to(rho_protocol::PermissionMode::Unknown);
        }
        self.with_kept(other, |kept| kept.may_here = wire.clone());
        other.with_kept(self, |kept| kept.may_there = wire);
    }

    /// Lists `other`'s machine as `name` from now on, as after the two
    /// linked again and it took another name.
    pub fn call_linked(&self, other: &Self, name: &str) {
        self.with_kept(other, |kept| {
            kept.identity = DaemonIdentity::new(kept.identity.id.clone(), name);
        });
    }

    /// Each change to what a linked machine may do here this daemon took,
    /// in order.
    pub fn grant_calls(&self) -> Vec<GrantCall> {
        self.service.lock().mesh.grant_calls.clone()
    }

    /// Changes this machine's record of `other`'s as `change` does.
    fn with_kept(&self, other: &Self, change: impl FnOnce(&mut Kept)) {
        let (a, b) = (self.mesh_machine(), other.mesh_machine());
        let id = lock(&b).identity.id.clone();
        let mut machine = lock(&a);
        let kept = machine
            .links
            .iter_mut()
            .find(|kept| kept.identity.id == id)
            .expect("the two are linked");
        change(kept);
    }

    fn mesh_machine(&self) -> Shared {
        Arc::clone(&self.service.lock().mesh.machine)
    }
}
