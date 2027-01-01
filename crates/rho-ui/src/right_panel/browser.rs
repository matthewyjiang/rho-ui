//! The Browser surface: the session's browser, which rho's daemon runs for
//! its browser tools, as the agent drives it. A toolbar has the tab's
//! address and who drives, over the tab itself, streamed from the daemon
//! ([`rho_ui_core::BrowserWatch`]) and scaled to fit; its tabs show above
//! once there are two. With no tab to show, a few words say why.
//!
//! The surface shows the browser's current tab, or one the person picked,
//! by its tab or a browser call's Show in the transcript, until the agent
//! moves, and marks where the agent's newest call acted ([`marks`]). While
//! the agent drives, the page is read-only: the person takes it over with
//! Take over, or by typing an address while it isn't running, and then
//! drives it from here ([`drive`]), the page rendered at the panel's size.
//! The surface watches its tab only while it is on screen and the browser
//! runs, as a watch keeps the daemon's browser from unloading; a watch
//! never starts the browser.
//!
//! The page meets the panel's edges, and its box is as large in every state
//! and for either driver, as the person's tabs are sized to it: what the
//! surface says of the page ([`notice`], the loading bar, the ring) floats
//! over it.
//!
//! While the person drives, a ring goes around the page: a thin one says it
//! is theirs, a thick one that it has the keyboard too. It goes while the
//! page takes no input: its connection down, or its watch refused.

mod chrome;
mod drive;
mod frame;
mod keyboard;
mod marks;
mod notice;
mod tabs;

use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    input::{InputState, Paste},
    progress::Progress,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, img, rems, AnyElement, App, AppContext as _, AsyncApp, Bounds, Context,
    DevicePixels, DispatchPhase, ElementInputHandler, Entity, ImageSource, InteractiveElement as _,
    IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _, Pixels,
    Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledImage as _,
    Subscription, Task, WeakEntity, Window,
};
use rho_ui_core::{
    BrowserCursor, BrowserDriver, BrowserState, BrowserViewport, BrowserWatch, BrowserWatched,
    Daemon, SessionBrowser, SessionId,
};

pub(crate) use self::drive::KEY_CONTEXT;
use self::frame::{decode, place, Ack, Drawn, Frame, Frames};
use super::{followed, message_with_action, Visibility};
use crate::{
    design::{IconLine, TOOL},
    session_view::{Link, SessionView},
};

/// How much larger than its frames a tab may be drawn before the surface
/// asks for larger ones: past that, the upscaled frame looks soft.
const GROW: f64 = 1.25;

/// How much smaller than its frames a tab may be drawn before the surface
/// asks for smaller ones. A JPEG frame twice the size drawn costs 3.6 to
/// 3.9 times the bytes and decode time (a docs page at 384 to 1280 px wide,
/// quality 60, measured), so past that the stream costs more than the one
/// full frame a new watch begins with.
const SHRINK: f64 = 0.5;

/// How long the frame's area must keep its size before a new watch asks for
/// frames of it. Dragging the panel's edge lays it out every frame, 16 ms
/// apart at 60 Hz, so a quarter second without one means the drag stopped.
const RESIZE_SETTLE: Duration = Duration::from_millis(250);

/// How much of the panel's color covers the last frame while the connection
/// is down: it reads as the past, still legible.
const STALE_COVER: f32 = 0.6;

/// How the session's connection is down.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Down {
    /// The app connects again by itself.
    Reconnecting,
    /// Only the person can have it connect again, as the session's own
    /// notice offers.
    Lost,
}

impl Down {
    fn says(self) -> &'static str {
        match self {
            Self::Reconnecting => "Reconnecting…",
            Self::Lost => "Disconnected",
        }
    }

    fn mark(self) -> AnyElement {
        match self {
            Self::Reconnecting => Spinner::new().into_any_element(),
            Self::Lost => Icon::new(Lucide::Unplug).into_any_element(),
        }
    }
}

pub(crate) struct BrowserSurface {
    /// The session's view, whose session reports the browser.
    view: WeakEntity<SessionView>,
    visibility: Visibility,
    watch: Option<Watching>,
    /// The last watch the daemon refused, until it takes one, another tab
    /// shows or the app connects again: a frame drawn earlier is out of date
    /// meanwhile.
    stopped: Option<Stopped>,
    frames: Frames,
    /// The ack the frame on screen is owed once painted.
    owed: Option<Ack>,
    /// The frame's area as last laid out, in device pixels, whether a tab
    /// shows or not.
    area: Rc<Cell<Option<(u32, u32)>>>,
    /// Where the frame's box was last laid out, in the window: the box a
    /// person's tabs are sized to.
    frame_box: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Waits for the area to keep its size, before watching again for it.
    resize: Option<Task<()>>,
    /// Syncs as the session view changes.
    observing: Option<Subscription>,
    driving: drive::Driving,
    /// A tab the person looks at, by a click on it or a browser call's Show,
    /// until the agent moves.
    viewing: Option<Viewing>,
    /// The address field while the person drives, made the first time.
    url: Option<Entity<InputState>>,
    url_typed: Option<Subscription>,
    /// Whether the field had the keyboard when it was last drawn.
    url_typing: bool,
    /// The toolbar's width as last laid out, which says what fits in it and
    /// how wide the tabs above it are.
    width: Rc<Cell<Option<Pixels>>>,
    /// The tabs' row, as scrolled.
    tab_row: ScrollHandle,
    revealed: Option<tabs::Revealed>,
}

/// A watch of one of the session's tabs, on one connection to its daemon.
/// Dropping it ends the watch: its task holds the [`rho_ui_core::BrowserWatch`].
struct Watching {
    daemon: Daemon,
    tab: String,
    /// The largest frame asked for, in device pixels.
    max: (u32, u32),
    state: Watch,
    /// The page's cursor under the person's pointer, as the watch last
    /// said: none before it says, and while the agent drives.
    cursor: Option<BrowserCursor>,
    /// Asks for the watch, then decodes its frames as they come.
    _task: Task<()>,
}

/// A watch the daemon refused.
struct Stopped {
    daemon: Daemon,
    tab: String,
    why: SharedString,
}

/// A tab the person looks at beside the agent's, and the agent's then: the
/// panel follows the agent again once it moves.
struct Viewing {
    tab: String,
    agent_on: Option<String>,
}

enum Watch {
    Asking,
    Live(BrowserViewport),
    /// The daemon refused it: why.
    Failed(SharedString),
    /// Its frames stopped: the tab closed, or the connection did.
    Ended,
}

impl BrowserSurface {
    pub(super) fn new(view: &WeakEntity<SessionView>, cx: &mut Context<'_, Self>) -> Self {
        let observed = view
            .upgrade()
            .map(|view| cx.observe(&view, |this, _, cx| this.sync(cx)));
        // A closed tab leaves no frame in the atlas; its watch ends as it
        // drops.
        cx.on_release(|this, cx| this.frames.release(cx)).detach();
        Self {
            view: view.clone(),
            visibility: Visibility::Hidden,
            watch: None,
            stopped: None,
            frames: Frames::default(),
            owed: None,
            area: Rc::default(),
            frame_box: Rc::default(),
            resize: None,
            observing: observed,
            driving: drive::Driving::new(cx),
            viewing: None,
            url: None,
            url_typed: None,
            url_typing: false,
            width: Rc::default(),
            tab_row: ScrollHandle::new(),
            revealed: None,
        }
    }

    /// Follows `view`, a view made again for the session.
    pub(super) fn follow(&mut self, view: &WeakEntity<SessionView>, cx: &mut Context<'_, Self>) {
        if self.view.entity_id() == view.entity_id() {
            return;
        }
        self.stop();
        self.stopped = None;
        self.frames.release(cx);
        self.view = view.clone();
        self.observing = view
            .upgrade()
            .map(|view| cx.observe(&view, |this, _, cx| this.sync(cx)));
        self.sync(cx);
    }

    /// Watches the tab only while it is on screen.
    pub(super) fn set_visibility(&mut self, visibility: Visibility, cx: &mut Context<'_, Self>) {
        if self.visibility != visibility {
            self.drop_keyboard(cx);
            self.visibility = visibility;
            self.sync(cx);
        }
    }

    fn browser(&self, cx: &gpui_kit::App) -> Option<SessionBrowser> {
        self.view.upgrade()?.read(cx).browser().cloned()
    }

    /// The tab to show of `browser`, while it runs and no new tab the
    /// person opened is on its way: the one they look at until the agent
    /// moves, else the agent's, else the first.
    fn shown_tab(&self, browser: &SessionBrowser) -> Option<String> {
        if browser.state != BrowserState::Running || self.driving.new_tab.is_some() {
            return None;
        }
        let listed = |tab: &String| browser.tabs.iter().any(|listed| listed.tab == *tab);
        let viewed = self.viewing.as_ref().map(|viewing| viewing.tab.clone());
        viewed
            .filter(listed)
            .or_else(|| browser.current.clone().filter(listed))
            .or_else(|| browser.tabs.first().map(|tab| tab.tab.clone()))
    }

    /// Shows tab `tab`, as a browser call's Show asks, or a click on it
    /// while the agent drives, until the agent moves to another tab. The
    /// agent's tab stays its own.
    pub(super) fn view_tab(&mut self, tab: String, cx: &mut Context<'_, Self>) {
        let agent_on = self.browser(cx).and_then(|browser| browser.current);
        self.viewing = Some(Viewing { tab, agent_on });
        // A tab picked after New tab replaces it: the new tab shows as its
        // own tab once the browser lists it.
        self.driving.new_tab = None;
        self.sync(cx);
    }

    /// Watches the tab to show, as the browser, the panel and the
    /// connection now are: a new watch for another tab or connection, none
    /// while the tab is off screen or the browser isn't running.
    fn sync(&mut self, cx: &mut Context<'_, Self>) {
        let driving = self.driving(cx);
        if driving {
            self.drives(cx);
        } else {
            self.stop_driving();
        }
        let browser = self.browser(cx);
        self.settle_new_tab(browser.as_ref(), cx);
        // A refused address goes with the field that showed it.
        if !driving && !takes_address(browser.as_ref()) && self.driving.opening.is_none() {
            self.driving.entered = None;
        }
        // The agent moved: the panel follows it again.
        let agent_on = browser.as_ref().map(|browser| &browser.current);
        if self
            .viewing
            .as_ref()
            .is_some_and(|viewing| agent_on != Some(&viewing.agent_on))
        {
            self.viewing = None;
        }
        self.settle_refusals(browser.as_ref());
        if !self.is_live(cx) {
            self.forget_typed();
        }
        let tab = browser.and_then(|browser| self.shown_tab(&browser));
        if self.frames.of(tab.as_deref().unwrap_or_default()).is_none() {
            self.frames.clear();
        }
        let followed = followed(&self.view, cx);
        if let Some((daemon, _)) = &followed {
            self.drop_held(daemon);
            // What failed on another connection may have failed with it.
            self.stopped.take_if(|stopped| {
                tab.as_ref() != Some(&stopped.tab) || !stopped.daemon.is_same_connection(daemon)
            });
        }
        let wanted = tab
            .filter(|_| self.visibility == Visibility::Shown)
            .zip(
                self.area
                    .get()
                    .filter(|&(width, height)| width > 0 && height > 0),
            )
            .zip(followed);
        let Some(((tab, area), (daemon, session))) = wanted else {
            self.stop();
            cx.notify();
            return;
        };
        let same = self
            .watch
            .as_ref()
            .is_some_and(|watch| watch.tab == tab && watch.daemon.is_same_connection(&daemon));
        if !same {
            self.stop();
            self.start(daemon, &session, tab, area, cx);
        }
        cx.notify();
    }

    /// Notes the frame's area laid out at `area` device pixels, sizes the
    /// tabs to it as it resizes while the person drives, places the frame
    /// in it again, and [`Self::refit`]s the watch to it.
    fn laid_out(&mut self, area: (u32, u32), cx: &mut Context<'_, Self>) {
        let before = self.area.replace(Some(area));
        if before == Some(area) {
            return;
        }
        // The view's first layout is no resize: the tabs keep the size the
        // person's take-over, on whichever client, gave them.
        if before.is_some() {
            self.size_tabs(cx);
        }
        cx.notify();
        if self.watch.is_none() {
            // The first layout: what to watch for is known now.
            self.sync(cx);
        } else {
            self.refit(cx);
        }
    }

    /// Watches again for the area's size once it keeps it for
    /// [`RESIZE_SETTLE`], if the live watch's frames don't suit it
    /// ([`GROW`], [`SHRINK`]), or the watch failed.
    fn refit(&mut self, cx: &mut Context<'_, Self>) {
        let (Some(watch), Some(area)) = (&self.watch, self.area.get()) else {
            return;
        };
        let suits = match watch.state {
            // The daemon never scales frames up: past the viewport's own
            // size, larger frames can't come.
            Watch::Live(viewport) => {
                let ratio = fit(area, viewport).min(1.) / fit(watch.max, viewport).min(1.);
                (SHRINK..=GROW).contains(&ratio)
            }
            Watch::Failed(_) => false,
            Watch::Asking | Watch::Ended => true,
        };
        if suits {
            self.resize = None;
            return;
        }
        self.resize = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESIZE_SETTLE).await;
            let _ = this.update(cx, |this, cx| {
                this.stop();
                this.sync(cx);
            });
        }));
    }

    /// Asks the daemon to watch `tab`, with frames to fit `max`, and draws
    /// each frame as it comes.
    fn start(
        &mut self,
        daemon: Daemon,
        session: &SessionId,
        tab: String,
        max: (u32, u32),
        cx: &mut Context<'_, Self>,
    ) {
        let (asking, session, shown) = (daemon.clone(), session.clone(), tab.clone());
        let task = cx.spawn(async move |this, cx| {
            let watch = match asking.watch_browser(&session, &shown, max.0, max.1).await {
                Ok(watch) => watch,
                Err(error) => {
                    let why = Watch::Failed(error.to_string().into());
                    let _ = this.update(cx, |this, cx| this.set_state(why, cx));
                    return;
                }
            };
            let live = Watch::Live(watch.viewport());
            if this
                .update(cx, |this, cx| this.set_state(live, cx))
                .is_err()
            {
                return;
            }
            Self::stream(watch, asking, shown, &this, cx).await;
            let _ = this.update(cx, |this, cx| this.set_state(Watch::Ended, cx));
        });
        self.watch = Some(Watching {
            daemon,
            tab,
            max,
            state: Watch::Asking,
            cursor: None,
            _task: task,
        });
    }

    /// Decodes and shows each of `watch`'s frames, of tab `tab`, and the
    /// page's cursor it sends, until the watch ends or the surface goes.
    async fn stream(
        mut watch: BrowserWatch,
        daemon: Daemon,
        tab: String,
        this: &WeakEntity<Self>,
        cx: &mut AsyncApp,
    ) {
        let started = watch.viewport();
        while let Some(watched) = watch.next().await {
            let frame = match watched {
                BrowserWatched::Frame(frame) => frame,
                BrowserWatched::Cursor(cursor) => {
                    if this
                        .update(cx, |this, cx| this.show_page_cursor(cursor, cx))
                        .is_err()
                    {
                        return;
                    }
                    continue;
                }
            };
            let (seq, named) = (frame.seq, frame.viewport);
            let image = cx.background_spawn(async move { decode(&frame) }).await;
            let ack = Ack {
                daemon: daemon.clone(),
                watch: watch.id().clone(),
                seq,
            };
            // A frame that didn't decode is acked all the same, so the
            // daemon sends the next.
            let shown = this.update(cx, |this, cx| {
                // A frame that names no viewport, as from a rho before
                // 3.11, shows the one the tab was last seen at.
                let viewport = named.or_else(|| this.live()).unwrap_or(started);
                if let Some(image) = image {
                    this.frames.show(&tab, Frame { image, viewport });
                }
                this.owed = Some(ack);
                this.resized(viewport, cx);
                cx.notify();
            });
            if shown.is_err() {
                return;
            }
        }
    }

    /// The viewport the watched tab was last seen at.
    fn live(&self) -> Option<BrowserViewport> {
        match self.watch.as_ref().map(|watch| &watch.state) {
            Some(Watch::Live(viewport)) => Some(*viewport),
            _ => None,
        }
    }

    /// Where the frame on screen is drawn, in the viewport it shows: each
    /// frame names its own, so one drawn before the tabs resized still
    /// maps input right. Before the first frame, the watch's.
    fn drawn(&self, cx: &App) -> Option<Drawn> {
        let viewport = self
            .frames
            .on_screen()
            .map(|frame| frame.viewport)
            .or_else(|| self.live())?;
        let driver = self
            .browser(cx)
            .map_or(BrowserDriver::Agent, |browser| browser.driver);
        Some(place(self.frame_box.get()?, viewport, driver))
    }

    /// Notes that the watched tab renders at `viewport` now, as a person
    /// resized it or handed it back, and [`Self::refit`]s the watch to it.
    fn resized(&mut self, viewport: BrowserViewport, cx: &mut Context<'_, Self>) {
        if let Some(Watching {
            state: Watch::Live(live),
            ..
        }) = &mut self.watch
        {
            if *live != viewport {
                *live = viewport;
                self.refit(cx);
            }
        }
    }

    /// Notes the watch's new state; a live watch checks that its frames
    /// suit the area as it is now, which may have changed while it was
    /// asked for.
    fn set_state(&mut self, state: Watch, cx: &mut Context<'_, Self>) {
        if let Some(watch) = &mut self.watch {
            // A refused watch waits for Retry or a resize: asking again by
            // itself, it would be refused over and over.
            let refused = matches!(state, Watch::Failed(_));
            match &state {
                Watch::Live(_) => self.stopped = None,
                Watch::Failed(why) => {
                    self.stopped = Some(Stopped {
                        daemon: watch.daemon.clone(),
                        tab: watch.tab.clone(),
                        why: why.clone(),
                    });
                }
                Watch::Asking | Watch::Ended => {}
            }
            watch.state = state;
            if !refused {
                self.refit(cx);
            }
        }
        cx.notify();
    }

    /// Ends the watch, if there is one; its frames stop at once.
    fn stop(&mut self) {
        self.resize = None;
        self.watch = None;
        self.owed = None;
        self.forget_typed();
    }

    /// The tab on screen's frame, for UI tests.
    #[cfg(test)]
    pub(crate) fn frame(&self) -> Option<std::sync::Arc<gpui_kit::RenderImage>> {
        self.frames
            .on_screen()
            .map(|frame| Arc::clone(&frame.image))
    }

    /// Measures the frame's box as it is laid out, in every state, so a
    /// take-over that starts the browser knows the size to ask for; while
    /// the person drives a tab on screen, it also takes their input
    /// method's text and follows the mouse anywhere on the window.
    fn measure(
        &self,
        driver: BrowserDriver,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement {
        let (area, frame_box, weak, scale) = (
            Rc::clone(&self.area),
            Rc::clone(&self.frame_box),
            cx.entity().downgrade(),
            window.scale_factor(),
        );
        let (entity, focus) = (cx.entity(), self.driving.focus.clone());
        canvas(
            move |bounds, _, cx| {
                frame_box.set(Some(bounds));
                let device = bounds.size.to_device_pixels(scale);
                let length = |side: DevicePixels| u32::try_from(side.0).unwrap_or(0);
                let size = (length(device.width), length(device.height));
                if area.get() != Some(size) {
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| this.laid_out(size, cx));
                    });
                }
            },
            move |bounds, (), window, cx| {
                if driver != BrowserDriver::User {
                    return;
                }
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                // Raw GPUI: a div hears only the pointer over it, and a
                // drag goes on past the frame until its button comes up.
                let moves = entity.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        moves.update(cx, |this, cx| this.mouse_move(event, window, cx));
                    }
                });
                let ups = entity.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        ups.update(cx, |this, cx| this.mouse_up(event, cx));
                    }
                });
            },
        )
        .size_full()
    }

    /// Watches the tab on screen again, as Retry asks.
    fn retry(&mut self, cx: &mut Context<'_, Self>) {
        self.stop();
        self.sync(cx);
    }

    /// The session's connection, if it isn't up: what the panel shows is as
    /// it was then.
    fn down(&self, cx: &App) -> Option<Down> {
        match self.view.upgrade()?.read(cx).link() {
            Link::Following => None,
            Link::Reconnecting | Link::Waiting(_) => Some(Down::Reconnecting),
            Link::Lost | Link::Refused(_) => Some(Down::Lost),
        }
    }

    /// Runs `act`, an overflow menu's item, unless the connection went down
    /// with the menu open.
    fn while_connected(
        &mut self,
        cx: &mut Context<'_, Self>,
        act: impl FnOnce(&mut Self, &mut Context<'_, Self>),
    ) {
        if self.down(cx).is_none() {
            act(self, cx);
        }
    }

    /// Whether the page is on screen as it now is. Input to one that isn't,
    /// its connection down or its watch refused, would act on it unseen,
    /// some of it only once a stalled connection moves again.
    fn is_live(&self, cx: &App) -> bool {
        self.down(cx).is_none() && self.stopped.is_none()
    }

    /// Retry, which watches the page again.
    fn retry_button(id: &'static str, cx: &Context<'_, Self>) -> Button {
        Button::new(id)
            .outline()
            .with_size(TOOL)
            .icon(Lucide::RotateCw)
            .label("Retry")
            .on_click(cx.listener(|this, _, _, cx| this.retry(cx)))
    }

    /// Why the daemon refused the watch of the tab on screen, if it did and
    /// none is asked for anew.
    fn watch_refused(&self) -> Option<&SharedString> {
        match &self.watch.as_ref()?.state {
            Watch::Failed(why) => Some(why),
            _ => None,
        }
    }

    /// In place of a page whose watch the daemon refused, `why` in its
    /// tooltip.
    fn cannot_show(why: SharedString, cx: &Context<'_, Self>) -> AnyElement {
        div()
            .id("browser-refused-why")
            .flex_1()
            .min_h_0()
            .tooltip(chrome::whole(why))
            .child(state_of(
                "browser-refused",
                Icon::new(Lucide::TriangleAlert),
                "Can't show this page",
                Some(Self::retry_button("browser-retry", cx).into_any_element()),
                cx,
            ))
            .into_any_element()
    }

    /// A new tab's page before the browser lists it: empty.
    fn blank_page(&self, window: &Window, cx: &App) -> AnyElement {
        div()
            .id("browser-blank")
            .test_support()
            .relative()
            .flex_1()
            .min_h_0()
            .children(self.ring(window, cx))
            .into_any_element()
    }

    /// The ring over the edges of a page the person drives, twice as thick
    /// while what they type goes to it. A line of the panel's color inside
    /// sets it off from any page, as a theme's green can be as light as one.
    fn ring(&self, window: &Window, cx: &App) -> Option<impl IntoElement> {
        let theme = cx.theme();
        let typing = self.driving.focus.is_focused(window);
        (self.driving(cx) && self.is_live(cx)).then(|| {
            let ring = div()
                .id("browser-ring")
                .test_support()
                .size_full()
                .map(|ring| {
                    if typing {
                        ring.border_2()
                    } else {
                        ring.border_1()
                    }
                })
                .border_color(theme.success)
                .child(div().size_full().border_1().border_color(theme.background));
            // The panel's edge, which resizes it, draws a line over the
            // page's first pixel: the ring starts after it.
            div()
                .absolute()
                .inset_0()
                .border_l_1()
                .border_color(theme.border)
                .child(ring)
        })
    }

    /// The tab's page: its frame, placed as [`Self::drawn`] says, or while
    /// none has come, nothing.
    fn view(&self, tab: &str, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let theme = cx.theme();
        let placed = self.drawn(cx).zip(self.frame_box.get());
        let on_page = |drawn: Drawn, frame_box: Bounds<Pixels>| {
            let at = drawn.origin - frame_box.origin;
            div()
                .absolute()
                .left(at.x)
                .top(at.y)
                .w(drawn.size.width)
                .h(drawn.size.height)
        };
        let frame = self.frames.of(tab).zip(placed);
        let page = frame.map(|(frame, (drawn, frame_box))| {
            on_page(drawn, frame_box)
                // Over the page alone: the bars beside it send no input, so
                // no cursor of theirs comes.
                .when_some(
                    self.page_cursor().filter(|_| self.is_live(cx)),
                    Styled::cursor,
                )
                // A mark ends at the page's edge.
                .overflow_hidden()
                .child(
                    img(ImageSource::Render(Arc::clone(&frame.image)))
                        .object_fit(ObjectFit::Fill)
                        .size_full()
                        .id("browser-frame")
                        .test_support(),
                )
                .children(self.mark(tab, drawn, window, cx))
                .when(self.down(cx).is_some(), |page| {
                    page.child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(theme.background.opacity(STALE_COVER)),
                    )
                })
        });
        // Where the page stops short of the panel, a line ends it: this
        // one's other sides are past the edge.
        let edge = frame.map(|(_, (drawn, frame_box))| {
            on_page(drawn, frame_box).child(
                div()
                    .absolute()
                    .inset_neg_px()
                    .border_1()
                    .border_color(theme.border),
            )
        });
        let ring = self.ring(window, cx).map(|ring| match placed {
            // On the page's edges, or the box's where it cuts the page off.
            Some((drawn, frame_box)) => {
                let size = drawn.size.min(&frame_box.size);
                on_page(Drawn { size, ..drawn }, frame_box).child(ring)
            }
            // The page's size isn't known yet.
            None => div().absolute().inset_0().child(ring),
        });
        // Only the person's page takes keys. It keeps them from the app while
        // it isn't live, as what they type isn't for that. Shift+Tab from
        // where Esc left the keyboard goes back past the page, not into it
        // again.
        let takes_keys = self.driving(cx);
        let released = &self.driving.released;
        let focus =
            (self.driving.focus.clone()).tab_stop(takes_keys && !released.is_focused(window));
        let view = div()
            .flex_1()
            .min_h_0()
            .id("browser-view")
            .test_support()
            .role(Role::Document)
            .when_some(
                self.title_of(tab, cx),
                StatefulInteractiveElement::aria_label,
            )
            .when(takes_keys, |view| view.key_context(drive::KEY_CONTEXT))
            .track_focus(&focus)
            .relative()
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_scroll(cx.listener(|this, event, _, cx| this.scroll(event, cx)))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|this, event, _, cx| this.key_up(event, cx)))
            .child(
                div()
                    .id("browser-area")
                    .test_support()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .children(edge)
                    .children(page)
                    .children(ring),
            );
        v_flex()
            .flex_1()
            .min_h_0()
            .child(view)
            .child(div().absolute().size_0().track_focus(released))
            .into_any_element()
    }

    /// The title of the browser's tab `tab`, or its address.
    fn title_of(&self, tab: &str, cx: &App) -> Option<String> {
        let browser = self.browser(cx)?;
        let tab = browser.tabs.iter().find(|listed| listed.tab == tab)?;
        Some(tabs::title(tab).to_owned())
    }
}

/// How large `area` draws a frame of `viewport`, scaled to fit: 1 at the
/// viewport's own size.
fn fit(area: (u32, u32), viewport: BrowserViewport) -> f64 {
    let width = f64::from(area.0) / f64::from(viewport.width.max(1));
    let height = f64::from(area.1) / f64::from(viewport.height.max(1));
    width.min(height)
}

/// What the surface shows in place of a page: an icon and a few words, over
/// `action` if one helps.
fn state_of(
    id: &'static str,
    icon: impl IntoElement,
    text: &'static str,
    action: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let icon = div().text_color(cx.theme().muted_foreground).child(icon);
    div()
        .id(id)
        .test_support()
        .flex_1()
        .min_h_0()
        .size_full()
        .child(message_with_action(
            text,
            Some(icon.into_any_element()),
            action,
        ))
        .into_any_element()
}

/// Whether the address takes a URL to start `browser`: none runs or
/// starts, as rho's take-over starts a browser that isn't running.
fn takes_address(browser: Option<&SessionBrowser>) -> bool {
    browser.is_none_or(|browser| {
        !matches!(
            browser.state,
            BrowserState::Running | BrowserState::Starting
        )
    })
}

/// What the surface shows in place of a tab while `browser` has none to
/// show: it isn't running, or has no tabs, when the person driving may
/// open one with `new_tab`.
fn no_tab(
    browser: Option<&SessionBrowser>,
    new_tab: Option<AnyElement>,
    cx: &Context<'_, BrowserSurface>,
) -> AnyElement {
    let restart = |label: &'static str| {
        Button::new("browser-restart")
            .outline()
            .small()
            .label(label)
            .on_click(cx.listener(|this, _, _, cx| this.restart_browser(cx)))
            .into_any_element()
    };
    let globe = || Icon::new(Lucide::Globe);
    match browser.map(|browser| browser.state) {
        Some(BrowserState::Running) => {
            state_of("browser-no-tabs", globe(), "No tabs open", new_tab, cx)
        }
        Some(BrowserState::Starting) => {
            state_of("browser-starting", Spinner::new(), "Starting…", None, cx)
        }
        Some(BrowserState::Unloaded) => state_of(
            "browser-unloaded",
            globe(),
            "Browser closed",
            Some(restart("Reopen")),
            cx,
        ),
        Some(BrowserState::Crashed) => state_of(
            "browser-crashed",
            Icon::new(Lucide::TriangleAlert),
            "Browser crashed",
            Some(restart("Restart")),
            cx,
        ),
        // Not started, or a state a newer daemon added.
        _ => state_of("browser-not-started", globe(), "No page open", None, cx),
    }
}

impl Render for BrowserSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.keyboard_follows_focus(window, cx);
        let browser = self.browser(cx);
        let line = IconLine::of(rems(0.75), window, cx);
        let shown = browser.as_ref().and_then(|browser| self.shown_tab(browser));
        let tab = browser
            .as_ref()
            .zip(shown.as_deref())
            .and_then(|(browser, shown)| browser.tabs.iter().find(|tab| tab.tab == shown));
        let running = browser
            .as_ref()
            .filter(|browser| browser.state == BrowserState::Running);
        let driving = self.driving(cx);
        let down = self.down(cx);
        // Who drives shows while the browser runs, and while the person
        // drives, which rho keeps through an unload or a crash: Hand back
        // lets the agent's waiting call go on.
        let driver = browser
            .as_ref()
            .filter(|browser| browser.state == BrowserState::Running || driving)
            .map(|browser| browser.driver);
        // A tab the person opened shows at once, before the browser lists
        // it: its tab, an empty page and the address.
        let new_tab = self.driving.new_tab.is_some();
        let drawn = shown
            .as_deref()
            .is_some_and(|tab| self.frames.of(tab).is_some());
        // A watch that ended did so with its connection, which `down` says.
        let refused = self.watch_refused().cloned();
        let loading = down.is_none()
            && (new_tab
                || tab.is_some_and(|tab| self.loads(tab))
                || shown.is_some() && !drawn && refused.is_none());
        let tab = tab.cloned();
        let tabs = running.and_then(|browser| self.tabs(browser, shown.as_deref(), window, cx));
        // The selected tab opens into the toolbar, in one color.
        let ground = if tabs.is_some() {
            cx.theme().tab_active
        } else {
            cx.theme().background
        };
        let toolbar = self.toolbar(tab.as_ref(), driver, ground, line, window, cx);
        // Only a tab on screen takes the person's input.
        let on_tab = driver.filter(|_| shown.is_some());
        let measure = self.measure(on_tab.unwrap_or(BrowserDriver::Agent), window, cx);
        let stopped = (self.stopped.as_ref()).filter(|_| drawn);
        let stopped = stopped.map(|stopped| stopped.why.clone());
        let refused = refused.filter(|_| !drawn && down.is_none());
        // A page on its way has the keyboard already, as Enter in the address
        // gives it.
        let awaited = ((shown.is_none() || refused.is_some())
            && self.driving.focus.is_focused(window))
        .then(|| self.driving.focus.clone().tab_stop(false));
        let body = match shown.as_deref() {
            Some(tab) => match refused {
                // Outside the page's view, which takes the keys: Retry's
                // are no input to a page the person can't see.
                Some(why) => Self::cannot_show(why, cx),
                None => self.view(tab, window, cx),
            },
            None if down.is_some() => div().into_any_element(),
            None if new_tab => self.blank_page(window, cx),
            None => no_tab(
                browser.as_ref(),
                driving.then(|| Self::open_tab_button(cx)),
                cx,
            ),
        };
        // Over the page's view, which keeps the keyboard if it has it.
        let undrawn = down.filter(|_| !drawn).map(|down| {
            let says = state_of("browser-down", down.mark(), down.says(), None, cx);
            div().absolute().inset_0().child(says)
        });
        // The page's box, measured over whatever the body shows.
        let body = v_flex()
            .relative()
            .flex_1()
            .min_h_0()
            // A press on the page lets go of the address, and of why it was
            // refused.
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| this.forget_url_refusal(cx)))
            .when_some(awaited, |body, focus| body.track_focus(&focus))
            .child(body)
            .children(undrawn)
            .child(
                div()
                    .id("browser-box")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .child(measure),
            )
            .when(loading, |body| {
                // Along the toolbar's lower edge, clear of the ring.
                body.child(
                    div().absolute().top_neg_0p5().left_0().right_0().child(
                        Progress::new("browser-loading")
                            .accessibility_label("Loading")
                            .loading(true)
                            .h_0p5()
                            .rounded_none(),
                    ),
                )
            })
            .children(self.url_notice(cx))
            .children(self.page_notices(stopped, down.filter(|_| drawn), cx));
        v_flex()
            .id("browser")
            .test_support()
            .size_full()
            .children(tabs)
            .child(toolbar)
            .child(body)
            // Drops replaced frames and acks in every state, a tab's or not.
            .child(self.frames.settle_on_paint(self.owed.take()))
    }
}
