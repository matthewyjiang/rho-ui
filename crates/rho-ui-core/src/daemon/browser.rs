//! Watching a tab of a session's browser (`rho/browser/watch`): the daemon
//! answers with the watch and its viewport, then sends the tab's frames as
//! `rho/browser/frame` notifications, at most
//! [`BrowserWatchParams::FRAMES_IN_FLIGHT`] ahead of the client's acks, and
//! while a person drives, the page's cursor under their pointer as
//! `rho/browser/cursor` ones. [`DaemonEvents::recv`](super::DaemonEvents::recv)
//! hands each to the [`BrowserWatch`] it belongs to through
//! [`SharedRoutes`], so neither reaches the app's event loop.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::Poll,
};

use futures::stream::FuturesUnordered;
use futures::{
    channel::{mpsc, oneshot},
    StreamExt as _,
};
use rho_protocol::{
    methods, BrowserCloseParams, BrowserControlDriver, BrowserControlParams, BrowserCursor,
    BrowserCursorParams, BrowserDestination, BrowserFrameAckParams, BrowserFrameParams,
    BrowserInput, BrowserInputParams, BrowserNavigateParams, BrowserTabAction, BrowserTabParams,
    BrowserUnwatchParams, BrowserViewport, BrowserViewportParams, BrowserWatchId,
    BrowserWatchParams, ErrorCode,
};

use super::{Daemon, DaemonError, SessionId};
use crate::exec;

/// Frames that arrive before their watch's answer is read: the daemon
/// sends the answer first, but the event stream may be read before the
/// request's caller resumes. Its first [`BrowserWatchParams::FRAMES_IN_FLIGHT`]
/// frames, for the new watch and for the one it replaces while their
/// streams overlap; older ones, as a watch's that ended, go first.
const EARLY_FRAMES: usize = 2 * BrowserWatchParams::FRAMES_IN_FLIGHT;

/// Cursors that arrive before their watch's answer is read, as a watch
/// that starts under the pointer sends one at once: the latest of the new
/// watch and of the one it replaces, as only the latest shows. Apart from
/// [`EARLY_FRAMES`], as acks don't pace cursors: a burst of them must not
/// push out a frame, which the watch waits on until it is acked.
const EARLY_CURSORS: usize = 2;

/// What a watch brings: a frame of its tab, or the page's cursor under
/// the pointer of the person driving.
#[derive(Debug)]
pub enum BrowserWatched {
    /// A frame to draw, then ack.
    Frame(BrowserFrameParams),
    /// The cursor to show over the frame.
    Cursor(BrowserCursor),
}

/// Where each watch's frames and cursors go, shared by a connection's [`Daemon`] and
/// its event stream.
#[derive(Debug, Default, Clone)]
pub(crate) struct SharedRoutes(Arc<Mutex<WatchRoutes>>);

#[derive(Debug, Default)]
struct WatchRoutes {
    watches: HashMap<BrowserWatchId, mpsc::UnboundedSender<BrowserWatched>>,
    /// Frames of watches not yet routed, oldest first.
    early_frames: VecDeque<BrowserFrameParams>,
    /// The latest cursor of each watch not yet routed, oldest first.
    early_cursors: VecDeque<BrowserCursorParams>,
}

impl SharedRoutes {
    fn lock(&self) -> MutexGuard<'_, WatchRoutes> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hands `frame` to its watch, or keeps it for a watch whose answer
    /// hasn't been read yet.
    pub(crate) fn route(&self, frame: BrowserFrameParams) {
        let mut routes = self.lock();
        if let Some(watch) = routes.watches.get(&frame.watch) {
            // A watch whose receiver went is unwatched, or soon will be.
            let _ = watch.unbounded_send(BrowserWatched::Frame(frame));
            return;
        }
        if routes.early_frames.len() == EARLY_FRAMES {
            routes.early_frames.pop_front();
        }
        routes.early_frames.push_back(frame);
    }

    /// Hands `cursor` to its watch, or keeps it for a watch whose answer
    /// hasn't been read yet.
    pub(crate) fn route_cursor(&self, cursor: BrowserCursorParams) {
        let mut routes = self.lock();
        if let Some(watch) = routes.watches.get(&cursor.watch) {
            let _ = watch.unbounded_send(BrowserWatched::Cursor(cursor.cursor));
            return;
        }
        let early = &mut routes.early_cursors;
        if let Some(latest) = early.iter_mut().find(|early| early.watch == cursor.watch) {
            *latest = cursor;
            return;
        }
        if routes.early_cursors.len() == EARLY_CURSORS {
            routes.early_cursors.pop_front();
        }
        routes.early_cursors.push_back(cursor);
    }

    /// Ends every watch, as the connection has.
    pub(crate) fn close(&self) {
        let mut routes = self.lock();
        routes.watches.clear();
        routes.early_frames.clear();
        routes.early_cursors.clear();
    }

    /// Routes `watch`'s frames and cursors, those that came early first.
    fn register(&self, watch: &BrowserWatchId) -> mpsc::UnboundedReceiver<BrowserWatched> {
        let (sender, watched) = mpsc::unbounded();
        let mut routes = self.lock();
        let (frames, later) = routes
            .early_frames
            .drain(..)
            .partition::<Vec<_>, _>(|frame| frame.watch == *watch);
        routes.early_frames.extend(later);
        let (cursors, later) = routes
            .early_cursors
            .drain(..)
            .partition::<Vec<_>, _>(|cursor| cursor.watch == *watch);
        routes.early_cursors.extend(later);
        let frames = frames.into_iter().map(BrowserWatched::Frame);
        let cursors = cursors
            .into_iter()
            .map(|cursor| BrowserWatched::Cursor(cursor.cursor));
        for early in frames.chain(cursors) {
            let _ = sender.unbounded_send(early);
        }
        routes.watches.insert(watch.clone(), sender);
        watched
    }

    fn unregister(&self, watch: &BrowserWatchId) {
        self.lock().watches.remove(watch);
    }
}

/// One watch of a tab: its frames and its cursors, each newest last, until the tab
/// closes, the connection does, or this is dropped, which ends it on the
/// daemon. A running watch keeps the daemon's browser from unloading.
#[derive(Debug)]
pub struct BrowserWatch {
    id: BrowserWatchId,
    viewport: BrowserViewport,
    watched: mpsc::UnboundedReceiver<BrowserWatched>,
    daemon: Daemon,
}

impl BrowserWatch {
    /// The watch, which acks name.
    pub fn id(&self) -> &BrowserWatchId {
        &self.id
    }

    /// The tab's viewport in CSS pixels as the watch started: a frame
    /// shows all of it, until a frame names another
    /// ([`BrowserFrameParams::viewport`]).
    pub fn viewport(&self) -> BrowserViewport {
        self.viewport
    }

    /// The next frame or cursor, or `None` once the watch ended. The
    /// daemon sends no frame while the tab doesn't change, and none past
    /// [`BrowserWatchParams::FRAMES_IN_FLIGHT`] unacked ones: ack each once
    /// it is drawn ([`Daemon::ack_browser_frame`]). It sends a cursor while
    /// a person drives, as it changes after their mouse input, and none
    /// from a rho that predates `rho/browser/cursor`: show the default
    /// cursor before the first, and while the agent drives, ignoring one
    /// that arrives then.
    pub async fn next(&mut self) -> Option<BrowserWatched> {
        self.watched.next().await
    }
}

impl Drop for BrowserWatch {
    fn drop(&mut self) {
        self.daemon.browser_watches.unregister(&self.id);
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
    /// [`crate::Session::browser`] lists while it runs, on a daemon that
    /// has a browser ([`crate::DaemonInfo::has_browser`]). Dropping the
    /// future before it answers ends the watch the daemon makes.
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
    ) -> Result<BrowserWatch, DaemonError> {
        let params = BrowserWatchParams::new(session.to_wire(), tab, max_width, max_height);
        let (answer, answered) = oneshot::channel();
        let daemon = self.clone();
        exec::spawn_io(async move {
            let watched = match daemon
                .client
                .request::<methods::BrowserWatch>(&params)
                .await
            {
                Ok(response) => Ok(BrowserWatch {
                    watched: daemon.browser_watches.register(&response.watch),
                    id: response.watch,
                    viewport: response.viewport,
                    daemon,
                }),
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

    /// Takes session `session`'s browser over from the agent, whose
    /// browser calls wait, for a person who views it at `viewport` CSS
    /// pixels, which its tabs then render at; without one they keep their
    /// size. The next [`crate::Session::browser`] shows the change. A
    /// person's control ends with this connection too.
    ///
    /// # Errors
    ///
    /// Fails if the session has no browser tools, its browser can't start,
    /// or the connection is gone. A take-over of a browser that isn't
    /// running starts it, and answers once it runs.
    pub async fn take_over_browser(
        &self,
        session: &SessionId,
        viewport: Option<BrowserViewport>,
    ) -> Result<(), DaemonError> {
        let mut params = BrowserControlParams::new(session.to_wire(), BrowserControlDriver::User);
        params.viewport = viewport;
        self.client
            .request::<methods::BrowserControl>(&params)
            .await?;
        Ok(())
    }

    /// Hands session `session`'s browser back to the agent, whose tabs go
    /// back to the daemon's own size.
    ///
    /// # Errors
    ///
    /// Fails if the session has no browser tools, or the connection is
    /// gone.
    pub async fn hand_back_browser(&self, session: &SessionId) -> Result<(), DaemonError> {
        let params = BrowserControlParams::new(session.to_wire(), BrowserControlDriver::Agent);
        self.client
            .request::<methods::BrowserControl>(&params)
            .await?;
        Ok(())
    }

    /// Renders session `session`'s tabs at `viewport`, the person's view
    /// of them in CSS pixels, while they drive, each side clamped to
    /// [`BrowserViewportParams::MIN`] and [`BrowserViewportParams::MAX`].
    /// Frames say when it took ([`BrowserFrameParams::viewport`]).
    ///
    /// # Errors
    ///
    /// Fails if the browser couldn't resize, or the connection is gone.
    pub async fn size_browser(
        &self,
        session: &SessionId,
        viewport: BrowserViewport,
    ) -> Result<BrowserSizing, DaemonError> {
        let params = BrowserViewportParams::new(session.to_wire(), viewport);
        match self
            .client
            .request::<methods::BrowserViewportMethod>(&params)
            .await
        {
            Ok(_) => Ok(BrowserSizing::Applied),
            Err(error) => match error.error_code() {
                Some(ErrorCode::NotDriver) => Ok(BrowserSizing::NotDriver),
                Some(ErrorCode::MethodNotFound) => Ok(BrowserSizing::Unsupported),
                _ => Err(error.into()),
            },
        }
    }

    /// Loads a URL in tab `tab`, as a person typed it, or goes back,
    /// forward or reloads; answered once the page starts loading. Only
    /// while a person drives.
    ///
    /// # Errors
    ///
    /// Fails with rho's reason for a URL it refuses, while the agent
    /// drives, or if the connection is gone.
    pub async fn navigate_browser(
        &self,
        session: &SessionId,
        tab: &str,
        to: BrowserDestination,
    ) -> Result<(), DaemonError> {
        let params = BrowserNavigateParams::new(session.to_wire(), tab, to);
        self.client
            .request::<methods::BrowserNavigate>(&params)
            .await?;
        Ok(())
    }

    /// Opens, closes or switches to a tab of session `session`'s browser;
    /// the tab a new one opened. Only while a person drives.
    ///
    /// # Errors
    ///
    /// Fails past the session's tab limit, for a tab it doesn't have, while
    /// the agent drives, or if the connection is gone.
    pub async fn browser_tab(
        &self,
        session: &SessionId,
        action: BrowserTabAction,
    ) -> Result<Option<String>, DaemonError> {
        let params = BrowserTabParams::new(session.to_wire(), action);
        let response = self
            .client
            .request::<methods::BrowserTabMethod>(&params)
            .await?;
        Ok(response.opened)
    }

    /// Closes session `session`'s browser, its tabs with it, whoever
    /// drives. The agent's next browser call opens a new one.
    ///
    /// # Errors
    ///
    /// Fails if the connection is gone.
    pub async fn close_browser(&self, session: &SessionId) -> Result<(), DaemonError> {
        let params = BrowserCloseParams::new(session.to_wire());
        self.client
            .request::<methods::BrowserClose>(&params)
            .await?;
        Ok(())
    }

    /// Where a person's input to tab `tab` of session `session`'s browser
    /// goes, in the order it is sent, without waiting for each answer, and
    /// why the daemon refused any of it.
    pub fn browser_inputs(
        &self,
        session: &SessionId,
        tab: &str,
    ) -> (BrowserInputs, BrowserRefusals) {
        let (inputs, mut queued) = mpsc::unbounded::<BrowserInput>();
        let (refusals, refused) = mpsc::unbounded();
        let (daemon, session, tab) = (self.clone(), session.to_wire(), tab.to_owned());
        exec::spawn_io(async move {
            let mut answers = FuturesUnordered::new();
            loop {
                futures::select_biased! {
                    input = queued.next() => {
                        let Some(input) = input else { break };
                        let params = BrowserInputParams::new(session.clone(), tab.clone(), input);
                        let client = Arc::clone(&daemon.client);
                        let mut answer = Box::pin(async move {
                            client.request::<methods::BrowserInputMethod>(&params).await
                        });
                        // rho-protocol's client queues a request's write on
                        // its first poll, as `Client::request` promises, so
                        // polling each once as it comes writes them in
                        // order: the daemon runs them in that order.
                        match futures::poll!(answer.as_mut()) {
                            Poll::Pending => answers.push(answer),
                            Poll::Ready(Err(error)) if error.error_code() != Some(ErrorCode::NotDriver) => {
                                let _ = refusals.unbounded_send(DaemonError::from(error));
                            }
                            Poll::Ready(_) => {}
                        }
                    }
                    answer = answers.select_next_some() => {
                        if let Err(error) = answer {
                            // While the agent drives, input is dropped: the
                            // panel catches up with the next browser event.
                            if error.error_code() != Some(ErrorCode::NotDriver) {
                                let _ = refusals.unbounded_send(DaemonError::from(error));
                            }
                        }
                    }
                }
            }
            // The last inputs' answers, before the task ends.
            while answers.next().await.is_some() {}
        });
        (BrowserInputs(inputs), BrowserRefusals(refused))
    }
}

/// What became of a person's size for their tabs ([`Daemon::size_browser`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserSizing {
    /// The tabs render at it, as clamped.
    Applied,
    /// The agent drives: its tabs keep the daemon's size.
    NotDriver,
    /// A rho before 3.11, whose tabs keep their size.
    Unsupported,
}

/// A person's input to one tab, sent in order ([`Daemon::browser_inputs`]).
/// Dropping it sends no more.
#[derive(Debug)]
pub struct BrowserInputs(mpsc::UnboundedSender<BrowserInput>);

impl BrowserInputs {
    /// Sends `input` after those sent before it.
    pub fn send(&self, input: BrowserInput) {
        let _ = self.0.unbounded_send(input);
    }
}

/// Why the daemon refused a person's input ([`Daemon::browser_inputs`]).
#[derive(Debug)]
pub struct BrowserRefusals(mpsc::UnboundedReceiver<DaemonError>);

impl BrowserRefusals {
    /// Why the daemon refused an input, as the browser failed, or `None`
    /// once the inputs are done. Input while the agent drives is dropped
    /// without one.
    pub async fn next_refusal(&mut self) -> Option<DaemonError> {
        self.0.next().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cursor that arrives before its watch's answer is read, as rho
    /// sends one when a watch starts under the person's pointer, reaches
    /// the watch once it is, the latest alone; another watch's stays out,
    /// and its later cursors can't push this one out.
    #[test]
    fn a_cursor_ahead_of_its_watch_waits_for_it() {
        let routes = SharedRoutes::default();
        let (watch, other) = (BrowserWatchId::new("w1"), BrowserWatchId::new("w2"));
        let early = |watch: &BrowserWatchId, cursor| {
            routes.route_cursor(BrowserCursorParams::new(watch.clone(), cursor));
        };
        early(&watch, BrowserCursor::Pointer);
        early(&watch, BrowserCursor::Text);
        for cursor in [
            BrowserCursor::Pointer,
            BrowserCursor::Grab,
            BrowserCursor::Copy,
        ] {
            early(&other, cursor);
        }
        let mut watched = routes.register(&watch);
        assert!(
            matches!(
                watched.try_recv(),
                Ok(BrowserWatched::Cursor(BrowserCursor::Text))
            ),
            "the latest early cursor"
        );
        assert!(watched.try_recv().is_err(), "and nothing else");
    }
}
