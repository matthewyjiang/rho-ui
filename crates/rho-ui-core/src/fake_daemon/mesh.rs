//! The fake daemon as one machine of several a person linked (rho 3.16):
//! once a test names it ([`FakeDaemon::set_identity`]), every hello names
//! it and `mesh`, `rho/mesh/list` lists the links a test gave it
//! ([`FakeDaemon::set_links`]), and the first page of
//! `rho/session/list_detailed` the sessions its own started on those
//! machines ([`FakeDaemon::hear_of`]). A session another machine's
//! started here ([`FakeDaemon::start_from`]) is listed, and its job, with
//! that one as its parent. Until it is named, it is a daemon from before
//! the mesh: it names no identity and answers `rho/mesh/list`
//! `MethodNotFound`.

use rho_protocol::{
    Caller, DaemonId, DaemonIdentity, ErrorCode, LinkGrant, LinkState, LinkedMachine,
    MeshListParams, MeshListResponse, MeshService, RemoteSessionSummary, RpcError, SessionAddress,
    SessionId,
};

use super::{service::Fake, FakeDaemon, Started};

/// Which machine the fake daemon is, and what it knows of the others.
#[derive(Debug, Default)]
pub(super) struct FakeMesh {
    /// Which daemon it is; `None` before rho 3.16.
    pub(super) identity: Option<DaemonIdentity>,
    /// The machines linked with it.
    links: Vec<LinkedMachine>,
    /// The sessions its own started on linked machines.
    pub(super) remote: Vec<RemoteSessionSummary>,
}

impl FakeDaemon {
    /// Names the daemon `identity`, from the next hello on, as rho 3.16's
    /// names itself: it links machines from then on.
    pub fn set_identity(&self, identity: DaemonIdentity) {
        self.service.lock().mesh.identity = Some(identity);
    }

    /// Has `rho/mesh/list` list `links`: each machine linked with this
    /// one, called by the name it gave itself, in its state.
    pub fn set_links(&self, links: Vec<(DaemonIdentity, LinkState)>) {
        self.service.lock().mesh.links = links
            .into_iter()
            .map(|(identity, state)| {
                let name = identity.name.clone();
                LinkedMachine::new(identity, name, LinkGrant::default(), 0).with_state(state)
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
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the trait's methods return futures; a scripted answer has nothing to await"
)]
impl MeshService for Fake {
    async fn list(&self, _: Caller, _: MeshListParams) -> Result<MeshListResponse, RpcError> {
        let state = self.lock();
        let Some(this_machine) = state.mesh.identity.clone() else {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "this rho daemon does not link machines",
            ));
        };
        Ok(MeshListResponse::new(
            this_machine,
            state.mesh.links.clone(),
        ))
    }
}
