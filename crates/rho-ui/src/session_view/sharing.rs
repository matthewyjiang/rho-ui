//! A guest follows this exact attachment, never a lookup by session ID.

use gpui_kit::{AsyncApp, Context, WeakEntity};
use rho_ui_core::PromptKey;

use super::SessionView;
use crate::guest::{Access, Live, Rejected, Request, Snapshot};

impl SessionView {
    pub(crate) fn stop_sharing(&mut self, cx: &mut Context<'_, Self>) {
        if self.share.live.take().is_some() {
            cx.notify();
        }
    }

    fn share_ready(&self) -> bool {
        self.is_listed()
            && self.holds()
            && self.export_attachment().is_some()
            && !self.session.is_replaying()
    }

    pub(super) fn start_share(
        &self,
        origin: &str,
        access: Access,
        cx: &mut Context<'_, Self>,
    ) -> Result<Live, String> {
        if !self.share.known_origins {
            return Err("Update Rho and reopen the session to share it.".into());
        }
        if !self.share_ready() {
            return Err("Connect and load this session before sharing it.".into());
        }
        Live::start(origin, access, |mut requests| {
            cx.spawn(async move |this, cx| {
                while let Some(Request { prompt, reply }) = requests.recv().await {
                    if !reply.is_closed() {
                        let result = feed(&this, prompt, cx).await;
                        let _ = reply.send(result);
                    }
                }
                let _ = this.update(cx, |_, cx| cx.notify());
            })
        })
    }

    fn grant(&self) -> Result<&Live, Rejected> {
        self.share
            .live
            .as_ref()
            .filter(|live| live.active() && self.share_ready())
            .ok_or(Rejected::Closed)
    }
}

async fn feed(
    view: &WeakEntity<SessionView>,
    prompt: Option<String>,
    cx: &mut AsyncApp,
) -> Result<Snapshot, Rejected> {
    if let Some(text) = prompt {
        let (daemon, id) = view
            .update(cx, |view, _| {
                if view.grant()?.access() != Access::Prompt {
                    return Err(Rejected::Closed);
                }
                if view.is_busy()
                    || !view.session.inputs().is_empty()
                    || view.session.held().is_some()
                {
                    return Err(Rejected::Busy);
                }
                Ok((view.daemon.clone(), view.session.id().clone()))
            })
            .map_err(|_| Rejected::Closed)??;
        // The protocol submits on first poll, before yielding. Never use
        // composer dispatch, queue behind a turn or retry.
        let attributed = format!("Guest: {text}").into();
        daemon
            .prompt(&id, &attributed, &PromptKey::generate())
            .await
            .map_err(|error| match error {
                rho_ui_core::DaemonError::Busy(_) => Rejected::Busy,
                _ => Rejected::Unknown,
            })?;
    }
    view.update(cx, |view, _| {
        Ok(view.grant()?.snapshot(view.session.entries()))
    })
    .map_err(|_| Rejected::Closed)?
}
