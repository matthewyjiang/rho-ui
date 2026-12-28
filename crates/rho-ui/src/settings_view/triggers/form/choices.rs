//! What each select of the trigger dialog offers.

use std::{cmp::Reverse, path::PathBuf};

use gpui_kit::component::{
    select::{SearchableVec, SelectItem, SelectState},
    IndexPath,
};
use gpui_kit::{App, Context, SharedString, Window};
use rho_ui_core::{session_list::Row, PermissionMode, SessionId};

use super::super::short_id;
use super::{Runs, Takes, TriggersFields};
use crate::{machines::MachineId, workspaces::tilde};

/// One choice of a select.
#[derive(Clone)]
pub(super) struct Choice<T> {
    pub(super) value: T,
    title: SharedString,
}

impl<T> Choice<T> {
    pub(super) fn new(value: T, title: impl Into<SharedString>) -> Self {
        Self {
            value,
            title: title.into(),
        }
    }
}

impl<T: Clone + PartialEq + 'static> SelectItem for Choice<T> {
    type Value = T;

    fn value(&self) -> &T {
        &self.value
    }

    fn title(&self) -> SharedString {
        self.title.clone()
    }
}

pub(super) type Choices<T> = SelectState<SearchableVec<Choice<T>>>;

/// A select of `items`, at `selected` if it is one.
pub(super) fn choices<T: Clone + PartialEq + 'static>(
    items: Vec<Choice<T>>,
    selected: Option<&T>,
    window: &mut Window,
    cx: &mut Context<'_, Choices<T>>,
) -> Choices<T> {
    let at = items.iter().position(|item| Some(&item.value) == selected);
    let at = at.map(|row| IndexPath::default().row(row));
    SelectState::new(SearchableVec::new(items), at, window, cx)
}

/// When a trigger can run, as far as its machine's rho `takes` it.
pub(super) fn run_choices(takes: Takes) -> Vec<Choice<Runs>> {
    [
        Runs::Daily,
        Runs::Every,
        Runs::OnceAt,
        Runs::OnceFound,
        Runs::ByHand,
    ]
    .into_iter()
    .filter(|runs| takes.once || !runs.is_once())
    .map(|runs| Choice::new(runs, runs.label()))
    .collect()
}

/// The modes new sessions can open in, after the one any there gets.
pub(super) fn mode_choices() -> Vec<Choice<Option<PermissionMode>>> {
    let modes = PermissionMode::ALL.map(|mode| Choice::new(Some(mode), mode.label()));
    [Choice::new(None, "Default")]
        .into_iter()
        .chain(modes)
        .collect()
}

/// The project on screen, if it is on `machine`: of a worktree, which may be
/// gone by the time a trigger runs, its repository's main checkout.
pub(super) fn shown_project(
    fields: &TriggersFields,
    machine: &MachineId,
    cx: &App,
) -> Option<PathBuf> {
    let shown = fields.project.as_ref();
    let shown = shown.filter(|shown| shown.machine == *machine)?;
    let workspaces = fields.workspaces.read(cx);
    let Some(at) = workspaces.find(&[shown]) else {
        return Some(shown.path.clone());
    };
    let workspace = workspaces.get(at);
    (!workspace.is_scratch()).then(|| workspace.root_path().to_path_buf())
}

/// `machine`'s projects, and the folder `used`, which the form starts from.
pub(super) fn project_choices(
    fields: &TriggersFields,
    machine: &MachineId,
    used: Option<&PathBuf>,
    cx: &App,
) -> Vec<Choice<PathBuf>> {
    let home = fields.workspaces.read(cx).home(machine);
    let projects = fields.projects.read(cx);
    let roots = projects.roots().filter(|root| root.machine == *machine);
    let mut paths: Vec<PathBuf> = roots.map(|root| root.path.clone()).collect();
    paths.extend(used.filter(|used| !paths.contains(used)).cloned());
    let choice = |path: PathBuf| {
        let title = tilde(&path, home.as_deref());
        Choice::new(path, title)
    };
    paths.into_iter().map(choice).collect()
}

/// `machine`'s sessions, the last used first, each with its project, and the
/// one `used` by the trigger edited.
pub(super) fn session_choices(
    fields: &TriggersFields,
    machine: &MachineId,
    used: Option<&SessionId>,
    cx: &App,
) -> Vec<Choice<SessionId>> {
    let (sidebar, workspaces) = (fields.sidebar.read(cx), fields.workspaces.read(cx));
    let mut rows: Vec<_> = sidebar
        .rows()
        .filter(|row| row.id.machine == *machine && !row.only_heard())
        .collect();
    rows.sort_by_key(|row| Reverse(row.updated));
    let choice = |row: &Row| {
        let project = &workspaces.get(row.workspace).short_name;
        let title = format!("{} · {project}", row.display_title());
        Choice::new(row.id.id.clone(), title)
    };
    let mut sessions: Vec<_> = rows.into_iter().map(choice).collect();
    let unlisted = used.filter(|used| !sessions.iter().any(|it| it.value == **used));
    let unlisted = unlisted.map(|session| {
        let title = format!("Session {}", short_id(session.as_str()));
        Choice::new(session.clone(), title)
    });
    sessions.extend(unlisted);
    sessions
}

/// The agents `ids`, after the default one, and the one `used` by the trigger
/// edited.
pub(super) fn agent_choices(
    used: Option<&String>,
    mut ids: Vec<String>,
) -> Vec<Choice<Option<String>>> {
    ids.extend(used.filter(|used| !ids.contains(used)).cloned());
    let named = ids.into_iter().map(|id| Choice::new(Some(id.clone()), id));
    [Choice::new(None, "Default")]
        .into_iter()
        .chain(named)
        .collect()
}
