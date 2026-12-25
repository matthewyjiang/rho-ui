//! Renaming a machine, from the overflow menu of its head in the
//! inspector: its Rho takes the new name (`rho/mesh/rename`), and Rho UI
//! names it so too. Machines already linked with it keep the name they
//! know it by, as rho does.

use super::{list, set_label, set_local_label, SettingsView};
use crate::machines::MachineId;
use crate::menus::DropdownMenu as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::PopupMenuItem,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, Anchor, AnyElement, App, AppContext as _, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
};

/// The dialog's content: the name field, and why the last rename failed.
struct Rename {
    view: WeakEntity<SettingsView>,
    machine: MachineId,
    name: Entity<InputState>,
    renaming: bool,
    failed: Option<SharedString>,
    _submits: Subscription,
}

impl SettingsView {
    /// The overflow menu of machine `machine`'s head: Rename…, while its
    /// Rho links machines, and Remove from all machines, while a connected
    /// machine linked with it can.
    pub(super) fn machine_menu(
        &self,
        machine: &MachineId,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let renames = self.machines.links.links_machines(machine, cx);
        let removal = self.removal(machine, cx);
        if !renames && removal.is_none() {
            return None;
        }
        let label = list::label(machine, cx);
        let name = self
            .machines
            .links
            .daemon_name(machine, cx)
            .unwrap_or_else(|| list::label(machine, cx).to_string());
        let (weak, id) = (cx.entity().downgrade(), machine.clone());
        Some(
            Button::new(SharedString::from(format!("machine-menu-{machine}")))
                .ghost()
                .small()
                .icon(Lucide::Ellipsis)
                .accessibility_label(list::control_name("More", machine, cx))
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let (view, id, name) = (weak.clone(), id.clone(), name.clone());
                    let rename = PopupMenuItem::new("Rename…").on_click(move |_, window, cx| {
                        open(&view, &id, &name, window, cx);
                    });
                    let menu = if renames { menu.item(rename) } else { menu };
                    match removal.clone() {
                        Some(removal) => menu.item(super::removal::menu_item(
                            removal,
                            weak.clone(),
                            label.clone(),
                        )),
                        None => menu,
                    }
                })
                .into_any_element(),
        )
    }
}

/// Opens the Rename dialog on `machine`, whose Rho calls it `name`.
fn open(
    view: &WeakEntity<SettingsView>,
    machine: &MachineId,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let input = cx.new(|cx| InputState::new(window, cx).default_value(name.to_owned()));
    let content = cx.new(|cx| Rename {
        view: view.clone(),
        machine: machine.clone(),
        name: input.clone(),
        renaming: false,
        failed: None,
        _submits: cx.subscribe_in(&input, window, |this: &mut Rename, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.rename(window, cx);
            }
        }),
    });
    let first = std::cell::Cell::new(true);
    crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
        if first.replace(false) {
            input.focus_handle(cx).focus(window, cx);
        }
        let content = content.clone();
        dialog
            .entrance(DialogEntrance::Fade)
            .title("Rename machine")
            .w(window.rem_size() * 24.)
            .content(move |body, _, _| body.child(content.clone()))
    });
}

impl Rename {
    /// Renames the machine as typed; the dialog closes once its Rho has.
    fn rename(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() || self.renaming {
            return;
        }
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let Some(daemon) = view.read(cx).machines.links.daemon(&self.machine, cx) else {
            self.failed = Some("It isn't connected.".into());
            cx.notify();
            return;
        };
        self.renaming = true;
        self.failed = None;
        cx.notify();
        let machine = self.machine.clone();
        cx.spawn_in(window, async move |this, cx| {
            let renamed = daemon.rename_machine(&name).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.renaming = false;
                match renamed {
                    Ok(name) => {
                        if machine.is_local() {
                            set_local_label(&name, cx);
                        } else {
                            set_label(&machine, &name, cx);
                        }
                        let _ = this.view.update(cx, SettingsView::links_changed);
                        window.close_dialog(cx);
                    }
                    Err(error) => {
                        this.failed = Some(format!("Couldn't rename it: {error}").into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

impl Render for Rename {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        let failed = self.failed.clone().map(|failed| {
            div()
                .id("rename-failed")
                .test_support()
                .aria_label(failed.clone())
                .text_sm()
                .text_color(cx.theme().danger)
                .child(failed)
        });
        v_flex()
            .gap_3()
            .child(Input::new(&self.name).id("rename-name").aria_label("Name"))
            .children(failed)
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("rename-cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("rename-confirm")
                            .primary()
                            .label("Rename")
                            .loading(self.renaming)
                            .disabled(self.renaming)
                            .on_click(move |_, window, cx| {
                                let _ = entity.update(cx, |this, cx| this.rename(window, cx));
                            }),
                    ),
            )
    }
}
