use super::{Approval, ExtensionEntry, ExtensionWrite, Status, Target};
use crate::{
    confirm::{Chosen, Review},
    design::{space, text_width},
};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::{
    assets::IconName as Lucide, div, rems, App, Div, ParentElement as _, Styled as _, Window,
};

/// Preserve ordinary paths, but distinguish a name containing a separator or
/// control character from multiple permissions or another line of the question.
pub(super) fn permissions(values: &[String]) -> String {
    if values.is_empty() {
        return "Nothing".into();
    }
    values
        .iter()
        .map(|value| {
            if value.is_empty()
                || value == "Nothing"
                || value.contains([',', '"', '(', ')'])
                || value.trim() != value
                || value
                    .chars()
                    .any(|ch| ch.escape_debug().count() > 1 && !matches!(ch, '\\' | '\''))
            {
                format!("{value:?}")
            } else {
                value.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

struct Permission {
    label: &'static str,
    value: String,
    before: Option<String>,
}

impl Permission {
    fn new(label: &'static str, now: &[String], before: Option<&[String]>) -> Self {
        Self {
            label,
            value: permissions(now),
            before: before
                .filter(|old| *old != now)
                .map(|old| format!("was {}", permissions(old))),
        }
    }

    fn row(&self, width: gpui_kit::Pixels, cx: &App) -> Div {
        h_flex()
            .w_full()
            .items_start()
            .gap(space::SIBLING)
            .child(div().flex_shrink_0().w(width).child(self.label))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap_x(space::PART)
                    .child(
                        div()
                            .min_w_0()
                            .text_color(cx.theme().foreground)
                            .child(self.value.clone()),
                    )
                    .children(self.before.clone()),
            )
    }
}

pub(super) fn ask(entry: &ExtensionEntry, target: &Target, window: &mut Window, cx: &mut App) {
    let (Some(d), Some(revision)) = (&entry.definition, &entry.revision) else {
        return;
    };
    let (why, runs, writes) = match &entry.status {
        Status::Disabled => (None, None, None),
        Status::NeedsApproval => (
            Some("Its earlier approval didn't cover this exact file."),
            None,
            None,
        ),
        Status::Changed => (
            Some("It changed since you turned it on. Earlier permissions are unknown."),
            None,
            None,
        ),
        Status::CodeChanged => (
            Some("The code changed since you turned it on. Permissions are unchanged."),
            None,
            None,
        ),
        Status::PermissionsChanged { runs, writes } => (
            Some("It changed since you turned it on."),
            Some(runs.as_slice()),
            Some(writes.as_slice()),
        ),
        _ => return,
    };
    let name = &entry.display_name;
    let title = if matches!(entry.status, Status::Disabled | Status::NeedsApproval) {
        format!("Turn on {name}?")
    } else {
        format!("Turn on the new version of {name}?")
    };
    let other = why.map(|_| {
        let (target, id) = (target.clone(), entry.id.clone());
        let off: Chosen = Box::new(move |_, cx| target.disable(id, cx));
        ("Turn off".into(), off)
    });
    let target = target.clone();
    let request = Approval::enable(
        target.spot.workspace.clone(),
        entry.id.clone(),
        revision.clone(),
    );
    let rows = [
        Permission::new("Runs", &d.runs, runs),
        Permission::new("Writes to", &d.writes, writes),
    ];
    let warning = (!d.runs.is_empty()).then_some(WARNING);
    Review {
        stakes: crate::confirm::Stakes::Change,
        icon: Lucide::FileCode,
        title: title.into(),
        confirm: "Turn on".into(),
        other,
    }
    .ask(
        window,
        cx,
        move |window, cx| {
            let width = text_width("Writes to", rems(0.875), window);
            v_flex()
                .gap(space::GROUP)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .children(why)
                .child(
                    v_flex()
                        .gap(space::SIBLING)
                        .children(rows.iter().map(|row| row.row(width, cx))),
                )
                .children(warning.map(|text| div().text_color(cx.theme().warning).child(text)))
        },
        move |_, cx| {
            target.send(ExtensionWrite::Approval(request), cx);
        },
    );
}

use crate::confirm::Stakes;
use rho_ui_core::{
    ExtensionAction as Action, ExtensionReview, ExtensionsApplyParams,
    ExtensionsPrepareParams as Request,
};

const WARNING: &str =
    "These programs run with your permissions before command approval. They are not sandboxed.";
const OFF: &str = "Stays off until you turn it on.";

pub(super) fn change(
    target: Target,
    request: Request,
    preview: ExtensionReview,
    window: &mut Window,
    cx: &mut App,
) {
    let (confirm, stakes, icon) = match request.action {
        Action::Add { .. } => ("Add", Stakes::Change, Lucide::Plus),
        Action::Update { .. } => ("Update", Stakes::Change, Lucide::FileCode),
        Action::Remove { .. } => ("Remove", Stakes::Loss, Lucide::Trash),
        _ => return,
    };
    let name = preview
        .id
        .split_once('/')
        .map_or(preview.id.as_str(), |(_, name)| name);
    let title = format!("{confirm} {name}?").into();
    let id = preview.id.clone();
    let change = ExtensionsApplyParams::new(request, preview.revision.clone());
    let removing = stakes == Stakes::Loss;
    Review {
        icon,
        stakes,
        title,
        confirm: confirm.into(),
        other: None,
    }
    .ask(
        window,
        cx,
        move |window, cx| {
            let mut body = v_flex()
                .text_sm()
                .gap(space::SIBLING)
                .text_color(cx.theme().muted_foreground);
            let width = text_width("Destination", rems(0.875), window);
            if removing {
                if preview.install.script_changed {
                    body = body.child(
                        div()
                            .text_color(cx.theme().warning)
                            .child("This copy differs from its recorded source."),
                    );
                }
                body = body.child("Removes this extension and revokes any approval.");
            } else {
                body = body.child(declaration(&preview, width, cx));
                let enabled = preview.update.as_ref().is_some_and(|u| u.enabled);
                if enabled && !preview.definition.runs.is_empty() {
                    body = body.child(div().text_color(cx.theme().warning).child(WARNING));
                }
                body = body.child(div().text_color(cx.theme().foreground).child(if enabled {
                    "Stays on with these permissions."
                } else {
                    OFF
                }));
            }
            body = body.child(metadata(&preview, stakes, width, cx));
            if removing {
                let kept = preview.settings_path.as_ref().map_or_else(
                    || "Settings are kept.".to_owned(),
                    |path| format!("Settings are kept at {}.", path.display()),
                );
                body = body.child(div().text_color(cx.theme().foreground).child(kept));
            }
            body
        },
        move |window, cx| target.apply(change, id, window, cx),
    );
}

fn declaration(preview: &ExtensionReview, width: gpui_kit::Pixels, cx: &App) -> Div {
    let d = &preview.definition;
    let before = preview.update.as_ref().map(|u| &u.previous);
    let mut body = v_flex().gap(space::PART);
    if let Some(update) = &preview.update {
        let changed = update.previous.runs != d.runs || update.previous.writes != d.writes;
        let permissions = if changed {
            "Permissions changed."
        } else {
            "Permissions unchanged."
        };
        let script = if update.script_changed {
            "Script changed."
        } else {
            "Only other files changed."
        };
        body = body.child(
            div()
                .text_color(if changed {
                    cx.theme().warning
                } else {
                    cx.theme().foreground
                })
                .child(format!("{permissions} {script}")),
        );
    } else if !d.description.is_empty() {
        body = body.child(d.description.clone());
    }
    body.child(Permission::new("Runs", &d.runs, before.map(|d| d.runs.as_slice())).row(width, cx))
        .child(
            Permission::new("Writes to", &d.writes, before.map(|d| d.writes.as_slice()))
                .row(width, cx),
        )
}

fn transition(previous: Option<&str>, now: &str) -> String {
    previous
        .filter(|old| *old != now)
        .map_or_else(|| now.to_owned(), |old| format!("{old} → {now}"))
}

fn metadata(p: &ExtensionReview, stakes: Stakes, width: gpui_kit::Pixels, cx: &App) -> Div {
    let update = p.update.as_ref();
    let row = |label, value: String| {
        Permission {
            label,
            value,
            before: None,
        }
        .row(width, cx)
    };
    let mut body = v_flex().gap(space::PART);
    if stakes != Stakes::Loss && !p.definition.version.is_empty() {
        body = body.child(row(
            "Version",
            transition(
                update.map(|u| u.previous.version.as_str()),
                &p.definition.version,
            ),
        ));
    }
    if update.is_none() {
        let scope = if p.id.starts_with("project/") {
            "Only this project"
        } else {
            "All projects"
        };
        body = body.child(row("Applies to", scope.into()));
    }
    body = body.child(row("Source", p.install.source.clone()));
    if let Some(path) = &p.install.path {
        body = body.child(row("Path", path.clone()));
    }
    if let Some(commit) = &p.install.commit {
        body = body.child(row(
            "Commit",
            transition(update.and_then(|u| u.previous_commit.as_deref()), commit),
        ));
    }
    if let Some(url) = update
        .and_then(|u| u.compare_url.as_ref())
        .filter(|url| url.starts_with("https://github.com/"))
    {
        body = body.child(
            gpui_kit::component::link::Link::new("extension-compare")
                .href(url.clone())
                .child("Compare"),
        );
    }
    let label = if stakes == Stakes::Loss || update.is_some() {
        "File"
    } else {
        "Destination"
    };
    body.child(row(label, p.destination.display().to_string()))
}
