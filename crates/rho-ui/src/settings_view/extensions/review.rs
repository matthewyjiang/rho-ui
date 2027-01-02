use super::{Approval, ExtensionEntry, ExtensionWrite, Status, Target};
use crate::{
    confirm::{Chosen, Review},
    design::{space, text_width},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::{
    assets::IconName as Lucide, div, rems, App, Div, InteractiveElement as _, ParentElement as _,
    Styled as _, Window,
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

    /// Only where the extension checks commands, or did before an update.
    fn checks(now: &ExtensionDefinition, before: Option<&ExtensionDefinition>) -> Option<Self> {
        let (now, before) = (now.guard, before.map(|old| old.guard));
        let value = |checks| if checks { CHECKS_VALUE } else { "No" };
        (now || before == Some(true)).then(|| Self {
            label: CHECKS,
            value: value(now).into(),
            before: before
                .filter(|old| *old != now)
                .map(|old| format!("was {}", value(old).to_lowercase())),
        })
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
    let mut rows = vec![
        Permission::new("Runs", &d.runs, runs),
        Permission::new("Writes to", &d.writes, writes),
    ];
    rows.extend(Permission::checks(d, None));
    let widest = if d.guard { CHECKS } else { "Writes to" };
    let warnings = warnings(d);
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
            let width = text_width(widest, rems(0.875), window);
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
                .children(
                    warnings
                        .iter()
                        .map(|text| div().text_color(cx.theme().warning).child(*text)),
                )
        },
        move |_, cx| {
            target.send(ExtensionWrite::Approval(request), cx);
        },
    );
}

use crate::confirm::Stakes;
use rho_ui_core::{
    ExtensionAction as Action, ExtensionDefinition, ExtensionOrigin, ExtensionReview,
    ExtensionsApplyParams, ExtensionsPrepareParams as Request,
};

const WARNING: &str =
    "These programs run with your permissions before command approval. They are not sandboxed.";
pub(super) const CHECKS: &str = "Checks commands";
pub(super) const CHECKS_VALUE: &str = "Can stop them or ask you";
const CHECKS_WARNING: &str = "Reads each shell command Rho is about to run, not other tools. If it breaks or its file changes, those commands are blocked until you review it or turn it off.";
const OFF: &str = "Stays off until you turn it on.";

/// What turning on `definition` risks.
fn warnings(definition: &ExtensionDefinition) -> Vec<&'static str> {
    let runs = (!definition.runs.is_empty()).then_some(WARNING);
    let checks = definition.guard.then_some(CHECKS_WARNING);
    runs.into_iter().chain(checks).collect()
}

pub(super) fn change(
    target: Target,
    request: Request,
    origin: ExtensionOrigin,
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
    let previous = preview.update.as_ref().map(|u| &u.previous);
    let checks = Permission::checks(&preview.definition, previous).filter(|_| !removing);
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
            let widest = checks.as_ref().map_or("Applies to", |row| row.label);
            let width = text_width(widest, rems(0.875), window);
            let mut body = v_flex()
                .text_sm()
                .gap(space::GROUP)
                .text_color(cx.theme().muted_foreground);
            if removing {
                let warning = preview.install.script_changed.then(|| {
                    div()
                        .text_color(cx.theme().warning)
                        .child("This copy differs from its recorded source.")
                });
                body = body.child(
                    v_flex()
                        .gap(space::PART)
                        .children(warning)
                        .child("Removes this extension and revokes any approval.")
                        .child(
                            div()
                                .text_color(cx.theme().foreground)
                                .child("Settings are kept."),
                        ),
                );
            } else {
                body = body
                    .child(declaration(&preview, checks.as_ref(), width, cx))
                    .child(metadata(&preview, width, cx));
            }
            let scope = match origin {
                ExtensionOrigin::Project => "Only this project",
                ExtensionOrigin::User => "All projects",
                _ => "Other",
            };
            body.child(fact("Applies to", scope.into(), width, cx))
        },
        move |window, cx| target.apply(change, id, window, cx),
    );
}

fn declaration(
    preview: &ExtensionReview,
    checks: Option<&Permission>,
    width: gpui_kit::Pixels,
    cx: &App,
) -> Div {
    let d = &preview.definition;
    let before = preview.update.as_ref().map(|u| &u.previous);
    let mut body = v_flex().gap(space::PART);
    if let Some(update) = &preview.update {
        let old = &update.previous;
        let changed = old.runs != d.runs || old.writes != d.writes || old.guard != d.guard;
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
    body = body
        .child(Permission::new("Runs", &d.runs, before.map(|d| d.runs.as_slice())).row(width, cx))
        .child(
            Permission::new("Writes to", &d.writes, before.map(|d| d.writes.as_slice()))
                .row(width, cx),
        )
        .children(checks.map(|row| row.row(width, cx).id("extension-checks").test_support()));
    let enabled = preview.update.as_ref().is_some_and(|u| u.enabled);
    let warnings = if enabled { warnings(d) } else { Vec::new() };
    v_flex()
        .gap(space::GROUP)
        .child(body)
        .children(
            warnings
                .into_iter()
                .map(|text| div().text_color(cx.theme().warning).child(text)),
        )
        .child(div().text_color(cx.theme().foreground).child(if enabled {
            "Stays on with these permissions."
        } else {
            OFF
        }))
}

fn transition(previous: Option<&str>, now: &str) -> String {
    previous
        .filter(|old| !old.is_empty() && *old != now)
        .map_or_else(|| now.to_owned(), |old| format!("{old} → {now}"))
}

fn fact(label: &'static str, value: String, width: gpui_kit::Pixels, cx: &App) -> Div {
    Permission {
        label,
        value,
        before: None,
    }
    .row(width, cx)
}

fn metadata(p: &ExtensionReview, width: gpui_kit::Pixels, cx: &App) -> Div {
    let update = p.update.as_ref();
    let mut body = v_flex().gap(space::PART);
    if !p.definition.version.is_empty() {
        let version = transition(
            update.map(|u| u.previous.version.as_str()),
            &p.definition.version,
        );
        body = body.child(fact("Version", version, width, cx));
    }
    if let Some(commit) = &p.install.commit {
        let short = |sha: &str| sha.chars().take(7).collect::<String>();
        let before = update.and_then(|u| u.previous_commit.as_deref()).map(short);
        let change = transition(before.as_deref(), &short(commit));
        let mut value = h_flex()
            .flex_1()
            .min_w_0()
            .flex_wrap()
            .gap_x(space::PART)
            .text_color(cx.theme().foreground)
            .child(change);
        if let Some(url) = update
            .and_then(|u| u.compare_url.as_ref())
            .filter(|url| url.starts_with("https://github.com/"))
        {
            value = value.child(
                h_flex().gap(space::PART).child("·").child(
                    gpui_kit::component::link::Link::new("extension-compare")
                        .href(url.clone())
                        .child("Compare"),
                ),
            );
        }
        body = body.child(
            h_flex()
                .items_start()
                .gap(space::SIBLING)
                .child(div().w(width).flex_shrink_0().child("Commit"))
                .child(value),
        );
    }
    body = body.child(fact("Source", p.install.source.clone(), width, cx));
    if let Some(path) = &p.install.path {
        body = body.child(fact("Path", path.clone(), width, cx));
    }
    body
}
