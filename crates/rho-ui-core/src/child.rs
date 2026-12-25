//! What a child job is to the session that started it, from the job list's
//! `child` (rho 3.10): every child is drawn from this, whichever tool
//! started it, never from its job's kind.

use rho_protocol::{methods::JobKind, ChildInfo, ChildRole as WireRole, JobSummary};

use crate::{runtime::Runtime, Kind};

/// How a child came to be, which says how it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChildRole {
    /// A subagent its parent's `agent` tool runs: its result returns into
    /// the turn that started it, and its session is owned, deleted with the
    /// parent's.
    Delegated,
    /// A session its parent started with session control (`sessions new`):
    /// kept and listed on its own.
    Started,
}

/// What a child job is to its parent, as a row, a card and a tab show it.
/// The runtime it runs on is its session's, which the row holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    role: ChildRole,
    agent: Option<String>,
    /// Local starter of a session-control job, even when its workspace
    /// is gone and the session catalog no longer lists it.
    pub(crate) starter: Option<crate::SessionId>,
    /// A started session's title, as its job says it: the only one left
    /// once the session catalog no longer lists it.
    pub(crate) title: Option<String>,
    /// See [`Self::is_by_client`].
    by_client: bool,
}

/// What a job in the daemon's listing is to the sidebar, the one place
/// that decides it: a session's own job, or a child's. `None` from
/// [`Self::of`] is a job the sidebar leaves out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Listed {
    /// A session a client started, or one of a role a newer daemon sends.
    Session,
    Child(Child),
}

impl Listed {
    /// What `job` is, or `None` for a workflow's drive or agent node, which
    /// its workflow shows, and for a run a daemon before 3.10 lists, which
    /// says no more of itself than its kind.
    pub(crate) fn of(job: &JobSummary) -> Option<Self> {
        Some(match role(job)? {
            Role::Session => Self::Session,
            Role::Child(role) => Self::Child(Child {
                role,
                agent: job.child.as_ref().and_then(|child| child.agent.clone()),
                starter: None,
                title: None,
                by_client: false,
            }),
        })
    }

    /// Whether [`Self::of`] lists `job`, without building what it is.
    pub(crate) fn lists(job: &JobSummary) -> bool {
        role(job).is_some()
    }

    /// Whether it is a subagent's job.
    pub(crate) fn is_delegated(&self) -> bool {
        matches!(self, Self::Child(child) if child.is_delegated())
    }
}

/// What a listed job is, short of a child's agent.
enum Role {
    Session,
    Child(ChildRole),
}

/// What `job` is, or `None` for a job the sidebar leaves out: see
/// [`Listed::of`].
fn role(job: &JobSummary) -> Option<Role> {
    let session = (job.kind == JobKind::Session).then_some(Role::Session);
    let Some(ChildInfo { role, .. }) = job.child.as_ref() else {
        return session;
    };
    match role {
        WireRole::Delegated => Some(Role::Child(ChildRole::Delegated)),
        WireRole::Started => Some(Role::Child(ChildRole::Started)),
        WireRole::WorkflowNode => None,
        // A role a newer daemon sends.
        _ => session,
    }
}

impl Child {
    /// A started session the saved list knows, or one with a parent that
    /// no job says more of: it runs as `agent`, when the list says. The
    /// saved list lists no subagent.
    pub fn started(agent: Option<&str>) -> Self {
        Self {
            role: ChildRole::Started,
            agent: agent.map(str::to_owned),
            starter: None,
            title: None,
            by_client: false,
        }
    }

    /// A subagent running as `agent`, as its job would say.
    pub fn subagent(agent: &str) -> Self {
        Self {
            role: ChildRole::Delegated,
            agent: Some(agent.to_owned()),
            starter: None,
            title: None,
            by_client: false,
        }
    }

    /// A session a client started, running as `agent`, as its job says.
    pub(crate) fn by_client(agent: &str) -> Self {
        Self {
            by_client: true,
            ..Self::started(Some(agent))
        }
    }

    /// Whether a client started it, not a session: it is no child, and is
    /// here for its agent alone.
    pub fn is_by_client(&self) -> bool {
        self.by_client
    }

    /// Has it run as `agent`, as a later job of its session says. A
    /// subagent stays what its run's job says: a prompt from a client gives
    /// its session a job of its own, which knows less.
    pub(crate) fn runs_now(&mut self, agent: &str) {
        if !self.is_delegated() {
            self.agent = Some(agent.to_owned());
        }
    }

    /// How it came to be.
    pub fn role(&self) -> ChildRole {
        self.role
    }

    /// Whether it is a subagent, whose result returns into its parent's
    /// turn.
    pub fn is_delegated(&self) -> bool {
        self.role == ChildRole::Delegated
    }

    /// The kind of a session that is no subagent, by the agent its job says
    /// it runs as. `None` when the job doesn't say, and for a subagent, which
    /// is no lead whatever agent it runs.
    pub(crate) fn kind(&self) -> Option<Kind> {
        let agent = self.agent.as_deref().filter(|_| !self.is_delegated())?;
        Some(Kind::of(agent))
    }

    /// Whether a child of `kind` folds under the session that started it.
    /// A started lead doesn't: it is a main session, over a family of its
    /// own. This is the one place that decides so.
    pub(crate) fn folds(&self, kind: Kind) -> bool {
        self.is_delegated() || kind != Kind::Lead
    }

    /// Whether it runs as `agent`, whatever runtime runs it.
    pub(crate) fn runs(&self, agent: &str) -> bool {
        self.agent.as_deref() == Some(agent)
    }

    /// The agent its row names, running on `runtime`: a subagent's
    /// definition, such as `explorer`, or a started session's, such as
    /// `orchestrator`. A started session that runs as its runtime's own
    /// agent, or rho's default, names none: its title and runtime say what
    /// it is.
    pub fn label(&self, runtime: Option<Runtime>) -> Option<&str> {
        let agent = self.agent.as_deref()?;
        match self.role {
            ChildRole::Delegated => Some(agent),
            ChildRole::Started => {
                let plain = [Runtime::Rho, runtime.unwrap_or_default()];
                (!plain.map(Runtime::session_agent).contains(&agent)).then_some(agent)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A subagent names its definition; a started session names its agent
    /// on any runtime, unless it is rho's default or the runtime's own.
    #[test]
    fn a_child_names_its_agent_by_the_label_rule() {
        let cases = [
            (
                ChildRole::Delegated,
                Some("explorer"),
                Some(Runtime::Rho),
                Some("explorer"),
            ),
            (
                ChildRole::Delegated,
                Some("worker"),
                Some(Runtime::ClaudeCode),
                Some("worker"),
            ),
            (
                ChildRole::Started,
                Some("default"),
                Some(Runtime::Rho),
                None,
            ),
            // Handed off to Claude Code since its job named it.
            (
                ChildRole::Started,
                Some("default"),
                Some(Runtime::ClaudeCode),
                None,
            ),
            (
                ChildRole::Started,
                Some("lead"),
                Some(Runtime::Rho),
                Some("lead"),
            ),
            (ChildRole::Started, Some("lead"), None, Some("lead")),
            (
                ChildRole::Started,
                Some("orchestrator"),
                Some(Runtime::ClaudeCode),
                Some("orchestrator"),
            ),
            (
                ChildRole::Started,
                Some("claude-cli"),
                Some(Runtime::ClaudeCode),
                None,
            ),
            (ChildRole::Delegated, None, None, None),
        ];
        for (role, agent, runtime, label) in cases {
            let child = Child {
                role,
                agent: agent.map(str::to_owned),
                starter: None,
                title: None,
                by_client: false,
            };
            assert_eq!(
                child.label(runtime),
                label,
                "{role:?} {agent:?} on {runtime:?}"
            );
        }
    }
}
