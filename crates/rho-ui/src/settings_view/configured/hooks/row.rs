//! One hook's row: its name, whose it is and what it runs, then its
//! status, its switch and its menu. Only a hook of a file its rho reads
//! (`rho/hooks/config/get`) has the switch and menu: one of a file that
//! doesn't parse can only be fixed in it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::PopupMenuItem,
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
    Enablement, HookContract, HookDraft, HookStatus, HookTools, HooksFile, HooksFileScope, TimeUnit,
};

use super::edit::{self, Opened, Where};
use super::HooksPage;
use crate::settings_view::configured::form::confirm_removal;
use crate::{
    configured::{warning_line, ChangeState, Configured, HookChange, HookKey, Outcome},
    design::space,
    machines::MachineId,
    menus::DropdownMenu as _,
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
    // `rho/hooks/list` names it after its file, as `user:lint`; the file
    // itself, by its name there.
    let bare = hook
        .id
        .split_once(':')
        .map_or(hook.id.as_str(), |(_, id)| id);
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
    let warnings: Vec<String> = hook.warnings.iter().filter_map(warning_line).collect();
    let lines: Vec<String> = standing
        .why
        .clone()
        .into_iter()
        .chain([whose(file, target.as_ref().map(|(_, draft)| draft), hook)])
        .collect();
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
                let file = target.key.file.clone();
                Button::new(edit_id.clone())
                    .outline()
                    .with_size(options.size())
                    .disabled(held)
                    .label("Edit…")
                    .accessibility_label(edit_label.clone())
                    .on_click(move |_, window, cx| {
                        let opened = Opened {
                            draft: draft.clone(),
                            file: file.clone(),
                        };
                        edit::open(place.clone(), opened, window, cx);
                    })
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
    DetailedRow::new(details, bare.to_owned(), warnings, lines, controls).item()
}

/// Whose it is, by its `file`, then what it runs on, its command and its
/// timeout.
fn whose(file: &HooksFile, draft: Option<&HookDraft>, hook: &HookContract) -> String {
    let owner = match file.scope {
        HooksFileScope::Project => "The project's",
        _ => "Yours",
    };
    let mut parts = vec![owner.to_owned()];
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

/// How `hook` stands: a change on its way or that failed first, then what
/// its file says of it.
fn standing(hook: &HookContract, change: Option<&ChangeState<HookChange>>) -> Standing {
    let busy = |text: &'static str| Standing {
        mark: Mark::Off,
        text: text.into(),
        why: None,
        busy: true,
    };
    match change {
        Some(ChangeState::Busy(HookChange::Set(Enablement::Enabled))) => {
            return busy("Turning on…");
        }
        Some(ChangeState::Busy(HookChange::Set(Enablement::Disabled))) => {
            return busy("Turning off…");
        }
        Some(ChangeState::Busy(HookChange::Remove)) => return busy("Removing…"),
        Some(ChangeState::Busy(HookChange::Save)) => return busy("Saving…"),
        // A failed save said so in its dialog.
        Some(ChangeState::Settled(change, Outcome::Failed(why)))
            if !matches!(change, HookChange::Save) =>
        {
            return Standing {
                mark: Mark::Bad,
                text: "Not changed".into(),
                why: Some(why.to_string()),
                busy: false,
            };
        }
        _ => {}
    }
    let (mark, text) = match hook.status {
        HookStatus::Active if hook.warnings.is_empty() => (Mark::Good, "Active"),
        HookStatus::Active => (Mark::Warn, "Active"),
        HookStatus::Off => (Mark::Off, "Off"),
        HookStatus::Untrusted => (Mark::Off, "Untrusted"),
        HookStatus::Disabled => (Mark::Off, "Disabled"),
        _ => (Mark::Off, "Unknown"),
    };
    Standing {
        mark,
        text: text.into(),
        why: None,
        busy: false,
    }
}

/// Keeps removal behind the actions menu.
fn menu(button: Button, target: &Target, removal: &SharedString) -> impl IntoElement {
    let (target, removal) = (target.clone(), removal.clone());
    button
        .icon(Lucide::Ellipsis)
        .accessibility_label(format!("{} actions", target.key.id))
        .tooltip("More actions")
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let (target, removal) = (target.clone(), removal.clone());
            menu.item(
                PopupMenuItem::new("Remove…").on_click(move |_, window, cx| {
                    let removed = target.clone();
                    confirm_removal(
                        &target.key.id,
                        &removal,
                        move |cx| removed.remove(cx),
                        window,
                        cx,
                    );
                }),
            )
        })
}

/// What removing a hook of the file at `path` on `place` does, in the words of its
/// confirmation.
fn removal(path: &str, place: &str) -> SharedString {
    format!(
        "Rho takes it out of {path} on {place}. Open sessions run it until they reload their \
         hooks."
    )
    .into()
}
