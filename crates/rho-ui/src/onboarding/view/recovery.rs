//! A storage choice is never the sign-in form's Continue action.

use crate::auths::{StoreProblem, StoreWrite};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    v_flex, Disableable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{div, AnyElement, App, IntoElement, ParentElement as _, Styled as _};
use rho_ui_core::{CredentialStoreKind, DaemonError};

use super::{actions, heading, machines, problem, space, Step, Ui};
use crate::onboarding::{machine::StoreFailure, storage::Store, Journey};

impl Ui {
    pub(super) fn storage(&self, failure: StoreFailure, cx: &App) -> AnyElement {
        let setup = self.onboarding.read(cx);
        let machine = &self.machine;
        let name = machines::place(machine, &setup.machines.read(cx).spoken_label(machine));
        let auths = setup.auths.read(cx);
        let store = Store::read(auths, machine);
        let missing = || {
            ("Password store isn't available", format!("The password store on {name} is missing or locked, so Rho can't save keys there."),true)
        };
        let (title, body, retry) = match (failure, store.kind) {
            (StoreFailure::Unreachable, _) => missing(),
            (_, Some(CredentialStoreKind::Os)) if store.pinned => ("Couldn't save to the password store", "Your sign-in wasn't saved. Go back to sign in and try again.".to_owned(),false),
            (_, Some(CredentialStoreKind::Os)) => missing(),
            (_, Some(CredentialStoreKind::File)) => ("Couldn't save keys in the file", "Your sign-in wasn't saved. Try again to recheck status, or go back to sign in.".to_owned(),true),
            _ => ("Couldn't save keys", "Rho couldn't check where keys are saved right now. Try again to recheck, or go back.".to_owned(),true),
        };
        let error = match auths.store_issue(machine) {
            Some(StoreProblem::Unreachable) if store.unavailable() => Some("Checked again. The password store still isn't available."),
            Some(StoreProblem::Selection(DaemonError::Refused(_))) if store.changeable => Some("Rho couldn't save keys there, so try again or choose the other option."),
            Some(StoreProblem::Selection(DaemonError::Closed)) => Some("Connection lost. Your choice may have saved; try again to check status, or go back."),
            Some(StoreProblem::Selection(DaemonError::StoreOverridden(_))) | None => None,
            Some(_) => Some("Couldn't check where keys are saved. Try again, or go back."),
        };
        v_flex()
            .flex_shrink_0()
            .gap(space::GROUP)
            .child(heading(title))
            .child(div().child(body))
            .when(store.pinned, |this| this.child(div().text_sm().child("RHO_CREDENTIAL_STORE sets where keys are saved, so you can't change it here.")))
            .when_some(error, |this, why| this.child(problem(why.to_owned(), cx)))
            .when(retry, |this| this.child(actions().child(self.store_button(StoreAction::Retry, cx).primary())))
            .when(store.changeable, |this| this
                .child(div().child(format!("The file on {name} isn't encrypted. Future sign-ins save keys there too, and keys saved earlier stay where they are.")))
                .child(actions().child(self.store_button(StoreAction::File, cx).outline())))
            .into_any_element()
    }

    fn store_button(&self, action: StoreAction, cx: &App) -> Button {
        let (id, label, request) = match action {
            StoreAction::Retry => ("onboarding-store-retry", "Try again", StoreWrite::Check),
            StoreAction::File => (
                "onboarding-store-file",
                "Save keys in a file",
                StoreWrite::Selection,
            ),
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
            .loading(auths.read(cx).store_request(&machine) == Some(request))
            .disabled(auths.read(cx).changing_credentials(&machine))
            .on_click(move |_, _, cx| {
                if !setup
                    .read(cx)
                    .journey(&machine)
                    .map(Journey::step)
                    .is_some_and(Step::chooses_store)
                {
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
