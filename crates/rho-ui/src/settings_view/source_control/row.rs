//! What a forge's row lets a person change of it: Edit… and Remove… for
//! one `config.toml` sets, a `gh` of their own for github.com, and Add… for
//! a host `gh` is only signed in to.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    menu::{PopupMenu, PopupMenuItem},
    setting::RenderOptions,
    Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Anchor, AnyElement, App, IntoElement as _, SharedString, Styled as _, Window};
use rho_ui_core::{takes_adapter, ForgeDraft, ForgeSource, ListedForge, TableEntry};

use super::edit::{self, Where};
use crate::failure;
use crate::menus::DropdownMenu as _;
use crate::settings_view::configured::form::confirm_removal;

/// What a forge's row offers.
#[derive(Clone)]
pub(super) enum Offer {
    Nothing,
    /// To remove its entry, and to edit it where the dialog can show it.
    Change {
        entry: TableEntry,
        draft: Option<Box<ForgeDraft>>,
    },
    /// github.com, with no entry: a `gh` other than the one rho finds.
    OwnGh,
    /// An entry for a host `gh` is only signed in to.
    Add,
}

impl Offer {
    /// What to offer for `host`: `listed` as the machine lists it, `entry`
    /// as its `config.toml` sets it.
    pub(super) fn of(listed: Option<&ListedForge>, entry: Option<&TableEntry>) -> Self {
        if let Some(entry) = entry {
            return Self::Change {
                entry: entry.clone(),
                draft: ForgeDraft::from_entry(entry).map(Box::new),
            };
        }
        match listed
            .filter(|forge| super::is_gh(forge))
            .map(|forge| forge.source)
        {
            Some(ForgeSource::BuiltIn) => Self::OwnGh,
            Some(ForgeSource::SignedIn) => Self::Add,
            _ => Self::Nothing,
        }
    }

    /// The control at the end of `host`'s row.
    pub(super) fn control(
        &self,
        host: &str,
        target: &Where,
        options: &RenderOptions,
    ) -> Option<AnyElement> {
        let id = |part: &str| SharedString::from(format!("source-control-{host}-{part}"));
        let (offer, target, host) = (self.clone(), target.clone(), host.to_owned());
        Some(match self {
            Self::Nothing => return None,
            Self::Add => Button::new(id("add"))
                .outline()
                .with_size(options.size())
                .label("Add…")
                .accessibility_label(format!("Add {host}…"))
                .on_click(move |_, window, cx| {
                    edit::open(target.clone(), ForgeDraft::for_host(&host), window, cx);
                })
                .into_any_element(),
            Self::Change { .. } | Self::OwnGh => Button::new(id("menu"))
                .ghost()
                .with_size(options.size())
                .icon(Lucide::Ellipsis)
                .mr(-crate::settings_view::controls::DOTS_INSET)
                .accessibility_label(format!("{host} actions"))
                .tooltip("More actions")
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    offer.items(menu, &host, &target)
                })
                .into_any_element(),
        })
    }

    fn items(&self, menu: PopupMenu, host: &str, target: &Where) -> PopupMenu {
        let opens = |label: &'static str, draft: ForgeDraft| {
            let target = target.clone();
            PopupMenuItem::new(label)
                .icon(Lucide::Pencil)
                .on_click(move |_, window, cx| {
                    edit::open(target.clone(), draft.clone(), window, cx);
                })
        };
        let (entry, draft) = match self {
            Self::Change { entry, draft } => (entry.clone(), draft),
            Self::OwnGh => {
                return menu.item(opens("Use another gh…", ForgeDraft::for_host(host)));
            }
            Self::Add | Self::Nothing => return menu,
        };
        let edit = draft
            .as_ref()
            .map(|draft| opens("Edit…", (**draft).clone()));
        let target = target.clone();
        menu.when_some(edit, PopupMenu::item).item(
            crate::menus::remove()
                .on_click(move |_, window, cx| ask_to_remove(&target, &entry, window, cx)),
        )
    }
}

/// Asks before taking `entry` out of `config.toml`.
fn ask_to_remove(target: &Where, entry: &TableEntry, window: &mut Window, cx: &mut App) {
    let host = entry.key.as_str();
    let (removed, gone, handle) = (target.clone(), entry.clone(), window.window_handle());
    let remove = move |cx: &mut App| {
        let task = removed.forges.update(cx, |forges, cx| {
            forges.remove(&removed.machine, gone.clone(), cx)
        });
        cx.spawn(async move |cx| {
            if let Err(why) = task.await {
                let _ = handle.update(cx, |_, window, cx| {
                    failure::tell(format!("Couldn't remove {}", gone.key), why, window, cx);
                });
            }
        })
        .detach();
    };
    confirm_removal(host, &removal(host, &target.place), remove, window, cx);
}

/// What removing the entry of `host` on `place` does.
fn removal(host: &str, place: &str) -> SharedString {
    if takes_adapter(host) {
        format!(
            "Rho on {place} goes back to its built-in forge for {host}, if it has one. Otherwise, \
             only linked pull requests work, and only if gh is signed in to {host} there."
        )
    } else {
        format!("Rho on {place} goes back to the gh it finds by itself.")
    }
    .into()
}
