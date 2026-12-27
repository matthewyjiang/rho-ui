//! The page's hooks: a group with the switch that trusts projects'
//! ([`trust`]), Add hook… and each hooks file, the user's and the
//! project's, saying whether it loads and, when it doesn't, why; then a
//! group per event, in the order a session meets them, of the hooks that
//! run on it. Each hook of a file its rho reads (`rho/hooks/config/get`)
//! has a switch and a menu to edit or remove it ([`row`]); the dialog that
//! adds and edits one is [`edit`], and the user's file as text is
//! [`file`].

mod edit;
mod file;
mod row;
pub(super) mod trust;

use std::path::Path;

use crate::settings_view::Section;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{RenderOptions, SettingItem},
    Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{rems, App, Entity, ParentElement as _, SharedString, Styled as _, Window};
use rho_ui_core::{
    HookContract, HookEvent, HooksConfigGetResponse, HooksConfigScope, HooksFile, HooksFileScope,
    HooksFileStatus, HooksListResponse,
};

use super::{status_item, unlisted, Shown};
use crate::{
    configured::{Answer, Configured, HookEntries},
    design::Tone,
    settings_view::configured::form::alerted,
    settings_view::{detailed::DetailedRow, status_mark, Mark, CONTROL_REMS},
    workspaces::tilde,
};

/// The id of the row of the hooks file at `path`, to show it by.
pub(super) fn file_row(path: &Path) -> SharedString {
    format!("hooks-row-{}", path.display()).into()
}

/// What the hooks need of the page.
pub(super) struct HooksPage<'a> {
    pub(super) shown: &'a Shown<'a>,
    pub(super) configured: &'a Entity<Configured>,
    /// The project it reads for, if any.
    pub(super) workspace: Option<&'a Path>,
    /// Whether a change to one of its hooks is on its way, which holds back
    /// the next ([`Configured::hooks_busy`]).
    pub(super) held: bool,
    pub(super) entries: &'a HookEntries,
}

impl HooksPage<'_> {
    /// The hooks `file` holds, when its rho read them.
    fn entries(&self, file: &HooksConfigScope) -> Option<&HooksConfigGetResponse> {
        let answer = match file {
            HooksConfigScope::User => Some(&self.entries.user),
            HooksConfigScope::Project { .. } => self.entries.project.as_ref(),
        };
        match answer? {
            Answer::Listed(entries) => Some(entries),
            Answer::TooOld | Answer::Failed(_) => None,
        }
    }

    /// The file a listed hooks file is.
    fn file_of(&self, scope: HooksFileScope) -> Option<HooksConfigScope> {
        match scope {
            HooksFileScope::User => Some(HooksConfigScope::User),
            HooksFileScope::Project => self.workspace.map(|it| HooksConfigScope::Project {
                workspace: it.to_path_buf(),
            }),
            _ => None,
        }
    }
}

/// The events, in the order a session meets them, each with how a group
/// of its hooks is headed. Settings' page list ([`super::super::PAGES_REMS`]
/// wide) names each group by its heading on one line: at the default UI
/// scale the headless shots fit "Before a tool runs" (18 characters) and
/// cut "Workflow step starts" (20).
const EVENTS: [(HookEvent, &str); 14] = [
    (HookEvent::SessionStarted, "Session starts"),
    (HookEvent::BeforeToolUse, "Before a tool runs"),
    (HookEvent::AfterToolUse, "After a tool runs"),
    (HookEvent::InputRequested, "Run waits for you"),
    (HookEvent::RunCompleted, "Run ends"),
    (HookEvent::RunFailed, "Run fails"),
    (HookEvent::SessionCompleted, "Session ends"),
    (HookEvent::SessionFailed, "Session fails"),
    (HookEvent::WorkflowStarted, "Workflow starts"),
    (HookEvent::WorkflowNodeStarted, "Step starts"),
    (HookEvent::WorkflowNodeFinished, "Step ends"),
    (HookEvent::WorkflowCompleted, "Workflow ends"),
    (HookEvent::WorkflowFailed, "Workflow fails"),
    (HookEvent::WorkflowCancelled, "Workflow cancelled"),
];

/// How `event` is named in a heading or a menu.
fn heading(event: HookEvent) -> &'static str {
    EVENTS
        .iter()
        .find(|(it, _)| *it == event)
        .map_or("On another event", |(_, heading)| heading)
}

/// The hooks group, then one per event.
pub(super) fn hooks_groups(
    listed: &Answer<HooksListResponse>,
    page: &HooksPage<'_>,
    trust: Option<SettingItem>,
    cx: &App,
) -> Vec<Section> {
    let group = Section::named("Hooks").items(trust);
    if let Some(item) = unlisted(listed, "hooks", page.shown) {
        return vec![group.item(item)];
    }
    let Answer::Listed(list) = listed else {
        return Vec::new();
    };
    let edit = edit::Where::of(list, page);
    let files = list.files.iter().flat_map(|file| {
        let item = file_item(file, page).id(file_row(&file.path));
        let wrong = file
            .missing
            .iter()
            .enumerate()
            .map(|(ix, hook)| row::missing_item(ix, hook, file, page, edit.as_ref(), cx));
        std::iter::once(item).chain(wrong).collect::<Vec<_>>()
    });
    let group = group
        .when_some(edit.clone(), |group, edit| {
            group.action(&["Add a hook", "hooks.toml"], edit::add(edit))
        })
        .items(broken(list, page.shown))
        .items(files);
    let hooks: Vec<(&HooksFile, &HookContract)> = list
        .files
        .iter()
        .flat_map(|file| file.hooks.iter().map(move |hook| (file, hook)))
        .collect();
    let mut groups = vec![group];
    let events = EVENTS
        .iter()
        .map(|(event, _)| *event)
        .chain([HookEvent::Unknown]);
    for event in events {
        let on: Vec<SettingItem> = hooks
            .iter()
            .filter(|(_, hook)| known(hook.event) == event)
            .map(|(file, hook)| row::hook_item(hook, file, page, edit.as_ref(), cx))
            .collect();
        if on.is_empty() {
            continue;
        }
        groups.push(Section::named(heading(event)).items(on));
    }
    groups
}

/// `event`, or [`HookEvent::Unknown`] for one this rho-ui doesn't name.
fn known(event: HookEvent) -> HookEvent {
    if EVENTS.iter().any(|(it, _)| *it == event) {
        event
    } else {
        HookEvent::Unknown
    }
}

/// Whether a session runs without something of `file`.
fn is_wrong(file: &HooksFile) -> bool {
    matches!(file.status, HooksFileStatus::Invalid { .. }) || !file.missing.is_empty()
}

/// The warning of a hooks file that doesn't load.
fn broken(list: &HooksListResponse, shown: &Shown<'_>) -> Option<SettingItem> {
    let file = list
        .files
        .iter()
        .find(|file| matches!(file.status, HooksFileStatus::Invalid { .. }))?;
    let path = tilde(&file.path, shown.home);
    let text = format!("Hooks in {path} on {} don't run.", shown.place());
    Some(SettingItem::render(move |_, _, _| {
        alerted("hooks-broken", Tone::Warning, None, text.clone())
    }))
}

/// A hooks file's row: where it is, whether it loads, and, for the user's,
/// Edit file….
fn file_item(file: &HooksFile, page: &HooksPage<'_>) -> SettingItem {
    let shown = page.shown;
    let scope = match file.scope {
        HooksFileScope::User => "user",
        HooksFileScope::Project => "project",
        _ => "other",
    };
    let title = tilde(&file.path, shown.home);
    let status = file_status(file);
    let lines = file_lines(file, shown);
    if file.scope != HooksFileScope::User {
        return status_item(format!("hooks-file-{scope}"), title, status, lines);
    }
    let (machine, configured) = (shown.machine.clone(), page.configured.clone());
    let held = page.held;
    let (mark, text) = status;
    let label = format!("{title}: {text}");
    let file_title = title.clone();
    let controls = move |options: &RenderOptions, _: &mut Window, cx: &mut App| {
        let (machine, configured, title) =
            (machine.clone(), configured.clone(), file_title.clone());
        h_flex()
            .w(rems(CONTROL_REMS))
            .max_w_full()
            .justify_between()
            .child(status_mark(
                "hooks-file-user".into(),
                label.clone(),
                mark,
                text,
                cx,
            ))
            .child(
                Button::new("hooks-file-edit")
                    .ghost()
                    .with_size(options.size())
                    .label("Edit file…")
                    .disabled(held)
                    .on_click(move |_, window, cx| {
                        file::dialog(&machine, title.clone(), &configured).open(window, cx);
                    }),
            )
    };
    DetailedRow::new("hooks-file-user-details", title, lines, [], controls).item()
}

fn file_status(file: &HooksFile) -> (Mark, &'static str) {
    match file.status {
        HooksFileStatus::Loaded if is_wrong(file) => (Mark::Warn, "Loaded"),
        HooksFileStatus::Absent => (Mark::Off, "No file"),
        HooksFileStatus::Loaded => (Mark::On, "Loaded"),
        HooksFileStatus::Untrusted { .. } => (Mark::Warn, "Untrusted"),
        HooksFileStatus::Invalid { .. } => (Mark::Bad, "Invalid"),
        HooksFileStatus::Disabled { .. } => (Mark::Warn, "Disabled"),
        _ => (Mark::Off, "Unknown"),
    }
}

/// Why sessions skip a hooks file, when they do.
fn file_lines(file: &HooksFile, shown: &Shown<'_>) -> Vec<String> {
    match &file.status {
        HooksFileStatus::Untrusted { error } => std::iter::once("Sessions skip it.".to_owned())
            .chain(
                error
                    .iter()
                    .map(|error| format!("It can't be loaded: {error}")),
            )
            .collect(),
        HooksFileStatus::Invalid { error } => vec![error.clone()],
        HooksFileStatus::Disabled { by } => {
            vec![format!("{} is invalid.", tilde(by, shown.home))]
        }
        _ => Vec::new(),
    }
}
