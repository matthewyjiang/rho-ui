//! One hook's row: its name, whose it is and what it runs, then its
//! status, its switch and its menu. Only a hook of a file its rho reads
//! (`rho/hooks/config/get`) has the switch and menu: one of a file that
//! doesn't parse can only be fixed in it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{RenderOptions, SettingItem},
    spinner::Spinner,
    switch::Switch,
    ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::{
    rems, Anchor, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    Enablement, HookContract, HookDraft, HookStatus, HookTools, HookWarning, HooksConfigScope,
    HooksFile, HooksFileScope, MissingHook, TimeUnit,
};

use super::edit::{self, Opened, Where};
use super::HooksPage;
use crate::settings_view::configured::form::confirm_removal;
use crate::{
    configured::{ChangeState, Configured, HookChange, HookKey, Outcome},
    design::space,
    machines::MachineId,
    menus::DropdownMenu as _,
    missing_hooks::problem,
    settings_view::{detailed::DetailedRow, status_mark, Mark, CONTROL_REMS},
    workspaces::tilde,
};

/// One hook of one machine, which its row's controls change.
#[derive(Clone)]
struct Target {
    machine: MachineId,
    key: HookKey,
    configured: Entity<Configured>,
}

impl Target {
    fn set_enabled(&self, enablement: Enablement, cx: &mut App) {
        self.configured.update(cx, |configured, cx| {
            configured.set_hook_enabled(&self.machine, self.key.clone(), enablement, cx);
        });
    }

    fn remove(&self, cx: &mut App) {
        self.configured.update(cx, |configured, cx| {
            configured.remove_hook(&self.machine, self.key.clone(), cx);
        });
    }
}

/// `hook`'s row, of `file`, as its latest change left it; its controls
/// wait while a change to any hook of its machine is on its way.
pub(super) fn hook_item(
    hook: &HookContract,
    file: &HooksFile,
    page: &HooksPage<'_>,
    edit: Option<&Where>,
    cx: &App,
) -> SettingItem {
    let bare = bare(&hook.id);
    let target = page.file_of(file.scope).and_then(|hook_file| {
        let entry = page
            .entries(&hook_file)?
            .hooks
            .iter()
            .find(|entry| entry.id == bare)?;
        let key = HookKey {
            file: hook_file,
            id: bare.to_owned(),
        };
        Some((key, HookDraft::from_entry(entry)))
    });
    let change = target.as_ref().and_then(|(key, _)| {
        page.configured
            .read(cx)
            .hook_change_state(page.shown.machine, key)
    });
    let standing = standing(hook, change.as_ref());
    let warnings: Vec<String> = (standing.why.clone().into_iter())
        .chain(hook.warnings.iter().filter_map(warning_line))
        .collect();
    let lines = [whose(file, target.as_ref().map(|(_, draft)| draft), hook)];
    let label = format!("{}: {}", hook.id, standing.text);
    let id = |part: &str| SharedString::from(format!("hook-{part}{}", hook.id));
    let (status_id, switch_id, menu_id) = (id(""), id("enabled-"), id("menu-"));
    let details = id("details-");
    let edit_id = id("edit-");
    let edit_label = format!("Edit {}", hook.id);
    let held = page.held;
    let controls = target.map(|(key, draft)| {
        let target = Target {
            machine: page.shown.machine.clone(),
            key,
            configured: page.configured.clone(),
        };
        // From its table, not its status: a hook of a file that doesn't
        // run lists as the file stands, on or off.
        let on = match change {
            Some(ChangeState::Busy(HookChange::Set(enablement))) => enablement,
            _ => draft.enablement(),
        } == Enablement::Enabled;
        let opened = edit.cloned().map(|place| (place, draft));
        (target, on, opened)
    });
    let removal = removal(&tilde(&file.path, page.shown.home), &page.shown.place());
    let controls = move |options: &RenderOptions, _: &mut Window, cx: &mut App| {
        let status = standing.render(status_id.clone(), label.clone(), cx);
        let controls = controls.clone().map(|(target, on, opened)| {
            let toggled = target.clone();
            let switch = Switch::new(switch_id.clone())
                .accessibility_label(format!("Run {}", target.key.id))
                .checked(on)
                .with_size(options.size())
                .disabled(held)
                .on_click(move |on: &bool, _, cx| {
                    toggled.set_enabled(Enablement::from(*on), cx);
                });
            let edit = opened.map(|(place, draft)| {
                edit_button(
                    edit_id.clone(),
                    edit_label.clone(),
                    (place, draft, target.key.file.clone()),
                )
                .with_size(options.size())
                .disabled(held)
            });
            let button = Button::new(menu_id.clone())
                .ghost()
                .with_size(options.size())
                .disabled(held);
            h_flex()
                .gap(space::SIBLING)
                .children(edit)
                .child(switch)
                .child(menu(button, &target, &removal))
        });
        h_flex()
            .w(rems(CONTROL_REMS))
            .max_w_full()
            .justify_between()
            .child(status)
            .children(controls)
    };
    DetailedRow::new(details, bare.to_owned(), warnings, lines, controls)
        .wrap_warnings()
        .item()
}

/// The row of `hook`, the wrong entry at `ix` of `file`'s: what is wrong,
/// and its Edit… and its menu where the page can tell it by its name.
pub(super) fn missing_item(
    ix: usize,
    hook: &MissingHook,
    file: &HooksFile,
    page: &HooksPage<'_>,
    edit: Option<&Where>,
    cx: &App,
) -> SettingItem {
    let scope = match file.scope {
        HooksFileScope::User => "user",
        HooksFileScope::Project { .. } => "project",
        _ => "other",
    };
    let id = |part: &str| SharedString::from(format!("hook-wrong-{part}{scope}-{ix}"));
    let title = hook.hook.clone().unwrap_or_else(|| "Unnamed hook".into());
    // Two of one name can't be told apart: Edit would open the other.
    let named = |name: &str| (file.hooks.iter()).any(|it| bare(&it.id) == name);
    let entry = hook.hook.as_deref().filter(|name| !named(name));
    let target = page.file_of(file.scope).and_then(|hook_file| {
        let entry = (page.entries(&hook_file)?.hooks.iter()).find(|it| Some(&*it.id) == entry)?;
        let key = HookKey {
            file: hook_file,
            id: entry.id.clone(),
        };
        Some((key, HookDraft::from_entry(entry)))
    });
    let change = target.as_ref().and_then(|(key, _)| {
        page.configured
            .read(cx)
            .hook_change_state(page.shown.machine, key)
    });
    let standing = match change_standing(change.as_ref()) {
        Some(standing) => standing,
        None => Standing {
            mark: if hook.may_block {
                Mark::Bad
            } else {
                Mark::Warn
            },
            text: "Doesn't run".into(),
            why: None,
            busy: false,
        },
    };
    let wrong = (standing.why.clone().into_iter()).chain([problem(hook).to_owned()]);
    let wrong: Vec<String> = wrong.collect();
    let label = format!("{title}: {}", standing.text);
    let (status_id, edit_id, menu_id) = (id("status-"), id("edit-"), id("menu-"));
    let edit_label = format!("Edit {title}");
    let held = page.held;
    let removal = removal(&tilde(&file.path, page.shown.home), &page.shown.place());
    let opened = target.map(|(key, draft)| {
        let target = Target {
            machine: page.shown.machine.clone(),
            key,
            configured: page.configured.clone(),
        };
        (target, edit.cloned().map(|place| (place, draft)))
    });
    let controls = move |options: &RenderOptions, _: &mut Window, cx: &mut App| {
        let status = standing.render(status_id.clone(), label.clone(), cx);
        let controls = opened.clone().map(|(target, opened)| {
            let edit = opened.map(|(place, draft)| {
                edit_button(
                    edit_id.clone(),
                    edit_label.clone(),
                    (place, draft, target.key.file.clone()),
                )
                .with_size(options.size())
                .disabled(held)
            });
            let button = Button::new(menu_id.clone())
                .ghost()
                .with_size(options.size())
                .disabled(held);
            h_flex()
                .gap(space::SIBLING)
                .children(edit)
                .child(menu(button, &target, &removal))
        });
        h_flex()
            .w(rems(CONTROL_REMS))
            .max_w_full()
            .justify_between()
            .child(status)
            .children(controls)
    };
    let lines = [owner(file).to_owned()];
    DetailedRow::new(id(""), title, wrong, lines, controls).item()
}

/// The button that opens `draft`, a hook of `file`, in the dialog.
fn edit_button(
    id: SharedString,
    label: String,
    (place, draft, file): (Where, HookDraft, HooksConfigScope),
) -> Button {
    Button::new(id)
        .outline()
        .label("Edit…")
        .accessibility_label(label)
        .on_click(move |_, window, cx| {
            let opened = Opened {
                draft: draft.clone(),
                file: file.clone(),
            };
            edit::open(place.clone(), opened, window, cx);
        })
}

/// A listed hook's name in its file: `rho/hooks/list` names it after its
/// file, as `user:lint`.
fn bare(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, id)| id)
}

/// Whose the hooks of `file` are.
fn owner(file: &HooksFile) -> &'static str {
    match file.scope {
        HooksFileScope::Project { .. } => "This project",
        _ => "Just you",
    }
}

/// Whose it is, by its `file`, then what it runs on, its command and its
/// timeout.
fn whose(file: &HooksFile, draft: Option<&HookDraft>, hook: &HookContract) -> String {
    let mut parts = vec![owner(file).to_owned()];
    if let HookTools::Matching { patterns } = &hook.tools {
        parts.push(patterns.join(", "));
    }
    // As the file writes it, so a project's shows `./lint.sh`, not where
    // that resolves to.
    let command = match draft {
        Some(draft) => draft.command.clone(),
        None => hook.command.join(" "),
    };
    parts.push(command);
    parts.push(timeout(hook.timeout_ms));
    parts.join(" · ")
}

/// A timeout, in the largest unit that holds it whole.
fn timeout(ms: u64) -> String {
    let (amount, unit) = TimeUnit::whole(ms);
    let unit = match unit {
        TimeUnit::Milliseconds => "ms",
        TimeUnit::Seconds => "s",
        TimeUnit::Minutes => "min",
    };
    format!("{amount} {unit}")
}

/// How a row's hook stands, and why, when that needs saying.
struct Standing {
    mark: Mark,
    text: SharedString,
    why: Option<String>,
    busy: bool,
}

impl Standing {
    fn render(&self, status_id: SharedString, label: String, cx: &App) -> gpui_kit::AnyElement {
        if self.busy {
            h_flex()
                .id(status_id)
                .test_support()
                .aria_label(label)
                .gap(space::PART)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(Spinner::new().small())
                .child(self.text.clone())
                .into_any_element()
        } else {
            status_mark(status_id, label, self.mark, self.text.clone(), cx).into_any_element()
        }
    }
}

/// How a hook's `change` stands, on its way or failed.
fn change_standing(change: Option<&ChangeState<HookChange>>) -> Option<Standing> {
    let busy = |text: &'static str| {
        Some(Standing {
            mark: Mark::Off,
            text: text.into(),
            why: None,
            busy: true,
        })
    };
    match change {
        Some(ChangeState::Busy(HookChange::Set(Enablement::Enabled))) => busy("Turning on…"),
        Some(ChangeState::Busy(HookChange::Set(Enablement::Disabled))) => busy("Turning off…"),
        Some(ChangeState::Busy(HookChange::Remove)) => busy("Removing…"),
        Some(ChangeState::Busy(HookChange::Save)) => busy("Saving…"),
        // A failed save said so in its dialog.
        Some(ChangeState::Settled(change, Outcome::Failed(why)))
            if !matches!(change, HookChange::Save) =>
        {
            Some(Standing {
                mark: Mark::Bad,
                text: "Not changed".into(),
                why: Some(why.to_string()),
                busy: false,
            })
        }
        _ => None,
    }
}

/// How `hook` stands: a change on its way or that failed first, then what
/// its file says of it.
fn standing(hook: &HookContract, change: Option<&ChangeState<HookChange>>) -> Standing {
    if let Some(standing) = change_standing(change) {
        return standing;
    }
    let (mark, text) = match hook.status {
        HookStatus::Active if hook.warnings.is_empty() => (Mark::Good, "Active"),
        HookStatus::Active => (Mark::Warn, "Active"),
        HookStatus::Off => (Mark::Off, "Off"),
        HookStatus::Untrusted => (Mark::Off, "Untrusted"),
        _ => (Mark::Off, "Unknown"),
    };
    let why = match change {
        Some(ChangeState::Settled(_, Outcome::Done(Some(left)))) => Some(left.to_string()),
        _ => None,
    };
    Standing {
        mark,
        text: text.into(),
        why,
        busy: false,
    }
}

/// Keeps removal behind the actions menu.
fn menu(button: Button, target: &Target, removal: &SharedString) -> impl IntoElement {
    let (target, removal) = (target.clone(), removal.clone());
    button
        .icon(Lucide::Ellipsis)
        .mr(-crate::settings_view::controls::DOTS_INSET)
        .accessibility_label(format!("{} actions", target.key.id))
        .tooltip("More actions")
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let (target, removal) = (target.clone(), removal.clone());
            menu.item(crate::menus::remove().on_click(move |_, window, cx| {
                let removed = target.clone();
                confirm_removal(
                    &target.key.id,
                    &removal,
                    move |cx| removed.remove(cx),
                    window,
                    cx,
                );
            }))
        })
}

/// What removing a hook of the file at `path` on `place` does, in the words of its
/// confirmation.
fn removal(path: &str, place: &str) -> SharedString {
    format!(
        "Rho removes it from {path} on {place}. Open sessions stop running it once any running \
         turn ends."
    )
    .into()
}

/// What `warning` means, if this rho-ui knows it.
fn warning_line(warning: &HookWarning) -> Option<String> {
    match warning {
        HookWarning::MissingEditTools { tools } => Some(format!(
            "Doesn't name {}, which a session may edit with instead.",
            tools.join(", ")
        )),
        _ => None,
    }
}
