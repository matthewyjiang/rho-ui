//! Saving a provider through the form rho describes ([`Auths::set_up`]).

use futures::channel::oneshot;
use gpui_kit::{Context, SharedString, Task};
use rho_ui_core::{
    CredentialStoreKind, Daemon, DaemonError, ProviderSetupResponse, SetupInput, SetupKey,
    SetupKind, SetupMethod, SetupSubmit,
};

use super::{Auths, Login, LoginOf, Phase, ANOTHER_UNDER_WAY};
use crate::machines::MachineId;

/// Why a form didn't reach an answer from rho.
#[derive(Debug)]
pub(crate) enum SetupFailed {
    /// Rho can't save keys in its credential store.
    Store,
    /// What the form showed has changed: the method as it is now, if rho
    /// still has it.
    Changed(Option<Box<SetupMethod>>),
    Refused(SharedString),
}

impl From<DaemonError> for SetupFailed {
    fn from(error: DaemonError) -> Self {
        match error {
            DaemonError::StoreUnavailable(_) => Self::Store,
            // Its answer went with the connection.
            DaemonError::Closed => {
                Self::Refused("Connection lost while saving. It may still have saved, so check before trying again.".into())
            }
            error => Self::Refused(error.to_string().into()),
        }
    }
}

impl Auths {
    /// Has `machine`'s rho save what `submit` holds, or start its login,
    /// which then goes as [`Self::login_to`]'s does. `store` is where the
    /// person chose to keep keys, where nobody had yet. Once sent it goes on
    /// without whoever asked; the profiles and providers are read again
    /// after it.
    pub(crate) fn set_up(
        &mut self,
        machine: &MachineId,
        submit: SetupSubmit,
        store: Option<CredentialStoreKind>,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<ProviderSetupResponse, SetupFailed>> {
        let refused = |why: &'static str| Task::ready(Err(SetupFailed::Refused(why.into())));
        let Some(entry) = self.entry_mut(machine) else {
            return refused("Rho isn't connected.");
        };
        let auth = submit.method.auth.clone().unwrap_or_default();
        if entry.busy.contains(&auth) {
            return refused(
                "A sign-in for this provider is already in progress. Try again in a moment.",
            );
        }
        let logs_in = submit.method.kind == SetupKind::Login;
        if logs_in {
            if entry.login.is_some() {
                return refused(ANOTHER_UNDER_WAY);
            }
            entry.login = Some(Login::new(LoginOf::Provider(auth.clone())));
        } else {
            entry.busy.push(auth.clone());
        }
        entry.notes.remove(&auth);
        cx.notify();

        let daemon = entry.daemon.clone();
        let machine = machine.clone();
        let (tx, rx) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let answer = send(&daemon, submit, store).await;
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.entry_on(&machine, &daemon) else {
                    return;
                };
                if logs_in {
                    this.login_answered(&machine, &daemon, &answer, cx);
                } else {
                    entry.busy.retain(|busy| *busy != auth);
                    this.refresh(&machine, cx);
                }
                this.read_providers_quietly(&machine, cx);
                cx.notify();
            });
            let _ = tx.send(answer);
        })
        .detach();
        cx.spawn(async move |_, _| {
            rx.await
                .unwrap_or_else(|_| Err(SetupFailed::from(DaemonError::Closed)))
        })
    }

    /// Names the login that started, or forgets the one that didn't.
    fn login_answered(
        &mut self,
        machine: &MachineId,
        daemon: &Daemon,
        answer: &Result<ProviderSetupResponse, SetupFailed>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        let Ok(ProviderSetupResponse::LoginStarted { login, .. }) = answer else {
            entry.login = None;
            return;
        };
        // Its prompt, or its end, may have arrived first.
        let Some(under_way) = entry.login.as_mut().filter(|it| it.is(login)) else {
            return;
        };
        if let Phase::Starting { cancelled } = under_way.phase {
            under_way.phase = if cancelled {
                super::stop(daemon, machine, login.clone(), cx);
                Phase::Stopping(login.clone())
            } else {
                Phase::Started(login.clone())
            };
        }
    }
}

async fn send(
    daemon: &Daemon,
    mut submit: SetupSubmit,
    store: Option<CredentialStoreKind>,
) -> Result<ProviderSetupResponse, SetupFailed> {
    if let Some(store) = store {
        daemon.choose_store(store).await?;
        // The revision names the store, and that it was chosen.
        match offered(daemon, &submit.method.id).await? {
            Some(now) if same_form(&now, &submit.method) => submit.method = now,
            now => return Err(SetupFailed::Changed(now.map(Box::new))),
        }
    }
    let unavailable = submit
        .method
        .key()
        .is_some_and(|key| key.state == SetupKey::Unavailable);
    if submit.key.is_some() && unavailable {
        return Err(SetupFailed::Store);
    }
    let shown = submit.method.clone();
    let answer = daemon.set_up_provider(submit).await?;
    if let ProviderSetupResponse::Invalid { field: None, .. } = &answer {
        // Refused whole: as it was out of date, or for another reason.
        let now = offered(daemon, &shown.id).await?;
        if now.as_ref().map(|now| &now.revision) != Some(&shown.revision) {
            return Err(SetupFailed::Changed(now.map(Box::new)));
        }
    }
    Ok(answer)
}

/// Method `id` as rho offers it now.
async fn offered(daemon: &Daemon, id: &str) -> Result<Option<SetupMethod>, SetupFailed> {
    let entries = daemon.providers().await?;
    Ok(entries
        .into_iter()
        .flat_map(|entry| entry.setup.methods)
        .find(|method| method.id == id))
}

/// Whether both ask a person the same, whatever store their keys are in.
pub(crate) fn same_form(now: &SetupMethod, shown: &SetupMethod) -> bool {
    let asks = |method: &SetupMethod| {
        let mut fields = method.fields.clone();
        for field in &mut fields {
            if let SetupInput::Key(key) = &mut field.input {
                key.state = SetupKey::None;
            }
        }
        (method.label.clone(), method.help.clone(), fields)
    };
    asks(now) == asks(shown)
}
