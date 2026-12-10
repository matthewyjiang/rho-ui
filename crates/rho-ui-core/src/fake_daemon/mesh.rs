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
//! bridge must run: `rho/mesh/listen` turns it on, or refuses as
//! [`FakeDaemon::refuse_listen`] says. With [`super::Script::mesh`]
//! [`MeshMethods::Missing`], the default, the daemon is from before linked
//! machines: it names no identity nor [`rho_protocol::DaemonFeature::Mesh`],
//! and answers each call `MethodNotFound`, until a test names it
//! ([`FakeDaemon::set_identity`]). [`MeshMethods::SetOnly`] is rho 3.16,
//! which changes a grant with `grant/set` alone. A test lays out a mesh at once with
//! [`FakeDaemon::link_with`] and [`FakeDaemon::set_link`], or lists links
//! to machines no fake daemon is ([`FakeDaemon::set_links`]).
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
    Caller, DaemonId, DaemonIdentity, ErrorCode, HolderRemoteSession, LinkGrant, LinkGrantFolders,
    LinkPath, LinkState, LinkedMachine, ListenRefusal, MachineStarter, MeshGrantGetParams,
    MeshGrantResponse, MeshGrantSetParams, MeshGrantUpdateParams, MeshLinkCodeParams,
    MeshLinkCodeResponse, MeshLinkParams, MeshLinkResponse, MeshListParams, MeshListResponse,
    MeshListenParams, MeshListenResponse, MeshRenameParams, MeshRenameResponse, MeshService,
    MeshUnlinkParams, MeshUnlinkResponse, RemoteSessionSummary, RpcError, SessionAddress,
    SessionId,
};

use super::{
    hold::{self, Answers},
    service::Fake,
    FakeDaemon, Started,
};
use crate::{Grant, GrantChange};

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

/// A fake machine: who it is, whether it listens, and its links.
#[derive(Debug)]
struct Machine {
    identity: DaemonIdentity,
    /// Where it listens, once it does.
    url: Option<String>,
    /// Why a listen is refused, and the daemon's words, until the test
    /// says otherwise.
    refusal: Option<(ListenRefusal, String)>,
    links: Vec<Kept>,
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
            url: None,
            refusal: None,
            links: Vec::new(),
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
        self.methods == MeshMethods::Served
    }

    /// The machine, or why `method` is refused.
    fn served(&self, method: &str) -> Result<Shared, RpcError> {
        let missing = match self.methods {
            MeshMethods::Missing => true,
            MeshMethods::SetOnly => method == rho_protocol::MESH_GRANT_UPDATE,
            MeshMethods::Served => false,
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
        let listed = lock(&machine)
            .links
            .iter()
            .find(|kept| kept.identity.id == id)
            .map(Kept::listed)
            .ok_or_else(|| RpcError::new(ErrorCode::InternalError, "the link went"))?;
        Ok(MeshLinkResponse::new(listed))
    }

    async fn list(&self, _: Caller, _: MeshListParams) -> Result<MeshListResponse, RpcError> {
        let machine = self.lock().mesh.served(rho_protocol::MESH_LIST)?;
        let listed = {
            let machine = lock(&machine);
            let mut links: Vec<LinkedMachine> = machine.links.iter().map(Kept::listed).collect();
            links.sort_by(|a, b| a.name.cmp(&b.name));
            MeshListResponse::new(machine.identity.clone(), links).with_url(machine.url.clone())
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
        let mut machine = lock(&machine);
        if let Some((refusal, message)) = &machine.refusal {
            let data = serde_json::to_value(refusal).expect("a refusal serializes");
            return Err(RpcError::new(ErrorCode::CannotListen, message.clone()).with_data(data));
        }
        if let Some(url) = &machine.url {
            return Ok(MeshListenResponse::already(url.clone()));
        }
        let url = format!("http://{}.fake:7777", machine.identity.name);
        machine.url = Some(url.clone());
        Ok(MeshListenResponse::started(url))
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

    /// Refuses `rho/mesh/listen` for `refusal`, in the daemon's `words`,
    /// as rho does when a person must enable something first.
    pub fn refuse_listen(&self, refusal: ListenRefusal, words: &str) {
        let machine = Arc::clone(&self.service.lock().mesh.machine);
        lock(&machine).refusal = Some((refusal, words.to_owned()));
    }

    /// Links this daemon's machine with `other`'s both ways, as if a person
    /// had, connected now.
    pub fn link_with(&self, other: &Self) {
        let (a, b) = (self.mesh_machine(), other.mesh_machine());
        link(&a, &b, &online());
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
        self.with_kept(other, |kept| kept.may_here = wire);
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
