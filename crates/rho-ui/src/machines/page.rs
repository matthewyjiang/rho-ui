//! A page's linked machines: its `rho-ui serve` keeps their keys, reaches
//! them, and alone lists, moves and removes them
//! ([`rho_ui_core::server::wire::LINKED`]). The page asks it to, and shows
//! what the server's settings then say.

use futures::{channel::oneshot, future::select};
use gpui_kit::{App, Global, Task};
use rho_ui_core::{
    server::{
        wire::{LinkedAsk, LinkedDone, LinkedProblem},
        LinkedError,
    },
    BridgePaste, DaemonTarget, KeyThere, ServerTarget, CONNECT_TIMEOUT,
};

use super::{tell_key_stays, RemoteMachine, Unused};
use crate::settings::Settings;

/// The server of the page this is. The desktop app has none.
pub(crate) struct PageServer(ServerTarget);

impl Global for PageServer {}

impl PageServer {
    /// Notes the server `daemon` is reached through, if one is.
    pub(crate) fn note(daemon: &DaemonTarget, cx: &mut App) {
        if let DaemonTarget::Server(server) = daemon {
            cx.set_global(Self(server.clone()));
        }
    }

    /// Has the page's server do `ask`; `None` on the desktop. Dropping the
    /// task doesn't take back what was asked: the page still says if a key
    /// stays valid on a machine for it.
    pub(crate) fn ask(ask: LinkedAsk, cx: &App) -> Option<Task<Result<LinkedDone, LinkedError>>> {
        let Self(server) = cx.try_global::<Self>()?;
        let server = server.clone();
        let (send, receive) = oneshot::channel();
        cx.spawn(async move |cx| {
            let answer = server.ask_linked(ask.clone()).await;
            if let Err(unheard) = send.send(answer) {
                cx.update(|cx| tell_unheard(&ask, &unheard, cx));
            }
        })
        .detach();
        Some(cx.spawn(async move |_| receive.await.expect("every ask has an answer")))
    }

    /// Waits until the settings are as `says`, which the server just made
    /// them, but no longer than for a connection: another app may have
    /// changed them again by then.
    pub(crate) fn heard(says: impl Fn(&Settings) -> bool + 'static, cx: &mut App) -> Task<()> {
        if says(cx.global::<Settings>()) {
            return Task::ready(());
        }
        let (tell, heard) = oneshot::channel();
        let mut tell = Some(tell);
        let changes = cx.observe_global::<Settings>(move |cx| {
            if says(cx.global::<Settings>()) {
                if let Some(tell) = tell.take() {
                    let _ = tell.send(());
                }
            }
        });
        let limit = cx.background_executor().timer(CONNECT_TIMEOUT);
        cx.spawn(async move |_| {
            select(heard, std::pin::pin!(limit)).await;
            drop(changes);
        })
    }
}

/// Says if a key stays valid on a machine, by the `answer` to `ask`, which
/// no view took.
fn tell_unheard(ask: &LinkedAsk, answer: &Result<LinkedDone, LinkedError>, cx: &mut App) {
    let (key, there) = match answer {
        Ok(done) => (Unused::Replaced, done.old_key),
        Err(LinkedError::Problem(
            LinkedProblem::Duplicate(there)
            | LinkedProblem::OtherMachine(there)
            | LinkedProblem::Removed(there),
        )) => (Unused::Other, *there),
        Err(_) => return,
    };
    let label = match (key, ask) {
        (Unused::Replaced, LinkedAsk::Renew { id, .. }) => {
            let machine = cx.global::<Settings>().machine(id.as_str());
            machine.map(RemoteMachine::shown_label)
        }
        (Unused::Other, LinkedAsk::Add { pairing, .. } | LinkedAsk::Renew { pairing, .. }) => {
            match BridgePaste::read_device(pairing) {
                Ok(BridgePaste::Code { address, name, .. }) if name.is_empty() => {
                    Some(address.host())
                }
                Ok(BridgePaste::Code { name, .. }) => Some(name),
                _ => None,
            }
        }
        _ => None,
    };
    if let Some(label) = label.filter(|_| there == KeyThere::Stays) {
        tell_key_stays(key, &label, cx);
    }
}
