//! A person driving the session's browser from the panel: taking it over
//! and handing it back, the tabs sized to the frame's box meanwhile, their
//! mouse, wheel, keys and input method on the
//! frame, and the toolbar's and chips' calls. rho takes input only while a
//! person drives; everything here waits for the session's next browser
//! event to show what it did, as the daemon says.
//!
//! With the frame focused and the person driving, every key goes to the
//! page but Esc, which gives the keyboard back to rho-ui, and paste, which
//! types the user's clipboard: the headless browser's is its own. Tab and
//! the app's Ctrl shortcuts off macOS are the page's (`main.rs` binds them
//! to nothing in the frame's key context).

use std::{future::Future, ops::Range, time::Duration};

use web_time::Instant;

use gpui_kit::{
    App, Bounds, Context, EntityInputHandler, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollDelta, ScrollEvent, SharedString, Task, UTF16Selection, Window,
};
use rho_ui_core::{
    BrowserDestination, BrowserDriver, BrowserInput, BrowserInputs, BrowserKeyAction,
    BrowserModifiers, BrowserMouseAction, BrowserMouseButton, BrowserSizing, BrowserState,
    BrowserTabAction, BrowserViewport, Daemon, DaemonError, SessionId,
};

use super::BrowserSurface;
use crate::right_panel::followed;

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
    /// Where the person's input goes.
    inputs: Option<Inputs>,
    /// What an input method is composing, shown nowhere: the page shows
    /// the text once committed.
    marked: Option<String>,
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
    /// Why the daemon refused the person's last action, until the next.
    pub(super) refused: Option<SharedString>,
    /// Why the daemon refused the URL typed into the address.
    pub(super) url_refused: Option<SharedString>,
    /// A URL the person typed with no tab to load it in, shown in the
    /// address while the browser starts for them and a new tab opens it.
    pub(super) opening: Option<String>,
    sizing: Sizing,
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

/// Where a refused action says why.
#[derive(Clone, Copy)]
enum Refusal {
    /// In the status line.
    Status,
    /// Under the address field.
    Address,
}

impl Driving {
    pub(super) fn new(cx: &mut Context<'_, BrowserSurface>) -> Self {
        Self {
            focus: cx.focus_handle(),
            inputs: None,
            marked: None,
            held: Vec::new(),
            keys_down: Vec::new(),
            moved: None,
            move_sent: None,
            refused: None,
            url_refused: None,
            opening: None,
            sizing: Sizing::default(),
        }
    }
}

impl BrowserSurface {
    /// Whether the person drives the session's browser, which rho keeps
    /// through an unload or a crash until they hand it back.
    pub(super) fn driving(&self, cx: &gpui_kit::App) -> bool {
        self.view.upgrade().is_some_and(|view| {
            view.read(cx)
                .browser()
                .is_some_and(|browser| browser.driver == BrowserDriver::User)
        })
    }

    /// Takes the browser over from the agent, its tabs sized to the
    /// frame's box.
    pub(super) fn take_over(&mut self, cx: &mut Context<'_, Self>) {
        let viewport = self.view_size();
        self.driving.sizing = Sizing::TakingOver { asked: viewport };
        self.act(Refusal::Status, cx, move |daemon, session| async move {
            daemon.take_over_browser(&session, viewport).await
        });
    }

    /// Hands the browser back to the agent, whose tabs rho puts back at its
    /// own size.
    pub(super) fn hand_back(&mut self, cx: &mut Context<'_, Self>) {
        self.act(Refusal::Status, cx, |daemon, session| async move {
            daemon.hand_back_browser(&session).await
        });
    }

    /// The frame's box as the tabs' viewport: whole CSS pixels, rounded
    /// down so the page fits. A window pixel is a CSS pixel.
    fn view_size(&self) -> Option<BrowserViewport> {
        let sides = self.frame_box.get()?.size;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::as_conversions,
            reason = "a side of the panel, floored, far inside u32; a negative one saturates to 0"
        )]
        let whole = |side: Pixels| side.as_f32().floor() as u32;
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
                    Err(error) => {
                        this.driving.refused = Some(error.to_string().into());
                        cx.notify();
                    }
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
        let Some(tab) = self
            .browser(cx)
            .and_then(|browser| self.shown_tab(&browser))
        else {
            return;
        };
        let shows = match to {
            BrowserDestination::Url { .. } => Refusal::Address,
            _ => Refusal::Status,
        };
        self.act(shows, cx, move |daemon, session| async move {
            daemon.navigate_browser(&session, &tab, to).await
        });
    }

    /// Loads `url`, typed into the address: in the tab on screen while the
    /// person drives, else in a new tab. Unless they drive a running
    /// browser, it takes the browser over first, which starts one that
    /// isn't running: rho answers once it runs, the person driving.
    pub(super) fn enter_url(&mut self, url: String, cx: &mut Context<'_, Self>) {
        let browser = self.browser(cx);
        let driving = self.driving(cx);
        if driving
            && browser
                .as_ref()
                .is_some_and(|browser| self.shown_tab(browser).is_some())
        {
            self.navigate(BrowserDestination::Url { url }, cx);
            return;
        }
        let runs = browser.is_some_and(|browser| browser.state == BrowserState::Running);
        let take_over = !(driving && runs);
        let viewport = self.view_size();
        if take_over {
            self.driving.sizing = Sizing::TakingOver { asked: viewport };
        }
        self.driving.opening = Some(url.clone());
        self.viewing = None;
        self.act(Refusal::Address, cx, move |daemon, session| async move {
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

    /// Opens, closes or switches to a tab. The panel follows the
    /// browser's current tab again, which a new one becomes, though a
    /// browser call's Show asked for another.
    pub(super) fn tab(&mut self, action: BrowserTabAction, cx: &mut Context<'_, Self>) {
        self.viewing = None;
        self.act(Refusal::Status, cx, move |daemon, session| async move {
            daemon.browser_tab(&session, action).await.map(drop)
        });
    }

    /// Closes the session's browser, tabs and all.
    pub(super) fn close_browser(&mut self, cx: &mut Context<'_, Self>) {
        self.act(Refusal::Status, cx, |daemon, session| async move {
            daemon.close_browser(&session).await
        });
    }

    /// Runs `call` with the session's daemon; a refusal says why where
    /// `shows` says. What it did shows in the session's next browser event.
    fn act<F: Future<Output = Result<(), DaemonError>> + 'static>(
        &mut self,
        shows: Refusal,
        cx: &mut Context<'_, Self>,
        call: impl FnOnce(Daemon, SessionId) -> F,
    ) {
        let Some((daemon, session)) = followed(&self.view, cx) else {
            return;
        };
        match shows {
            Refusal::Status => self.driving.refused = None,
            Refusal::Address => self.driving.url_refused = None,
        }
        let answer = call(daemon, session);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            if answer.is_ok() && matches!(shows, Refusal::Status) {
                return;
            }
            let why = answer
                .err()
                .map(|error| SharedString::from(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                // A refused take-over leaves the browser to whoever drives.
                if !this.driving(cx) {
                    if let Sizing::TakingOver { .. } = this.driving.sizing {
                        this.driving.sizing = Sizing::Idle;
                    }
                }
                match shows {
                    Refusal::Status => this.driving.refused = why,
                    // The URL typed has its tab now, or never will.
                    Refusal::Address => {
                        this.driving.url_refused = why;
                        this.driving.opening = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Sends `input` to the tab on screen, after the inputs before it and
    /// the pointer's last move.
    fn send(&mut self, input: BrowserInput, cx: &mut Context<'_, Self>) {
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
    /// waiting move has gone, which [`Self::send`] sees to.
    fn send_now(&mut self, input: BrowserInput, cx: &mut Context<'_, Self>) {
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
                    let why = SharedString::from(error.to_string());
                    let _ = this.update(cx, |this, cx| {
                        this.driving.refused = Some(why);
                        cx.notify();
                    });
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

    /// Ends the person's input, as they no longer drive or the tab went.
    pub(super) fn stop_driving(&mut self) {
        self.driving.inputs = None;
        self.driving.held.clear();
        self.driving.keys_down.clear();
        self.driving.moved = None;
        self.driving.move_sent = None;
        self.driving.marked = None;
        // A take-over this view waits on outlasts the agent driving.
        if !matches!(self.driving.sizing, Sizing::TakingOver { .. }) {
            self.driving.sizing = Sizing::Idle;
        }
    }

    /// `position` on the window as a point of the tab's viewport, in CSS
    /// pixels, if the frame shows there.
    fn page_point(&self, position: Point<Pixels>, cx: &App) -> Option<(f64, f64)> {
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
        if !self.driving(cx) {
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
        if !self.driving(cx) {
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
        if !self.driving(cx) {
            return;
        }
        if hands_keyboard_back(&event.keystroke) {
            window.blur(cx);
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key_char.is_some() {
            self.driving.marked = None;
        }
        if !self.driving.keys_down.contains(&event.keystroke.key) {
            self.driving.keys_down.push(event.keystroke.key.clone());
        }
        self.send(key_down(&event.keystroke), cx);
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
fn key(action: BrowserKeyAction, keystroke: &Keystroke, text: Option<String>) -> BrowserInput {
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
/// knows is what is being composed; committed text goes to the page as
/// text. Keys an input method doesn't take reach [`BrowserSurface::key_down`].
impl EntityInputHandler for BrowserSurface {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<UTF16Selection> {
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

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.driving.marked = None;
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
        self.driving.marked = Some(text.to_owned()).filter(|text| !text.is_empty());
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
