//! A storage choice is never the sign-in form's Continue action.

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    separator::Separator,
    v_flex, Disableable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{div, AnyElement, App, IntoElement, ParentElement as _, Styled as _};
use rho_ui_core::{CredentialStoreKind, DaemonError};

use super::{actions, heading, machines, problem, space, Step, Ui};
use crate::auths::{StoreProblem, StoreWrite};
use crate::onboarding::{machine::StoreFailure, storage::Store, Journey};

impl Ui {
    pub(super) fn storage(&self, failure: StoreFailure, cx: &App) -> AnyElement {
        let setup = self.onboarding.read(cx);
        let machine = &self.machine;
        let name = machines::place(machine, &setup.machines.read(cx).spoken_label(machine));
        let auths = setup.auths.read(cx);
        let store = Store::read(auths, machine);
        let back_only = failure == StoreFailure::Refused
            && store.pinned
            && match store.kind {
                Some(CredentialStoreKind::Os) => true,
                Some(CredentialStoreKind::File) => auths
                    .store(machine)
                    .is_some_and(|s| s.store != CredentialStoreKind::File),
                _ => false,
            };
        let (title, body) = match (failure, store.kind) {
            _ if back_only => (
                if store.kind == Some(CredentialStoreKind::File) {
                    "Couldn't save keys in the file"
                } else {
                    "Couldn't save to the password store"
                },
                "Your sign-in wasn't saved. Go back to sign in and try again.".to_owned(),
            ),
            (StoreFailure::Unreachable, _) | (_, Some(CredentialStoreKind::Os)) => (
                "Password store isn't available",
                format!("The password store on {name} is missing or locked, so Rho can't save keys there."),
            ),
            (_, Some(CredentialStoreKind::File)) => (
                "Couldn't save keys in the file",
                "Your sign-in wasn't saved. Try again to recheck status, or go back to sign in.".to_owned(),
            ),
            _ => (
                "Couldn't save keys",
                "Rho couldn't check where keys are saved right now. Try again to recheck, or go back.".to_owned(),
            ),
        };
        let issue = auths.store_issue(machine);
        let checked = match issue {
            Some(StoreProblem::Check { unreachable, .. }) => *unreachable,
            _ => None,
        };
        let title = if issue.is_some_and(StoreProblem::pending_choice) {
            "Couldn't confirm your choice"
        } else if checked == Some(CredentialStoreKind::File) {
            "Key file isn't available"
        } else {
            title
        };
        let error = match issue {
            _ if checked == Some(CredentialStoreKind::Os) => {
                Some("Checked again. The password store still isn't available.")
            }
            _ if checked == Some(CredentialStoreKind::File) => {
                Some("Checked again. Rho can't use the key file.")
            }
            Some(StoreProblem::Selection(DaemonError::StoreUnavailable(_))) if store.changeable => {
                Some("Rho couldn't save keys there, so try again or choose the other option.")
            }
            Some(StoreProblem::Selection(DaemonError::Closed)) => {
                Some("Connection lost. Your choice may have saved; try again to check status, or go back.")
            }
            Some(StoreProblem::Selection(DaemonError::StoreOverridden(_))) | None => None,
            Some(_) => Some("Couldn't check where keys are saved. Try again, or go back."),
        };
        let message = match error {
            Some(why) => problem(why.to_owned(), cx).into_any_element(),
            None => div().child(body).into_any_element(),
        };
        let group = || v_flex().gap(space::SIBLING);
        let password = group()
            .child(message)
            .when(store.pinned, |this| {
                this.child(div().text_sm().child(
                    "RHO_CREDENTIAL_STORE sets where keys are saved, so you can't change it here.",
                ))
            })
            .when(!back_only, |this| {
                this.child(actions().child(self.store_button(StoreAction::Retry, cx).primary()))
            });
        v_flex()
            .flex_shrink_0()
            .gap(space::GROUP)
            .child(heading(title))
            .child(password)
            .when(store.changeable, |this| {
                let warning = format!("Rho can save keys in a file on {name} instead. The file isn't encrypted, and future sign-ins use it too.");
                let file = self.store_button(StoreAction::File, cx).outline();
                this.child(Separator::horizontal())
                    .child(group().child(div().child(warning)).child(actions().child(file)))
            })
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
                            auths.choose_store(&machine, CredentialStoreKind::File, cx);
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
