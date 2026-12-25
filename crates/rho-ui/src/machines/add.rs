//! One writer for new machines, whether from Connect or a linked machine.
//! Serializing keychain calls alone leaves a gap: another addition can take
//! the same account before its owner appears in settings.

use std::rc::Rc;

use futures::{channel::oneshot, lock::Mutex};
use gpui_kit::{App, AsyncApp, Global, Task};
use rho_ui_core::{DaemonId, KeyThere, KeychainError};

use super::{
    held::{end_unused, release},
    tell_key_stays,
    token::{self, NewKey},
    KnownDaemons, MachineId, MachineWork, Reach, RemoteMachine, Unused,
};
use crate::settings::{update, Settings};

#[derive(Default)]
struct Writer(Rc<Mutex<()>>);
impl Global for Writer {}

pub(crate) enum AddError {
    /// The machine is on the list; what became of the key its code got.
    Duplicate(KeyThere),
    Keychain(KeychainError),
}

pub(crate) struct Verified {
    pub machine: RemoteMachine,
    pub key: Option<NewKey>,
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
        let work = MachineWork::begin(cx);
        let (mut unused, machine) = (self.key.clone(), self.machine.clone());
        cx.spawn(async move |cx| {
            let guard = writer.lock().await;
            let committed = self.commit(cx).await;
            // Ending the key waits on the machine; other additions don't.
            drop(guard);
            let mut end = async |cx: &mut AsyncApp| match unused.take() {
                Some(key) => end_unused(key, &machine.reach, cx).await,
                None => KeyThere::Gone,
            };
            let result = match committed {
                Ok(Some(id)) => Ok(id),
                Ok(None) => Err(AddError::Duplicate(end(cx).await)),
                Err(why) => Err(AddError::Keychain(why)),
            };
            if let (Ok(id), Some(list)) = (&result, join) {
                cx.update(|cx| list.update(cx, |machines, cx| machines.start_join(id, cx)));
            }
            // Nobody is there to hear it, or to try the key again.
            let there = match send.send(result) {
                Err(Err(AddError::Keychain(_))) => end(cx).await,
                Err(Err(AddError::Duplicate(there))) => there,
                Ok(()) | Err(Ok(_)) => KeyThere::Gone,
            };
            if there == KeyThere::Stays {
                let label = machine.shown_label();
                cx.update(|cx| tell_key_stays(Unused::Other, &label, cx));
            }
            drop(work);
        })
        .detach();
        cx.spawn(async move |_| {
            receive
                .await
                .expect("the machine writer completes before the app closes")
        })
    }

    /// Keeps the key, then lists the machine: as `None` if it is on the list,
    /// and the key has no use.
    async fn commit(mut self, cx: &mut AsyncApp) -> Result<Option<MachineId>, KeychainError> {
        let id = self.machine.id();
        // Only a bridge's machine has a key.
        let kept = match (self.key.take(), &self.machine.reach) {
            (Some(key), Reach::Bridge { address, .. }) => Some((key.token, address.clone())),
            _ => None,
        };
        if let Some((token, address)) = &kept {
            let keep = cx.update(|cx| {
                self.available(cx)
                    .then(|| token::keep(&id, address, token.secret().to_owned(), cx))
            });
            let Some(keep) = keep else {
                return Ok(None);
            };
            keep.await?;
        }
        Ok(cx.update(|cx| {
            // An existing machine's first hello can reveal a duplicate while
            // the keychain is open.
            if self.available(cx) {
                if let Some((token, _)) = &kept {
                    release(token, cx);
                }
                update(cx, |settings| settings.machines.push(self.machine));
                KnownDaemons::set(&id, self.daemon.as_ref(), cx);
                return Some(id);
            }
            if let Some((_, address)) = &kept {
                token::discard(&id, address, cx);
            }
            None
        }))
    }
}
