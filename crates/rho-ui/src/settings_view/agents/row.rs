//! An agent's row: what it says of the agent, and its controls, which
//! follow from what rho lets the user change of it: a model picker for an
//! agent whose model the user may override, with View file in its menu for
//! a plugin's; Edit… and, in its menu, Delete… for one of the user's files;
//! View… for any other file. While a change is on its way they wait.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariant, ButtonVariants as _},
    description_list::DescriptionList,
    dialog::DialogEntrance,
    h_flex,
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    select::Select,
    setting::{RenderOptions, SettingItem},
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{AgentAccess, AgentInfo, AgentOrigin, AgentPromptPolicy, AgentTools};

use super::{
    declared, file, file_title, keyword, model_line, model_text, reasoning, runtime_name, source,
    ShownAgent,
};
use crate::previews::Previews;
use crate::{
    configured::{AgentChange, ChangeState, Configured, Outcome},
    design::space,
    settings_view::{
        configured::Shown, detailed::DetailedRow, model_picker::ModelSelect, CONTROL_REMS,
    },
    workspaces::tilde,
};

/// One agent, as the page showed it on a machine.
#[derive(Clone)]
pub(super) struct Row {
    pub(super) agent: ShownAgent,
    pub(super) configured: Entity<Configured>,
    /// The runtimes it names as previews.
    pub(super) previews: Previews,
}

impl Row {
    /// Its element `agent-def-{id}/{part}`.
    fn id(&self, part: &str) -> SharedString {
        SharedString::from(format!("agent-def-{}/{part}", self.agent.key.id))
    }
}

/// `agent`'s row: its warnings, the note its last change left, what it's
/// for, its model and where it's defined; and its controls.
pub(super) fn item(
    agent: &AgentInfo,
    row: Row,
    state: Option<&ChangeState<AgentChange>>,
    picker: Option<ModelSelect>,
    shown: &Shown<'_>,
) -> SettingItem {
    let (failed, note) = match state {
        Some(ChangeState::Settled(_, Outcome::Failed(why))) => (Some(why.to_string()), None),
        Some(ChangeState::Settled(_, Outcome::Done(Some(said)))) => (None, Some(said.to_string())),
        _ => (None, None),
    };
    let unset = (agent.requires_own_model && agent.model_override.is_none())
        .then(|| "Off until it has a model of its own.".to_owned());
    let problem = agent
        .model_override
        .as_ref()
        .and_then(|set| set.problem.clone());
    let warnings: Vec<String> = unset.into_iter().chain(problem).chain(failed).collect();
    let source = source(agent, shown.home);
    let lines: Vec<String> = note
        .iter()
        .cloned()
        .chain((!agent.description.is_empty()).then(|| agent.description.clone()))
        .chain(model_line(agent, row.previews))
        .chain(source.clone())
        .collect();
    let facts = {
        let (agent, id, previews) = (agent.clone(), row.id("full"), row.previews);
        Rc::new(move |_: &mut Window, _: &mut App| {
            facts(&agent, &id, note.as_deref(), source.as_deref(), previews)
        })
    };
    let details = row.id("details");
    let busy = match state {
        Some(&ChangeState::Busy(change)) => Some(change),
        _ => None,
    };
    let controls = Controls {
        busy,
        access: agent.access,
        has_file: agent.origin != AgentOrigin::Internal,
        model_text: model_text(agent),
        file: file::Opens {
            title: file_title(agent, shown.home),
            editable: agent.access == AgentAccess::Editable,
            row: row.clone(),
        },
        deletion: Deletion::of(agent, shown),
        picker,
        row,
    };
    let controls =
        move |options: &RenderOptions, _: &mut Window, cx: &mut App| controls.render(options, cx);
    let mut detailed =
        DetailedRow::new(details, agent.id.clone(), warnings, lines, controls).facts(facts);
    if let Some(keyword) = keyword(agent) {
        detailed = detailed.keyword(keyword);
    }
    detailed.item()
}

/// What Show all opens for `agent` under its warnings: the `note` its
/// last change left, then each fact under its label. Each fact reads as
/// "label: value" to assistive technology, its id `{ids}-{label}`.
fn facts(
    agent: &AgentInfo,
    ids: &str,
    note: Option<&str>,
    source: Option<&str>,
    previews: Previews,
) -> AnyElement {
    let model = match (&agent.model_override, agent.access) {
        (Some(_), _) => Some(format!("{} (override)", model_text(agent))),
        (None, AgentAccess::Internal | AgentAccess::ModelOnly) => Some(model_text(agent)),
        (None, _) => declared(&agent.model).or_else(|| Some("Its starter's".to_owned())),
    };
    let tools = match &agent.tools {
        AgentTools::All => "All".to_owned(),
        AgentTools::Only { names } if names.is_empty() => "None".to_owned(),
        AgentTools::Only { names } => names.join(", "),
        _ => "Other".to_owned(),
    };
    let prompt = match agent.prompt.policy {
        AgentPromptPolicy::Replace => "Replaces Rho's",
        _ => "Adds to Rho's",
    };
    // What a plugin's agent runs on with no override, which its picker
    // names only as "Agent default".
    let default = (agent.access == AgentAccess::ModelOnly)
        .then(|| declared(&agent.model))
        .flatten();
    let facts = [
        (!agent.description.is_empty()).then(|| ("Description", agent.description.clone())),
        model.map(|model| ("Model", model)),
        default.map(|default| ("Default", default)),
        reasoning(agent).map(|level| ("Reasoning", level.to_owned())),
        Some((
            "Runtime",
            runtime_name(agent.runtime, previews).map_or_else(|| "Rho".to_owned(), String::from),
        )),
        Some(("Tools", tools)),
        Some(("Prompt", prompt.to_owned())),
        source.map(|source| ("Source", source.to_owned())),
    ];
    let list = facts.into_iter().flatten().fold(
        DescriptionList::horizontal()
            .bordered(false)
            .columns(1)
            .label_width(rems(LABEL_REMS)),
        |list, (label, value)| {
            let value = div()
                .id(SharedString::from(format!("{ids}-{label}")))
                .test_support()
                .aria_label(format!("{label}: {value}"))
                .child(value)
                .into_any_element();
            list.item(label, value, 1)
        },
    );
    v_flex()
        .gap(space::SIBLING)
        .children(note.map(|note| div().child(note.to_owned())))
        .child(list)
        .into_any_element()
}

/// The labels' column in [`facts`], as the Plugins page's: "Description",
/// its longest label, is 4.3 rems of small text.
const LABEL_REMS: f32 = 6.;

/// What a row's controls draw from.
struct Controls {
    busy: Option<AgentChange>,
    access: AgentAccess,
    /// Whether it has a definition to show: all but an internal agent do.
    has_file: bool,
    /// The model it runs on, shown when the daemon lists no models.
    model_text: String,
    file: file::Opens,
    deletion: Deletion,
    picker: Option<ModelSelect>,
    row: Row,
}

impl Controls {
    fn render(&self, options: &RenderOptions, cx: &App) -> Div {
        let controls = h_flex()
            .w(rems(CONTROL_REMS))
            .gap(space::SIBLING)
            .justify_end();
        let name = &self.row.agent.key.id;
        if self.busy == Some(AgentChange::Delete) {
            let status = h_flex()
                .id(self.row.id("status"))
                .test_support()
                .aria_label(format!("{name}: Deleting…"))
                .gap(space::PART)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(Spinner::new().small())
                .child("Deleting…");
            return controls.child(status);
        }
        match self.access {
            AgentAccess::Internal | AgentAccess::ModelOnly => {
                let view = (self.access == AgentAccess::ModelOnly && self.has_file).then(|| {
                    let file = self.file.clone();
                    self.menu(options, move |menu| {
                        let file = file.clone();
                        menu.item(
                            PopupMenuItem::new("View file")
                                .on_click(move |_, window, cx| file.open(window, cx)),
                        )
                    })
                });
                controls
                    .child(div().flex_1().min_w_0().child(self.picker(options, cx)))
                    .children(view)
            }
            AgentAccess::Editable => {
                let (row, deletion) = (self.row.clone(), self.deletion.clone());
                let menu = self.menu(options, move |menu| {
                    let (row, deletion) = (row.clone(), deletion.clone());
                    menu.item(
                        PopupMenuItem::new("Delete…").on_click(move |_, window, cx| {
                            confirm_deletion(&row, &deletion, window, cx);
                        }),
                    )
                });
                controls
                    .child(self.opener("edit", "Edit…", options))
                    .child(menu)
            }
            _ if self.has_file => controls.child(self.opener("view", "View…", options)),
            _ => controls,
        }
    }

    /// The model picker, or the model alone when the daemon lists none.
    fn picker(&self, options: &RenderOptions, cx: &App) -> AnyElement {
        let id = self.row.id("model");
        match &self.picker {
            Some(state) => Select::new(state)
                .id(id)
                .with_size(options.size())
                .accessibility_label(format!("{} model", self.row.agent.key.id))
                .placeholder("Not set")
                .disabled(self.busy.is_some())
                .menu_width(rems(20.))
                .into_any_element(),
            None => div()
                .id(id)
                .test_support()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(self.model_text.clone())
                .into_any_element(),
        }
    }

    /// A button `agent-def-{id}/{part}` that opens the file's dialog.
    fn opener(&self, part: &str, label: &'static str, options: &RenderOptions) -> Button {
        let file = self.file.clone();
        Button::new(self.row.id(part))
            .outline()
            .with_size(options.size())
            .label(label)
            .disabled(self.busy.is_some())
            .on_click(move |_, window, cx| file.open(window, cx))
    }

    /// The row's menu, of what `items` adds.
    fn menu(
        &self,
        options: &RenderOptions,
        items: impl Fn(PopupMenu) -> PopupMenu + 'static,
    ) -> impl IntoElement {
        Button::new(self.row.id("menu"))
            .ghost()
            .with_size(options.size())
            .icon(Lucide::Ellipsis)
            .accessibility_label(format!("{} actions", self.row.agent.key.id))
            .tooltip("More actions")
            .disabled(self.busy.is_some())
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| items(menu))
    }
}

/// What the confirmation of a deletion says.
#[derive(Clone)]
struct Deletion {
    name: String,
    /// The file, on the machine.
    effect: String,
}

impl Deletion {
    fn of(agent: &AgentInfo, shown: &Shown<'_>) -> Self {
        let path = agent
            .path
            .as_ref()
            .map_or_else(|| agent.id.clone(), |path| tilde(path, shown.home));
        Self {
            name: agent.id.clone(),
            effect: format!("Rho deletes {path} on {}.", shown.place()),
        }
    }
}

/// Asks before deleting `row`'s agent file; the daemon deletes it only
/// once the user confirms.
fn confirm_deletion(row: &Row, deletion: &Deletion, window: &mut Window, cx: &mut App) {
    let (row, deletion) = (row.clone(), deletion.clone());
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let row = row.clone();
        alert
            .entrance(DialogEntrance::Fade)
            .icon(Icon::new(Lucide::Trash).text_color(cx.theme().danger))
            .title(format!("Delete {}?", deletion.name))
            .description(deletion.effect.clone())
            .confirm()
            .ok_text("Delete")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, _, cx| {
                row.configured.update(cx, |configured, cx| {
                    configured.delete_agent(&row.agent.machine, row.agent.key.clone(), cx);
                });
                true
            })
    });
}
