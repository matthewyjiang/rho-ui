//! A person driving the session's browser from the panel: taking it over
//! and handing it back, the tabs sized to the frame's box meanwhile, their
//! mouse, wheel, keys and input method on the
//! frame, and the toolbar's and tabs' calls. rho takes input only while a
//! person drives; everything here waits for the session's next browser
//! event to show what it did, as the daemon says, but a new tab and a
//! load, which show from the click.
//!
//! With the frame focused and the person driving, every key goes to the
//! page but Esc, which gives the keyboard back to rho-ui, and paste, which
//! types the user's clipboard: the headless browser's is its own. In a
//! page, the browser rho-ui runs in keeps a few of its own too
//! (`keys::browser_keeps`). Tab and
//! the app's Ctrl shortcuts off macOS are the page's (`main.rs` binds them
//! to nothing in the frame's key context).

use std::{future::Future, ops::Range, time::Duration};

use web_time::Instant;

use gpui_kit::{
    App, Bounds, Context, CursorStyle, EntityInputHandler, FocusHandle, KeyDownEvent, KeyUpEvent,
    Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollDelta, ScrollEvent, SharedString, Task, UTF16Selection, Window,
};
use rho_ui_core::{
    BrowserCursor, BrowserDestination, BrowserDriver, BrowserInput, BrowserInputs,
    BrowserKeyAction, BrowserModifiers, BrowserMouseAction, BrowserMouseButton, BrowserSizing,
    BrowserState, BrowserTab, BrowserTabAction, BrowserViewport, Daemon, DaemonError,
    SessionBrowser, SessionId,
};

use super::{keyboard::Typed, BrowserSurface};
use crate::{
    keys::{browser_keeps, browser_types, by_touch, loses_key_up, Panel},
    right_panel::followed,
};

/// The frame's key context, in which `main.rs` leaves the page the keys
/// the app binds elsewhere.
pub(crate) const KEY_CONTEXT: &str = "BrowserFrame";

/// How often the pointer's moves go to the page at most: the browser takes
/// a move about once a frame while the pointer keeps moving, its answers
/// 16.5 ms apart (chrome-headless-shell 158, rho 3.11), while a mouse
/// reports 125 moves a second and up, and a display may refresh at 120 Hz
/// or more. Moves sent faster than the page takes them only queue.
const MOVE_INTERVAL: Duration = Duration::from_micros(16_500);

/// How far one line of a wheel that turns by lines scrolls, in CSS pixels:
/// Chromium's own step for a wheel line (`kPixelsPerLineStep`).
const WHEEL_LINE: f64 = 40.;

/// What driving the browser keeps between frames.
pub(super) struct Driving {
    /// The frame's, which takes the keyboard while the person drives.
    pub(super) focus: FocusHandle,
    /// Where Esc on the frame leaves the keyboard: beside it, for Tab and
    /// Shift+Tab to go on from.
    pub(super) released: FocusHandle,
    /// Where the person's input goes.
    inputs: Option<Inputs>,
    /// What an input method is composing, shown nowhere: the page shows
    /// the text once committed.
    pub(super) marked: Option<String>,
    /// What a phone's on-screen keyboard typed, while the person has it
    /// shown for the page: `None` on any other device.
    pub(super) keyboard: Option<Typed>,
    /// The mouse buttons pressed on the frame and not yet released, which
    /// keep a drag going past the frame.
    held: Vec<BrowserMouseButton>,
    /// The keys whose key-down went to the page and not yet their key-up:
    /// one whose key-down a shortcut took sends no key-up either.
    keys_down: Vec<String>,
    /// Where the pointer last moved on the tab on screen, not yet sent:
    /// moves go at most once a [`MOVE_INTERVAL`], and before any other
    /// input.
    moved: Option<(String, BrowserInput)>,
    /// When the last move went, by the app's clock.
    move_sent: Option<Instant>,
    /// Why the daemon refused the person's last action, until the next, or
    /// until [`BrowserSurface::settle_refusals`].
    pub(super) refused: Option<SharedString>,
    /// The URL last entered into the address, or opened from a link and
    /// refused, until [`BrowserSurface::settle_refusals`].
    pub(super) entered: Option<Entered>,
    /// What the refusals above are about.
    seen: Option<Seen>,
    /// A URL the person typed with no tab to load it in, shown in the
    /// address while the browser starts for them and a new tab opens it.
    pub(super) opening: Option<String>,
    /// A tab the person opened that the browser doesn't list yet: it
    /// shows at once, with an empty page and address, as a local browser's
    /// does.
    pub(super) new_tab: Option<NewTab>,
    /// How many tabs the person opened, each [`NewTab`]'s ticket, so the
    /// answer for one never fills in another.
    opened_tabs: u64,
    /// The tab the person sent back, forward, reloading or to a URL: it
    /// shows loading from the click until the daemon answers.
    pub(super) loading: Option<String>,
    sizing: Sizing,
}

/// A URL that shows in the address in place of the page's own.
pub(super) enum Entered {
    /// The daemon hasn't answered yet.
    Asked(String),
    /// The daemon refused it, which `why` says under the address until the
    /// person edits or leaves it.
    Refused { url: String, why: SharedString },
}

impl Entered {
    pub(super) fn url(&self) -> &str {
        match self {
            Self::Asked(url) | Self::Refused { url, .. } => url,
        }
    }
}

/// Who drives, and the tab on screen with its address: a refusal is about
/// these, and goes once one changes.
#[derive(PartialEq)]
struct Seen {
    driver: BrowserDriver,
    page: Option<(String, String)>,
}

/// A tab the person opened, on its way.
pub(super) struct NewTab {
    /// Which of the person's new tabs it is.
    ticket: u64,
    /// The tabs the browser listed when the person opened it: one it lists
    /// before the daemon answers is the new tab, which the row shows once.
    before: Vec<String>,
    /// The tabs the browser listed since, not in `before`: the new tab, if
    /// gone again by the time the daemon answers, closed before it showed.
    /// One that opened and closed between two of the session's browser
    /// events goes unseen, and stays on its way until the person picks a
    /// tab or hands back.
    seen: Vec<String>,
    /// The tab, once the daemon answered with it.
    opened: Option<String>,
    /// A URL typed into the address meanwhile, which loads in the tab once
    /// the browser lists it.
    typed: Option<String>,
}

/// The person's tabs sized to the frame's box. rho asks a client to send
/// the size when it takes the browser over and when its view resizes, not
/// otherwise, so two clients don't take turns resizing the tabs.
#[derive(Default)]
enum Sizing {
    /// No one drives, or someone did since this view last sized the tabs.
    #[default]
    Idle,
    /// This view took the browser over at `asked`, and waits to drive.
    TakingOver { asked: Option<BrowserViewport> },
    /// The person drives: the size this view last asked for, and the
    /// request on its way, whose answer asks again for the box's size if
    /// it changed meanwhile.
    Driving {
        asked: Option<BrowserViewport>,
        asking: Option<Task<()>>,
    },
    /// A rho before 3.11, which keeps the tabs' size.
    Unsupported,
}

/// The person's input to the tab on screen, on the connection it was made
/// on, with the task that shows what the daemon refused of it.
struct Inputs {
    tab: String,
    daemon: Daemon,
    sent: BrowserInputs,
    _refusals: Task<()>,
}

/// A key with no name, as GPUI's web platform gives it: the one that
/// `keyboard.rs`'s `refill_box` presses.
const NAMELESS: &str = "unidentified";

/// Where a refused action says why.
enum Refusal {
    /// At the page's foot.
    Action,
    /// Floating under the address field, which shows this URL, while the tab
    /// it was for, if any had it yet, is on screen.
    Address { url: String, tab: Option<String> },
}

impl Driving {
    /// A URL typed for the new tab on its way, which loads once it shows.
    pub(super) fn typed_for_new_tab(&self) -> Option<String> {
        self.new_tab.as_ref()?.typed.clone()
    }

    pub(super) fn new(cx: &mut Context<'_, BrowserSurface>) -> Self {
        Self {
            focus: cx.focus_handle(),
            released: cx.focus_handle(),
            inputs: None,
            marked: None,
            keyboard: None,
            held: Vec::new(),
            keys_down: Vec::new(),
            moved: None,
            move_sent: None,
            refused: None,
            entered: None,
            seen: None,
            opening: None,
            new_tab: None,
            opened_tabs: 0,
            loading: None,
            sizing: Sizing::default(),
        }
    }
}

impl BrowserSurface {
    /// Shows `cursor`, the page's under the person's pointer, over the
    /// frame while they drive. One the agent's turn sends is stale.
    pub(super) fn show_page_cursor(&mut self, cursor: BrowserCursor, cx: &mut Context<'_, Self>) {
        let driving = self.driving(cx);
        let Some(watch) = self.watch.as_mut().filter(|_| driving) else {
            return;
        };
        if watch.cursor != Some(cursor) {
            watch.cursor = Some(cursor);
            cx.notify();
        }
    }

    /// The cursor over the frame: the page's while the person drives, if
    /// the watch said one.
    pub(crate) fn page_cursor(&self) -> Option<CursorStyle> {
        self.watch.as_ref()?.cursor.map(cursor_style)
    }

    /// Whether the person drives the session's browser, which rho keeps
    /// through an unload or a crash until they hand it back.
    pub(super) fn driving(&self, cx: &gpui_kit::App) -> bool {
        self.view.upgrade().is_some_and(|view| {
            view.read(cx)
                .browser()
                .is_some_and(|browser| browser.driver == BrowserDriver::User)
        })
    }

    /// Taking over starts the browser. Keep the previous driver: a failed
    /// start changes nothing, and a successful one must not stall the agent.
    pub(super) fn restart_browser(&mut self, cx: &mut Context<'_, Self>) {
        let Some(browser) = self.browser(cx) else {
            return;
        };
        if !matches!(
            browser.state,
            BrowserState::Unloaded | BrowserState::Crashed
        ) {
            return;
        }
        if browser.driver == BrowserDriver::User {
            self.take_over(cx);
        } else {
            self.act(Refusal::Action, cx, |daemon, session| async move {
                daemon.take_over_browser(&session, None).await?;
                daemon.hand_back_browser(&session).await
            });
        }
    }

    /// Takes the browser over from the agent, its tabs sized to the
    /// frame's box.
    pub(super) fn take_over(&mut self, cx: &mut Context<'_, Self>) {
        let viewport = self.view_size();
        self.driving.sizing = Sizing::TakingOver { asked: viewport };
        self.act(Refusal::Action, cx, move |daemon, session| async move {
            daemon.take_over_browser(&session, viewport).await
        });
    }

    /// Hands the browser back to the agent, whose tabs rho puts back at its
    /// own size.
    pub(super) fn hand_back(&mut self, cx: &mut Context<'_, Self>) {
        self.act(Refusal::Action, cx, |daemon, session| async move {
            daemon.hand_back_browser(&session).await
        });
    }

    /// The frame's box as the tabs' viewport: whole CSS pixels, rounded up
    /// so the page covers it, as at a display scale of 125 or 150% the box
    /// ends within one. A window pixel is a CSS pixel.
    fn view_size(&self) -> Option<BrowserViewport> {
        let sides = self.frame_box.get()?.size;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::as_conversions,
            reason = "a side of the panel, rounded up, far inside u32; a negative one saturates to 0"
        )]
        let whole = |side: Pixels| side.as_f32().ceil() as u32;
        let viewport = BrowserViewport::new(whole(sides.width), whole(sides.height));
        (viewport.width > 0 && viewport.height > 0).then_some(viewport)
    }

    /// Notes that the person drives: once this view's own take-over
    /// went through, it sizes the tabs to the box, should the box have
    /// changed meanwhile.
    pub(super) fn drives(&mut self, cx: &mut Context<'_, Self>) {
        match std::mem::take(&mut self.driving.sizing) {
            Sizing::TakingOver { asked } => {
                self.driving.sizing = Sizing::Driving {
                    asked,
                    asking: None,
                };
                self.size_tabs(cx);
            }
            // Another client took it over: this one sizes the tabs once
            // its view resizes.
            Sizing::Idle => {
                self.driving.sizing = Sizing::Driving {
                    asked: None,
                    asking: None,
                };
            }
            sizing => self.driving.sizing = sizing,
        }
    }

    /// Sizes the person's tabs to the frame's box while they drive: one
    /// request at a time, each answer asking again for the box's latest
    /// size, so dragging the panel's edge sends as many as the daemon
    /// answers, the page following, not one per frame laid out.
    pub(super) fn size_tabs(&mut self, cx: &mut Context<'_, Self>) {
        let Sizing::Driving {
            asked,
            asking: None,
        } = self.driving.sizing
        else {
            return;
        };
        let Some(viewport) = self.view_size().filter(|&size| asked != Some(size)) else {
            return;
        };
        let Some((daemon, session)) = followed(&self.view, cx) else {
            return;
        };
        let asking = cx.spawn(async move |this, cx| {
            let answer = daemon.size_browser(&session, viewport).await;
            let _ = this.update(cx, |this, cx| {
                if let Sizing::Driving { asking, .. } = &mut this.driving.sizing {
                    *asking = None;
                }
                match answer {
                    Ok(BrowserSizing::Applied) => this.size_tabs(cx),
                    // Handed back meanwhile: the next browser event says so.
                    Ok(BrowserSizing::NotDriver) => {}
                    // The frames show scaled to fit.
                    Ok(BrowserSizing::Unsupported) => this.driving.sizing = Sizing::Unsupported,
                    Err(error) => this.refuse(&error, cx),
                }
            });
        });
        self.driving.sizing = Sizing::Driving {
            asked: Some(viewport),
            asking: Some(asking),
        };
    }

    /// Takes the tab on screen to `to`. A refused URL says why under the
    /// address.
    pub(super) fn navigate(&mut self, to: BrowserDestination, cx: &mut Context<'_, Self>) {
        if let Some(tab) = self
            .browser(cx)
            .and_then(|browser| self.shown_tab(&browser))
        {
            self.navigate_tab(tab, to, cx);
        }
    }

    /// Takes tab `tab` to `to`, which shows loading until the daemon
    /// answers. A refused URL says why under the address.
    fn navigate_tab(&mut self, tab: String, to: BrowserDestination, cx: &mut Context<'_, Self>) {
        let shows = match &to {
            BrowserDestination::Url { url } => Refusal::Address {
                url: url.clone(),
                tab: Some(tab.clone()),
            },
            _ => Refusal::Action,
        };
        let (to_tab, loaded) = (tab.clone(), tab.clone());
        let went =
            self.act_then(
                shows,
                cx,
                move |daemon, session| async move {
                    daemon.navigate_browser(&session, &to_tab, to).await
                },
                move |this, _, _| {
                    if this.driving.loading.as_ref() == Some(&loaded) {
                        this.driving.loading = None;
                    }
                },
            );
        if went {
            self.driving.loading = Some(tab);
        }
    }

    /// Loads `url`, typed into the address: in the tab on screen while the
    /// person drives, else in a new tab. Unless they drive a running
    /// browser, it takes the browser over first, which starts one that
    /// isn't running: rho answers once it runs, the person driving.
    pub(super) fn enter_url(&mut self, url: String, cx: &mut Context<'_, Self>) {
        let browser = self.browser(cx);
        // The new tab on its way loads it once it shows.
        let on_screen = self.driving.new_tab.is_none()
            && self.driving(cx)
            && browser
                .as_ref()
                .is_some_and(|browser| self.shown_tab(browser).is_some());
        // A new tab on its way has it as its own.
        if self.driving.new_tab.is_none() {
            self.driving.entered = Some(Entered::Asked(url.clone()));
        }
        if on_screen {
            self.navigate(BrowserDestination::Url { url }, cx);
        } else {
            self.open_page(url, cx);
        }
    }

    /// Opens `url` in a new tab, as a link's menu asks, or in the new tab on
    /// its way, once it shows. Unless the person drives a running browser,
    /// it takes the browser over first, as [`Self::enter_url`] does.
    pub(crate) fn open_page(&mut self, url: String, cx: &mut Context<'_, Self>) {
        if let Some(new_tab) = &mut self.driving.new_tab {
            new_tab.typed = Some(url);
            return;
        }
        let browser = self.browser(cx);
        let driving = self.driving(cx);
        let runs = browser.is_some_and(|browser| browser.state == BrowserState::Running);
        let take_over = !(driving && runs);
        let viewport = self.view_size();
        if take_over {
            self.driving.sizing = Sizing::TakingOver { asked: viewport };
        }
        self.driving.opening = Some(url.clone());
        self.viewing = None;
        let shows = Refusal::Address {
            url: url.clone(),
            tab: None,
        };
        self.act(shows, cx, move |daemon, session| async move {
            if take_over {
                daemon.take_over_browser(&session, viewport).await?;
            }
            let Some(tab) = daemon.browser_tab(&session, BrowserTabAction::New).await? else {
                return Ok(());
            };
            daemon
                .navigate_browser(&session, &tab, BrowserDestination::Url { url })
                .await
        });
    }

    /// Closes or switches to a tab, and drops a new tab on its way: it shows
    /// as any tab once the browser lists it. The panel follows the
    /// browser's current tab again, though another was looked at.
    pub(super) fn tab(&mut self, action: BrowserTabAction, cx: &mut Context<'_, Self>) {
        self.viewing = None;
        self.driving.new_tab = None;
        // The browser reports only changes: none if its current tab, now
        // shown, stays current.
        self.sync(cx);
        self.act(Refusal::Action, cx, move |daemon, session| async move {
            daemon.browser_tab(&session, action).await
        });
    }

    /// Opens a new tab, which shows at once with an empty page and address,
    /// the address taking the keyboard: once the browser lists the tab, it
    /// shows as any tab and loads what was typed meanwhile, or the refusal
    /// says why. One opens at a time.
    pub(super) fn open_tab(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.driving.new_tab.is_some() {
            return;
        }
        let before = self
            .browser(cx)
            .map_or_default(|browser| browser.tabs.into_iter().map(|tab| tab.tab).collect());
        let ticket = self.driving.opened_tabs + 1;
        let went =
            self.act_then(
                Refusal::Action,
                cx,
                |daemon, session| async move {
                    daemon.browser_tab(&session, BrowserTabAction::New).await
                },
                move |this, answer, cx| {
                    let Some(new_tab) =
                        (this.driving.new_tab.as_mut()).filter(|new_tab| new_tab.ticket == ticket)
                    else {
                        return;
                    };
                    match answer {
                        Ok(Some(opened)) => new_tab.opened = Some(opened.clone()),
                        _ => this.driving.new_tab = None,
                    }
                    // The browser may have listed the tab before the answer.
                    this.sync(cx);
                },
            );
        if !went {
            return;
        }
        self.viewing = None;
        self.driving.entered = None;
        self.driving.opened_tabs = ticket;
        self.driving.new_tab = Some(NewTab {
            ticket,
            before,
            seen: Vec::new(),
            opened: None,
            typed: None,
        });
        let field = self.url_input(window, cx);
        field.update(cx, |field, cx| field.set_value("", window, cx));
        self.type_url(window, cx);
    }

    /// Once the browser lists the new tab on its way, shows it as any tab,
    /// loading what the person typed meanwhile. A browser that stopped
    /// shows why instead, and a tab that closed before it could show, the
    /// tab on screen.
    pub(super) fn settle_new_tab(
        &mut self,
        browser: Option<&SessionBrowser>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(new_tab) = &mut self.driving.new_tab else {
            return;
        };
        let Some(browser) = browser.filter(|browser| browser.state == BrowserState::Running) else {
            self.driving.new_tab = None;
            return;
        };
        let listed = |tab: &String| browser.tabs.iter().any(|shown| shown.tab == *tab);
        for shown in &browser.tabs {
            if !new_tab.before.contains(&shown.tab) && !new_tab.seen.contains(&shown.tab) {
                new_tab.seen.push(shown.tab.clone());
            }
        }
        let Some(opened) = new_tab.opened.clone() else {
            return;
        };
        if listed(&opened) {
            let typed = new_tab.typed.take();
            self.driving.new_tab = None;
            if let Some(url) = typed {
                // What was entered before is about another tab.
                self.settle_refusals(Some(browser));
                self.driving.entered = Some(Entered::Asked(url.clone()));
                self.navigate_tab(opened, BrowserDestination::Url { url }, cx);
            }
        } else if new_tab.seen.contains(&opened) {
            // Closed before it could show.
            self.driving.new_tab = None;
        }
    }

    /// Drops what the daemon refused once the driver, the tab on screen or
    /// its address changes: it was about what showed before. A refused URL
    /// never loads, so it moves no tab itself.
    pub(super) fn settle_refusals(&mut self, browser: Option<&SessionBrowser>) {
        let seen = browser.map(|browser| {
            let shown = self.shown_tab(browser);
            let page = browser
                .tabs
                .iter()
                .find(|tab| shown.as_ref() == Some(&tab.tab));
            Seen {
                driver: browser.driver,
                page: page.map(|tab| (tab.tab.clone(), tab.url.clone())),
            }
        });
        if self.driving.seen != seen {
            self.driving.seen = seen;
            self.driving.refused = None;
            self.driving.entered = None;
            self.drop_composed();
            self.forget_typed();
        }
    }

    /// Drops why the daemon refused a URL, as the address no longer shows
    /// that URL.
    pub(super) fn forget_url_refusal(&mut self, cx: &mut Context<'_, Self>) {
        let refused =
            (self.driving.entered).take_if(|entered| matches!(entered, Entered::Refused { .. }));
        if refused.is_some() {
            cx.notify();
        }
    }

    /// Whether the row leaves `tab` out: the browser listed it before the
    /// daemon answered with the new tab on its way, which it is.
    pub(super) fn hides(&self, tab: &BrowserTab) -> bool {
        self.driving
            .new_tab
            .as_ref()
            .is_some_and(|new_tab| !new_tab.before.contains(&tab.tab))
    }

    /// Whether `tab` loads, as the browser says or from the person's click.
    pub(super) fn loads(&self, tab: &BrowserTab) -> bool {
        tab.loading || self.driving.loading.as_ref() == Some(&tab.tab)
    }

    /// Closes the session's browser, tabs and all.
    pub(super) fn close_browser(&mut self, cx: &mut Context<'_, Self>) {
        self.act(Refusal::Action, cx, |daemon, session| async move {
            daemon.close_browser(&session).await
        });
    }

    /// Runs `call` with the session's daemon; a refusal says why where
    /// `shows` says. What it did shows in the session's next browser event.
    fn act<T: 'static, F: Future<Output = Result<T, DaemonError>> + 'static>(
        &mut self,
        shows: Refusal,
        cx: &mut Context<'_, Self>,
        call: impl FnOnce(Daemon, SessionId) -> F,
    ) {
        self.act_then(shows, cx, call, |_, _, _| {});
    }

    /// [`Self::act`], `then` taking the daemon's answer first. Whether the
    /// call went: not with the session's view gone.
    fn act_then<T: 'static, F: Future<Output = Result<T, DaemonError>> + 'static>(
        &mut self,
        shows: Refusal,
        cx: &mut Context<'_, Self>,
        call: impl FnOnce(Daemon, SessionId) -> F,
        then: impl FnOnce(&mut Self, &Result<T, DaemonError>, &mut Context<'_, Self>) + 'static,
    ) -> bool {
        let Some((daemon, session)) = followed(&self.view, cx) else {
            return false;
        };
        self.commit_composed(cx);
        self.forget_typed();
        self.driving.refused = None;
        if matches!(shows, Refusal::Address { .. }) {
            self.forget_url_refusal(cx);
        }
        let answer = call(daemon, session);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                then(this, &answer, cx);
                cx.notify();
                // An action that went shows in the next browser event, and
                // leaves alone a refusal shown since and a take-over on its
                // way.
                if answer.is_ok() && matches!(shows, Refusal::Action) {
                    return;
                }
                // A refused take-over leaves the browser to whoever drives.
                if !this.driving(cx) {
                    if let Sizing::TakingOver { .. } = this.driving.sizing {
                        this.driving.sizing = Sizing::Idle;
                    }
                }
                // It is about what shows now, not what the last event left.
                let browser = this.browser(cx);
                this.settle_refusals(browser.as_ref());
                match shows {
                    Refusal::Action => {
                        if let Err(error) = &answer {
                            this.refuse(error, cx);
                        }
                    }
                    // The URL typed has its tab now, or never will.
                    Refusal::Address { url, tab } => {
                        this.driving.opening = None;
                        let why = answer.as_ref().err().and_then(why_refused);
                        // One entered since still waits for its answer.
                        let newer = (this.driving.entered.as_ref())
                            .is_some_and(|entered| entered.url() != url);
                        let on_screen = browser.and_then(|browser| this.shown_tab(&browser));
                        if !newer && (tab.is_none() || tab == on_screen) {
                            this.driving.entered = why.map(|why| Entered::Refused { url, why });
                        }
                    }
                }
            });
        })
        .detach();
        cx.notify();
        true
    }

    /// Sends `input` to the tab on screen, after the inputs before it and
    /// the pointer's last move.
    pub(super) fn send(&mut self, input: BrowserInput, cx: &mut Context<'_, Self>) {
        if moves_caret(&input) {
            self.commit_composed(cx);
            self.forget_typed();
        }
        self.send_moved(cx);
        self.send_now(input, cx);
    }

    /// Sends the pointer's move to `at` on the tab on screen with the next
    /// display frame at least a [`MOVE_INTERVAL`] after the last move,
    /// unless a newer move or other input comes first.
    fn send_move(&mut self, at: BrowserInput, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(tab) = self
            .browser(cx)
            .and_then(|browser| self.shown_tab(&browser))
        else {
            return;
        };
        if self.driving.moved.replace((tab, at)).is_none() {
            Self::send_move_in_time(window, cx);
        }
    }

    /// Sends the waiting move on a display frame once a [`MOVE_INTERVAL`]
    /// has passed since the last.
    fn send_move_in_time(window: &mut Window, cx: &mut Context<'_, Self>) {
        cx.on_next_frame(window, |this, window, cx| {
            let now = cx.background_executor().now();
            let due = this
                .driving
                .move_sent
                .is_none_or(|sent| now.saturating_duration_since(sent) >= MOVE_INTERVAL);
            if due {
                this.send_moved(cx);
            } else if this.driving.moved.is_some() {
                Self::send_move_in_time(window, cx);
            }
        });
    }

    /// Sends the pointer's waiting move, if its tab is still on screen.
    fn send_moved(&mut self, cx: &mut Context<'_, Self>) {
        let Some((tab, moved)) = self.driving.moved.take() else {
            return;
        };
        let shown = self
            .browser(cx)
            .and_then(|browser| self.shown_tab(&browser));
        if shown.as_deref() == Some(tab.as_str()) {
            self.driving.move_sent = Some(cx.background_executor().now());
            self.send_now(moved, cx);
        }
    }

    /// Sends `input` to the tab on screen at once: only once the pointer's
    /// waiting move has gone, which [`Self::send`] sees to. A page that isn't
    /// live gets releases alone, of what was pressed while it was, or it
    /// would think that held from then on. A stalled connection holds them,
    /// and brings them before any later input once it moves again.
    fn send_now(&mut self, input: BrowserInput, cx: &mut Context<'_, Self>) {
        if !self.is_live(cx) && !is_release(&input) {
            return;
        }
        let Some(tab) = self
            .browser(cx)
            .and_then(|browser| self.shown_tab(&browser))
        else {
            return;
        };
        let Some((daemon, session)) = followed(&self.view, cx) else {
            return;
        };
        let current =
            self.driving.inputs.as_ref().is_some_and(|inputs| {
                inputs.tab == tab && inputs.daemon.is_same_connection(&daemon)
            });
        if !current {
            let (sent, mut refusals) = daemon.browser_inputs(&session, &tab);
            let shown = cx.spawn(async move |this, cx| {
                while let Some(error) = refusals.next_refusal().await {
                    let _ = this.update(cx, |this, cx| this.refuse(&error, cx));
                }
            });
            self.driving.inputs = Some(Inputs {
                tab,
                daemon,
                sent,
                _refusals: shown,
            });
        }
        if let Some(inputs) = &self.driving.inputs {
            inputs.sent.send(input);
        }
    }

    /// Forgets what is held in the page once `daemon` is on another
    /// connection than the presses went on: rho hands the browser back as
    /// that one ends, so no release can follow on this one.
    pub(super) fn drop_held(&mut self, daemon: &Daemon) {
        let sent_on_another = (self.driving.inputs.as_ref())
            .is_some_and(|sent| !sent.daemon.is_same_connection(daemon));
        if sent_on_another {
            self.let_go();
        }
    }

    /// Ends where the person's input goes, with what was held there.
    fn let_go(&mut self) {
        self.driving.inputs = None;
        self.driving.held.clear();
        self.driving.keys_down.clear();
        self.driving.moved = None;
        self.forget_typed();
    }

    /// Says at the page's foot why the daemon refused an action or input, if
    /// `error` is a refusal ([`why_refused`]).
    fn refuse(&mut self, error: &DaemonError, cx: &mut Context<'_, Self>) {
        if let Some(why) = why_refused(error) {
            self.driving.refused = Some(why);
            cx.notify();
        }
    }

    /// Ends the person's input, as they no longer drive or the tab went.
    pub(super) fn stop_driving(&mut self) {
        self.let_go();
        if let Some(watch) = &mut self.watch {
            watch.cursor = None;
        }
        self.driving.move_sent = None;
        self.driving.marked = None;
        self.driving.keyboard = None;
        self.driving.new_tab = None;
        self.driving.loading = None;
        // A take-over this view waits on outlasts the agent driving.
        if !matches!(self.driving.sizing, Sizing::TakingOver { .. }) {
            self.driving.sizing = Sizing::Idle;
        }
    }

    /// `position` on the window as a point of the tab's viewport, in CSS
    /// pixels, if the frame shows there.
    fn page_point(&self, position: Point<Pixels>, cx: &App) -> Option<(f64, f64)> {
        // The box may cut off the page's last pixel.
        if !self.frame_box.get()?.contains(&position) {
            return None;
        }
        let (viewport, (x, y)) = self.to_page(position, cx)?;
        let inside = (0. ..f64::from(viewport.width)).contains(&x)
            && (0. ..f64::from(viewport.height)).contains(&y);
        inside.then_some((x, y))
    }

    /// `position` moved to the frame's nearest edge, for a drag that left
    /// it.
    fn clamped(&self, position: Point<Pixels>, cx: &App) -> Option<(f64, f64)> {
        let (viewport, (x, y)) = self.to_page(position, cx)?;
        Some((
            x.clamp(0., f64::from(viewport.width) - 1.),
            y.clamp(0., f64::from(viewport.height) - 1.),
        ))
    }

    /// The viewport of the frame on screen, and `position` in its CSS
    /// pixels, inside it or not.
    fn to_page(&self, position: Point<Pixels>, cx: &App) -> Option<(BrowserViewport, (f64, f64))> {
        let drawn = self.drawn(cx)?;
        let x = f64::from((position.x - drawn.origin.x).as_f32()) / drawn.scale;
        let y = f64::from((position.y - drawn.origin.y).as_f32()) / drawn.scale;
        Some((drawn.viewport, (x, y)))
    }

    pub(super) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        window.focus(&self.driving.focus, cx);
        self.settle_keyboard(cx);
        if !self.driving(cx) || !self.is_live(cx) {
            return;
        }
        let (Some((x, y)), Some(button)) =
            (self.page_point(event.position, cx), button(event.button))
        else {
            return;
        };
        if !self.driving.held.contains(&button) {
            self.driving.held.push(button);
        }
        let clicks = u32::try_from(event.click_count).unwrap_or(1);
        self.send(
            mouse(
                BrowserMouseAction::Pressed,
                (x, y),
                Some(button),
                clicks,
                event.modifiers,
            ),
            cx,
        );
        cx.stop_propagation();
    }

    pub(super) fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<'_, Self>) {
        let Some(button) = button(event.button) else {
            return;
        };
        if !self.driving.held.contains(&button) || !self.driving(cx) {
            return;
        }
        self.driving.held.retain(|held| *held != button);
        let point = self
            .page_point(event.position, cx)
            .or_else(|| self.clamped(event.position, cx));
        if let Some(at) = point {
            let clicks = u32::try_from(event.click_count).unwrap_or(1);
            self.send(
                mouse(
                    BrowserMouseAction::Released,
                    at,
                    Some(button),
                    clicks,
                    event.modifiers,
                ),
                cx,
            );
        }
    }

    pub(super) fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.driving(cx) || !self.is_live(cx) {
            return;
        }
        let point = self.page_point(event.position, cx);
        let point = point.or_else(|| {
            (!self.driving.held.is_empty())
                .then(|| self.clamped(event.position, cx))
                .flatten()
        });
        if let Some(at) = point {
            let moved = mouse(BrowserMouseAction::Moved, at, None, 0, event.modifiers);
            self.send_move(moved, window, cx);
        }
    }

    pub(super) fn scroll(&mut self, event: &ScrollEvent, cx: &mut Context<'_, Self>) {
        if !self.driving(cx) {
            return;
        }
        let (Some((x, y)), Some(drawn)) = (self.page_point(event.position, cx), self.drawn(cx))
        else {
            return;
        };
        // GPUI's deltas move the content: positive scrolls toward the top,
        // the page's negative.
        let (dx, dy) = match event.delta {
            ScrollDelta::Pixels(delta) => (
                -f64::from(delta.x.as_f32()) / drawn.scale,
                -f64::from(delta.y.as_f32()) / drawn.scale,
            ),
            ScrollDelta::Lines(delta) => (
                -f64::from(delta.x) * WHEEL_LINE,
                -f64::from(delta.y) * WHEEL_LINE,
            ),
            // A wheel that Windows has turn a page at a time.
            ScrollDelta::Pages(delta) => (
                -f64::from(delta.x) * f64::from(drawn.viewport.width),
                -f64::from(delta.y) * f64::from(drawn.viewport.height),
            ),
        };
        let modifiers = modifiers(event.modifiers);
        self.send(
            BrowserInput::Wheel {
                x,
                y,
                dx,
                dy,
                modifiers,
            },
            cx,
        );
        cx.stop_propagation();
    }

    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.driving(cx) || browser_types(&event.keystroke, cx) {
            return;
        }
        if event.keystroke.key == NAMELESS {
            return;
        }
        // Its paste comes back as text, to the input handler.
        if browser_keeps(&event.keystroke, Panel::Browser, cx) {
            return;
        }
        if hands_keyboard_back(&event.keystroke) {
            window.focus(&self.driving.released, cx);
            cx.stop_propagation();
            return;
        }
        // What is typed for the page isn't for the app either.
        if !self.is_live(cx) {
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key_char.is_some() {
            self.driving.marked = None;
        }
        self.send(key_down(&event.keystroke), cx);
        if loses_key_up(&event.keystroke, cx) {
            // Else the page would think the key held from then on.
            self.send(key(BrowserKeyAction::Up, &event.keystroke, None), cx);
        } else if !self.driving.keys_down.contains(&event.keystroke.key) {
            self.driving.keys_down.push(event.keystroke.key.clone());
        }
        // The page types it: the platform mustn't type it again.
        cx.stop_propagation();
    }

    pub(super) fn key_up(&mut self, event: &KeyUpEvent, cx: &mut Context<'_, Self>) {
        let name = &event.keystroke.key;
        if self.driving(cx) && self.driving.keys_down.contains(name) {
            self.driving.keys_down.retain(|down| down != name);
            self.send(key(BrowserKeyAction::Up, &event.keystroke, None), cx);
            cx.stop_propagation();
        }
    }
}

impl BrowserSurface {
    /// Types the user's clipboard into the page, as its text.
    pub(super) fn paste(&mut self, cx: &mut Context<'_, Self>) {
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        if let Some(text) = text.filter(|text| !text.is_empty() && self.driving(cx)) {
            self.send(BrowserInput::Text { text }, cx);
        }
    }
}

/// Why the daemon refused what failed with `error`: none if the connection
/// ended under it, which the panel says itself. By the error, not by how the
/// connection is: the error can come before the app learns it ended, or once
/// another took its place.
fn why_refused(error: &DaemonError) -> Option<SharedString> {
    match error {
        DaemonError::Closed | DaemonError::Stopping(_) => None,
        error => Some(error.to_string().into()),
    }
}

/// Whether `keystroke` gives the keyboard back to rho-ui: Esc, alone.
fn hands_keyboard_back(keystroke: &Keystroke) -> bool {
    keystroke.key == "escape" && !keystroke.modifiers.modified()
}

/// The key-down `keystroke` sends the page, with the text it types: none
/// for a shortcut, and `\r` for Enter, which the page's forms and text
/// areas act on, as rho's own Enter does. A character Option or Alt Gr
/// types goes without the modifier, which rho takes for a shortcut,
/// typing nothing.
fn key_down(keystroke: &Keystroke) -> BrowserInput {
    let held = keystroke.modifiers;
    let typed = match keystroke.key.as_str() {
        "enter" => Some("\r".to_owned()),
        _ => keystroke.key_char.clone(),
    }
    .filter(|_| !held.control && !held.platform);
    let mut keystroke = keystroke.clone();
    if typed.is_some() {
        keystroke.modifiers.alt = false;
    }
    key(BrowserKeyAction::Down, &keystroke, typed)
}

/// Whether `input` may move the page's caret, or change the field it is in.
fn moves_caret(input: &BrowserInput) -> bool {
    !matches!(
        input,
        BrowserInput::Wheel { .. }
            | BrowserInput::Mouse {
                action: BrowserMouseAction::Moved,
                ..
            }
    )
}

/// Whether `input` lets go of a mouse button or key.
fn is_release(input: &BrowserInput) -> bool {
    matches!(
        input,
        BrowserInput::Mouse {
            action: BrowserMouseAction::Released,
            ..
        } | BrowserInput::Key {
            action: BrowserKeyAction::Up,
            ..
        }
    )
}

/// The page's name for a mouse button; none for one it has no name for.
fn button(button: MouseButton) -> Option<BrowserMouseButton> {
    match button {
        MouseButton::Left => Some(BrowserMouseButton::Left),
        MouseButton::Right => Some(BrowserMouseButton::Right),
        MouseButton::Middle => Some(BrowserMouseButton::Middle),
        MouseButton::Navigate(_) => None,
    }
}

fn mouse(
    action: BrowserMouseAction,
    (x, y): (f64, f64),
    button: Option<BrowserMouseButton>,
    clicks: u32,
    held: Modifiers,
) -> BrowserInput {
    BrowserInput::Mouse {
        action,
        x,
        y,
        button,
        clicks,
        modifiers: modifiers(held),
    }
}

/// The page's modifiers for GPUI's: the platform key is the meta key.
fn modifiers(held: Modifiers) -> BrowserModifiers {
    let mut modifiers = BrowserModifiers::NONE;
    if held.alt {
        modifiers = modifiers.with_alt();
    }
    if held.control {
        modifiers = modifiers.with_ctrl();
    }
    if held.platform {
        modifiers = modifiers.with_meta();
    }
    if held.shift {
        modifiers = modifiers.with_shift();
    }
    modifiers
}

/// A key input for `keystroke`, typing `text`.
pub(super) fn key(
    action: BrowserKeyAction,
    keystroke: &Keystroke,
    text: Option<String>,
) -> BrowserInput {
    let (key, code) = dom_key(keystroke);
    BrowserInput::Key {
        action,
        key,
        code,
        text,
        modifiers: modifiers(keystroke.modifiers),
    }
}

/// `KeyboardEvent.key` and `.code` for a GPUI keystroke: a named key's
/// names, else the character it types, with the code of a letter or digit.
fn dom_key(keystroke: &Keystroke) -> (String, Option<String>) {
    let named = match keystroke.key.as_str() {
        "enter" => Some(("Enter", "Enter")),
        "escape" => Some(("Escape", "Escape")),
        "backspace" => Some(("Backspace", "Backspace")),
        "tab" => Some(("Tab", "Tab")),
        "space" => Some((" ", "Space")),
        "delete" => Some(("Delete", "Delete")),
        "insert" => Some(("Insert", "Insert")),
        "left" => Some(("ArrowLeft", "ArrowLeft")),
        "right" => Some(("ArrowRight", "ArrowRight")),
        "up" => Some(("ArrowUp", "ArrowUp")),
        "down" => Some(("ArrowDown", "ArrowDown")),
        "home" => Some(("Home", "Home")),
        "end" => Some(("End", "End")),
        "pageup" => Some(("PageUp", "PageUp")),
        "pagedown" => Some(("PageDown", "PageDown")),
        _ => None,
    };
    if let Some((key, code)) = named {
        return (key.to_owned(), Some(code.to_owned()));
    }
    let function = keystroke
        .key
        .strip_prefix('f')
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    if let Some(n) = function {
        let name = format!("F{n}");
        return (name.clone(), Some(name));
    }
    let key = keystroke
        .key_char
        .clone()
        .unwrap_or_else(|| keystroke.key.clone());
    let mut chars = keystroke.key.chars();
    let code = match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() => {
            Some(format!("Key{}", c.to_ascii_uppercase()))
        }
        (Some(c), None) if c.is_ascii_digit() => Some(format!("Digit{c}")),
        _ => None,
    };
    (key, code)
}

/// Input methods. The page has the text, so the only text the handler
/// knows is what is being composed, and what a phone's keyboard typed
/// ([`Typed`]); committed text goes to the page as text. Keys an input
/// method doesn't take reach [`BrowserSurface::key_down`].
impl EntityInputHandler for BrowserSurface {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<String> {
        let (text, held) = self.keyboard_text(range)?;
        *adjusted = Some(held);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<UTF16Selection> {
        if let Some(selected) = self.keyboard_selection() {
            return Some(selected);
        }
        let end = self.marked_len();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<'_, Self>) -> Option<Range<usize>> {
        self.driving.marked.is_some().then(|| 0..self.marked_len())
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<'_, Self>) {
        self.driving.marked = None;
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) {
        self.keyboard_selects(range);
    }

    /// On a phone only while the person has the keyboard shown, or any tap
    /// on the page would raise it.
    fn accepts_text_input(&self, _: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        self.driving.keyboard.is_some() || !by_touch(cx)
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.driving.marked = None;
        if self.keyboard_types(range, text, cx) {
            return;
        }
        if self.driving(cx) && !text.is_empty() {
            self.send(
                BrowserInput::Text {
                    text: text.to_owned(),
                },
                cx,
            );
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) {
        self.driving.marked = (!text.is_empty()).then(|| text.to_owned());
    }

    /// The frame, where the input method's window goes: the page's caret
    /// isn't known here.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<Bounds<Pixels>> {
        self.frame_box.get()
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<usize> {
        None
    }
}

impl BrowserSurface {
    fn marked_len(&self) -> usize {
        self.driving
            .marked
            .as_ref()
            .map_or(0, |marked| marked.encode_utf16().count())
    }
}

/// The desktop's cursor for `cursor`, a CSS one: the nearest the platform
/// draws, and the arrow for one it has none like.
fn cursor_style(cursor: BrowserCursor) -> CursorStyle {
    match cursor {
        BrowserCursor::Text => CursorStyle::IBeam,
        BrowserCursor::VerticalText => CursorStyle::IBeamCursorForVerticalLayout,
        BrowserCursor::Pointer => CursorStyle::PointingHand,
        BrowserCursor::Crosshair => CursorStyle::Crosshair,
        BrowserCursor::Grab => CursorStyle::OpenHand,
        BrowserCursor::Grabbing => CursorStyle::ClosedHand,
        BrowserCursor::NotAllowed | BrowserCursor::NoDrop => CursorStyle::OperationNotAllowed,
        BrowserCursor::Alias => CursorStyle::DragLink,
        BrowserCursor::Copy => CursorStyle::DragCopy,
        BrowserCursor::ContextMenu => CursorStyle::ContextualMenu,
        BrowserCursor::EResize => CursorStyle::ResizeRight,
        BrowserCursor::WResize => CursorStyle::ResizeLeft,
        BrowserCursor::NResize => CursorStyle::ResizeUp,
        BrowserCursor::SResize => CursorStyle::ResizeDown,
        BrowserCursor::EwResize => CursorStyle::ResizeLeftRight,
        BrowserCursor::NsResize => CursorStyle::ResizeUpDown,
        BrowserCursor::NeResize | BrowserCursor::SwResize | BrowserCursor::NeswResize => {
            CursorStyle::ResizeUpRightDownLeft
        }
        BrowserCursor::NwResize | BrowserCursor::SeResize | BrowserCursor::NwseResize => {
            CursorStyle::ResizeUpLeftDownRight
        }
        BrowserCursor::ColResize => CursorStyle::ResizeColumn,
        BrowserCursor::RowResize => CursorStyle::ResizeRow,
        _ => CursorStyle::Arrow,
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::Keystroke;

    use super::dom_key;

    /// GPUI's key names become the page's: named keys by their DOM names,
    /// a letter as typed with its key code.
    #[test]
    fn keys_get_the_pages_names() {
        let named = |source: &'static str| {
            let keystroke = Keystroke::parse(source).expect("a keystroke");
            dom_key(&keystroke)
        };
        assert_eq!(named("enter"), ("Enter".into(), Some("Enter".into())));
        assert_eq!(
            named("left"),
            ("ArrowLeft".into(), Some("ArrowLeft".into()))
        );
        assert_eq!(named("f5"), ("F5".into(), Some("F5".into())));
        let mut shifted = Keystroke::parse("shift-a").expect("a keystroke");
        shifted.key_char = Some("A".into());
        assert_eq!(dom_key(&shifted), ("A".into(), Some("KeyA".into())));
    }
}
