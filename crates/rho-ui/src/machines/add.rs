//! One writer for new machines, whether from Connect or a linked machine.
//! Serializing keychain calls alone leaves a gap: another addition can take
//! the same account before its owner appears in settings.

use std::rc::Rc;

use futures::{channel::oneshot, lock::Mutex};
use gpui_kit::{App, Global, Task};
use rho_ui_core::{BridgeToken, DaemonId, KeychainError};

use super::{KnownDaemons, MachineId, RemoteMachine};
use crate::settings::{update, Settings};

#[derive(Default)]
struct Writer(Rc<Mutex<()>>);
impl Global for Writer {}

/// The machines being added now, one clone each: a restart of rho-ui waits
/// for them.
#[derive(Default)]
struct AddAttempts(Rc<()>);
impl Global for AddAttempts {}

/// A machine being added, for as long as this is kept.
pub(crate) struct AddAttempt {
    _counted: Rc<()>,
}

impl AddAttempt {
    pub(crate) fn begin(cx: &mut App) -> Self {
        Self {
            _counted: Rc::clone(&cx.default_global::<AddAttempts>().0),
        }
    }

    pub(crate) fn is_under_way(cx: &App) -> bool {
        cx.try_global::<AddAttempts>()
            .is_some_and(|attempts| Rc::strong_count(&attempts.0) > 1)
    }
}

pub(crate) enum AddError {
    Duplicate,
    Keychain(KeychainError),
}

pub(crate) struct Verified {
    pub machine: RemoteMachine,
    pub token: Option<BridgeToken>,
    pub daemon: Option<DaemonId>,
}

impl Verified {
    fn available(&self, cx: &App) -> bool {
        let settings = cx.global::<Settings>();
        !settings.machines.iter().any(|other| {
            other.id == self.machine.id || other.reach.address() == self.machine.reach.address()
        }) && !self
            .daemon
            .as_ref()
            .is_some_and(|id| KnownDaemons::all(cx).iter().any(|(_, known)| known == id))
    }

    /// Once the keychain write starts, finish or clean it up even if the
    /// settings window closes while the keychain waits to be unlocked. It
    /// holds a restart itself, as the form's attempt ends with that window.
    pub(crate) fn save(
        self,
        join: Option<gpui_kit::Entity<super::Machines>>,
        cx: &mut App,
    ) -> Task<Result<MachineId, AddError>> {
        let writer = Rc::clone(&cx.default_global::<Writer>().0);
        let (send, receive) = oneshot::channel();
        let attempt = AddAttempt::begin(cx);
        cx.spawn(async move |cx| {
            let _guard = writer.lock().await;
            let result = self.commit(cx).await;
            if let (Ok(id), Some(list)) = (&result, join) {
                cx.update(|cx| list.update(cx, |machines, cx| machines.start_join(id, cx)));
            }
            let _ = send.send(result);
            drop(attempt);
        })
        .detach();
        cx.spawn(async move |_| {
            receive
                .await
                .expect("the machine writer completes before the app closes")
        })
    }

    async fn commit(mut self, cx: &mut gpui_kit::AsyncApp) -> Result<MachineId, AddError> {
        let id = self.machine.id();
        let credential = self.token.take();
        if let Some(token) = &credential {
            let keep = cx
                .update(|cx| {
                    self.available(cx)
                        .then(|| super::keep_token(&id, token.secret().to_owned(), cx))
                })
                .ok_or(AddError::Duplicate)?;
            keep.await.map_err(AddError::Keychain)?;
        }
        let saved = cx.update(|cx| {
            if !self.available(cx) {
                return false;
            }
            update(cx, |settings| settings.machines.push(self.machine));
            KnownDaemons::set(&id, self.daemon.as_ref(), cx);
            true
        });
        if saved {
            return Ok(id);
        }
        // An existing machine's first hello can reveal a duplicate while
        // the keychain is open. Never delete another owner's token.
        #[cfg(not(target_family = "wasm"))]
        if let Some(token) = credential {
            let cleanup = cx.update(|cx| {
                let account = id.token_account();
                cx.global::<Settings>()
                    .machine(id.as_str())
                    .is_none()
                    .then(|| {
                        super::AppKeychain::run(cx, move |keys| {
                            if keys.get(&account)?.as_deref() == Some(token.secret()) {
                                keys.delete(&account)?;
                            }
                            Ok(())
                        })
                    })
            });
            if let Some(cleanup) = cleanup {
                cleanup.await.map_err(AddError::Keychain)?;
            }
        }
        Err(AddError::Duplicate)
    }
}
