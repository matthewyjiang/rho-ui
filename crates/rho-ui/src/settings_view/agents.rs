//! The Agents page, rho's `/agents`: every agent a session in the chosen
//! project on the chosen machine would load (see [`crate::configured`]),
//! grouped as `/agents` groups them, the user's own first, highest
//! precedence first within each group, then the definition files rho
//! skipped. What a row offers follows from what rho lets the user change
//! ([`row`]): an internal agent, or a plugin's on rho's runtime, picks the
//! model it runs on, saved at once; one of the user's own files is edited
//! as text ([`file`]) or deleted once the user confirms; any other file is
//! viewed. New agent… starts a session that asks what the agent is for and
//! writes its file.
//!
//! The page shows the machine and project MCP & hooks and Plugins show,
//! from the same read, which every change reads again.
//!
//! Its element IDs are `agent-def-{id}/{part}` for an agent's row, which
//! no agent's id, a file's name, can make another's.

mod file;
mod row;

use std::path::Path;
use std::rc::Rc;

use crate::settings_view::{Destination, Section as PageSection};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::Button,
    h_flex,
    setting::{RenderOptions, SettingField, SettingItem},
    Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    rems, App, Context, Entity, ParentElement as _, SharedString, Styled as _, Subscription, Window,
};
use rho_ui_core::{
    agent_settings::{selection_name, ListedModels, ModelList, ModelRuntime, ModelSelection},
    AgentAccess, AgentInfo, AgentModel, AgentModelPolicy, AgentOrigin, AgentRuntime,
    AgentsListResponse, ReasoningLevel, Runtime, SkippedAgentFile,
};

use super::{
    configured::{Shown, Spot},
    detailed::DetailedRow,
    model_picker::{model_items, Listing, ModelPickers, Wanted},
    status_mark, Mark, SettingsView, CONTROL_REMS,
};
use crate::previews::{self, Previews};
use crate::{
    configured::{AgentChange, AgentKey, Answer, ChangeState, Configured},
    machines::{MachineId, Place},
    rho_settings::{Loaded, RhoSettings},
    workspaces::tilde,
};

/// Starts a session in a place with a first message, and shows it.
pub(crate) type NewSession = Rc<dyn Fn(Place, String, &mut Window, &mut App)>;

/// The message New agent… starts its session with.
const CREATE: &str = "/agents create";

/// The page's own state: the model pickers of the agents shown.
pub(super) struct AgentsFields {
    pickers: ModelPickers<ShownAgent>,
    new_session: NewSession,
    _subscriptions: [Subscription; 2],
}

/// An agent the page lists, on the machine it lists it for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ShownAgent {
    pub(super) machine: MachineId,
    pub(super) key: AgentKey,
}

impl AgentsFields {
    pub(super) fn new(
        configured: &Entity<Configured>,
        rho_settings: &Entity<RhoSettings>,
        new_session: NewSession,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        // A read in, or the models the daemon lists, changed.
        let subscriptions = [
            cx.observe_in(configured, window, |this, _, window, cx| {
                this.sync_agent_pickers(window, cx);
            }),
            cx.observe_in(rho_settings, window, |this, _, window, cx| {
                this.sync_agent_pickers(window, cx);
            }),
        ];
        Self {
            pickers: ModelPickers::default(),
            new_session,
            _subscriptions: subscriptions,
        }
    }
}

impl SettingsView {
    /// Gives each agent shown whose model the user may override a picker
    /// of the models its daemon lists, showing its override, and drops the
    /// pickers of agents no longer shown. None while the daemon can't list
    /// the models.
    pub(super) fn sync_agent_pickers(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let spot = self.configured_target(cx);
        let wanted: Vec<Wanted<ShownAgent>> = {
            let configured = self.configured.configured.read(cx);
            let agents = match configured
                .reading_in(&spot.machine, spot.workspace.as_deref())
                .map(|reading| &reading.agents)
            {
                Some(Answer::Listed(listed)) => &listed.agents[..],
                _ => &[],
            };
            match self.rho_settings(cx).loaded(&spot.machine) {
                Some(Loaded::Ready(settings)) => match settings.models() {
                    ListedModels::Listed(models) => agents
                        .iter()
                        .filter(|agent| takes_model(agent))
                        .map(|agent| {
                            let shown = ShownAgent {
                                machine: spot.machine.clone(),
                                key: key(&spot, agent),
                            };
                            let state = configured.agent_change_state(&spot.machine, &shown.key);
                            wanted(shown, agent, models, state.as_ref())
                        })
                        .collect(),
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            }
        };
        let configured = self.configured.configured.clone();
        let pick = |agent: &ShownAgent| {
            let (configured, agent) = (configured.clone(), agent.clone());
            move |model: Option<ModelSelection>, cx: &mut App| {
                pick_model(&configured, &agent, model, cx);
            }
        };
        self.agents.pickers.sync(wanted, pick, window, cx);
    }

    pub(super) fn agents_page(&self, cx: &mut Context<'_, Self>) -> Destination {
        let view = cx.entity().downgrade();
        let page = Destination::new("Agents", Lucide::Bot);
        let mut head = match self.configured_head(page, view, cx) {
            Ok(head) => head,
            Err(page) => return *page,
        };
        let reading = head.reading;
        let listed = match &reading.agents {
            Answer::Listed(listed) => listed,
            unread => return head.unlisted(unread, "agents"),
        };
        let shown = head.shown();
        let new_agent = self.new_agent_item(&head.spot, shown.home, listed.agents.len());
        let groups = Rows {
            view: self,
            configured: head.configured,
            entity: &self.configured.configured,
            spot: &head.spot,
            shown: &shown,
            previews: previews::previews(cx),
        }
        .groups(listed);
        head.items.push(new_agent);
        head.page(groups)
    }

    /// New agent…, which starts a session in the project shown, else in
    /// the machine's home, that asks what the agent is for.
    fn new_agent_item(&self, spot: &Spot, home: Option<&Path>, count: usize) -> SettingItem {
        let place = spot
            .workspace
            .clone()
            .or_else(|| home.map(Path::to_path_buf))
            .map(|path| Place::new(spot.machine.clone(), path));
        let new_session = Rc::clone(&self.agents.new_session);
        let field = SettingField::render(move |options, _, _| {
            let (place, new_session) = (place.clone(), Rc::clone(&new_session));
            Button::new("agent-def-new")
                .outline()
                .with_size(options.size())
                .icon(Lucide::Plus)
                .label("New agent in session…")
                .disabled(place.is_none())
                .on_click(move |_, window, cx| {
                    if let Some(place) = place.clone() {
                        window.close_dialog(cx);
                        new_session(place, CREATE.to_owned(), window, cx);
                    }
                })
        });
        SettingItem::new(
            if count == 1 {
                "1 agent".to_owned()
            } else {
                format!("{count} agents")
            },
            field,
        )
        .keywords(["Create an agent", "New agent", "Create in a new session"])
    }
}

/// `agent`, as listed for `spot`'s project.
fn key(spot: &Spot, agent: &AgentInfo) -> AgentKey {
    AgentKey {
        workspace: spot.workspace.clone(),
        id: agent.id.clone(),
    }
}

/// What `agent`'s picker lists of `models`: rho's models, Claude Code's
/// too where it may run on them, after the choice that clears its
/// override, unless it needs a model of its own.
/// It's held while a change to its model is on its way (`state`).
fn wanted(
    shown: ShownAgent,
    agent: &AgentInfo,
    models: &ModelList,
    state: Option<&ChangeState<AgentChange>>,
) -> Wanted<ShownAgent> {
    let runtimes: &[ModelRuntime] = if agent.accepts_claude_cli {
        &[ModelRuntime::Rho, ModelRuntime::ClaudeCli]
    } else {
        &[ModelRuntime::Rho]
    };
    let clear = (!agent.requires_own_model).then(|| unset_model(agent));
    let current = agent.model_override.as_ref().map(|set| set.model.clone());
    let listing = Listing {
        ids: "agent-def-choice/",
        runtimes,
        clear,
    };
    Wanted {
        key: shown,
        items: model_items(&listing, models, current.as_ref()),
        current,
        held: matches!(state, Some(ChangeState::Busy(AgentChange::Model))),
    }
}

/// Whether the user may override `agent`'s model.
fn takes_model(agent: &AgentInfo) -> bool {
    matches!(agent.access, AgentAccess::Internal | AgentAccess::ModelOnly)
}

/// Sets `agent`'s override to `model`, or clears it. It goes even when the
/// page's read says that's what it is: the Rho page may have changed the
/// override since.
fn pick_model(
    configured: &Entity<Configured>,
    agent: &ShownAgent,
    model: Option<ModelSelection>,
    cx: &mut App,
) {
    configured.update(cx, |configured, cx| {
        configured.set_agent_model(&agent.machine, agent.key.clone(), model, cx);
    });
}

/// The groups `/agents` sorts agents into, in its order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Yours,
    Workflow,
    Shared,
    Plugin,
    BuiltIn,
    Internal,
    /// An origin a newer rho sends.
    Other,
}

impl Section {
    const ALL: [Self; 7] = [
        Self::Yours,
        Self::Workflow,
        Self::Shared,
        Self::Plugin,
        Self::BuiltIn,
        Self::Internal,
        Self::Other,
    ];

    fn of(origin: AgentOrigin) -> Self {
        match origin {
            AgentOrigin::RhoHome | AgentOrigin::Project => Self::Yours,
            AgentOrigin::Workflow => Self::Workflow,
            AgentOrigin::AgentsHome => Self::Shared,
            AgentOrigin::UserPlugin | AgentOrigin::ProjectPlugin => Self::Plugin,
            AgentOrigin::BuiltIn => Self::BuiltIn,
            AgentOrigin::Internal => Self::Internal,
            _ => Self::Other,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Yours => "Your agents",
            Self::Workflow => "Workflow agents",
            Self::Shared => "Shared agents",
            Self::Plugin => "Plugin agents",
            Self::BuiltIn => "Built-in agents",
            Self::Internal => "Internal agents",
            Self::Other => "Other agents",
        }
    }
}

/// What the agent rows are drawn from.
struct Rows<'a> {
    view: &'a SettingsView,
    configured: &'a Configured,
    entity: &'a Entity<Configured>,
    spot: &'a Spot,
    shown: &'a Shown<'a>,
    previews: Previews,
}

impl Rows<'_> {
    /// A group for each section that has agents, then one of the skipped
    /// files, if any.
    fn groups(&self, listed: &AgentsListResponse) -> Vec<PageSection> {
        let mut groups: Vec<PageSection> = Section::ALL
            .into_iter()
            .filter_map(|section| {
                let items: Vec<SettingItem> = listed
                    .agents
                    .iter()
                    .filter(|agent| Section::of(agent.origin) == section)
                    .map(|agent| self.item(agent))
                    .collect();
                (!items.is_empty()).then(|| PageSection::named(section.title()).items(items))
            })
            .collect();
        if !listed.skipped.is_empty() {
            let items = listed
                .skipped
                .iter()
                .enumerate()
                .map(|(ix, skipped)| self.skipped_item(ix, skipped));
            groups.push(PageSection::named("Skipped files").items(items));
        }
        groups
    }

    /// `agent`'s row.
    fn item(&self, agent: &AgentInfo) -> SettingItem {
        let shown = ShownAgent {
            machine: self.spot.machine.clone(),
            key: key(self.spot, agent),
        };
        let state = self
            .configured
            .agent_change_state(&shown.machine, &shown.key);
        let picker = self.view.agents.pickers.get(&shown);
        let row = row::Row {
            agent: shown,
            configured: self.entity.clone(),
            previews: self.previews,
        };
        row::item(agent, row, state.as_ref(), picker, self.shown)
    }

    /// A file rho skipped, which defines no agent until it's fixed.
    fn skipped_item(&self, ix: usize, skipped: &SkippedAgentFile) -> SettingItem {
        let title = tilde(&skipped.path, self.shown.home);
        let id = SharedString::from(format!("agent-def-skipped/{ix}"));
        let label = format!("{title}: Skipped");
        let controls = move |_: &RenderOptions, _: &mut Window, cx: &mut App| {
            h_flex()
                .w(rems(CONTROL_REMS))
                .max_w_full()
                .child(status_mark(
                    id.clone(),
                    label.clone(),
                    Mark::Bad,
                    "Skipped",
                    cx,
                ))
        };
        DetailedRow::new(
            format!("agent-def-skipped/{ix}/details"),
            title,
            [skipped.message.clone()],
            [],
            controls,
        )
        .item()
    }
}

/// The model `agent` runs on as a line says it: its override, else what
/// it runs on without one.
fn model_text(agent: &AgentInfo) -> String {
    match &agent.model_override {
        Some(set) => selection_name(&set.model),
        None => unset_model(agent).to_owned(),
    }
}

/// What `agent` runs on with no override: an internal agent that needs a
/// model of its own, nothing; any other internal agent, the
/// conversation's model; any other agent, its definition's.
fn unset_model(agent: &AgentInfo) -> &'static str {
    match agent.access {
        AgentAccess::Internal if agent.requires_own_model => "Not set",
        AgentAccess::Internal => "Conversation model",
        _ => "Agent default",
    }
}

/// `agent`'s model, reasoning and runtime, as one line, where they say
/// more than its picker does: a plugin's agent's picker shows only "Agent
/// default" for the model its definition names.
fn model_line(agent: &AgentInfo, previews: Previews) -> Option<String> {
    let model = match (&agent.model_override, agent.access) {
        (Some(_), AgentAccess::Internal | AgentAccess::ModelOnly) => {
            Some("Model override".to_owned())
        }
        (None, AgentAccess::Internal) => None,
        (Some(_), _) => Some(format!("{} (override)", model_text(agent))),
        (None, _) => declared(&agent.model),
    };
    let reasoning = reasoning(agent).map(|level| format!("{level} reasoning"));
    let fast = agent.fast.then(|| "fast".to_owned());
    let runtime = runtime_name(agent.runtime, previews).map(|name| format!("Runs on {name}"));
    let parts: Vec<String> = model
        .into_iter()
        .chain(reasoning)
        .chain(fast)
        .chain(runtime)
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The model `model` names, as its policy reads; `None` for one that
/// inherits its starter's.
fn declared(model: &AgentModel) -> Option<String> {
    let name = match (&model.provider, &model.model) {
        (Some(provider), Some(model)) => format!("{provider}/{model}"),
        (None, Some(model)) => model.clone(),
        _ => return None,
    };
    let name = match &model.auth {
        Some(auth) => format!("{name} ({auth})"),
        None => name,
    };
    match model.policy {
        AgentModelPolicy::Prefer => Some(format!("Prefers {name}")),
        AgentModelPolicy::Require => Some(format!("Requires {name}")),
        AgentModelPolicy::Select => Some(format!("{name}, or another per call")),
        _ => Some(name),
    }
}

/// A runtime other than rho's own, by name.
fn runtime_name(runtime: AgentRuntime, previews: Previews) -> Option<SharedString> {
    match Runtime::from_wire(runtime) {
        Some(runtime) => runtime.external().map(|runtime| previews.label(runtime)),
        None => Some("another runtime".into()),
    }
}

/// `agent`'s reasoning level, override included, if it has its own.
fn reasoning(agent: &AgentInfo) -> Option<&'static str> {
    agent
        .reasoning
        .and_then(ReasoningLevel::from_wire)
        .map(ReasoningLevel::label)
}

/// Where `agent`'s definition is, as one line: its file, and the plugin
/// that ships it. Rho embeds a built-in or internal agent's.
fn source(agent: &AgentInfo, home: Option<&Path>) -> Option<String> {
    let path = agent.path.as_ref().map(|path| tilde(path, home));
    match (&agent.plugin, path) {
        (Some(plugin), _) => Some(format!("From plugin {plugin}")),
        (None, Some(path)) => Some(format!("In {path}")),
        (None, None) => None,
    }
}

/// `agent`'s file, as a dialog's title names it.
fn file_title(agent: &AgentInfo, home: Option<&Path>) -> String {
    agent.path.as_ref().map_or_else(
        || format!("{} (built in)", agent.id),
        |path| tilde(path, home),
    )
}

/// The path a row's keyword search matches, if it has a file.
fn keyword(agent: &AgentInfo) -> Option<String> {
    agent.path.as_ref().map(|path| path.display().to_string())
}
