//! One hook's row: its name, whose it is and what it runs, then its
//! status, its switch and its menu. Only a hook of a file its rho reads
//! (`rho/hooks/config/get`) has the switch and menu: one of a file that
//! doesn't parse can only be fixed in it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariant, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    setting::{SettingField, SettingItem},
    spinner::Spinner,
    switch::Switch,
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    rems, Anchor, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    Enablement, HookContract, HookDraft, HookSave, HookStatus, HookTools, HooksFile,
};

use super::edit::{self, Opened, Where};
use super::HooksPage;
use crate::{
    configured::{warning_line, Configured, HookChange, HookChangeState, HookKey, HookResult},
    design::space,
    machines::MachineId,
    settings_view::{described, status_mark, Mark, CONTROL_REMS},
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
    let mut lines = vec![whose(target.as_ref().map(|(_, draft)| draft), hook)];
    lines.extend(hook.warnings.iter().filter_map(warning_line));
    lines.extend(standing.why.clone());
    let label = format!("{}: {}", hook.id, standing.text);
    let id = |part: &str| SharedString::from(format!("hook-{part}{}", hook.id));
    let (status_id, switch_id, menu_id) = (id(""), id("enabled-"), id("menu-"));
    let held = page.held || standing.busy;
    let controls = target.map(|(key, draft)| {
        let target = Target {
            machine: page.shown.machine.clone(),
            key,
            configured: page.configured.clone(),
        };
        let on = match change {
            Some(HookChangeState::Busy(HookChange::Set(enablement))) => {
                enablement == Enablement::Enabled
            }
            _ => hook.status != HookStatus::Off,
        };
        let opened = edit.cloned().map(|place| (place, draft));
        (target, on, opened)
    });
    let removal = removal(&tilde(&file.path, page.shown.home), &page.shown.place());
    let field = SettingField::render(move |options, _, cx| {
        let status = if standing.busy {
            h_flex()
                .id(status_id.clone())
                .test_support()
                .aria_label(label.clone())
                .gap(space::PART)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(Spinner::new().small())
                .child(standing.text.clone())
                .into_any_element()
        } else {
            status_mark(
                status_id.clone(),
                label.clone(),
                standing.mark,
                standing.text.clone(),
                cx,
            )
            .into_any_element()
        };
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
            let button = Button::new(menu_id.clone())
                .ghost()
                .with_size(options.size())
                .disabled(held);
            h_flex()
                .gap(space::SIBLING)
                .child(switch)
                .child(menu(button, &target, &removal, opened))
        });
        h_flex()
            .w(rems(CONTROL_REMS))
            .justify_between()
            .child(status)
            .children(controls)
    });
    let title = SharedString::from(bare.to_owned());
    described(SettingItem::new(title, field), Some(lines.join("\n")))
}

/// Whose it is, then what it runs on, its command and its timeout.
fn whose(draft: Option<&HookDraft>, hook: &HookContract) -> String {
    let owner = match hook.id.split_once(':') {
        Some(("project", _)) => "The project's",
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
    match ms {
        ms if ms % 60_000 == 0 => format!("{} min", ms / 60_000),
        ms if ms % 1_000 == 0 => format!("{} s", ms / 1_000),
        ms => format!("{ms} ms"),
    }
}

/// How a row's hook stands, and why, when that needs saying.
struct Standing {
    mark: Mark,
    text: SharedString,
    why: Option<String>,
    busy: bool,
}

/// How `hook` stands: a change on its way or that failed first, then what
/// its file says of it.
fn standing(hook: &HookContract, change: Option<&HookChangeState>) -> Standing {
    let busy = |text: &'static str| Standing {
        mark: Mark::Off,
        text: text.into(),
        why: None,
        busy: true,
    };
    match change {
        Some(HookChangeState::Busy(HookChange::Set(Enablement::Enabled))) => {
            return busy("Turning on…");
        }
        Some(HookChangeState::Busy(HookChange::Set(Enablement::Disabled))) => {
            return busy("Turning off…");
        }
        Some(HookChangeState::Busy(HookChange::Remove)) => return busy("Removing…"),
        Some(HookChangeState::Busy(HookChange::Save(_))) => return busy("Saving…"),
        // A failed save said so in its dialog.
        Some(HookChangeState::Settled(change, HookResult::Failed(why)))
            if !matches!(change, HookChange::Save(_)) =>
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

/// `button` as a row's … menu: Edit…, when Add hook… is offered, and
/// Remove….
fn menu(
    button: Button,
    target: &Target,
    removal: &SharedString,
    opened: Option<(Where, HookDraft)>,
) -> impl IntoElement {
    let (target, removal) = (target.clone(), removal.clone());
    button
        .icon(Lucide::Ellipsis)
        .accessibility_label(format!("{} actions", target.key.id))
        .tooltip("More actions")
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let (target, removal) = (target.clone(), removal.clone());
            let menu = match opened.clone() {
                Some((place, draft)) => {
                    let file = target.key.file.clone();
                    menu.item(PopupMenuItem::new("Edit…").on_click(move |_, window, cx| {
                        let opened = Opened {
                            draft: draft.clone(),
                            file: file.clone(),
                            save: HookSave::Edit,
                        };
                        edit::open(place.clone(), opened, window, cx);
                    }))
                }
                None => menu,
            };
            menu.item(
                PopupMenuItem::new("Remove…").on_click(move |_, window, cx| {
                    confirm_removal(&target, &removal, window, cx);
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

/// Asks before removing `target`'s hook; the daemon removes it only once
/// the user confirms.
fn confirm_removal(target: &Target, effect: &SharedString, window: &mut Window, cx: &mut App) {
    let (target, effect) = (target.clone(), effect.clone());
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let target = target.clone();
        alert
            .entrance(DialogEntrance::Fade)
            .icon(Icon::new(Lucide::Trash).text_color(cx.theme().danger))
            .title(format!("Remove {}?", target.key.id))
            .description(effect.clone())
            .confirm()
            .ok_text("Remove")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, _, cx| {
                target.remove(cx);
                true
            })
    });
}
