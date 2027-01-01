//! The fake daemon's agents, `rho/agents/*`: a catalog it keeps in memory
//! and changes as each request asks, shaped as rho's is.
//!
//! The user has, highest precedence first: `reviewer`, their own file in
//! `~/.rho/agents`, which a save may change; `researcher`, shared in
//! `~/.agents/agents`, read-only; the plugin `pstack`'s `architect`, on
//! rho's runtime, which takes a model override, and its `critic`, on
//! Claude Code, which takes none; the built-in `explorer` and `lead`, on the
//! runtimes [`Script::runtimes`] says; and rho's four
//! internal agents, as rho reserves them: `advisor`, which needs a model of
//! its own and may run on Claude Code, `compaction`, `permission-classifier`,
//! which needs a model of its own, and `session-title`. Discovery skipped
//! `~/.rho/agents/broken.md`, which lacks a description.
//!
//! Given a workspace, its project has its own `deployer` too, in
//! `.agents/agents`, which comes first: the fake trusts every project.
//!
//! A saved file must describe its agent (`description: ...`) and, as Rho
//! 3.15 reads one, name it only by its file, with no `name` field, else it
//! is refused as `AgentInvalid`; its description is the row's then. A
//! user's agent hides a built-in one of its name, as Rho's `reviewer`,
//! which a delete brings back. With [`Script::agents`]
//! [`AgentMethods::Missing`] it is a daemon from before agents, which
//! answers `MethodNotFound`.

use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash as _, Hasher as _},
    path::{Path, PathBuf},
};

use rho_protocol::{
    AgentAccess, AgentInfo, AgentModel, AgentModelOverride, AgentModelPolicy, AgentOrigin,
    AgentPrompt, AgentPromptPolicy, AgentRuntime, AgentTools, AgentsFileDeleteParams,
    AgentsFileDeleteResponse, AgentsFileGetParams, AgentsFileGetResponse, AgentsFileSetParams,
    AgentsFileSetResponse, AgentsListParams, AgentsListResponse, AgentsModelSetParams,
    AgentsModelSetResponse, ConfigRevision, ErrorCode, ModelSelection, RpcError, SkippedAgentFile,
};

use super::{
    configured::in_workspace, configured::rho_home, runtimes::RuntimeMethods, FakeDaemon, Script,
    State,
};
use crate::{platform, LEAD_AGENT};

/// Whether the fake daemon serves `rho/agents/*`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentMethods {
    /// It serves them.
    #[default]
    Served,
    /// As a daemon from before them: each answers `MethodNotFound`.
    Missing,
}

/// One agent and, for one with a file, its text.
#[derive(Clone, Debug)]
struct Agent {
    info: AgentInfo,
    text: Option<String>,
}

/// The fake daemon's agents.
#[derive(Debug)]
pub(super) struct FakeAgents {
    methods: AgentMethods,
    /// The user's and rho's, highest precedence first.
    user: Vec<Agent>,
    /// Each project's own, by its workspace: its `deployer` until a save
    /// or delete changes it.
    projects: BTreeMap<PathBuf, Vec<Agent>>,
    /// Each override set, by agent id, as `config.toml` keeps them for
    /// every workspace.
    overrides: BTreeMap<String, AgentModelOverride>,
}

impl FakeAgents {
    pub(super) fn new(script: &Script) -> Self {
        Self {
            methods: script.agents,
            user: user_agents(script.runtimes),
            projects: BTreeMap::new(),
            overrides: BTreeMap::new(),
        }
    }

    /// Refuses `method` as a daemon from before agents would.
    fn served(&self, method: &str) -> Result<(), RpcError> {
        if self.methods == AgentMethods::Missing {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                format!("unknown method {method}"),
            ));
        }
        Ok(())
    }

    /// Every agent a session in `workspace` would load, overrides applied:
    /// of those sharing an id, the first, as rho shows only the definition
    /// that wins.
    pub(super) fn list(&mut self, workspace: Option<&Path>) -> Vec<AgentInfo> {
        let project = workspace.map_or_else(Vec::new, |workspace| {
            project(&mut self.projects, workspace).clone()
        });
        let mut ids = BTreeSet::new();
        project
            .iter()
            .chain(&self.user)
            .filter(|agent| ids.insert(agent.info.id.clone()))
            .map(|agent| self.with_override(&agent.info))
            .collect()
    }

    /// The runtimes a session can run agent `id` on, as its row lists them.
    pub(super) fn runtimes_of(&mut self, id: &str) -> Vec<AgentRuntime> {
        self.find(id, None)
            .map_or_else(|_| Vec::new(), |agent| agent.info.runtimes.clone())
    }

    /// `info` with its override, if one is set and it takes one.
    fn with_override(&self, info: &AgentInfo) -> AgentInfo {
        let mut info = info.clone();
        if matches!(info.access, AgentAccess::Internal | AgentAccess::ModelOnly) {
            info.model_override = self.overrides.get(&info.id).cloned();
            if let Some(set) = &info.model_override {
                info.reasoning = set.reasoning.or(info.reasoning);
            }
        }
        info
    }

    /// The agent `id` in `workspace`, from its project first.
    fn find(&mut self, id: &str, workspace: Option<&Path>) -> Result<&mut Agent, RpcError> {
        let project = workspace.map(|workspace| project(&mut self.projects, workspace));
        project
            .into_iter()
            .flatten()
            .chain(&mut self.user)
            .find(|agent| agent.info.id == id)
            .ok_or_else(|| RpcError::new(ErrorCode::AgentNotFound, format!("no agent named {id}")))
    }

    fn set_model(&mut self, params: &AgentsModelSetParams) -> Result<AgentInfo, RpcError> {
        let info = self
            .find(&params.id, params.workspace.as_deref())?
            .info
            .clone();
        if !matches!(info.access, AgentAccess::Internal | AgentAccess::ModelOnly) {
            return Err(RpcError::new(
                ErrorCode::AgentNotEditable,
                format!("agent {} takes no model override", info.id),
            ));
        }
        match &params.model {
            None if info.requires_own_model => {
                return Err(invalid_params(format!(
                    "internal agent {} needs a model of its own",
                    info.id
                )));
            }
            None => {
                self.overrides.remove(&info.id);
            }
            Some(ModelSelection::ClaudeCli { .. }) if !info.accepts_claude_cli => {
                return Err(invalid_params(format!(
                    "agent {} can't run on Claude Code",
                    info.id
                )));
            }
            Some(model) => {
                let set = AgentModelOverride::new(model.clone(), params.reasoning, None);
                self.overrides.insert(info.id.clone(), set);
            }
        }
        Ok(self.with_override(&info))
    }

    fn get_file(
        &mut self,
        params: &AgentsFileGetParams,
    ) -> Result<AgentsFileGetResponse, RpcError> {
        let agent = self.find(&params.id, params.workspace.as_deref())?;
        let Some(text) = &agent.text else {
            return Err(not_editable(&agent.info.id, "has no file"));
        };
        Ok(AgentsFileGetResponse::new(
            agent.info.path.clone(),
            text.clone(),
            revision(text),
        ))
    }

    fn set_file(
        &mut self,
        params: &AgentsFileSetParams,
    ) -> Result<AgentsFileSetResponse, RpcError> {
        let agent = self.find(&params.id, params.workspace.as_deref())?;
        let (Some(text), Some(path)) = (&agent.text, agent.info.path.clone()) else {
            return Err(not_editable(&agent.info.id, "isn't one of your agents"));
        };
        if agent.info.access != AgentAccess::Editable {
            return Err(not_editable(&agent.info.id, "isn't one of your agents"));
        }
        if revision(text) != params.revision {
            return Err(RpcError::new(
                ErrorCode::ConfigConflict,
                "agent file changed since editing began",
            ));
        }
        let field = |name: &str| {
            params
                .text
                .lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
                .map(|value| value.trim().to_owned())
        };
        // As Rho 3.15 reads a file: its name is the agent's id, and a
        // `name` field is one it doesn't know.
        if field("name").is_some() {
            return Err(RpcError::new(
                ErrorCode::AgentInvalid,
                format!("{}: unknown field `name`", path.display()),
            ));
        }
        let Some(description) = field("description").filter(|it| !it.is_empty()) else {
            return Err(RpcError::new(
                ErrorCode::AgentInvalid,
                format!("{}: field 'description': is required", path.display()),
            ));
        };
        agent.info.description = description;
        agent.text = Some(params.text.clone());
        Ok(AgentsFileSetResponse::new(path, revision(&params.text)))
    }

    fn delete_file(
        &mut self,
        params: &AgentsFileDeleteParams,
    ) -> Result<AgentsFileDeleteResponse, RpcError> {
        let agent = self.find(&params.id, params.workspace.as_deref())?;
        if agent.info.access != AgentAccess::Editable {
            return Err(not_editable(&agent.info.id, "isn't one of your agents"));
        }
        let path = agent.info.path.clone().unwrap_or_default();
        let id = params.id.clone();
        let origin = agent.info.origin;
        let deleted = |agents: &mut Vec<Agent>| {
            let at = agents
                .iter()
                .position(|agent| agent.info.id == id && agent.info.origin == origin);
            at.map(|at| agents.remove(at))
        };
        if deleted(&mut self.user).is_none() {
            if let Some(workspace) = &params.workspace {
                deleted(project(&mut self.projects, workspace));
            }
        }
        // The definition it shadowed, which wins now.
        let revealed = self
            .list(params.workspace.as_deref())
            .into_iter()
            .find(|agent| agent.id == id)
            .map(|agent| agent.origin);
        Ok(AgentsFileDeleteResponse::new(path, revealed))
    }
}

/// An agent with a file the user may not change, as rho lists it.
fn info(id: &str, origin: AgentOrigin, access: AgentAccess, description: &str) -> AgentInfo {
    AgentInfo::new(
        id.to_owned(),
        origin,
        None,
        None,
        access,
        AgentRuntime::Rho,
        description.to_owned(),
        AgentModel::new(AgentModelPolicy::Inherit, None, None, None),
        None,
        false,
        false,
        None,
        AgentTools::All,
        false,
        false,
        AgentPrompt::new(AgentPromptPolicy::Extend, String::new()),
    )
}

/// The text of an agent's definition file.
fn definition(description: &str, body: &str) -> String {
    format!("---\ndescription: {description}\n---\n\n{body}\n")
}

/// An agent of a file at `path`, with `description`.
fn file_agent(
    id: &str,
    (origin, access): (AgentOrigin, AgentAccess),
    path: PathBuf,
    description: &str,
    body: &str,
) -> Agent {
    let mut info = info(id, origin, access, description);
    info.path = Some(path);
    info.prompt = AgentPrompt::new(AgentPromptPolicy::Extend, body.to_owned());
    Agent {
        info,
        text: Some(definition(description, body)),
    }
}

/// The user's and rho's agents when the daemon starts.
fn user_agents(daemon: RuntimeMethods) -> Vec<Agent> {
    let home = platform::home_dir().unwrap_or_else(|| PathBuf::from("/home/user"));
    let mut reviewer = file_agent(
        "reviewer",
        (AgentOrigin::RhoHome, AgentAccess::Editable),
        rho_home().join("agents/reviewer.md"),
        "Reviews a diff for bugs.",
        "Read the diff and list what breaks.",
    );
    reviewer.info.model = AgentModel::new(
        AgentModelPolicy::Prefer,
        Some("fake".to_owned()),
        Some("large".to_owned()),
        None,
    );
    reviewer.info.tools = AgentTools::Only {
        names: vec!["read_file".to_owned(), "grep".to_owned()],
    };
    let researcher = file_agent(
        "researcher",
        (AgentOrigin::AgentsHome, AgentAccess::ReadOnly),
        home.join(".agents/agents/researcher.md"),
        "Finds papers on a topic.",
        "Search, then summarize.",
    );
    let plugin = rho_home().join("plugins/pstack/io.github.matthewyjiang.rho/agents");
    let mut architect = file_agent(
        "architect",
        (AgentOrigin::UserPlugin, AgentAccess::ModelOnly),
        plugin.join("architect.md"),
        "Sketches a design before code.",
        "Compare two designs.",
    );
    architect.info.plugin = Some("pstack".to_owned());
    // As rho reads `model: fake/small`: the provider stays in the model.
    architect.info.model = AgentModel::new(
        AgentModelPolicy::Prefer,
        None,
        Some("fake/small".to_owned()),
        None,
    );
    let mut critic = file_agent(
        "critic",
        (AgentOrigin::UserPlugin, AgentAccess::ReadOnly),
        plugin.join("critic.md"),
        "Argues against a plan.",
        "Find the weakest step.",
    );
    critic.info.plugin = Some("pstack".to_owned());
    critic.info.runtime = AgentRuntime::ClaudeCli;
    vec![reviewer, researcher, architect, critic]
        .into_iter()
        .chain(rhos_agents(daemon))
        .collect()
}

/// Rho's own agents: built in, then internal.
fn rhos_agents(daemon: RuntimeMethods) -> [Agent; 7] {
    // Rho's own reviewer, which the user's shadows, as Rho 3.15's does.
    let builtin_reviewer = Agent {
        info: info(
            "reviewer",
            AgentOrigin::BuiltIn,
            AgentAccess::ReadOnly,
            "Reviews a change.",
        ),
        text: Some(definition("Reviews a change.", "Review it.")),
    };
    let explorer = Agent {
        info: info(
            "explorer",
            AgentOrigin::BuiltIn,
            AgentAccess::ReadOnly,
            "Reads code to answer a question.",
        ),
        text: Some(definition(
            "Reads code to answer a question.",
            "Search wide.",
        )),
    };
    let lead = Agent {
        info: info(
            LEAD_AGENT,
            AgentOrigin::BuiltIn,
            AgentAccess::ReadOnly,
            "Leads a goal to merged pull requests.",
        )
        .with_runtimes(match daemon {
            RuntimeMethods::ClaudeDelegates | RuntimeMethods::SwitchesLeads => {
                vec![AgentRuntime::Rho, AgentRuntime::ClaudeCli]
            }
            RuntimeMethods::Listed | RuntimeMethods::BeforeSwitch | RuntimeMethods::Absent => {
                Vec::new()
            }
        }),
        text: Some(definition(
            "Leads a goal to merged pull requests.",
            "Start one session per pull request.",
        )),
    };
    let internal = |id: &str, description: &str, requires: bool, claude: bool| {
        let mut info = info(
            id,
            AgentOrigin::Internal,
            AgentAccess::Internal,
            description,
        );
        info.requires_own_model = requires;
        info.accepts_claude_cli = claude;
        Agent { info, text: None }
    };
    [
        explorer,
        lead,
        builtin_reviewer,
        internal("advisor", "Advises the conversation's model.", true, true),
        internal(
            "compaction",
            "Summarizes a long conversation.",
            false,
            false,
        ),
        internal(
            "permission-classifier",
            "Decides which tool calls need approval.",
            true,
            false,
        ),
        internal("session-title", "Names a session.", false, false),
    ]
}

/// `workspace`'s project's own agent.
fn project_agent(workspace: &Path) -> Agent {
    file_agent(
        "deployer",
        (AgentOrigin::Project, AgentAccess::Editable),
        in_workspace(workspace, ".agents/agents/deployer.md"),
        "Ships a branch to staging.",
        "Run the deploy script.",
    )
}

/// The definition files discovery skipped.
fn skipped() -> Vec<SkippedAgentFile> {
    vec![SkippedAgentFile::new(
        rho_home().join("agents/broken.md"),
        Some("description".to_owned()),
        "missing field `description`".to_owned(),
    )]
}

/// A file's revision: any byte changes it.
fn revision(text: &str) -> ConfigRevision {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    ConfigRevision::new(format!("{:x}", hasher.finish()))
}

fn invalid_params(message: String) -> RpcError {
    RpcError::new(ErrorCode::InvalidParams, message)
}

/// `workspace`'s project's own agents, among `projects`.
fn project<'a>(
    projects: &'a mut BTreeMap<PathBuf, Vec<Agent>>,
    workspace: &Path,
) -> &'a mut Vec<Agent> {
    projects
        .entry(workspace.to_path_buf())
        .or_insert_with(|| vec![project_agent(workspace)])
}

fn not_editable(id: &str, why: &str) -> RpcError {
    RpcError::new(ErrorCode::AgentNotEditable, format!("agent {id} {why}"))
}

impl State {
    /// Answers `rho/agents/list`.
    pub(super) fn agents_list(
        &mut self,
        params: &AgentsListParams,
    ) -> Result<AgentsListResponse, RpcError> {
        self.agents.served(rho_protocol::AGENTS_LIST)?;
        let agents = self.agents.list(params.workspace.as_deref());
        Ok(AgentsListResponse::new(agents, skipped()))
    }

    /// Handles `rho/agents/model/set`.
    pub(super) fn agents_model_set(
        &mut self,
        params: &AgentsModelSetParams,
    ) -> Result<AgentsModelSetResponse, RpcError> {
        self.agents.served(rho_protocol::AGENTS_MODEL_SET)?;
        self.agents
            .set_model(params)
            .map(AgentsModelSetResponse::new)
    }

    /// Answers `rho/agents/file/get`.
    pub(super) fn agents_file_get(
        &mut self,
        params: &AgentsFileGetParams,
    ) -> Result<AgentsFileGetResponse, RpcError> {
        self.agents.served(rho_protocol::AGENTS_FILE_GET)?;
        self.agents.get_file(params)
    }

    /// Handles `rho/agents/file/set`.
    pub(super) fn agents_file_set(
        &mut self,
        params: &AgentsFileSetParams,
    ) -> Result<AgentsFileSetResponse, RpcError> {
        self.agents.served(rho_protocol::AGENTS_FILE_SET)?;
        self.agents.set_file(params)
    }

    /// Handles `rho/agents/file/delete`.
    pub(super) fn agents_file_delete(
        &mut self,
        params: &AgentsFileDeleteParams,
    ) -> Result<AgentsFileDeleteResponse, RpcError> {
        self.agents.served(rho_protocol::AGENTS_FILE_DELETE)?;
        self.agents.delete_file(params)
    }
}

impl FakeDaemon {
    /// Every agent a session in `workspace` would load, as
    /// `rho/agents/list` lists them now.
    pub fn agents(&self, workspace: Option<&Path>) -> Vec<AgentInfo> {
        self.service.lock().agents.list(workspace)
    }

    /// The text of agent `id`'s file in `workspace`, as `rho/agents/file/get`
    /// reads it now; `None` for an agent with none, or none of that id.
    pub fn agent_text(&self, id: &str, workspace: Option<&Path>) -> Option<String> {
        let mut state = self.service.lock();
        state.agents.find(id, workspace).ok()?.text.clone()
    }

    /// Sets agent `id`'s model override, as a hand edit of `config.toml`
    /// does.
    pub fn set_agent_override(
        &self,
        id: &str,
        model: ModelSelection,
        reasoning: Option<crate::ReasoningLevel>,
    ) {
        let set =
            AgentModelOverride::new(model, reasoning.map(crate::ReasoningLevel::to_wire), None);
        self.service
            .lock()
            .agents
            .overrides
            .insert(id.to_owned(), set);
    }

    /// Has the user's agent `id` run on `runtime`, as its definition's
    /// `runtime:` names it.
    ///
    /// # Panics
    ///
    /// If there is no such agent: the test has a bug.
    pub fn set_agent_runtime(&self, id: &str, runtime: AgentRuntime) {
        let mut state = self.service.lock();
        state
            .agents
            .find(id, None)
            .expect("an agent of that id")
            .info
            .runtime = runtime;
    }

    /// Has leads run on rho's own loop alone, as the user's own `lead` with
    /// a model of its own does.
    ///
    /// # Panics
    ///
    /// If there is no such agent: the fake has a bug.
    pub fn keep_leads_on_rho(&self) {
        let mut state = self.service.lock();
        let lead = state.agents.find(LEAD_AGENT, None).expect("rho's lead");
        lead.info.runtimes = vec![AgentRuntime::Rho];
    }

    /// Changes the text of agent `id`'s file, as a hand edit on the machine
    /// does.
    ///
    /// # Panics
    ///
    /// If there is no such file: the test has a bug.
    pub fn edit_agent_file(&self, id: &str, text: &str) {
        let mut state = self.service.lock();
        let agent = state.agents.find(id, None).expect("an agent of that id");
        assert!(agent.text.is_some(), "agent {id} has no file");
        agent.text = Some(text.to_owned());
    }
}
