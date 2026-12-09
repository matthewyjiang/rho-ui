//! The fake daemon's machine and the machines linked with it,
//! `rho/mesh/*`, as rho keeps them: each fake daemon is a machine with a
//! name and an id of its own, and two fake daemons in one test process
//! link as two rho daemons do. One mints a link code, the other redeems
//! it, and each then keeps the other, with what it may do there. A grant
//! one changes, the other sees as it would over their live link, and an
//! unlink while the two are online forgets both halves; otherwise the
//! other side shows the link as unlinked.
//!
//! A machine must listen before another can redeem its code, as rho's
//! bridge must run: `rho/mesh/listen` turns it on, or refuses as
//! [`FakeDaemon::refuse_listen`] says. With [`super::Script::mesh`]
//! [`MeshMethods::Missing`], the default, the daemon is from before linked
//! machines: it names no identity nor [`rho_protocol::DaemonFeature::Mesh`],
//! and answers each call `MethodNotFound`, until a test names it
//! ([`FakeDaemon::set_identity`]). A test lays out a mesh at once with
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
    Caller, DaemonId, DaemonIdentity, ErrorCode, LinkGrant, LinkPath, LinkState, LinkedMachine,
    ListenRefusal, MeshGrantGetParams, MeshGrantResponse, MeshGrantSetParams, MeshLinkCodeParams,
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

/// Whether the fake daemon links machines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeshMethods {
    /// As a daemon from before linked machines.
    #[default]
    Missing,
    /// It names itself and `mesh`, and serves `rho/mesh/*`.
    Served,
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
        }
    }

    /// Who the machine is, while it links machines.
    pub(super) fn identity(&self) -> Option<DaemonIdentity> {
        (self.methods == MeshMethods::Served).then(|| lock(&self.machine).identity.clone())
    }

    /// The machine, or why `method` is refused.
    fn served(&self, method: &str) -> Result<Shared, RpcError> {
        if self.methods == MeshMethods::Missing {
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
        let wait = self.lock().answer_holds.of(Answers::GrantSets).arrive();
        hold::released(wait).await?;
        let machine = self.lock().mesh.served(rho_protocol::MESH_GRANT_SET)?;
        // As rho checks a grant before it keeps it (`app/mesh/grants.rs`).
        if let Some(folders) = &params.grant.folders {
            let why = if folders.is_empty() {
                Some("name at least one folder, or allow any folder".to_owned())
            } else {
                folders
                    .iter()
                    .find(|folder| !folder.is_absolute())
                    .map(|folder| {
                        format!(
                            "{} is not an absolute path on this machine",
                            folder.display()
                        )
                    })
            };
            if let Some(why) = why {
                let message = format!("{}: {why}", params.machine);
                return Err(RpcError::new(ErrorCode::InvalidParams, message));
            }
        }
        let (peer, id, online) = {
            let mut machine = lock(&machine);
            let id = machine.identity.id.clone();
            let kept = kept(&mut machine, &params.machine)?;
            kept.may_here = params.grant.clone();
            let online = matches!(kept.state, LinkState::Online { .. });
            (kept.peer.upgrade(), id, online)
        };
        // Reported over their live link, as rho mirrors it.
        if let (Some(peer), true) = (peer, online) {
            if let Some(kept) = lock(&peer)
                .links
                .iter_mut()
                .find(|kept| kept.identity.id == id)
            {
                kept.may_there = params.grant.clone();
            }
        }
        Ok(MeshGrantResponse::new(params.grant))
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
        let (identity, peers) = {
            let mut machine = lock(&machine);
            machine.identity = DaemonIdentity::new(machine.identity.id.clone(), name);
            let peers: Vec<_> = machine
                .links
                .iter()
                .map(|kept| Weak::clone(&kept.peer))
                .collect();
            (machine.identity.clone(), peers)
        };
        for peer in peers.iter().filter_map(Weak::upgrade) {
            if let Some(kept) = lock(&peer)
                .links
                .iter_mut()
                .find(|kept| kept.identity.id == identity.id)
            {
                kept.identity = identity.clone();
            }
        }
        Ok(MeshRenameResponse::new(identity))
    }
}

impl FakeDaemon {
    /// Names the daemon `identity`, from the next hello on, as rho 3.16's
    /// names itself: it links machines from then on.
    pub fn set_identity(&self, identity: DaemonIdentity) {
        let mut state = self.service.lock();
        state.mesh.methods = MeshMethods::Served;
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
    pub fn grant_to(&self, other: &Self) -> Option<crate::Grant> {
        let (a, b) = (self.mesh_machine(), other.mesh_machine());
        let id = lock(&b).identity.id.clone();
        let machine = lock(&a);
        machine
            .links
            .iter()
            .find(|kept| kept.identity.id == id)
            .map(|kept| crate::Grant::from_wire(kept.may_here.clone()))
    }

    fn mesh_machine(&self) -> Shared {
        Arc::clone(&self.service.lock().mesh.machine)
    }
}
