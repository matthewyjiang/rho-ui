//! Fetching the tool output a remote daemon left out of the session's
//! events, as the steps that show it open ([`crate::work::deferred`]).

use gpui_kit::{Context, Window};
use rho_ui_core::{FetchedOutput, OutputError, OutputRef};

use super::{Loading, SessionView};
use crate::work::deferred::OutputFetch;

impl SessionView {
    /// Fetches the deferred items the open steps show that nobody asked
    /// for yet, one request each, in turn: an item can be megabytes, and
    /// the first to come shows sooner than if they all shared the link.
    /// Steps opened apart fetch apart. A new attach ends the run: it asks
    /// again for what was left.
    pub(super) fn fetch_outputs(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !matches!(self.loading, Loading::Ready) {
            return;
        }
        let wanted = self.transcript.start_fetches(self.session.entries());
        if wanted.is_empty() {
            return;
        }
        let (daemon, id) = (self.daemon.clone(), self.session.id().clone());
        let attach = self.attachments;
        cx.spawn_in(window, async move |this, cx| {
            for item in wanted {
                let fetched = daemon.tool_output(&id, &item).await;
                let current = this.update_in(cx, |this, _, cx| {
                    this.output_arrived(&item, attach, fetched, cx);
                    this.attachments == attach
                });
                if !current.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Puts `item`, asked for during attach `attach`, in the steps that
    /// show it, or says why it isn't there.
    fn output_arrived(
        &mut self,
        item: &OutputRef,
        attach: u64,
        fetched: Result<FetchedOutput, OutputError>,
        cx: &mut Context<'_, Self>,
    ) {
        // During a replay the rows draw what was shown before it; they
        // take the session's entries once it has caught up.
        let ready = matches!(self.loading, Loading::Ready);
        let fetch = match fetched {
            Ok(output) => {
                self.transcript.output_fetched(item);
                for ix in self.session.fill_output(item, output) {
                    if ready {
                        self.transcript.changed(self.session.entries(), ix, cx);
                    }
                }
                cx.notify();
                return;
            }
            // Since asked, the session attached anew, which asks again.
            Err(_) if !ready || attach != self.attachments => return,
            Err(OutputError::Gone) => OutputFetch::Gone,
            Err(OutputError::Daemon(_)) => OutputFetch::Failed,
        };
        let showing = self.session.showing(item);
        self.transcript.output_failed(item, fetch, &showing, cx);
        cx.notify();
    }

    /// A deferred item's Retry: fetches every failed one again.
    pub(super) fn retry_outputs(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.transcript.retry_outputs();
        self.fetch_outputs(window, cx);
        cx.notify();
    }
}
