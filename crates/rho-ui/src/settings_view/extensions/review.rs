use super::{Approval, ExtensionEntry, ExtensionWrite, Status, Target};
use crate::confirm::{Confirmation, Extras, Stakes};
use gpui_kit::{assets::IconName as Lucide, App, Window};

pub(super) fn permissions(values: &[String]) -> String {
    if values.is_empty() {
        "Nothing".into()
    } else {
        values.join(", ")
    }
}

fn line(now: &[String], before: Option<&[String]>) -> String {
    let value = permissions(now);
    match before {
        Some(old) if old != now => format!("{value} (was {})", permissions(old)),
        _ => value,
    }
}

pub(super) fn ask(entry: &ExtensionEntry, target: &Target, window: &mut Window, cx: &mut App) {
    let (Some(definition), Some(revision)) = (&entry.definition, &entry.revision) else {
        return;
    };
    let (why, runs, writes) = match &entry.status {
        Status::Disabled => ("", None, None),
        Status::NeedsApproval => (
            "Its earlier approval didn't cover this exact file.\n\n",
            None,
            None,
        ),
        Status::Changed => (
            "It changed since you turned it on. Earlier permissions are unknown.\n\n",
            None,
            None,
        ),
        Status::CodeChanged => (
            "The code changed since you turned it on. Permissions are unchanged.\n\n",
            None,
            None,
        ),
        Status::PermissionsChanged { runs, writes } => (
            "It changed since you turned it on.\n\n",
            Some(runs.as_slice()),
            Some(writes.as_slice()),
        ),
        _ => return,
    };
    let name = &entry.display_name;
    let (title, confirm) = if matches!(entry.status, Status::Disabled | Status::NeedsApproval) {
        (format!("Turn on {name}?"), "Turn on")
    } else {
        (
            format!("Turn on the new version of {name}?"),
            "Turn on the new version",
        )
    };
    let mut extras = Extras::default();
    if !definition.runs.is_empty() {
        extras.warning = Some(
            "These programs run with your permissions before command approval. They are not sandboxed.".into(),
        );
    }
    if entry.status != Status::Disabled {
        let (id, target) = (entry.id.clone(), target.clone());
        extras.other = Some((
            "Turn off".into(),
            Box::new(move |_, cx| target.disable(id, cx)),
        ));
    }
    let target = target.clone();
    let request = Approval::enable(
        target.spot.workspace.clone(),
        entry.id.clone(),
        revision.clone(),
    );
    let runs = line(&definition.runs, runs);
    let writes = line(&definition.writes, writes);
    Confirmation {
        icon: Lucide::FileCode,
        stakes: Stakes::Change,
        title: title.into(),
        consequence: format!("{why}Runs: {runs}\nWrites to: {writes}").into(),
        confirm: confirm.into(),
    }
    .ask_with(extras, window, cx, move |_, cx| {
        target.send(ExtensionWrite::Approval(request), cx);
    });
}
