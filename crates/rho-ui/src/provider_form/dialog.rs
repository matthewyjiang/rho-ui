//! The form in a dialog, as Settings opens it: it closes once the provider
//! is set up, and closing it stops a login under way.

use gpui_kit::component::{
    button::Button,
    dialog::{DialogEntrance, DialogFooter, DialogId},
    v_flex, WindowExt as _,
};
use gpui_kit::{
    rems, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Window,
};
use rho_ui_core::{ProviderEntry, SetupMethod};

use super::{FormEvent, ProviderForm};
use crate::{
    auths::{Auths, AuthsEvent, Providers},
    confirm::{open_dialog, titled},
    machines::MachineId,
};

struct FormDialog {
    machine: MachineId,
    form: Entity<ProviderForm>,
    dialog: Option<DialogId>,
    _events: [Subscription; 3],
}

/// Opens the form of `method`, one of `entry`'s, on `machine`. Nothing
/// opens for one this version can't draw.
pub(crate) fn open(
    auths: &Entity<Auths>,
    machine: &MachineId,
    entry: &ProviderEntry,
    method: &SetupMethod,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(form) = ProviderForm::new(auths, machine, entry, method, window, cx) else {
        return;
    };
    let title = form.read(cx).title();
    let first = form.read(cx).first_focus(cx);
    let view = cx.new(|cx| FormDialog {
        machine: machine.clone(),
        dialog: None,
        _events: [
            cx.subscribe_in(&form, window, FormDialog::on_form),
            cx.subscribe_in(auths, window, FormDialog::on_auths),
            cx.observe(&form, |_, _, cx| cx.notify()),
        ],
        form,
    });
    let content = view.clone();
    let id = open_dialog(window, cx, move |dialog, _, _| {
        let dialog = dialog.entrance(DialogEntrance::Fade);
        titled(dialog, title.clone(), content.clone())
    });
    view.update(cx, |this, _| this.dialog = Some(id));
    if let Some(first) = first {
        first.focus(window, cx);
    }
}

/// Opens the form that signs in to profile `auth` on `machine`, once its
/// providers are read.
pub(crate) fn open_for(
    auths: &Entity<Auths>,
    machine: &MachineId,
    auth: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(Providers::Ready(entries)) = auths.read(cx).providers(machine) else {
        return;
    };
    let found = entries.iter().find_map(|entry| {
        let mut methods = entry.setup.methods.iter();
        let method = methods.find(|method| method.auth.as_deref() == Some(auth))?;
        Some((entry.clone(), method.clone()))
    });
    if let Some((entry, method)) = found {
        open(auths, machine, &entry, &method, window, cx);
    }
}

impl FormDialog {
    fn on_form(
        &mut self,
        _: &Entity<ProviderForm>,
        event: &FormEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            FormEvent::Connected(_) => self.close(window, cx),
            FormEvent::StoreUnavailable => self.form.update(cx, |form, cx| {
                form.refuse("Rho can't save keys there. Choose another credential store.");
                cx.notify();
            }),
        }
    }

    fn on_auths(
        &mut self,
        _: &Entity<Auths>,
        event: &AuthsEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // What it shows is the last connection's.
        if matches!(event, AuthsEvent::Disconnected { machine } if *machine == self.machine) {
            self.close(window, cx);
        }
    }

    fn close(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(dialog) = self.dialog {
            window.close_dialog_by_id(dialog, cx);
        }
    }
}

impl Render for FormDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let cancel = Button::new("provider-form-cancel")
            .outline()
            .label("Cancel")
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        v_flex()
            .text_sm()
            .gap(rems(1.25))
            .child(self.form.clone())
            .child(
                DialogFooter::new()
                    .flex_wrap()
                    .child(cancel)
                    .child(ProviderForm::save_button(&self.form, cx)),
            )
    }
}
