//! The page's hooks: a group with Add hook… and each hooks file, the
//! user's and the project's, saying whether it loads and, when it doesn't,
//! why and what to do; then a group per event, in the order a session meets
//! them, of the hooks that run on it. Each hook of a file its rho reads
//! (`rho/hooks/config/get`) has a switch and a menu to edit or remove it
//! ([`row`]); the dialog that adds and edits one is [`edit`], and the
//! user's file as text is [`file`].

mod edit;
mod file;
mod row;

use std::path::Path;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{SettingField, SettingGroup, SettingItem},
    Disableable as _, Sizable as _,
};
use gpui_kit::{div, rems, App, Entity, InteractiveElement as _, ParentElement as _, Styled as _};
use rho_ui_core::{
    HookContract, HookEvent, HookStatus, HooksConfigGetResponse, HooksConfigScope, HooksFile,
    HooksFileScope, HooksFileStatus, HooksListResponse,
};

use super::{status_item, trust_hint, unlisted, Shown};
use crate::{
    configured::{Answer, Configured, HookEntries},
    settings_view::{described, status_mark, Mark, CONTROL_REMS},
    workspaces::tilde,
};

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
/// of its hooks is headed.
const EVENTS: [(HookEvent, &str); 14] = [
    (HookEvent::SessionStarted, "When a session starts"),
    (HookEvent::BeforeToolUse, "Before a tool runs"),
    (HookEvent::AfterToolUse, "After a tool runs"),
    (HookEvent::InputRequested, "When a run waits for you"),
    (HookEvent::RunCompleted, "When a run ends"),
    (HookEvent::RunFailed, "When a run fails"),
    (HookEvent::SessionCompleted, "When a session ends"),
    (HookEvent::SessionFailed, "When a session fails"),
    (HookEvent::WorkflowStarted, "When a workflow starts"),
    (
        HookEvent::WorkflowNodeStarted,
        "When a workflow step starts",
    ),
    (HookEvent::WorkflowNodeFinished, "When a workflow step ends"),
    (HookEvent::WorkflowCompleted, "When a workflow ends"),
    (HookEvent::WorkflowFailed, "When a workflow fails"),
    (HookEvent::WorkflowCancelled, "When a workflow is cancelled"),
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
    cx: &App,
) -> Vec<SettingGroup> {
    let group = SettingGroup::new().title("Hooks");
    if let Some(item) = unlisted(listed, "hooks", page.shown.label) {
        return vec![group.item(item)];
    }
    let Answer::Listed(list) = listed else {
        return Vec::new();
    };
    let edit = edit::Where::of(list, page);
    let group = group
        .items(edit.clone().map(edit::item))
        .items(broken(list, page.shown))
        .items(list.files.iter().map(|file| file_item(file, page)));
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
        let mut group = SettingGroup::new().title(heading(event)).items(on);
        if event == HookEvent::BeforeToolUse {
            group = group.description(
                "Rho waits for these before the tool runs: one that fails or runs out of time \
                 denies the tool call.",
            );
        }
        groups.push(group);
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

/// The warning of a hooks file that doesn't load, which stops every hook.
fn broken(list: &HooksListResponse, shown: &Shown<'_>) -> Option<SettingItem> {
    let file = list
        .files
        .iter()
        .find(|file| matches!(file.status, HooksFileStatus::Invalid { .. }))?;
    let whose = match file.scope {
        HooksFileScope::User => "Your hooks file",
        _ => "The project's hooks file",
    };
    let text = format!(
        "{whose} doesn't load, so sessions on {} run no hooks until it's fixed, the other \
         file's included.",
        shown.place()
    );
    Some(SettingItem::render(move |_, _, _| {
        // Kit's Alert doesn't register for tests; its wrapper does.
        div()
            .id("hooks-broken")
            .test_support()
            .w_full()
            .child(Alert::warning("hooks-broken-alert", text.clone()).small())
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
    let status = file_status(&file.status);
    let lines = file_lines(file, shown);
    if file.scope != HooksFileScope::User {
        return status_item(format!("hooks-file-{scope}"), title, status, lines);
    }
    let opens = file::Opens {
        machine: shown.machine.clone(),
        place: shown.place(),
        title: title.clone(),
        configured: page.configured.clone(),
    };
    let held = page.held;
    let (mark, text) = status;
    let label = format!("{title}: {text}");
    let field = SettingField::render(move |options, _, cx| {
        let opens = opens.clone();
        h_flex()
            .w(rems(CONTROL_REMS))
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
                    .on_click(move |_, window, cx| opens.open(window, cx)),
            )
    });
    described(
        SettingItem::new(title, field),
        (!lines.is_empty()).then(|| lines.join("\n")),
    )
}

fn file_status(status: &HooksFileStatus) -> (Mark, &'static str) {
    match status {
        HooksFileStatus::Absent => (Mark::Off, "No file"),
        HooksFileStatus::Loaded => (Mark::On, "Loaded"),
        HooksFileStatus::Untrusted { .. } => (Mark::Warn, "Untrusted"),
        HooksFileStatus::Invalid { .. } => (Mark::Bad, "Invalid"),
        HooksFileStatus::Disabled { .. } => (Mark::Warn, "Disabled"),
        _ => (Mark::Off, "Unknown"),
    }
}

/// What a hooks file's status means for sessions, and what to do about it.
fn file_lines(file: &HooksFile, shown: &Shown<'_>) -> Vec<String> {
    match &file.status {
        HooksFileStatus::Absent => Vec::new(),
        HooksFileStatus::Loaded => vec![loaded_line(file)],
        HooksFileStatus::Untrusted { error } => {
            let mut lines = vec![format!(
                "Sessions skip it. To trust project hooks, {}",
                trust_hint(
                    shown,
                    "RHO_TRUST_PROJECT_HOOKS",
                    "every project's hooks file"
                )
            )];
            lines.extend(
                error
                    .iter()
                    .map(|error| format!("It can't be loaded: {error}")),
            );
            lines
        }
        HooksFileStatus::Invalid { error } => {
            vec![
                error.clone(),
                "Sessions run no hooks until it's fixed.".to_owned(),
            ]
        }
        HooksFileStatus::Disabled { by } => vec![format!(
            "{} is invalid, so sessions run no hooks.",
            tilde(by, shown.home)
        )],
        _ => vec!["A status this rho-ui doesn't know.".to_owned()],
    }
}

/// What sessions run of a file that loads: the hooks it has on.
fn loaded_line(file: &HooksFile) -> String {
    let off = file
        .hooks
        .iter()
        .filter(|hook| hook.status == HookStatus::Off)
        .count();
    let on = file.hooks.len() - off;
    let run = match on {
        0 if off == 0 => return "Defines no hooks.".to_owned(),
        0 => "Sessions run none of its hooks".to_owned(),
        1 => "Sessions run its 1 hook".to_owned(),
        n => format!("Sessions run its {n} hooks"),
    };
    match off {
        0 => format!("{run}."),
        n => format!("{run}; {n} off."),
    }
}
