//! A storage choice is never the sign-in form's Continue action.

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    v_flex, Disableable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{div, AnyElement, App, IntoElement, ParentElement as _, Styled as _};
use rho_ui_core::CredentialStoreKind;

use super::{actions, heading, machines, problem, space, SignIn, Step, Ui};
use crate::onboarding::{machine::StoreFailure, storage::Store, Journey};

impl Ui {
    pub(super) fn storage(&self, failure: StoreFailure, cx: &App) -> AnyElement {
        let setup = self.onboarding.read(cx);
        let machine = &self.machine;
        let name = machines::place(machine, &setup.machines.read(cx).spoken_label(machine));
        let auths = setup.auths.read(cx);
        let store = Store::read(auths, machine);
        let missing = || {
            ("Password store isn't available", format!("The password store on {name} is missing or locked, so Rho can't save keys there."))
        };
        let (title, body) = match (failure, store.kind) {
            (StoreFailure::Unreachable, _) => missing(),
            (_, Some(CredentialStoreKind::Os)) if store.pinned => ("Couldn't save to the password store", "Your sign-in wasn't saved. Go back to sign in and try again.".to_owned()),
            (_, Some(CredentialStoreKind::Os)) => missing(),
            (_, Some(CredentialStoreKind::File)) => ("Couldn't save keys in the file", "Your sign-in wasn't saved. Try again to recheck status, or go back to sign in.".to_owned()),
            _ => ("Couldn't save keys", "Rho couldn't check where keys are saved right now. Try again to recheck, or go back.".to_owned()),
        };
        let error = if store.pinned {
            Some("RHO_CREDENTIAL_STORE sets where keys are saved, so you can't change it here.")
        } else if store.changeable && auths.store_problem(machine).is_some() {
            Some("Rho couldn't save keys there, so try again or choose the other option.")
        } else {
            None
        };
        let retry = !(failure == StoreFailure::Refused
            && store.pinned
            && store.kind == Some(CredentialStoreKind::Os));
        v_flex()
            .flex_shrink_0()
            .gap(space::GROUP)
            .child(heading(title))
            .child(div().child(body))
            .when_some(error, |this, why| this.child(problem(why.to_owned(), cx)))
            .when(retry, |this| this.child(actions().child(self.store_button(StoreAction::Retry, cx).primary())))
            .when(store.changeable, |this| this
                .child(div().child(format!("The file on {name} isn't encrypted. Future sign-ins save keys there too, and keys saved earlier stay where they are.")))
                .child(actions().child(self.store_button(StoreAction::File, cx).outline())))
            .into_any_element()
    }

    fn store_button(&self, action: StoreAction, cx: &App) -> Button {
        let (id, label) = match action {
            StoreAction::Retry => ("onboarding-store-retry", "Try again"),
            StoreAction::File => ("onboarding-store-file", "Save keys in a file"),
        };
        let machine = self.machine.clone();
        let setup = self.onboarding.clone();
        let auths = setup.read(cx).auths.clone();
        let Some(daemon) = auths.read(cx).daemon(&machine) else {
            return Button::new(id).label(label).disabled(true);
        };
        let connection = daemon.connection();
        Button::new(id)
            .label(label)
            .disabled(auths.read(cx).changing_credentials(&machine))
            .on_click(move |_, _, cx| {
                if !matches!(
                    setup.read(cx).journey(&machine).map(Journey::step),
                    Some(Step::SignIn {
                        state: SignIn::Store(_),
                        ..
                    })
                ) {
                    return;
                }
                auths.update(cx, |auths, cx| {
                    if auths.changing_credentials(&machine)
                        || !auths.daemon(&machine).is_some_and(|d| connection.is_of(&d))
                    {
                        return;
                    }
                    match action {
                        StoreAction::Retry => auths.check_store(&machine, cx),
                        StoreAction::File if Store::read(auths, &machine).changeable => {
                            auths.choose_store(&machine, CredentialStoreKind::File, cx)
                        }
                        StoreAction::File => {}
                    }
                });
            })
    }
}

enum StoreAction {
    Retry,
    File,
}
