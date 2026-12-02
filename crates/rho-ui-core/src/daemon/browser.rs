//! Watching a tab of a session's browser (`rho/browser/watch`): the daemon
//! answers with the watch and its viewport, then sends the tab's frames as
//! `rho/browser/frame` notifications, at most
//! [`BrowserWatchParams::FRAMES_IN_FLIGHT`] ahead of the client's acks.
//! [`DaemonEvents::recv`](super::DaemonEvents::recv) hands each frame to the
//! [`BrowserWatch`] it belongs to through [`SharedRoutes`], so frames never
//! reach the app's event loop.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use futures::{
    channel::{mpsc, oneshot},
    StreamExt as _,
};
use rho_protocol::{
    methods, BrowserFrameAckParams, BrowserFrameParams, BrowserUnwatchParams, BrowserViewport,
    BrowserWatchId, BrowserWatchParams, ErrorCode,
};

use super::{Daemon, DaemonError, SessionId};
use crate::exec;

/// Frames that arrive before their watch's answer is read: the daemon
/// sends the answer first, but the event stream may be read before the
/// request's caller resumes. Its first [`BrowserWatchParams::FRAMES_IN_FLIGHT`]
/// frames, for the new watch and for the one it replaces while their
/// streams overlap; older ones, as a watch's that ended, go first.
const EARLY_FRAMES: usize = 2 * BrowserWatchParams::FRAMES_IN_FLIGHT;

/// Where each watch's frames go, shared by a connection's [`Daemon`] and
/// its event stream.
#[derive(Debug, Default, Clone)]
pub(crate) struct SharedRoutes(Arc<Mutex<FrameRoutes>>);

#[derive(Debug, Default)]
struct FrameRoutes {
    watches: HashMap<BrowserWatchId, mpsc::UnboundedSender<BrowserFrameParams>>,
    /// Frames of watches not yet routed, oldest first.
    early: VecDeque<BrowserFrameParams>,
}

impl SharedRoutes {
    fn lock(&self) -> MutexGuard<'_, FrameRoutes> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hands `frame` to its watch, or keeps it for a watch whose answer
    /// hasn't been read yet.
    pub(crate) fn route(&self, frame: BrowserFrameParams) {
        let mut routes = self.lock();
        if let Some(watch) = routes.watches.get(&frame.watch) {
            // A watch whose receiver went is unwatched, or soon will be.
            let _ = watch.unbounded_send(frame);
            return;
        }
        if routes.early.len() == EARLY_FRAMES {
            routes.early.pop_front();
        }
        routes.early.push_back(frame);
    }

    /// Ends every watch's frames, as the connection has.
    pub(crate) fn close(&self) {
        let mut routes = self.lock();
        routes.watches.clear();
        routes.early.clear();
    }

    /// Routes `watch`'s frames, those that came early first.
    fn register(&self, watch: &BrowserWatchId) -> mpsc::UnboundedReceiver<BrowserFrameParams> {
        let (sender, frames) = mpsc::unbounded();
        let mut routes = self.lock();
        let (early, later) = routes
            .early
            .drain(..)
            .partition::<Vec<_>, _>(|frame| frame.watch == *watch);
        routes.early.extend(later);
        for frame in early {
            let _ = sender.unbounded_send(frame);
        }
        routes.watches.insert(watch.clone(), sender);
        frames
    }

    fn unregister(&self, watch: &BrowserWatchId) {
        self.lock().watches.remove(watch);
    }
}

/// One watch of a tab: its frames, newest last, until the tab closes, the
/// connection does, or this is dropped, which ends it on the daemon. A
/// running watch keeps the daemon's browser from unloading.
#[derive(Debug)]
pub struct BrowserWatch {
    id: BrowserWatchId,
    viewport: BrowserViewport,
    frames: mpsc::UnboundedReceiver<BrowserFrameParams>,
    daemon: Daemon,
}

impl BrowserWatch {
    /// The watch, which acks name.
    pub fn id(&self) -> &BrowserWatchId {
        &self.id
    }

    /// The tab's viewport in CSS pixels: every frame shows all of it.
    pub fn viewport(&self) -> BrowserViewport {
        self.viewport
    }

    /// The next frame, or `None` once the watch ended. The daemon sends
    /// no frame while the tab doesn't change, and none past
    /// [`BrowserWatchParams::FRAMES_IN_FLIGHT`] unacked ones: ack each once
    /// it is drawn ([`Daemon::ack_browser_frame`]).
    pub async fn next_frame(&mut self) -> Option<BrowserFrameParams> {
        self.frames.next().await
    }
}

impl Drop for BrowserWatch {
    fn drop(&mut self) {
        self.daemon.browser_frames.unregister(&self.id);
        let (daemon, params) = (
            self.daemon.clone(),
            BrowserUnwatchParams::new(self.id.clone()),
        );
        // Ending one that already ended succeeds; a connection that's gone
        // ended it anyway.
        exec::spawn_io(async move {
            let _ = daemon
                .client
                .request::<methods::BrowserUnwatch>(&params)
                .await;
        });
    }
}

impl Daemon {
    /// Watches tab `tab` of session `session`'s browser, with frames scaled
    /// to fit `max_width` by `max_height` device pixels, neither 0. A watch
    /// never starts the browser: watch only a tab the session's latest
    /// [`crate::Session::browser`] lists while it runs. Returns `None` from
    /// a daemon that can't stream its browser (`MethodNotFound`). Dropping
    /// the future before it answers ends the watch the daemon makes.
    ///
    /// # Errors
    ///
    /// Fails if the session is unknown, the tab isn't one of its running
    /// browser's, or the connection is gone.
    pub async fn watch_browser(
        &self,
        session: &SessionId,
        tab: &str,
        max_width: u32,
        max_height: u32,
    ) -> Result<Option<BrowserWatch>, DaemonError> {
        let params = BrowserWatchParams::new(session.to_wire(), tab, max_width, max_height);
        let (answer, answered) = oneshot::channel();
        let daemon = self.clone();
        exec::spawn_io(async move {
            let watched = match daemon
                .client
                .request::<methods::BrowserWatch>(&params)
                .await
            {
                Ok(response) => Ok(Some(BrowserWatch {
                    frames: daemon.browser_frames.register(&response.watch),
                    id: response.watch,
                    viewport: response.viewport,
                    daemon,
                })),
                Err(error) if error.error_code() == Some(ErrorCode::MethodNotFound) => Ok(None),
                Err(error) => Err(error.into()),
            };
            // A caller that stopped waiting drops the watch, which ends it.
            let _ = answer.send(watched);
        });
        answered.await.map_err(|_| DaemonError::Closed)?
    }

    /// Tells the daemon frame `seq` of `watch` is drawn, and the ones
    /// before it, so it sends the next.
    ///
    /// # Errors
    ///
    /// Fails if the watch ended, which is harmless after an unwatch, or the
    /// connection is gone.
    pub async fn ack_browser_frame(
        &self,
        watch: &BrowserWatchId,
        seq: u64,
    ) -> Result<(), DaemonError> {
        let params = BrowserFrameAckParams::new(watch.clone(), seq);
        self.client
            .request::<methods::BrowserFrameAck>(&params)
            .await?;
        Ok(())
    }
}
