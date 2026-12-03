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
//!
//! A person drives as with rho: `rho/browser/control` hands the browser to
//! them or back, and input, navigate and tab calls are `NotDriver` while
//! the agent drives. The fake keeps each call ([`FakeDaemon::browser_calls`]);
//! navigate and tab calls change its tabs as rho's would, and a URL with
//! "refused" in it is refused, as one the `navigate` tool refuses.

use base64::Engine as _;
use rho_protocol::{
    browser_frames, BrowserControlDriver, BrowserDestination, BrowserDriver, BrowserElement,
    BrowserFrameAckParams, BrowserFrameAckResponse, BrowserFrameParams, BrowserFrameSender,
    BrowserFrames, BrowserInput, BrowserState, BrowserTab, BrowserTabAction, BrowserUnwatchParams,
    BrowserUnwatchResponse, BrowserViewport, BrowserWatchId, BrowserWatchParams,
    BrowserWatchResponse, ErrorCode, RpcError, SessionBrowser, SessionEvent, SessionId,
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
    /// A person's calls, in the order they came.
    calls: Vec<BrowserCall>,
    /// How many watches it has started, for their IDs.
    started: u64,
    /// Whether the daemon was built without a browser, so its hello names
    /// no [`rho_protocol::DaemonFeature::Browser`].
    pub(super) none: bool,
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

/// A person's call to a session's browser, as the fake got it.
#[derive(Clone, Debug, PartialEq)]
pub enum BrowserCall {
    /// `rho/browser/control`.
    Control(BrowserControlDriver),
    /// `rho/browser/input` to a tab.
    Input(String, BrowserInput),
    /// `rho/browser/navigate` of a tab.
    Navigate(String, BrowserDestination),
    /// `rho/browser/tab`.
    Tab(BrowserTabAction),
    /// `rho/browser/close`.
    Close,
}

impl BrowserCall {
    /// Whether rho refuses the call while the agent drives: taking over
    /// and closing the browser are anyone's.
    fn needs_driver(&self) -> bool {
        !matches!(self, Self::Control(_) | Self::Close)
    }
}

/// The session's tab limit, rho's.
const TAB_LIMIT: usize = 10;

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

    /// Keeps a person's `call` to session `session`'s browser, and hands
    /// its running browser to `change`, which may refuse the call; the
    /// browser it leaves is reported.
    pub(super) fn drive_browser<T>(
        &mut self,
        session: &SessionId,
        call: BrowserCall,
        change: impl FnOnce(&mut SessionBrowser) -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        let driving = call.needs_driver();
        // rho hands over a browser that unloaded or crashed too.
        let any_state = matches!(call, BrowserCall::Control(_));
        self.browsers.calls.push(call);
        let mut browser = self
            .session(session)?
            .browser
            .clone()
            .filter(|browser| any_state || browser.state == BrowserState::Running)
            .ok_or_else(|| {
                RpcError::new(
                    ErrorCode::InvalidParams,
                    format!("session {session}'s browser tools are not running"),
                )
            })?;
        if driving && browser.driver != BrowserDriver::User {
            return Err(RpcError::new(
                ErrorCode::NotDriver,
                format!("the agent drives session {session}'s browser"),
            ));
        }
        let answer = change(&mut browser)?;
        self.show_browser(session.as_str(), browser);
        Ok(answer)
    }

    /// Whether session `session`'s browser runs.
    pub(super) fn browser_runs(&mut self, session: &SessionId) -> Result<bool, RpcError> {
        let browser = self.session(session)?.browser.as_ref();
        Ok(browser.is_some_and(|browser| browser.state == BrowserState::Running))
    }

    /// Shows session `session`'s browser `state`, with no tabs and its
    /// driver unchanged, as rho's start for a person's take-over does
    /// before it hands the browser over.
    pub(super) fn start_browser(
        &mut self,
        session: &SessionId,
        state: BrowserState,
    ) -> Result<(), RpcError> {
        let browser = self.session(session)?.browser.as_ref();
        let driver = browser.map_or(BrowserDriver::Agent, |browser| browser.driver);
        let started = SessionBrowser::new(state, Vec::new(), None, driver);
        self.show_browser(session.as_str(), started);
        Ok(())
    }

    /// Gives session `id` the browser `browser`, as the daemon reports a
    /// change to its followers. Watches of a tab it no longer lists end, as
    /// do all of the session's once it stops running.
    fn show_browser(&mut self, id: &str, browser: SessionBrowser) {
        for watch in &mut self.browsers.watches {
            let listed = browser.state == BrowserState::Running
                && browser.tabs.iter().any(|tab| tab.tab == watch.params.tab);
            if watch.session == id && !listed {
                watch.frames = None;
            }
        }
        if let Some(session) = self.sessions.get_mut(id) {
            session.show_browser(browser);
        }
    }
}

/// Has `browser` load `to` in tab `tab`, as a person's navigate does.
pub(super) fn navigate(
    browser: &mut SessionBrowser,
    tab: &str,
    to: &BrowserDestination,
) -> Result<(), RpcError> {
    let shown = browser
        .tabs
        .iter_mut()
        .find(|shown| shown.tab == tab)
        .ok_or_else(|| RpcError::new(ErrorCode::InvalidParams, format!("no tab {tab}")))?;
    if let BrowserDestination::Url { url } = to {
        if url.contains("refused") {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                format!("{url} is not a URL the browser may open"),
            ));
        }
        let url = if url.contains("://") {
            url.clone()
        } else {
            format!("https://{url}")
        };
        shown.title.clone_from(&url);
        shown.url = url;
    }
    Ok(())
}

/// Has `browser` open, close or switch to a tab, as a person's tab call
/// does; the tab it opened.
pub(super) fn tab(
    browser: &mut SessionBrowser,
    action: &BrowserTabAction,
) -> Result<Option<String>, RpcError> {
    let listed = |browser: &SessionBrowser, tab: &str| browser.tabs.iter().any(|t| t.tab == tab);
    let no_tab = |tab: &str| RpcError::new(ErrorCode::InvalidParams, format!("no tab {tab}"));
    match action {
        BrowserTabAction::New => {
            if browser.tabs.len() == TAB_LIMIT {
                return Err(RpcError::new(
                    ErrorCode::InvalidParams,
                    format!("the session has its limit of {TAB_LIMIT} tabs open"),
                ));
            }
            // Fewer than the limit are open, so one of these is free.
            let id = (1..=TAB_LIMIT)
                .map(|n| format!("tab-{n}"))
                .find(|id| !listed(browser, id))
                .unwrap_or_default();
            browser
                .tabs
                .push(BrowserTab::new(id.clone(), "New tab", "about:blank", false));
            browser.current = Some(id.clone());
            Ok(Some(id))
        }
        BrowserTabAction::Close { tab } => {
            if !listed(browser, tab) {
                return Err(no_tab(tab));
            }
            browser.tabs.retain(|t| t.tab != *tab);
            if browser.current.as_deref() == Some(tab.as_str()) {
                browser.current = browser.tabs.last().map(|t| t.tab.clone());
            }
            Ok(None)
        }
        BrowserTabAction::Activate { tab } => {
            if !listed(browser, tab) {
                return Err(no_tab(tab));
            }
            browser.current = Some(tab.clone());
            Ok(None)
        }
        _ => Err(RpcError::new(
            ErrorCode::InvalidParams,
            "an unknown tab action",
        )),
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
        state.session_mut(id);
        state.show_browser(id.as_str(), browser);
    }

    /// Has the daemon's next hellos name no browser, as a rho before 3.10,
    /// or one built without the browser feature, does.
    pub fn without_browser(&self) {
        self.service.lock().browsers.none = true;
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

    /// Has session `id`'s agent call browser tool `tool` with `input`, as
    /// call `call`, in a turn of its own unless one runs: running, which a
    /// call waits as while a person drives the browser, or `finished` in a
    /// tab, with the element it acted on by ref, if it did.
    ///
    /// # Panics
    ///
    /// If the fake daemon has no session `id`.
    pub fn call_browser(
        &self,
        id: &UiSessionId,
        call: &str,
        tool: &str,
        input: &serde_json::Value,
        finished: Option<(&str, Option<BrowserElement>)>,
    ) {
        let mut state = self.service.lock();
        let turn = state.next_turn();
        let session = state.session_mut(id);
        if session.turn.is_none() {
            session.begin_own_turn(turn);
        }
        session.browser_call(call, tool, input, finished);
    }

    /// A person's browser calls, in the order they came.
    pub fn browser_calls(&self) -> Vec<BrowserCall> {
        self.service.lock().browsers.calls.clone()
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
    /// Publishes call `call` of browser tool `tool` with `input`, as rho
    /// does: its card is of the browser family, its header the bare tool
    /// name, and once `finished`
    /// in a tab its content names the tab, then the element it acted on by
    /// ref, if it did.
    pub(super) fn browser_call(
        &mut self,
        call: &str,
        tool: &str,
        input: &serde_json::Value,
        finished: Option<(&str, Option<BrowserElement>)>,
    ) {
        use rho_protocol::{
            display::{ToolFamily, ToolHeader},
            ToolCallId, ToolCallUpdate, ToolContent, ToolKind, ToolStatus,
        };
        let (status, content) = match finished {
            None => (ToolStatus::InProgress, None),
            Some((tab, element)) => {
                let mut content = vec![
                    super::text(&format!("{tool} done")),
                    ToolContent::Browser {
                        tab: tab.to_owned(),
                    },
                ];
                content.extend(element.map(ToolContent::BrowserElement));
                (ToolStatus::Completed, Some(content))
            }
        };
        let card = super::card(status, ToolFamily::Browser, ToolHeader::call(tool, None));
        self.publish(SessionEvent::tool_call(ToolCallUpdate {
            id: ToolCallId::new(call),
            title: Some(tool.to_owned()),
            kind: Some(ToolKind::Fetch),
            status: Some(status),
            raw_input: Some(input.clone()),
            content,
            locations: None,
            display: Some(card.into()),
        }));
    }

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
/// and opens [`BROWSE_URL`] in its first tab, as rho's does: the call runs,
/// the browser starts and runs, then the call finishes in the tab.
pub(super) fn browse(session: &mut super::FakeSession, id: &str) {
    let input = serde_json::json!({ "url": BROWSE_URL });
    session.browser_call(id, "navigate", &input, None);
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
    session.browser_call(id, "navigate", &input, Some(("tab-1", None)));
}

/// The page the prompt "browse" opens.
pub const BROWSE_URL: &str = "https://widgets.acme.test/docs";
/// The title of [`BROWSE_URL`].
pub const BROWSE_TITLE: &str = "Introduction · Acme Widgets";
