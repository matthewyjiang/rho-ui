//! The Browser surface: the session's browser, which rho's daemon runs for
//! its browser tools, as the agent drives it. Its tabs show as chips above
//! a toolbar with the tab's address and who drives, then the tab itself,
//! streamed from the daemon ([`rho_ui_core::BrowserWatch`]) and scaled to
//! fit. While the browser starts, after it unloaded or crashed, or with no
//! tab open, it says so instead.
//!
//! The surface shows the agent's current tab. The chips, the address and
//! the toolbar are read-only: taking the browser over is always an
//! explicit act, which this surface doesn't offer yet. The surface watches its tab only while it is on screen
//! and the browser runs, as a watch keeps the daemon's browser from
//! unloading; a watch never starts the browser.

mod frame;

use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle},
    h_flex,
    progress::Progress,
    skeleton::Skeleton,
    spinner::Spinner,
    tab::{Tab, TabBar},
    tag::Tag,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, img, rems, size, AnyElement, AppContext as _, AsyncApp, Context, DevicePixels,
    ImageSource, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Render,
    SharedString, Size, StatefulInteractiveElement as _, Styled as _, StyledImage as _,
    Subscription, Task, WeakEntity, Window,
};
use rho_ui_core::{
    BrowserDriver, BrowserState, BrowserViewport, BrowserWatch, Daemon, SessionBrowser, SessionId,
};

use self::frame::{decode, Ack, Frames};
use super::{followed, Visibility};
use crate::{
    design::{space, IconLine, OnIconLine as _, Pill as _, TOOL},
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

pub(super) struct BrowserSurface {
    /// The session's view, whose session reports the browser.
    view: WeakEntity<SessionView>,
    visibility: Visibility,
    watch: Option<Watching>,
    frames: Frames,
    /// The ack the frame on screen is owed once painted.
    owed: Option<Ack>,
    /// The frame's area as last laid out, in device pixels.
    area: Rc<Cell<Option<(u32, u32)>>>,
    /// Waits for the area to keep its size, before watching again for it.
    resize: Option<Task<()>>,
    /// Syncs as the session view changes.
    observing: Option<Subscription>,
}

/// A watch of one of the session's tabs, on one connection to its daemon.
/// Dropping it ends the watch: its task holds the [`rho_ui_core::BrowserWatch`].
struct Watching {
    daemon: Daemon,
    tab: String,
    /// The largest frame asked for, in device pixels.
    max: (u32, u32),
    state: Watch,
    /// Asks for the watch, then decodes its frames as they come.
    _task: Task<()>,
}

enum Watch {
    Asking,
    Live(BrowserViewport),
    /// The daemon refused it, or can't stream its browser: why.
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
            resize: None,
            observing: observed,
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

    /// The tab to show of `browser`, while it runs: the agent's, else the
    /// first.
    fn shown_tab(browser: &SessionBrowser) -> Option<String> {
        if browser.state != BrowserState::Running {
            return None;
        }
        let listed = |tab: &String| browser.tabs.iter().any(|listed| listed.tab == *tab);
        browser
            .current
            .clone()
            .filter(listed)
            .or_else(|| browser.tabs.first().map(|tab| tab.tab.clone()))
    }

    /// Watches the tab to show, as the browser, the panel and the
    /// connection now are: a new watch for another tab or connection, none
    /// while the tab is off screen or the browser isn't running.
    fn sync(&mut self, cx: &mut Context<'_, Self>) {
        let tab = self
            .browser(cx)
            .and_then(|browser| Self::shown_tab(&browser));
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

    /// Notes the frame's area laid out at `area` device pixels, and
    /// [`Self::refit`]s the watch to it.
    fn laid_out(&mut self, area: (u32, u32), cx: &mut Context<'_, Self>) {
        if self.area.replace(Some(area)) == Some(area) {
            return;
        }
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
                Ok(Some(watch)) => watch,
                Ok(None) => {
                    let why = "This rho can't show its browser. Update rho to see it here.";
                    let _ =
                        this.update(cx, |this, cx| this.set_state(Watch::Failed(why.into()), cx));
                    return;
                }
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
            _task: task,
        });
    }

    /// Decodes and shows each of `watch`'s frames, of tab `tab`, until the
    /// watch ends or the surface goes.
    async fn stream(
        mut watch: BrowserWatch,
        daemon: Daemon,
        tab: String,
        this: &WeakEntity<Self>,
        cx: &mut AsyncApp,
    ) {
        while let Some(frame) = watch.next_frame().await {
            let seq = frame.seq;
            let image = cx.background_spawn(async move { decode(&frame) }).await;
            let ack = Ack {
                daemon: daemon.clone(),
                watch: watch.id().clone(),
                seq,
            };
            // A frame that didn't decode is acked all the same, so the
            // daemon sends the next.
            let shown = this.update(cx, |this, cx| {
                if let Some(image) = image {
                    this.frames.show(&tab, image);
                }
                this.owed = Some(ack);
                cx.notify();
            });
            if shown.is_err() {
                return;
            }
        }
    }

    /// Notes the watch's new state; a live watch checks that its frames
    /// suit the area as it is now, which may have changed while it was
    /// asked for.
    fn set_state(&mut self, state: Watch, cx: &mut Context<'_, Self>) {
        if let Some(watch) = &mut self.watch {
            watch.state = state;
            self.refit(cx);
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
        self.frames.image().cloned()
    }

    /// The tab chips, read-only while the agent drives.
    fn chips(browser: &SessionBrowser, shown: &str, window: &Window) -> AnyElement {
        let tabs = browser.tabs.iter().map(|tab| {
            let title = if tab.title.is_empty() {
                &tab.url
            } else {
                &tab.title
            };
            let mark = if tab.loading {
                Spinner::new().xsmall().into_any_element()
            } else {
                Icon::new(Lucide::Globe).xsmall().into_any_element()
            };
            Tab::new()
                .prefix(mark)
                .label(SharedString::from(title.clone()))
                .disabled(true)
        });
        let selected = browser.tabs.iter().position(|tab| tab.tab == shown);
        TabBar::new("browser-tabs")
            .folder()
            .small()
            .max_width(rems(13.).to_pixels(window.rem_size()))
            .children(tabs)
            .when_some(selected, TabBar::selected_index)
            .into_any_element()
    }

    /// Back, forward and reload, the tab's address, and who drives. They
    /// are read-only until a person can take the browser over.
    fn toolbar(
        url: Option<&str>,
        driver: BrowserDriver,
        line: IconLine,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let nav = |id: &'static str, icon: Lucide, label: &'static str| {
            Button::new(id)
                .ghost()
                .with_size(TOOL)
                .icon(icon)
                .disabled(true)
                .accessibility_label(label)
                .tooltip("Only the agent drives the browser from here")
        };
        let secure = url.is_some_and(|url| url.starts_with("https://"));
        let address = url.map_or_else(
            || SharedString::from("No page"),
            |url| SharedString::from(url.trim_start_matches("https://").to_owned()),
        );
        let (driving, who) = match driver {
            BrowserDriver::User => ("You're driving", Lucide::User),
            _ => ("Agent driving", Lucide::Bot),
        };
        h_flex()
            .flex_shrink_0()
            .gap(space::PART)
            .px(space::SIBLING)
            .py(space::PART)
            .border_b_1()
            .border_color(theme.border)
            .child(nav("browser-back", Lucide::ArrowLeft, "Back"))
            .child(nav("browser-forward", Lucide::ArrowRight, "Forward"))
            .child(nav("browser-reload", Lucide::RotateCw, "Reload"))
            .child(
                h_flex()
                    .id("browser-url")
                    .test_support()
                    .aria_label(address.clone())
                    .flex_1()
                    .min_w_0()
                    .h_7()
                    .mx(space::PART)
                    .px(space::SIBLING)
                    .gap(space::SIBLING)
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.input)
                    .text_color(if url.is_some() {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .when(secure, |this| {
                        this.child(
                            Icon::new(Lucide::Lock)
                                .xsmall()
                                .text_color(theme.muted_foreground),
                        )
                    })
                    .child(div().min_w_0().truncate().on_icon_line(line).child(address)),
            )
            .child(
                Tag::info()
                    .pill(theme)
                    .flex_none()
                    .child(Icon::new(who).xsmall())
                    .child(driving),
            )
            .into_any_element()
    }

    /// The tab's frame, scaled to fit, at the top and centered across, as a
    /// page reads from its top, or while none has come,
    /// a skeleton of it, or why it can't come. It notes the area it is laid
    /// out in.
    fn view(&self, tab: &str, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let theme = cx.theme();
        let (area, entity, scale) = (
            Rc::clone(&self.area),
            cx.entity().downgrade(),
            window.scale_factor(),
        );
        let measure = canvas(
            move |bounds, _, cx| {
                let device = bounds.size.to_device_pixels(scale);
                let length = |side: DevicePixels| u32::try_from(side.0).unwrap_or(0);
                let size = (length(device.width), length(device.height));
                if area.get() != Some(size) {
                    cx.defer(move |cx| {
                        let _ = entity.update(cx, |this, cx| this.laid_out(size, cx));
                    });
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full();
        let state = self.watch.as_ref().map(|watch| &watch.state);
        let content = match (self.frames.of(tab), state) {
            // A box of the frame's shape at the top, as wide as the area
            // unless that makes it too tall; `Contain` centers the frame in
            // it.
            (Some(image), _) => div()
                .w_full()
                .max_h_full()
                .aspect_ratio(aspect(image.size(0)))
                .child(
                    img(ImageSource::Render(Arc::clone(image)))
                        .object_fit(ObjectFit::Contain)
                        .size_full()
                        .id("browser-frame")
                        .test_support(),
                )
                .into_any_element(),
            (None, Some(Watch::Failed(why))) => state_of(
                "browser-refused",
                Icon::new(Lucide::TriangleAlert),
                "Can't show this tab",
                why.clone(),
            ),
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
                    .child(Skeleton::new().w_full().aspect_ratio(ratio))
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
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .p(space::SIBLING)
            .bg(theme.muted)
            .child(
                div()
                    .id("browser-area")
                    .test_support()
                    .relative()
                    .size_full()
                    .child(measure)
                    .child(content),
            )
            .into_any_element()
    }
}

/// How large `area` draws a frame of `viewport`, scaled to fit: 1 at the
/// viewport's own size.
fn fit(area: (u32, u32), viewport: BrowserViewport) -> f64 {
    let width = f64::from(area.0) / f64::from(viewport.width.max(1));
    let height = f64::from(area.1) / f64::from(viewport.height.max(1));
    width.min(height)
}

/// A state of the browser with no tab to show: an icon, what it is, and
/// what comes next.
fn state_of(
    id: &'static str,
    icon: impl IntoElement,
    title: &'static str,
    text: impl Into<SharedString>,
) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .flex_1()
        .min_h_0()
        .child(
            Empty::new().h_full().header(
                EmptyHeader::new()
                    .media(EmptyMedia::new().child(icon))
                    .title(EmptyTitle::new().child(title))
                    .description(EmptyDescription::new().child(text.into())),
            ),
        )
        .into_any_element()
}

/// What the surface shows in place of a tab while `browser` has none to
/// show: it isn't running, or has no tabs.
fn no_tab(browser: Option<&SessionBrowser>) -> AnyElement {
    let not_started = || {
        state_of(
            "browser-not-started",
            Icon::new(Lucide::Globe),
            "No browser yet",
            "The agent hasn't opened a page yet.",
        )
    };
    let Some(browser) = browser else {
        return not_started();
    };
    match browser.state {
        BrowserState::Running => state_of(
            "browser-no-tabs",
            Icon::new(Lucide::AppWindow),
            "No tabs are open",
            "The agent closed its last tab. Its next page opens in a new one.",
        ),
        // rho's browser downloads chrome-headless-shell on its first start:
        // 133 MB for linux64 (rho-browser's `install.rs`).
        BrowserState::Starting => state_of(
            "browser-starting",
            Spinner::new(),
            "Starting the browser…",
            "Its first start on a machine downloads it first, about 133 MB.",
        ),
        // rho's idle unload (5 minutes) and restart (60 to 125 ms,
        // measured in rho's browser PR) are its own: no field says them.
        BrowserState::Unloaded => state_of(
            "browser-unloaded",
            Icon::new(Lucide::Globe),
            "The browser is unloaded",
            "It closed after 5 minutes without use, and its tabs closed with it. \
             The agent's next browser call starts it again, in about a tenth of a second.",
        ),
        BrowserState::Crashed => state_of(
            "browser-crashed",
            Icon::new(Lucide::TriangleAlert),
            "The browser crashed",
            "It exited on its own, and its tabs closed with it. \
             The agent's next browser call starts it again.",
        ),
        // Not started, or a state a newer daemon added.
        _ => not_started(),
    }
}

impl Render for BrowserSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let browser = self.browser(cx);
        let line = IconLine::of(rems(0.875), window, cx);
        let shown = browser.as_ref().and_then(Self::shown_tab);
        let tab = browser
            .as_ref()
            .zip(shown.as_deref())
            .and_then(|(browser, shown)| browser.tabs.iter().find(|tab| tab.tab == shown));
        let driver = browser
            .as_ref()
            .map_or(BrowserDriver::Agent, |browser| browser.driver);
        let loading = tab.is_some_and(|tab| tab.loading);
        let toolbar = Self::toolbar(tab.map(|tab| tab.url.as_str()), driver, line, cx);
        let chips = browser
            .as_ref()
            .zip(shown.as_deref())
            .map(|(browser, shown)| Self::chips(browser, shown, window));
        let state = self.watch.as_ref().map(|watch| &watch.state);
        let body = match shown.as_deref() {
            Some(tab) => self.view(tab, window, cx),
            None => no_tab(browser.as_ref()),
        };
        let theme = cx.theme();
        let status = shown.as_ref().map(|_| {
            let drawn = shown
                .as_deref()
                .is_some_and(|tab| self.frames.of(tab).is_some());
            let said = match state {
                Some(Watch::Live(viewport)) if drawn => {
                    format!("Live · {}×{}", viewport.width, viewport.height)
                }
                Some(Watch::Ended) => "The stream stopped".to_owned(),
                _ => "Waiting for the page…".to_owned(),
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
                .child(said)
        });
        v_flex()
            .id("browser")
            .test_support()
            .size_full()
            .children(chips)
            .child(toolbar)
            .when(loading, |this| {
                this.child(
                    Progress::new("browser-loading")
                        .loading(true)
                        .h_0p5()
                        .rounded_none(),
                )
            })
            .child(body)
            .children(status)
            // Drops replaced frames and acks in every state, a tab's or not.
            .child(self.frames.settle_on_paint(self.owed.take()))
    }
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
