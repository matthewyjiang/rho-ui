//! A page's linked machines: its `rho-ui serve` keeps their keys, reaches
//! them, and alone lists, moves and removes them
//! ([`rho_ui_core::server::wire::LINKED`]). The page asks it to, and shows
//! what the server's settings then say.

use futures::{channel::oneshot, future::select};
use gpui_kit::{App, Global, Task};
use rho_ui_core::{
    server::{wire::LinkedAsk, LinkedError},
    DaemonTarget, MachineId, ServerTarget, CONNECT_TIMEOUT,
};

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
    /// task doesn't take back what was asked.
    pub(crate) fn ask(ask: LinkedAsk, cx: &App) -> Option<Task<Result<MachineId, LinkedError>>> {
        let Self(server) = cx.try_global::<Self>()?;
        let server = server.clone();
        Some(cx.spawn(async move |_| server.ask_linked(ask).await))
    }

    /// Waits until the settings list machine `id`, which the server just
    /// added, but no longer than for a connection: another app may have
    /// removed it by then.
    pub(crate) fn listed(id: &MachineId, cx: &mut App) -> Task<()> {
        let lists =
            |id: &MachineId, cx: &App| cx.global::<Settings>().machine(id.as_str()).is_some();
        if lists(id, cx) {
            return Task::ready(());
        }
        let (tell, listed) = oneshot::channel();
        let (mut tell, id) = (Some(tell), id.clone());
        let changes = cx.observe_global::<Settings>(move |cx| {
            if lists(&id, cx) {
                if let Some(tell) = tell.take() {
                    let _ = tell.send(());
                }
            }
        });
        let limit = cx.background_executor().timer(CONNECT_TIMEOUT);
        cx.spawn(async move |_| {
            select(listed, std::pin::pin!(limit)).await;
            drop(changes);
        })
    }
}
