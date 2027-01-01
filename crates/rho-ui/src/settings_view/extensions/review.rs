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
    let warning = (!d.runs.is_empty()).then_some(
        "These programs run with your permissions before command approval. They are not sandboxed.",
    );
    Review {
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
