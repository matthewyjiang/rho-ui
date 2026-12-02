//! The fake daemon's browser: each session's, as a test scripts it with
//! [`FakeDaemon::set_browser`] or the prompt "browse" opens it, and the
//! watches of its tabs.
//!
//! A watch answers as rho's does: an unknown session is `SessionNotFound`,
//! and a tab its running browser doesn't list is `InvalidParams`, as a
//! watch never starts the browser. It sends its first frame at once, as
//! Chrome's screencast does, and one more for each
//! [`FakeDaemon::draw_browser`], never more than
//! [`BrowserWatchParams::FRAMES_IN_FLIGHT`] ahead of the client's acks.
//! Every frame is [`PAGE`], a 1280×800 JPEG of a made-up docs page, the
//! viewport's size. A watch ends with `rho/browser/unwatch`, when its tab
//! leaves the session's tabs, and when the browser stops running.

use base64::Engine as _;
use rho_protocol::{
    browser_frames, BrowserFrameAckParams, BrowserFrameAckResponse, BrowserFrameParams,
    BrowserFrameSender, BrowserFrames, BrowserState, BrowserUnwatchParams, BrowserUnwatchResponse,
    BrowserViewport, BrowserWatchId, BrowserWatchParams, BrowserWatchResponse, ErrorCode, RpcError,
    SessionBrowser, SessionEvent,
};

use super::{FakeDaemon, State, UiSessionId};

/// What every frame shows: a page of the made-up Acme Widgets docs, as the
/// headless shell draws it at the viewport's size, JPEG at quality 60.
const PAGE: &[u8] = include_bytes!("browser_page.jpg");

/// Every tab's viewport, rho's (decision 7 of its browser design), which
/// [`PAGE`] is drawn at.
const VIEWPORT: (u32, u32) = (1280, 800);

/// The fake's watches, and what clients asked of them.
#[derive(Debug, Default)]
pub(super) struct FakeBrowsers {
    watches: Vec<FakeWatch>,
    /// How many watches it has started, for their IDs.
    started: u64,
}

#[derive(Debug)]
struct FakeWatch {
    id: BrowserWatchId,
    session: String,
    params: BrowserWatchParams,
    /// Gone once the watch ended: its frames stop.
    frames: Option<BrowserFrameSender>,
    sent: u64,
    acked: u64,
}

impl FakeWatch {
    /// Sends the next frame, if the client's acks leave room for it.
    fn draw(&mut self) -> bool {
        let Some(frames) = &self.frames else {
            return false;
        };
        let ahead = usize::try_from(self.sent - self.acked).unwrap_or(usize::MAX);
        if ahead >= BrowserWatchParams::FRAMES_IN_FLIGHT {
            return false;
        }
        let frame = BrowserFrameParams::new(
            self.id.clone(),
            self.sent + 1,
            "image/jpeg",
            base64::engine::general_purpose::STANDARD.encode(PAGE),
            VIEWPORT.0,
            VIEWPORT.1,
            super::unix_now() * 1000,
        );
        let sent = frames.send(frame).is_ok();
        self.sent += u64::from(sent);
        sent
    }
}

/// A watch as the fake saw it, for a test to check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenWatch {
    /// The tab it watched.
    pub tab: String,
    /// The widest frame its client draws, in pixels.
    pub max_width: u32,
    /// The tallest frame its client draws, in pixels.
    pub max_height: u32,
    /// How many frames it sent.
    pub sent: u64,
    /// The last frame the client acked, or 0.
    pub acked: u64,
    /// Whether it still runs.
    pub open: bool,
}

impl State {
    fn watch(&mut self, id: &BrowserWatchId) -> Result<&mut FakeWatch, RpcError> {
        self.browsers
            .watches
            .iter_mut()
            .find(|watch| watch.id == *id)
            .ok_or_else(|| RpcError::new(ErrorCode::InvalidParams, format!("no watch {id}")))
    }

    /// `rho/browser/watch`.
    pub(super) fn watch_browser(
        &mut self,
        params: BrowserWatchParams,
    ) -> Result<(BrowserWatchResponse, BrowserFrames), RpcError> {
        if params.max_width == 0 || params.max_height == 0 {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "max_width and max_height must be positive",
            ));
        }
        let session = params.session.as_str().to_owned();
        let browser = self.session(&params.session)?.browser.as_ref();
        let running = browser.filter(|browser| browser.state == BrowserState::Running);
        if !running.is_some_and(|browser| browser.tabs.iter().any(|tab| tab.tab == params.tab)) {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                format!("no tab {} in a running browser", params.tab),
            ));
        }
        self.browsers.started += 1;
        let id = BrowserWatchId::new(format!("watch-{}", self.browsers.started));
        let (sender, frames) = browser_frames();
        let mut watch = FakeWatch {
            id: id.clone(),
            session,
            params,
            frames: Some(sender),
            sent: 0,
            acked: 0,
        };
        watch.draw();
        self.browsers.watches.push(watch);
        let viewport = BrowserViewport::new(VIEWPORT.0, VIEWPORT.1);
        Ok((BrowserWatchResponse::new(id, viewport), frames))
    }

    /// `rho/browser/frame_ack`.
    pub(super) fn ack_browser_frame(
        &mut self,
        params: &BrowserFrameAckParams,
    ) -> Result<BrowserFrameAckResponse, RpcError> {
        let watch = self.watch(&params.watch)?;
        watch.acked = watch.acked.max(params.seq);
        Ok(BrowserFrameAckResponse::default())
    }

    /// `rho/browser/unwatch`.
    pub(super) fn unwatch_browser(
        &mut self,
        params: &BrowserUnwatchParams,
    ) -> BrowserUnwatchResponse {
        if let Ok(watch) = self.watch(&params.watch) {
            watch.frames = None;
        }
        BrowserUnwatchResponse::default()
    }
}

impl FakeDaemon {
    /// Gives session `id` the browser `browser`, as the daemon reports a
    /// change to its followers. Watches of a tab it no longer lists end, as
    /// do all of the session's once it stops running.
    ///
    /// # Panics
    ///
    /// If the fake daemon has no session `id`.
    pub fn set_browser(&self, id: &UiSessionId, browser: SessionBrowser) {
        let mut state = self.service.lock();
        for watch in &mut state.browsers.watches {
            let listed = browser.state == BrowserState::Running
                && browser.tabs.iter().any(|tab| tab.tab == watch.params.tab);
            if watch.session == id.as_str() && !listed {
                watch.frames = None;
            }
        }
        state.session_mut(id).show_browser(browser);
    }

    /// Has tab `tab` of session `id` draw a frame, sent to each of its
    /// watches the client's acks leave room for. Returns how many got it.
    pub fn draw_browser(&self, id: &UiSessionId, tab: &str) -> usize {
        let mut state = self.service.lock();
        state
            .browsers
            .watches
            .iter_mut()
            .filter(|watch| watch.session == id.as_str() && watch.params.tab == tab)
            .map(FakeWatch::draw)
            .filter(|&sent| sent)
            .count()
    }

    /// Every watch clients started, in order.
    pub fn browser_watches(&self) -> Vec<SeenWatch> {
        let state = self.service.lock();
        state
            .browsers
            .watches
            .iter()
            .map(|watch| SeenWatch {
                tab: watch.params.tab.clone(),
                max_width: watch.params.max_width,
                max_height: watch.params.max_height,
                sent: watch.sent,
                acked: watch.acked,
                open: watch.frames.is_some(),
            })
            .collect()
    }
}

impl super::FakeSession {
    /// Reports `browser` to the session's followers, and keeps it for the
    /// next attach's replay.
    pub(super) fn show_browser(&mut self, browser: SessionBrowser) {
        self.publish(SessionEvent::Browser {
            browser: Box::new(browser.clone()),
        });
        self.browser = Some(browser);
    }
}

/// The prompt "browse"'s call, `id`: a `navigate` that starts the browser
/// and opens [`BROWSE_URL`] in its first tab.
pub(super) fn browse(session: &mut super::FakeSession, id: &str) {
    use rho_protocol::{
        display::{ToolFamily, ToolHeader},
        BrowserDriver, BrowserTab, ToolCallId, ToolContent, ToolKind, ToolStatus,
    };
    let starting = SessionBrowser::new(
        BrowserState::Starting,
        Vec::new(),
        None,
        BrowserDriver::Agent,
    );
    session.show_browser(starting);
    let tab = BrowserTab::new("tab-1", BROWSE_TITLE, BROWSE_URL, false);
    let running = SessionBrowser::new(
        BrowserState::Running,
        vec![tab],
        Some("tab-1".to_owned()),
        BrowserDriver::Agent,
    );
    session.show_browser(running);
    let header = ToolHeader::call("navigate", Some(BROWSE_URL.to_owned()));
    session.tool(
        &ToolCallId::new(id),
        ("navigate", ToolKind::Fetch),
        ToolStatus::Completed,
        vec![
            super::text(&format!("Opened {BROWSE_URL}: {BROWSE_TITLE}")),
            ToolContent::Browser {
                tab: "tab-1".to_owned(),
            },
        ],
        super::card(ToolStatus::Completed, ToolFamily::Web, header),
    );
}

/// The page the prompt "browse" opens.
pub const BROWSE_URL: &str = "https://widgets.acme.test/docs";
/// The title of [`BROWSE_URL`].
pub const BROWSE_TITLE: &str = "Introduction · Acme Widgets";
