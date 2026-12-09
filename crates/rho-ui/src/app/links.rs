//! What one connected daemon says of the machines linked with it
//! (`rho/mesh/list`, rho 3.16 on), for whether each machine rho-ui can't
//! reach is asleep or unreachable ([`crate::machines::Presence`]). rho
//! pushes no change to it, so it is read as the daemon connects and every
//! [`LINKS_POLL`] after.

use std::time::Duration;

use gpui_kit::{Context, Task};
use rho_ui_core::{Daemon, DaemonError};

use super::RhoApp;
use crate::machines::MachineId;

/// How often a daemon's links are read again. A machine's state shows to
/// the minute ("Asleep since 01:12"), and the sidebar redraws its times
/// every 30 s (`sidebar::TICK`), so a fresher read would show nothing new.
pub(super) const LINKS_POLL: Duration = Duration::from_secs(30);

impl RhoApp {
    /// Reads `daemon`'s links for `machine` until the connection ends or
    /// the task is dropped. A daemon that doesn't link machines has none,
    /// which takes no request.
    pub(super) fn follow_links(
        machine: &MachineId,
        daemon: &Daemon,
        cx: &mut Context<'_, Self>,
    ) -> Task<()> {
        let (daemon, machine) = (daemon.clone(), machine.clone());
        cx.spawn(async move |this, cx| loop {
            match daemon.links().await {
                Ok(links) => {
                    let set = this.update(cx, |this, cx| {
                        this.machines.update(cx, |machines, cx| {
                            if machines.set_links(&machine, links) {
                                cx.notify();
                            }
                        });
                    });
                    if set.is_err() {
                        return;
                    }
                }
                // The event pump reports the connection's end.
                Err(DaemonError::Closed) => return,
                // The last word stands until a read answers.
                Err(_) => {}
            }
            cx.background_executor().timer(LINKS_POLL).await;
        })
    }
}
