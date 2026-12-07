//! The agents a session in a workspace would load, as rho's `/agents`
//! lists them, and the changes it allows (`rho/agents/*`): an internal or
//! plugin agent's model override, and the user's own agent files, read and
//! written whole.
//!
//! Every call acts on the daemon's machine, for the workspace it names, or
//! the daemon user's home without one, which leaves no project agents.
//! Whether a project's agents load follows this client's environment
//! (`RHO_TRUST_PROJECT_AGENTS`), as for the sessions it opens. Creating an
//! agent is no call: a session sent the prompt `/agents create` asks what
//! the agent is for and writes its file.

use std::path::Path;

use rho_protocol::{
    methods, AgentInfo, AgentsFileDeleteParams, AgentsFileDeleteResponse, AgentsFileGetParams,
    AgentsFileGetResponse, AgentsFileSetParams, AgentsListParams, AgentsListResponse,
    AgentsModelSetParams, ClientEnvironment, ClientError, ConfigRevision, ErrorCode,
    ModelSelection,
};

use super::{Daemon, DaemonError};
use crate::ReasoningLevel;

/// Why the daemon changed or read no agent. Each agent refusal is its own
/// variant, read from its error code; each holds the daemon's message,
/// which is meant for people.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AgentError {
    /// No agent of that id loads there any more (`AgentNotFound`): the list
    /// it was picked from is out of date.
    #[error("{0}")]
    NotFound(String),
    /// The agent doesn't allow the change (`AgentNotEditable`), as a file
    /// of a plugin, or the file of an internal agent, which has none.
    #[error("{0}")]
    NotEditable(String),
    /// The text doesn't define a valid agent of that id (`AgentInvalid`):
    /// the message names the problem. Nothing was written.
    #[error("{0}")]
    Invalid(String),
    /// Any other failure: the file changed since it was read, or another
    /// rho holds its edit lock ([`DaemonError::Conflict`]), a model the agent can't take, a daemon
    /// from before agents, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

impl From<ClientError> for AgentError {
    fn from(error: ClientError) -> Self {
        let ClientError::Rpc { error: refusal, .. } = &error else {
            return Self::Daemon(error.into());
        };
        let message = refusal.message.clone();
        match refusal.error_code() {
            Some(ErrorCode::AgentNotFound) => Self::NotFound(message),
            Some(ErrorCode::AgentNotEditable) => Self::NotEditable(message),
            Some(ErrorCode::AgentInvalid) => Self::Invalid(message),
            _ => Self::Daemon(error.into()),
        }
    }
}

impl Daemon {
    /// Every agent a session in `workspace` would load, highest precedence
    /// first, and the definition files rho skipped. `None` from a daemon
    /// older than `rho/agents/*`, which will never have them.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses `workspace`, or the connection is gone.
    pub async fn agents(
        &self,
        workspace: Option<&Path>,
    ) -> Result<Option<AgentsListResponse>, DaemonError> {
        let params = AgentsListParams::new(
            workspace.map(Path::to_path_buf),
            ClientEnvironment::clone(&self.environment),
        );
        match self.client.request::<methods::AgentsList>(&params).await {
            Ok(list) => Ok(Some(list)),
            Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Runs agent `id` on `model` at `reasoning`, or the agent's own level
    /// when `None`, or clears its override when `model` is `None`, so it
    /// runs on the model its definition names, or an internal agent on the
    /// conversation model. Returns the agent as [`Self::agents`] now lists
    /// it.
    ///
    /// # Errors
    ///
    /// [`AgentError::NotEditable`] for an agent that takes no override;
    /// else as [`AgentError::Daemon`] says, such as a Claude Code model for
    /// an agent that can't run on it, or clearing the override of one that
    /// needs its own model.
    pub async fn set_agent_model(
        &self,
        id: &str,
        model: Option<ModelSelection>,
        reasoning: Option<ReasoningLevel>,
        workspace: Option<&Path>,
    ) -> Result<AgentInfo, AgentError> {
        let reasoning = model.as_ref().and(reasoning).map(ReasoningLevel::to_wire);
        let params = AgentsModelSetParams::new(
            id.to_owned(),
            model,
            reasoning,
            workspace.map(Path::to_path_buf),
            ClientEnvironment::clone(&self.environment),
        );
        let set = self
            .client
            .request::<methods::AgentsModelSet>(&params)
            .await?;
        Ok(set.agent)
    }

    /// The whole definition file of agent `id`, and the revision a write or
    /// delete sends back. A built-in agent reads as the text rho embeds.
    ///
    /// # Errors
    ///
    /// [`AgentError::NotEditable`] for an internal agent, which has no
    /// file; [`AgentError::NotFound`]; else as [`AgentError::Daemon`] says.
    pub async fn agent_file(
        &self,
        id: &str,
        workspace: Option<&Path>,
    ) -> Result<AgentsFileGetResponse, AgentError> {
        let params = AgentsFileGetParams::new(
            id.to_owned(),
            workspace.map(Path::to_path_buf),
            ClientEnvironment::clone(&self.environment),
        );
        Ok(self
            .client
            .request::<methods::AgentsFileGet>(&params)
            .await?)
    }

    /// Replaces the definition file of the user's agent `id` with `text`,
    /// against `revision`. Returns the file's new revision.
    ///
    /// # Errors
    ///
    /// [`AgentError::Invalid`] with the problem when `text` doesn't define
    /// a valid agent `id`; [`DaemonError::Conflict`] when the file changed
    /// since `revision`, or another rho holds its edit lock;
    /// [`AgentError::NotEditable`] for an agent not the
    /// user's own. Nothing was written then.
    pub async fn set_agent_file(
        &self,
        id: &str,
        text: String,
        revision: ConfigRevision,
        workspace: Option<&Path>,
    ) -> Result<ConfigRevision, AgentError> {
        let params = AgentsFileSetParams::new(
            id.to_owned(),
            text,
            revision,
            workspace.map(Path::to_path_buf),
            ClientEnvironment::clone(&self.environment),
        );
        let set = self
            .client
            .request::<methods::AgentsFileSet>(&params)
            .await?;
        Ok(set.revision)
    }

    /// Deletes the definition file of the user's agent `id`, whatever it
    /// holds, as `/agents` does. The request is the confirmation: ask the
    /// user first. Returns the file deleted, and the origin of a definition
    /// of the same id it shadowed, which applies now.
    ///
    /// # Errors
    ///
    /// [`AgentError::NotEditable`] for an agent not the user's own;
    /// [`AgentError::NotFound`]; else as [`AgentError::Daemon`] says.
    pub async fn delete_agent_file(
        &self,
        id: &str,
        workspace: Option<&Path>,
    ) -> Result<AgentsFileDeleteResponse, AgentError> {
        let params = AgentsFileDeleteParams::new(
            id.to_owned(),
            None,
            workspace.map(Path::to_path_buf),
            ClientEnvironment::clone(&self.environment),
        );
        Ok(self
            .client
            .request::<methods::AgentsFileDelete>(&params)
            .await?)
    }
}
