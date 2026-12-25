//! Copy settings in the Machines page's inspector: a From and a To machine,
//! what differs between them by kind, checked for the next copy, and what
//! the last copy or revert came to. The code calls a copy a sync. [`crate::settings_sync`] holds it all;
//! this draws it. A section and its rows draw from their fields alone, so a
//! kind `rho_ui_core::sync` adds shows up with no change here.

use std::collections::BTreeSet;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    setting::RenderOptions,
    v_flex, Disableable as _, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Context, Entity, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Subscription,
};
use rho_ui_core::sync::{
    Action, Group, LeftBecause, LeftSecrets, Offer, RevertRow, RevertState, Row as SyncRow, RowKey,
    RowState,
};
use rho_ui_core::{AuthStatus, AuthSummary};

use super::rows::{section, Row};
use super::SettingsView;
use crate::bedrock_form::asks_region;
use crate::design::space;
use crate::settings_view::{status_mark, MachineDropdown, Mark, Tone};
use crate::words::{leading, listed};
use crate::{
    auths::Auths,
    machines::{self, DaemonAction, MachineId, Machines},
    rho_settings::RhoSettings,
    settings_sync::{clock, Busy, Compare, Outcome, Ran, Revert, RunKind, SettingsSync, Stop},
    sign_in,
    updates::UpdateRho,
};

/// Sync's own state: the app's sync, which outlives the dialog, and the
/// machines' sign-ins, for the rows that sign the target in.
pub(in crate::settings_view) struct SyncFields {
    sync: Entity<SettingsSync>,
    pub(super) auths: Entity<Auths>,
    _subscriptions: [Subscription; 2],
}

impl SyncFields {
    /// The copy direction stays visible while reviewing a long comparison.
    pub(super) fn direction(&self, machines: &Machines, cx: &App) -> Option<String> {
        let sync = self.sync.read(cx);
        let to = sync.to()?;
        Some(format!(
            "{} → {}",
            machines.spoken_label(sync.from()),
            machines.spoken_label(to)
        ))
    }

    /// Opens the sync on the page, and reads again once a machine it
    /// waits on connects.
    pub(in crate::settings_view) fn new(
        machines: &Entity<Machines>,
        rho_settings: &Entity<RhoSettings>,
        auths: &Entity<Auths>,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let sync = SettingsSync::shared(machines, rho_settings, cx);
        sync.update(cx, SettingsSync::open);
        let shown = cx.observe(&sync, |_, _, cx| cx.notify());
        let connected = cx.observe(rho_settings, |this, _, cx| {
            this.sync.sync.update(cx, SettingsSync::open);
        });
        Self {
            sync,
            auths: auths.clone(),
            _subscriptions: [shown, connected],
        }
    }
}

/// A row's element ID: `part`, its kind, and its key.
fn row_id(part: &str, key: &RowKey) -> SharedString {
    format!("{part}-{}-{}", key.kind.id(), key.id).into()
}

/// Nothing, as a row's control: the row says it all.
fn nothing() -> AnyElement {
    div().into_any_element()
}

impl SettingsView {
    /// The Sync section, and below it the sections of what differs, or of
    /// what a revert would undo.
    pub(super) fn sync_sections(&self, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let entity = self.sync.sync.clone();
        let sync = entity.read(cx);
        let machines = self.machine_list.read(cx);
        let head = |rows: Vec<AnyElement>| {
            section("sync", Some("Copy settings".into()), rows).into_any_element()
        };
        let Some(to) = sync.to().cloned() else {
            let none = Tone::Muted.text("No other machines", cx);
            return vec![head(vec![Row::new("Machines", none).into_any_element()])];
        };
        let target = machines.spoken_label(&to);
        let busy = sync.busy();
        let mut rows = vec![
            machine_row(
                "From",
                machines,
                sync.from(),
                &entity,
                SettingsSync::pick_from,
                busy,
            ),
            machine_row("To", machines, &to, &entity, SettingsSync::pick_to, busy),
            compare_row(sync, machines, &to, &entity),
        ];
        rows.extend(banners(sync, &target, &entity, &self.machine_list, cx));
        let mut sections = vec![head(rows)];
        if let Some(revert) = sync.revert() {
            sections.push(revert_section(revert, sync, &target, &entity, cx));
        } else if let Compare::Ready { diff, checked } = sync.compare() {
            let on = Target {
                machine: &to,
                label: &target,
                auths: &self.sync.auths,
            };
            for group in &diff.groups {
                sections.push(diff_section(group, checked, &on, &entity, cx));
            }
            let selected = diff.plan(checked).len();
            sections.push(submit_section(selected, sync.busy(), &target, &entity));
        }
        sections
    }
}

/// The picker of the From or To machine.
fn machine_row(
    title: &'static str,
    machines: &Machines,
    shown: &MachineId,
    sync: &Entity<SettingsSync>,
    pick: fn(&mut SettingsSync, MachineId, &mut Context<'_, SettingsSync>),
    busy: Option<&Busy>,
) -> AnyElement {
    let sync = sync.clone();
    let dropdown = MachineDropdown::new(title, machines, shown, move |machine, _, cx| {
        sync.update(cx, |sync, cx| pick(sync, machine, cx));
    });
    let options = RenderOptions::new().with_disabled(busy.is_some());
    Row::new(title, dropdown.button(&options))
        .when(busy.is_some(), Row::disabled)
        .into_any_element()
}

/// What the comparison stands at, with Swap and Refresh.
fn compare_row(
    sync: &SettingsSync,
    machines: &Machines,
    to: &MachineId,
    entity: &Entity<SettingsSync>,
) -> AnyElement {
    let summary = match sync.compare() {
        Compare::Idle => [sync.from(), to]
            .into_iter()
            .find_map(|machine| machines::unreachable_note(machines, machine))
            .unwrap_or_else(|| "Connecting…".to_owned()),
        Compare::Reading => "Reading both machines…".to_owned(),
        Compare::Failed(why) => format!("Couldn't read them: {why}"),
        Compare::Ready { diff, checked } => {
            let differ = diff.rows().count();
            let cant = diff
                .rows()
                .filter(|row| matches!(row.state(), RowState::CantCopy(_)))
                .count();
            let mut parts = vec![
                how_many_differ(differ),
                format!("{} selected", checked.len()),
            ];
            if cant > 0 {
                parts.push(format!("{cant} can't be copied"));
            }
            if diff.is_empty() {
                "Both machines hold the same.".to_owned()
            } else {
                parts.join(" · ")
            }
        }
    };
    let idle = sync.busy().is_none();
    let (swap, reread) = (entity.clone(), entity.clone());
    let buttons = h_flex()
        .flex_wrap()
        .gap_2()
        .child(
            Button::new("sync-swap")
                .outline()
                .icon(Lucide::ArrowLeftRight)
                .label("Swap")
                .disabled(!idle)
                .on_click(move |_, _, cx| swap.update(cx, SettingsSync::swap)),
        )
        .child(
            Button::new("sync-reread")
                .outline()
                .icon(Lucide::RotateCw)
                .label("Refresh")
                .disabled(!idle)
                .on_click(move |_, _, cx| reread.update(cx, SettingsSync::reread)),
        );
    Row::new("Differences", buttons)
        .description(Some(summary))
        .into_any_element()
}

/// The last run's outcome and Revert, a line with Retry per row that
/// failed, one prompt to restart the target, or why the run wrote
/// nothing.
fn banners(
    sync: &SettingsSync,
    target: &str,
    entity: &Entity<SettingsSync>,
    machine_list: &Entity<Machines>,
    cx: &App,
) -> Vec<AnyElement> {
    let busy = sync.busy();
    let revertible = sync.revertible(cx);
    let outcome = sync
        .outcome()
        .filter(|outcome| Some(&outcome.target) == sync.to());
    let mut rows = Vec::new();
    let title = outcome
        .and_then(|outcome| outcome_title(outcome, target))
        .or_else(|| revertible.map(|at| (format!("Last copy to {target} · {}", clock(at)), None)));
    if let Some((title, stopped)) = title {
        let revert = revertible.map(|_| {
            let entity = entity.clone();
            Button::new("sync-revert")
                .outline()
                .icon(Lucide::Undo2)
                .label("Revert")
                .loading(busy == Some(&Busy::Reverting))
                .disabled(busy.is_some())
                .on_click(move |_, _, cx| entity.update(cx, SettingsSync::start_revert))
                .into_any_element()
        });
        let control = revert.unwrap_or_else(nothing);
        rows.push(
            Row::new(title, control)
                .description(stopped)
                .into_any_element(),
        );
    }
    let Some(outcome) = outcome else {
        return rows;
    };
    let (failed, restart, left) = match &outcome.ran {
        Ran::Unread(why) => {
            rows.push(unwritten_row(outcome.kind, why.clone(), target));
            return rows;
        }
        Ran::Written {
            failed,
            restart,
            left,
            ..
        } => {
            if outcome.ran.stop() == Some(Stop::Before) {
                let why = "It changed since it was read.".to_owned();
                rows.push(unwritten_row(outcome.kind, why, target));
            }
            (failed, restart, left)
        }
    };
    let verb = match outcome.kind {
        RunKind::Sync => "copy",
        RunKind::Revert => "revert",
    };
    for failure in failed {
        let key = failure.item.key().clone();
        let retrying = busy == Some(&Busy::Retrying(key.clone()));
        let entity = entity.clone();
        let retry = Button::new(row_id("sync-retry", &key))
            .outline()
            .label("Retry")
            .loading(retrying)
            .disabled(busy.is_some())
            .on_click(move |_, _, cx| entity.update(cx, |sync, cx| sync.retry(&key, cx)));
        let title = format!("{} didn't {verb}", failure.item.label());
        rows.push(
            Row::new(title, retry)
                .description(Some(failure.reason.clone()))
                .into_any_element(),
        );
    }
    let ends = [sync.from(), &outcome.target].map(|id| (id, machine_list.read(cx).label(id)));
    rows.extend(left.iter().map(|left| left_row(left, target, &ends, cx)));
    if !restart.is_empty() {
        rows.push(restart_row(restart, &outcome.target, target, machine_list));
    }
    rows
}

/// A server that synced to `target` without the stored secrets it reads,
/// with what to do about it. `ends` are the two machines synced, with
/// their labels: each one too old to copy the secrets gets an update.
fn left_row(
    left: &LeftSecrets,
    target: &str,
    ends: &[(&MachineId, SharedString)],
    cx: &App,
) -> AnyElement {
    let title = format!("{} copied without {}", left.server, secret_names(left));
    let id = SharedString::from(format!("sync-left-{}", left.server));
    let mark = status_mark(id, title.clone(), Mark::Warn, "Missing", cx);
    let too_old: &[String] = match &left.because {
        LeftBecause::TooOld(machines) => machines,
        LeftBecause::NoValue(_) => &[],
    };
    // Core names the machines by label, not ID.
    let updates = ends
        .iter()
        .filter(|(_, label)| too_old.iter().any(|old| *old == **label))
        .map(|(id, _)| UpdateRho::new(&format!("sync-left-{}-{id}", left.server), id));
    v_flex()
        .gap_2()
        .child(Row::new(title, mark).description(Some(left_words(left, target))))
        .children(updates)
        .into_any_element()
}

/// "its secret TOKEN", or "its secrets KEY and TOKEN".
pub(super) fn secret_names(left: &LeftSecrets) -> String {
    let names: Vec<SharedString> = left.names.iter().map(Into::into).collect();
    let secrets = if names.len() == 1 {
        "secret"
    } else {
        "secrets"
    };
    format!("its {secrets} {}", listed(&names))
}

/// Why a server's stored secrets don't come to `target` with it, how to
/// put that right, and where a value `target` has already would go.
pub(super) fn left_words(left: &LeftSecrets, target: &str) -> String {
    let (it, a_value, goes) = if left.names.len() == 1 {
        ("it", "a value", "it now goes")
    } else {
        ("them", "values", "they now go")
    };
    let store = format!("set {it} on {target} in Settings → MCP & hooks");
    let why = match &left.because {
        LeftBecause::TooOld(machines) => {
            let machines: Vec<SharedString> = machines.iter().map(Into::into).collect();
            let machines = listed(&machines);
            format!("Rho on {machines} is too old to copy {it}. Update Rho there, or {store}.")
        }
        LeftBecause::NoValue(machine) => {
            let store = leading(&store);
            format!("{machine} has no value stored for {it}. {store}.")
        }
    };
    let Some(to) = &left.goes_to else {
        return why;
    };
    let server = &left.server;
    format!("{why} If {target} already has {a_value} stored for {server}, {goes} to {to}.")
}

/// One prompt to restart `machine`, `target`, for the settings that apply
/// only then.
fn restart_row(
    restart: &[String],
    machine: &MachineId,
    target: &str,
    machine_list: &Entity<Machines>,
) -> AnyElement {
    let (machines, machine) = (machine_list.clone(), machine.clone());
    let button = Button::new("sync-restart")
        .outline()
        .label(format!("Restart {target}…"))
        .on_click(move |_, _, cx| {
            machines::ask(&machines, DaemonAction::Restart(machine.clone()), cx);
        });
    let title = format!(
        "{} {} once {target}'s Rho restarts",
        restart.join(", "),
        if restart.len() == 1 {
            "applies"
        } else {
            "apply"
        },
    );
    Row::new(title, button).into_any_element()
}

/// Why a run wrote nothing.
fn unwritten_row(kind: RunKind, why: String, target: &str) -> AnyElement {
    let title = match kind {
        RunKind::Sync => format!("Nothing was copied to {target}"),
        RunKind::Revert => format!("Nothing was reverted on {target}"),
    };
    Row::new(title, nothing())
        .description(Some(why))
        .into_any_element()
}

/// What the last run wrote, as its banner's title, with what a run that
/// stopped part way left; `None` when it wrote nothing.
fn outcome_title(outcome: &Outcome, target: &str) -> Option<(String, Option<String>)> {
    let Ran::Written { landed, total, .. } = &outcome.ran else {
        return None;
    };
    let whole = landed == total;
    Some(match (outcome.ran.stop(), outcome.kind) {
        (Some(Stop::Before), _) => return None,
        (Some(Stop::PartWay), RunKind::Sync) => {
            let note = format!("{landed} of {total} landed.");
            (
                format!("Stopped: {target} changed while copying"),
                Some(note),
            )
        }
        (Some(Stop::PartWay), RunKind::Revert) => {
            let note = format!("{landed} of {total} reverted.");
            (
                format!("Stopped: {target} changed while reverting"),
                Some(note),
            )
        }
        (None, RunKind::Sync) if whole => (format!("Copied {total} to {target}"), None),
        (None, RunKind::Sync) => (format!("Copied {landed} of {total} to {target}"), None),
        (None, RunKind::Revert) if whole => (format!("Reverted {total} on {target}"), None),
        (None, RunKind::Revert) => (format!("Reverted {landed} of {total} on {target}"), None),
    })
}

/// The machine a sync writes to: its name, and its sign-ins, for the rows
/// that offer one.
pub(super) struct Target<'a> {
    pub(super) machine: &'a MachineId,
    pub(super) label: &'a str,
    pub(super) auths: &'a Entity<Auths>,
}

/// One kind's rows, under a header that checks or unchecks them all.
pub(super) fn diff_section(
    group: &Group,
    checked: &BTreeSet<RowKey>,
    target: &Target<'_>,
    entity: &Entity<SettingsSync>,
    cx: &App,
) -> AnyElement {
    let copyable: Vec<&RowKey> = group
        .rows
        .iter()
        .filter(|row| row.is_copyable())
        .map(|row| &row.key)
        .collect();
    let selected = copyable
        .iter()
        .filter(|key| checked.contains(**key))
        .count();
    let all = !copyable.is_empty() && selected == copyable.len();
    let mixed = selected > 0 && !all;
    let kind = group.kind;
    let header_control = if copyable.is_empty() {
        nothing()
    } else {
        let entity = entity.clone();
        Checkbox::new(SharedString::from(format!("sync-group-{}", kind.id())))
            .accessibility_label(format!("Copy all {}", kind.title()))
            .checked(all)
            .indeterminate(mixed)
            .on_click(move |_, _, cx| entity.update(cx, |sync, cx| sync.toggle_group(kind, cx)))
            .into_any_element()
    };
    let differ = group.rows.len();
    let header = Row::new(kind.title(), header_control)
        .description(Some(format!(
            "{} · {selected} selected",
            how_many_differ(differ)
        )))
        .into_any_element();
    let rows = group
        .rows
        .iter()
        .map(|row| sync_row(row, checked, target, entity, cx));
    section(
        SharedString::from(format!("sync-kind-{}", kind.id())),
        None,
        std::iter::once(header).chain(rows),
    )
    .into_any_element()
}

/// "1 differs" or "{n} differ".
fn how_many_differ(n: usize) -> String {
    match n {
        1 => "1 differs".to_owned(),
        _ => format!("{n} differ"),
    }
}

/// One row: its check, or why it can't be copied, under what it changes;
/// for a row that offers it, what signs the target in instead.
fn sync_row(
    row: &SyncRow,
    checked: &BTreeSet<RowKey>,
    target: &Target<'_>,
    entity: &Entity<SettingsSync>,
    cx: &App,
) -> AnyElement {
    let checked = checked.contains(&row.key);
    let id = row_id("sync-row", &row.key);
    let label = row.label.clone();
    let lines = Some(row_lines(row, target.label).join("\n"));
    let offered = row.offer.as_ref().and_then(|offer| match offer {
        Offer::SignIn { auth } => {
            let profile = target.auths.read(cx).profile(target.machine, auth)?;
            Some(sign_in_row(row, profile, target, cx))
        }
    });
    if let Some(row) = offered {
        return row.description(lines).into_any_element();
    }
    let control = match row.state() {
        RowState::CantCopy(_) => status_mark(
            id,
            format!("{label}: can't copy"),
            Mark::Off,
            "Can't copy",
            cx,
        )
        .into_any_element(),
        RowState::Checked | RowState::Unchecked => {
            let (entity, key) = (entity.clone(), row.key.clone());
            Checkbox::new(id)
                .accessibility_label(format!("Copy {label}"))
                .checked(checked)
                .on_click(move |_, _, cx| entity.update(cx, |sync, cx| sync.toggle(&key, cx)))
                .into_any_element()
        }
    };
    Row::new(row.label.clone(), control)
        .description(lines)
        .into_any_element()
}

/// A row whose profile signs in on the target instead: Sign in, the login's
/// page and code while it waits, then that it signed in.
fn sign_in_row(row: &SyncRow, profile: &AuthSummary, target: &Target<'_>, cx: &App) -> Row {
    let ids = row_id("sync-sign-in", &row.key).to_string();
    let auths = target.auths;
    let logging_in = auths
        .read(cx)
        .login(target.machine)
        .is_some_and(|login| login.auth() == Some(profile.auth.as_str()));
    let controls = if profile.status == AuthStatus::SignedIn {
        let label = format!("{}: signed in", profile.label);
        status_mark(ids.clone().into(), label, Mark::Good, "Signed in", cx).into_any_element()
    } else {
        sign_in::controls(
            &ids,
            auths,
            target.machine,
            profile,
            None,
            Size::default(),
            cx,
        )
    };
    let note = auths.read(cx).note(target.machine, &profile.auth).cloned();
    let control = v_flex()
        .gap(space::PART)
        .child(controls)
        .when_some(note.as_ref(), |this, note| {
            this.child(sign_in::note_line(&ids, note, cx))
        });
    Row::new(row.label.clone(), control).when(logging_in || asks_region(profile), Row::vertical)
}

/// What a row says under its label: what syncing it changes, and what
/// stands in its way.
fn row_lines(row: &SyncRow, target: &str) -> Vec<String> {
    let missing = String::new;
    let source = row.source.clone().unwrap_or_else(missing);
    let there = row.target.clone().unwrap_or_else(missing);
    let change = match row.action {
        Action::Add => format!("Adds {source}"),
        Action::Change => format!("{there} → {source}"),
        Action::Remove => format!("Only on {target}: removes {there}"),
    };
    let reason = match row.state() {
        RowState::CantCopy(why) => Some(why),
        RowState::Checked | RowState::Unchecked => None,
    };
    let left = row.left_secrets().map(|left| {
        let names = secret_names(left);
        format!("Doesn't copy {names}: {}", left_words(left, target))
    });
    std::iter::once(change)
        .chain(row.note.clone())
        .chain(left)
        .chain(reason)
        .collect()
}

/// The Copy button, under what it writes.
fn submit_section(
    selected: usize,
    busy: Option<&Busy>,
    target: &str,
    entity: &Entity<SettingsSync>,
) -> AnyElement {
    let entity = entity.clone();
    let button = Button::new("sync-submit")
        .primary()
        .label(format!("Copy {selected} to {target}"))
        .loading(busy == Some(&Busy::Syncing))
        .disabled(selected == 0 || busy.is_some())
        .on_click(move |_, _, cx| entity.update(cx, SettingsSync::sync));
    section(
        "sync-submit-section",
        None,
        [Row::new("Copy", button).into_any_element()],
    )
    .into_any_element()
}

/// What the target changed since the sync, each kept unless checked, and
/// Revert for the rest.
fn revert_section(
    revert: &Revert,
    sync: &SettingsSync,
    target: &str,
    entity: &Entity<SettingsSync>,
    cx: &App,
) -> AnyElement {
    let changed: Vec<&RevertRow> = revert.review.changed().collect();
    let at = clock(revert.at);
    let header = Row::new(
        format!(
            "{target} changed {} of these since the copy at {at}",
            changed.len()
        ),
        Tone::Muted.text("Kept as they are now", cx),
    )
    .into_any_element();
    let rows = changed.into_iter().map(|row| {
        let id = row_id("sync-revert-row", &row.key);
        let label = row.label.clone();
        let (control, reason) = match &row.state {
            RevertState::Blocked(why) => {
                let text = format!("{label}: can't revert");
                let mark = status_mark(id, text, Mark::Off, "Can't revert", cx);
                (mark.into_any_element(), Some(why.clone()))
            }
            RevertState::Changed | RevertState::Unchanged => {
                let (entity, key) = (entity.clone(), row.key.clone());
                let checkbox = Checkbox::new(id)
                    .accessibility_label(format!("Revert {label} anyway"))
                    .checked(revert.anyway.contains(&row.key))
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |sync, cx| sync.toggle_anyway(&key, cx));
                    });
                (checkbox.into_any_element(), None)
            }
        };
        let values = format!(
            "Copied {} · now {} · before the copy {}",
            row.synced, row.now, row.before
        );
        let lines: Vec<String> = std::iter::once(values).chain(reason).collect();
        Row::new(row.label.clone(), control)
            .description(Some(lines.join("\n")))
            .into_any_element()
    });
    let count = revert.review.plan(&revert.anyway).len();
    let label = if revert.anyway.is_empty() {
        format!("Revert the other {count}")
    } else {
        format!("Revert {count}")
    };
    let busy = sync.busy().is_some();
    let (cancel, submit) = (entity.clone(), entity.clone());
    let footer = h_flex()
        .gap_2()
        .child(
            Button::new("sync-revert-cancel")
                .outline()
                .label("Cancel")
                .on_click(move |_, _, cx| cancel.update(cx, SettingsSync::cancel_revert)),
        )
        .child(
            Button::new("sync-revert-submit")
                .danger()
                .label(label)
                .disabled(count == 0 || busy)
                .on_click(move |_, _, cx| submit.update(cx, SettingsSync::finish_revert)),
        );
    section(
        "sync-revert-review",
        None,
        std::iter::once(header).chain(rows).chain(std::iter::once(
            Row::new("Revert", footer).into_any_element(),
        )),
    )
    .into_any_element()
}
