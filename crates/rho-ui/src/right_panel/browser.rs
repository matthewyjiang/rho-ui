//! The Browser surface: the session's browser, which rho's daemon runs for
//! its browser tools, as the agent drives it. Its tabs show as chips above
//! a toolbar with the tab's address and who drives, then the tab itself,
//! streamed from the daemon ([`rho_ui_core::BrowserWatch`]) and scaled to
//! fit. While the browser starts, after it unloaded or crashed, or with no
//! tab open, it says so instead.
//!
//! The surface shows the browser's current tab, or one a browser call's
//! Show in the transcript asked for, until the agent moves, and marks where
//! the agent's newest call acted ([`marks`]). While the agent drives, it
//! is read-only: the person takes it over with Take over, or by typing an
//! address while it isn't running, and then drives it from here
//! ([`drive`]), the page rendered at the panel's size. The surface
//! watches its tab only while it is on screen and the browser runs, as a
//! watch keeps the daemon's browser from unloading; a watch never starts
//! the browser.

mod chrome;
mod drive;
mod frame;
mod marks;

use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle},
    h_flex,
    input::{InputState, Paste},
    live_region::LiveRegion,
    progress::Progress,
    skeleton::Skeleton,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, img, rems, size, transparent_black, AnyElement, App, AppContext as _, AsyncApp,
    Bounds, Context, DevicePixels, DispatchPhase, Div, ElementInputHandler, Entity, ImageSource,
    InteractiveElement as _, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, ObjectFit,
    ParentElement as _, Pixels, Render, Role, ScrollHandle, SharedString, Size,
    StatefulInteractiveElement, Styled, StyledImage as _, Subscription, Task, WeakEntity, Window,
};
use rho_ui_core::{
    BrowserCursor, BrowserDriver, BrowserState, BrowserViewport, BrowserWatch, BrowserWatched,
    Daemon, SessionBrowser, SessionId,
};

pub(crate) use self::drive::KEY_CONTEXT;
use self::frame::{decode, place, Ack, Drawn, Frame, Frames};
use super::{followed, Visibility};
use crate::{
    design::{space, IconLine},
    session_view::SessionView,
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

pub(crate) struct BrowserSurface {
    /// The session's view, whose session reports the browser.
    view: WeakEntity<SessionView>,
    visibility: Visibility,
    watch: Option<Watching>,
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
    /// A tab a browser call's Show asked for, shown until the agent moves.
    viewing: Option<Viewing>,
    /// The address field while the person drives, made the first time.
    url: Option<Entity<InputState>>,
    url_typed: Option<Subscription>,
    /// What fits in the toolbar at its width as last laid out.
    toolbar_room: Rc<Cell<chrome::Room>>,
    /// The tab chips' row, as scrolled.
    tab_row: ScrollHandle,
    revealed: Option<chrome::Revealed>,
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

/// A tab a browser call's Show asked for, and the agent's tab when it
/// did: the panel follows the agent again once it moves.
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
            toolbar_room: Rc::default(),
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
            self.visibility = visibility;
            self.sync(cx);
        }
    }

    fn browser(&self, cx: &gpui_kit::App) -> Option<SessionBrowser> {
        self.view.upgrade()?.read(cx).browser().cloned()
    }

    /// The tab to show of `browser`, while it runs and no new tab the
    /// person opened is on its way: the one a browser call's Show asked
    /// for until the agent moves, else the agent's, else the first.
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

    /// Follows the browser's current tab again, as the agent-elsewhere
    /// note asks.
    fn follow_agent(&mut self, cx: &mut Context<'_, Self>) {
        self.viewing = None;
        self.sync(cx);
    }

    /// Shows tab `tab`, as a browser call's Show asks, until the agent
    /// moves to another tab. The agent's tab stays its own.
    pub(super) fn view_tab(&mut self, tab: String, cx: &mut Context<'_, Self>) {
        let agent_on = self.browser(cx).and_then(|browser| browser.current);
        self.viewing = Some(Viewing { tab, agent_on });
        // A tab picked after New tab replaces it: the new tab shows as its
        // own chip once the browser lists it.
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
            self.driving.url_refused = None;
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
        let tab = browser.and_then(|browser| self.shown_tab(&browser));
        if self.frames.of(tab.as_deref().unwrap_or_default()).is_none() {
            self.frames.clear();
        }
        let wanted = tab
            .filter(|_| self.visibility == Visibility::Shown)
            .zip(
                self.area
                    .get()
                    .filter(|&(width, height)| width > 0 && height > 0),
            )
            .zip(followed(&self.view, cx));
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
    /// asked for. A refused one drops the frame of the watch before, which
    /// would never change again, and says why until Retry or a resize.
    fn set_state(&mut self, state: Watch, cx: &mut Context<'_, Self>) {
        if let Some(watch) = &mut self.watch {
            let refused = matches!(state, Watch::Failed(_));
            watch.state = state;
            if refused {
                self.frames.clear();
            } else {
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
        // Until the next draw the frame still has the keyboard after a
        // refusal took it off screen: text is no input to a hidden page.
        let hidden = self.cannot_show().is_some();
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
                if !hidden {
                    let handler = ElementInputHandler::new(bounds, entity.clone());
                    window.handle_input(&focus, handler, cx);
                }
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

    /// A new tab's page before the browser lists it: a skeleton of the
    /// page, in the ring that says the person drives.
    fn blank_page(cx: &Context<'_, Self>) -> AnyElement {
        page_box(BrowserDriver::User, cx)
            .id("browser-blank")
            .test_support()
            .child(Skeleton::new().size_full())
            .into_any_element()
    }

    /// Why the tab on screen can't be shown, if the daemon refused its watch.
    fn cannot_show(&self) -> Option<SharedString> {
        let watch = self.watch.as_ref()?;
        match &watch.state {
            Watch::Failed(why) => Some(why.clone()),
            _ => None,
        }
    }

    /// The tab's frame, placed as [`Self::drawn`] says, or while none has
    /// come, a skeleton of it.
    fn view(
        &self,
        tab: &str,
        driver: BrowserDriver,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let state = self.watch.as_ref().map(|watch| &watch.state);
        let placed = self.drawn(cx).zip(self.frame_box.get());
        let content = match (self.frames.of(tab), state) {
            (Some(frame), _) => match placed {
                Some((drawn, frame_box)) => {
                    let at = drawn.origin - frame_box.origin;
                    div()
                        .absolute()
                        .left(at.x)
                        .top(at.y)
                        .w(drawn.size.width)
                        .h(drawn.size.height)
                        // Over the page alone: the bars beside it send no
                        // input, so no cursor of theirs comes.
                        .when_some(self.page_cursor(), Styled::cursor)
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
                        .into_any_element()
                }
                // Not laid out yet: the next frame places it.
                None => div().into_any_element(),
            },
            (None, Some(Watch::Live(viewport))) => {
                let ratio = aspect(size(
                    DevicePixels(i32::try_from(viewport.width).unwrap_or(i32::MAX)),
                    DevicePixels(i32::try_from(viewport.height).unwrap_or(i32::MAX)),
                ));
                div()
                    .id("browser-waiting")
                    .test_support()
                    .size_full()
                    .flex()
                    .items_start()
                    .child(Skeleton::new().w_full().h_auto().aspect_ratio(ratio))
                    .into_any_element()
            }
            (None, _) => div()
                .id("browser-waiting")
                .test_support()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(Spinner::new())
                .into_any_element(),
        };
        // Only the person's page takes keys. Shift+Tab from where Esc left
        // the keyboard goes back past the page, not into it again.
        let takes_keys = driver == BrowserDriver::User;
        let released = &self.driving.released;
        let focus =
            (self.driving.focus.clone()).tab_stop(takes_keys && !released.is_focused(window));
        let typing = takes_keys && focus.is_focused(window);
        let page = page_box(driver, cx)
            .id("browser-view")
            .test_support()
            .role(Role::Document)
            .when_some(
                self.title_of(tab, cx),
                StatefulInteractiveElement::aria_label,
            )
            .when(takes_keys, |page| page.key_context(drive::KEY_CONTEXT))
            .track_focus(&focus)
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            .relative()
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
                    .child(content),
            )
            .when(typing, |page| page.child(keyboard_ring(cx)));
        v_flex()
            .flex_1()
            .min_h_0()
            .child(page)
            .child(div().absolute().size_0().track_focus(released))
            .into_any_element()
    }

    /// The title of the browser's tab `tab`, or its address.
    fn title_of(&self, tab: &str, cx: &App) -> Option<String> {
        let browser = self.browser(cx)?;
        let tab = browser.tabs.iter().find(|listed| listed.tab == tab)?;
        Some(chrome::title(tab).to_owned())
    }
}

/// Insets the tab's view from the body's edges, the same in every state
/// and for either driver, so the frame's box keeps its size as the
/// browser starts or the person takes over: the box a person's tabs are
/// sized to.
fn framed<E: Styled>(element: E) -> E {
    element.p(space::SIBLING).border_2()
}

/// The box a tab's page fills, [`framed`], ringed while the person drives
/// (`driver`) to say their input goes to the page.
fn page_box(driver: BrowserDriver, cx: &App) -> Div {
    let theme = cx.theme();
    framed(div())
        .flex_1()
        .min_h_0()
        .bg(theme.muted)
        .border_color(if driver == BrowserDriver::User {
            theme.success
        } else {
            transparent_black()
        })
}

/// A second ring, between [`page_box`]'s and the page, while what the person
/// types goes to the page.
fn keyboard_ring(cx: &App) -> Div {
    div()
        .absolute()
        .inset(rems(0.1875))
        .border_2()
        .border_color(cx.theme().ring)
}

/// The width over the height of a frame of `sides`.
fn aspect(sides: Size<DevicePixels>) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        clippy::as_conversions,
        reason = "a frame's sides are far below 2^24"
    )]
    let side = |side: DevicePixels| side.0.max(1) as f32;
    side(sides.width) / side(sides.height)
}

/// How large `area` draws a frame of `viewport`, scaled to fit: 1 at the
/// viewport's own size.
fn fit(area: (u32, u32), viewport: BrowserViewport) -> f64 {
    let width = f64::from(area.0) / f64::from(viewport.width.max(1));
    let height = f64::from(area.1) / f64::from(viewport.height.max(1));
    width.min(height)
}

/// A state of the browser with no tab to show: an icon and a title.
fn state_of(id: &'static str, icon: impl IntoElement, title: &'static str) -> AnyElement {
    acting_state(id, icon, title, None, None)
}

/// As [`state_of`], with optional detail, and `action` under the header.
fn acting_state(
    id: &'static str,
    icon: impl IntoElement,
    title: &'static str,
    text: Option<SharedString>,
    action: Option<AnyElement>,
) -> AnyElement {
    let header = EmptyHeader::new()
        .media(EmptyMedia::new().child(icon))
        .title(EmptyTitle::new().child(title));
    let header = match text {
        Some(text) => header.description(EmptyDescription::new().child(text)),
        None => header,
    };
    let empty = Empty::new().h_full().header(header);
    div()
        .id(id)
        .test_support()
        .flex_1()
        .min_h_0()
        .child(match action {
            Some(action) => empty.content(EmptyContent::new().child(action)),
            None => empty,
        })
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
fn no_tab(browser: Option<&SessionBrowser>, new_tab: Option<AnyElement>) -> AnyElement {
    let not_started = || {
        state_of(
            "browser-not-started",
            Icon::new(Lucide::Globe),
            "No page open",
        )
    };
    let Some(browser) = browser else {
        return not_started();
    };
    match browser.state {
        BrowserState::Running if browser.driver == BrowserDriver::User => acting_state(
            "browser-no-tabs",
            Icon::new(Lucide::AppWindow),
            "No tabs open",
            None,
            new_tab,
        ),
        BrowserState::Running => state_of(
            "browser-no-tabs",
            Icon::new(Lucide::AppWindow),
            "No tabs open",
        ),
        BrowserState::Starting => state_of("browser-starting", Spinner::new(), "Starting…"),
        // How long it sat idle is rho's `[browser] unload_idle_after`,
        // which nothing on the wire says.
        BrowserState::Unloaded => state_of(
            "browser-unloaded",
            Icon::new(Lucide::Globe),
            "Closed while idle",
        ),
        BrowserState::Crashed => state_of(
            "browser-crashed",
            Icon::new(Lucide::TriangleAlert),
            "Browser crashed",
        ),
        // Not started, or a state a newer daemon added.
        _ => not_started(),
    }
}

impl BrowserSurface {
    /// Asks again for the watch the daemon refused.
    fn retry_button(cx: &Context<'_, Self>) -> AnyElement {
        Button::new("browser-retry")
            .outline()
            .small()
            .label("Retry")
            .on_click(cx.listener(|this, _, _, cx| {
                this.stop();
                this.sync(cx);
            }))
            .into_any_element()
    }

    /// The line under the tab, or a new one on its way, so the page's box
    /// keeps its size: its stream, a refused action, and, on a tab Show
    /// asked for, where the agent is meanwhile.
    fn status_line(
        &self,
        running: Option<&SessionBrowser>,
        shown: Option<&str>,
        cx: &Context<'_, Self>,
    ) -> Option<impl IntoElement> {
        // The watch of the tab before outlasts the click on New tab.
        let watch = self.watch.as_ref().filter(|_| shown.is_some());
        let state = watch.map(|watch| &watch.state);
        let theme = cx.theme();
        let refused = self.driving.refused.clone().map(|why| {
            div()
                .id("browser-action-refused")
                .test_support()
                .min_w_0()
                .tooltip(chrome::whole(why.clone()))
                .child(
                    LiveRegion::new("browser-action-refused-why", why)
                        .truncate()
                        .text_color(theme.danger),
                )
        });
        // A tab Show asked for: where the agent is meanwhile.
        let elsewhere = running.and_then(|browser| {
            let current = browser.current.as_deref()?;
            (shown? != current).then_some(())?;
            let tab = browser.tabs.iter().find(|tab| tab.tab == current)?;
            Some(chrome::title(tab).to_owned())
        });
        let on_page = shown.is_some() || self.driving.new_tab.is_some();
        (on_page || refused.is_some()).then(|| {
            let drawn = shown.is_some_and(|tab| self.frames.of(tab).is_some());
            let said = match state {
                Some(Watch::Live(_)) if drawn => Some("Live"),
                Some(Watch::Ended) => Some("The stream stopped"),
                // The page's place says it, and why.
                Some(Watch::Failed(_)) => None,
                _ => Some("Waiting for the page…"),
            };
            h_flex()
                .id("browser-status")
                .test_support()
                .flex_shrink_0()
                .h_7()
                .px(space::GROUP)
                .gap(space::SIBLING)
                .border_t_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.muted_foreground)
                .children(said.filter(|_| on_page))
                .children(refused)
                .children(elsewhere.map(|title| {
                    div().ml_auto().min_w_0().child(
                        Button::new("browser-agent-elsewhere")
                            .ghost()
                            .xsmall()
                            .icon(Lucide::Bot)
                            .label(format!("The agent is on {title}"))
                            .tooltip("Show the agent's tab")
                            .on_click(cx.listener(|this, _, _, cx| this.follow_agent(cx))),
                    )
                }))
        })
    }
}

impl Render for BrowserSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let browser = self.browser(cx);
        let line = IconLine::of(rems(0.875), window, cx);
        let shown = browser.as_ref().and_then(|browser| self.shown_tab(browser));
        let tab = browser
            .as_ref()
            .zip(shown.as_deref())
            .and_then(|(browser, shown)| browser.tabs.iter().find(|tab| tab.tab == shown));
        let running = browser
            .as_ref()
            .filter(|browser| browser.state == BrowserState::Running);
        let driving = self.driving(cx);
        // Who drives shows while the browser runs, and while the person
        // drives, which rho keeps through an unload or a crash: Hand back
        // lets the agent's waiting call go on.
        let driver = browser
            .as_ref()
            .filter(|browser| browser.state == BrowserState::Running || driving)
            .map(|browser| browser.driver);
        // A tab the person opened shows at once, before the browser lists
        // it: its chip, an empty page and the address.
        let new_tab = self.driving.new_tab.is_some();
        let loading = tab.is_some_and(|tab| self.loads(tab));
        let tab = tab.cloned();
        let toolbar = self.toolbar(tab.as_ref(), driver, line, window, cx);
        let chips = running
            .filter(|browser| !browser.tabs.is_empty() || new_tab)
            .map(|browser| self.chips(browser, shown.as_deref(), window, cx));
        // Only a tab on screen takes the person's input.
        let on_tab = driver.filter(|_| shown.is_some());
        let measure = self.measure(on_tab.unwrap_or(BrowserDriver::Agent), window, cx);
        let cannot_show = self.cannot_show();
        let body = match (shown.as_deref(), cannot_show) {
            // Outside the page's view, which takes the keys: Retry's are
            // no input to a page the person can't see.
            (Some(_), Some(why)) => acting_state(
                "browser-refused",
                Icon::new(Lucide::TriangleAlert),
                "Can't show this page",
                Some(why),
                Some(Self::retry_button(cx)),
            ),
            (Some(tab), None) => self.view(tab, driver.unwrap_or(BrowserDriver::Agent), window, cx),
            (None, _) if new_tab => Self::blank_page(cx),
            (None, _) => no_tab(browser.as_ref(), driving.then(|| Self::open_tab_button(cx))),
        };
        // The frame's box, measured over whatever the body shows.
        let body = v_flex()
            .relative()
            .flex_1()
            .min_h_0()
            // A press on the page lets go of the address, and of why it was
            // refused.
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| this.forget_url_refusal(cx)))
            .child(body)
            .child(
                framed(div().absolute().inset_0())
                    .border_color(transparent_black())
                    .child(
                        div()
                            .id("browser-box")
                            .test_support()
                            .size_full()
                            .child(measure),
                    ),
            )
            // Over the body's top edge, so a page loading never resizes
            // the frame's box, and with it the person's tabs; inside the
            // ring that says the person drives.
            .when(loading, |body| {
                body.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_2()
                        .border_color(transparent_black())
                        .child(
                            Progress::new("browser-loading")
                                .accessibility_label("Loading")
                                .loading(true)
                                .h_0p5()
                                .rounded_none(),
                        ),
                )
            })
            .children(
                self.driving
                    .url_refused
                    .clone()
                    .map(|why| chrome::refused_note(why, cx)),
            );
        let status = self.status_line(running, shown.as_deref(), cx);
        v_flex()
            .id("browser")
            .test_support()
            .size_full()
            .children(chips)
            .child(toolbar)
            .child(body)
            .children(status)
            // Drops replaced frames and acks in every state, a tab's or not.
            .child(self.frames.settle_on_paint(self.owed.take()))
    }
}
