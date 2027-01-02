//! One video the browser plays for the page. Its element shows nothing: it
//! holds the file and makes the sound, and [`Video::picture`] copies what it
//! would show, for the page to draw where a menu or a dialog can lie over it.
//!
//! The browser holds the file, not the page, whose memory never shrinks, and
//! gives everything back once [`Video`] drops.

use std::{cell::Cell, rc::Rc, sync::Arc};

use futures::channel::mpsc;
use gpui_kit::{Pixels, RenderImage, Size};
use js_sys::{Array, Function, Promise};
use wasm_bindgen::{closure::Closure, prelude::wasm_bindgen, JsCast as _, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    Blob, BlobPropertyBag, HtmlElement, HtmlMediaElement, HtmlVideoElement, OffscreenCanvas,
    OffscreenCanvasRenderingContext2d, Url,
};

use super::{files::document, save::blob_of, webp};

#[wasm_bindgen]
extern "C" {
    /// What web-sys lacks of a video: the browser's word that it shows a new
    /// picture.
    #[wasm_bindgen(extends = HtmlVideoElement)]
    type Pictures;

    #[wasm_bindgen(method, catch, js_name = requestVideoFrameCallback)]
    fn request(this: &Pictures, shown: &Function) -> Result<u32, JsValue>;

    #[wasm_bindgen(method, js_name = cancelVideoFrameCallback)]
    fn cancel(this: &Pictures, request: u32);
}

/// The events after which a video stands elsewhere than its last picture
/// said. The keyboard's own play and pause keys reach the element without
/// the page, which hears of them here.
const EVENTS: [&str; 5] = ["play", "pause", "ended", "seeked", "error"];

/// Out of sight, but in the page and in view: browsers rest a video that
/// isn't. It has no `controls`, so Tab passes it by.
const HIDDEN: &str = "position: fixed; width: 1px; height: 1px; opacity: 0; pointer-events: none";

thread_local! {
    /// Whether the page has a [`Video`]: one at a time.
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

/// Holds [`OPEN`].
struct Claim;

impl Drop for Claim {
    fn drop(&mut self) {
        OPEN.set(false);
    }
}

/// The first picture of the MP4 `bytes`, at most `side` pixels either way. It
/// starts without its sound for that, as an iPhone loads no picture of a video
/// that stands.
///
/// # Errors
///
/// Says why if the browser can't play it.
pub(crate) async fn still(bytes: &[u8], side: u16) -> Result<Arc<RenderImage>, Refused> {
    let (mut video, _) = Video::make(None).map_err(|why| format(&why))?;
    video.element.set_muted(true);
    let file = Parts::default();
    file.push(bytes)?;
    video.open(file).await?;
    #[expect(
        clippy::disallowed_methods,
        reason = "a picture is sized in its own pixels"
    )]
    let room = gpui_kit::px(f32::from(side));
    let picture = video.picture(gpui_kit::size(room, room), 1.);
    picture.ok_or(Refused::Format)
}

/// Why the browser doesn't play a video.
#[derive(Clone, Copy)]
pub(crate) enum Refused {
    /// The page has another open.
    Busy,
    /// It has no room for the file.
    NoRoom,
    /// It can't decode it.
    Format,
}

/// An MP4's bytes, a piece at a time, which the browser holds.
#[derive(Default)]
pub(crate) struct Parts(Array);

impl Parts {
    /// Adds `bytes`.
    ///
    /// # Errors
    ///
    /// [`Refused::NoRoom`] if the browser can't take them, and
    /// [`Refused::Format`] if the first aren't an MP4's. Browsers go by what
    /// a file holds, not by its type, and a playlist has them load whatever
    /// addresses it names.
    pub(crate) fn push(&self, bytes: &[u8]) -> Result<(), Refused> {
        if self.0.length() == 0 && bytes.get(4..8) != Some(b"ftyp") {
            return Err(Refused::Format);
        }
        let piece = blob_of(bytes).map_err(|why| no_room(&why))?;
        self.0.push(&piece);
        Ok(())
    }

    async fn address(&self) -> Result<String, JsValue> {
        let kind = BlobPropertyBag::new();
        kind.set_type("video/mp4");
        let file = Blob::new_with_blob_sequence_and_options(&self.0, &kind)?;
        // A browser out of room fails only here, as in [`super::save`].
        JsFuture::from(file.slice_with_f64(file.size() - 1.)?.array_buffer()).await?;
        Url::create_object_url_with_blob(&file)
    }
}

pub(crate) struct Video {
    /// `None` for one that only gives a [`still`].
    _claim: Option<Claim>,
    element: Pictures,
    /// Of the file, once it came.
    address: Option<String>,
    canvas: OffscreenCanvasRenderingContext2d,
    /// Notes `stale`, and tells the receiver [`Self::new`] gave.
    changed: Closure<dyn FnMut()>,
    /// It stands elsewhere than its last [`Self::picture`].
    stale: Rc<Cell<bool>>,
    request: Cell<Option<u32>>,
}

impl Video {
    /// Makes one with no file yet. Call it in the click that asks for it:
    /// Safari lets an element play sound later on only if that loaded it.
    ///
    /// # Errors
    ///
    /// [`Refused::Busy`] while there is another.
    pub(crate) fn new() -> Result<(Self, mpsc::Receiver<()>), Refused> {
        if OPEN.replace(true) {
            return Err(Refused::Busy);
        }
        Self::make(Some(Claim)).map_err(|why| format(&why))
    }

    fn make(claim: Option<Claim>) -> Result<(Self, mpsc::Receiver<()>), JsValue> {
        let document = document().ok_or("no document")?;
        // Without `willReadFrequently`, which Chromium's console asks for: it
        // has the processor scale each picture. On a graphics card a 1080p
        // one then takes 10 ms rather than 3; without a card both take 7.
        let canvas = OffscreenCanvas::new(1, 1)?
            .get_context("2d")?
            .ok_or("no canvas to draw on")?;
        // Room for one: what changes before it is heard is heard as one.
        let (mut tell, heard) = mpsc::channel(0);
        let stale = Rc::<Cell<bool>>::default();
        let video = Self {
            _claim: claim,
            element: document.create_element("video")?.unchecked_into(),
            address: None,
            canvas: canvas.unchecked_into(),
            changed: Closure::new({
                let stale = Rc::clone(&stale);
                move || {
                    stale.set(true);
                    let _ = tell.try_send(());
                }
            }),
            stale,
            request: Cell::default(),
        };
        let element = &video.element;
        // An iPhone would else play it full screen.
        element.set_attribute("playsinline", "")?;
        element.set_attribute("style", HIDDEN)?;
        element.set_preload("auto");
        for event in EVENTS {
            let changed = video.changed.as_ref().unchecked_ref();
            element.add_event_listener_with_callback(event, changed)?;
        }
        document.body().ok_or("no body")?.append_child(element)?;
        element.load();
        Ok((video, heard))
    }

    /// Plays `file`, and returns once its first picture and its length are
    /// known. It may stand paused then: a browser that refuses to start
    /// sound this long after the click waits for another.
    ///
    /// # Errors
    ///
    /// Says why if the browser can't play it.
    pub(crate) async fn open(&mut self, file: Parts) -> Result<(), Refused> {
        let address = file.address().await.map_err(|why| no_room(&why))?;
        self.element.set_src(&address);
        self.address = Some(address);
        let started = self.element.play().map_err(|why| format(&why))?;
        if let Err(why) = self.settled(&started).await {
            log::warn!("rho-ui: the video didn't start: {why:?}");
        }
        if self.element.ready_state() < HtmlMediaElement::HAVE_METADATA {
            self.heard(HtmlElement::set_onloadedmetadata).await;
        }
        // One cut off after its header is over as it starts, though the
        // browser may say so only once it moved. Not asked at its end: a tab
        // behind another may play a whole one and count no picture.
        let quality = || self.element.get_video_playback_quality();
        let none = || quality().total_video_frames() == 0;
        if none() && !self.paused() && !self.ended() {
            self.heard(HtmlElement::set_ontimeupdate).await;
        }
        let empty = self.ended() && none();
        // With no picture, it is a sound, or a codec the browser lacks. With
        // no end, there is nowhere to seek.
        let endless = !self.element.duration().is_finite();
        if self.failed() || self.element.video_width() == 0 || endless || empty {
            return Err(Refused::Format);
        }
        self.next().map_err(|why| format(&why))
    }

    /// Waits for the event that `listen` listens to, or for the browser to
    /// give up.
    async fn heard(&self, listen: fn(&HtmlElement, Option<&Function>)) {
        let heard = Promise::new(&mut |heard, _| listen(&self.element, Some(&heard)));
        let _ = self.settled(&heard).await;
    }

    /// Waits for `promise`, or for the browser to give up: Firefox then never
    /// settles what `play` promised.
    async fn settled(&self, promise: &Promise) -> Result<(), JsValue> {
        if self.failed() {
            return Ok(());
        }
        let failed = Promise::new(&mut |failed, _| self.element.set_onerror(Some(&failed)));
        JsFuture::from(Promise::race(&Array::of2(promise, &failed))).await?;
        Ok(())
    }

    /// Whether the browser gave up on it.
    pub(crate) fn failed(&self) -> bool {
        self.element.error().is_some()
    }

    pub(crate) fn play(&self) {
        let Ok(started) = self.element.play() else {
            return;
        };
        // One that may not start stays paused, and says so.
        spawn_local(async move {
            let _ = JsFuture::from(started).await;
        });
    }

    pub(crate) fn pause(&self) {
        let _ = self.element.pause();
    }

    pub(crate) fn seek(&self, milliseconds: f32) {
        self.element
            .set_current_time(f64::from(milliseconds) / 1000.);
    }

    pub(crate) fn paused(&self) -> bool {
        self.element.paused()
    }

    pub(crate) fn ended(&self) -> bool {
        self.element.ended()
    }

    /// Where it stands, in milliseconds.
    pub(crate) fn at(&self) -> f32 {
        milliseconds(self.element.current_time())
    }

    /// How long it is, in milliseconds.
    pub(crate) fn length(&self) -> f32 {
        milliseconds(self.element.duration())
    }

    /// The width and height the browser shows it at, turned upright.
    pub(crate) fn dimensions(&self) -> (u32, u32) {
        (self.element.video_width(), self.element.video_height())
    }

    /// Whether it changed since this was last asked. The browser notes a new
    /// picture just before the frame that can show it.
    pub(crate) fn take_stale(&self) -> bool {
        self.stale.take()
    }

    /// Its picture is needed again, though it didn't change.
    pub(crate) fn set_stale(&self) {
        self.stale.set(true);
    }

    /// Has it tell of its next picture, once.
    ///
    /// # Errors
    ///
    /// Fails in a browser that can't tell.
    pub(crate) fn next(&self) -> Result<(), JsValue> {
        if let Some(request) = self.request.take() {
            self.element.cancel(request);
        }
        let changed = self.changed.as_ref().unchecked_ref();
        self.request.set(Some(self.element.request(changed)?));
        Ok(())
    }

    /// Its picture now, to fill `area` at `scale` device pixels each, and no
    /// larger than it is. `None` while the browser has none, or it has no
    /// room.
    pub(crate) fn picture(&self, area: Size<Pixels>, scale: f32) -> Option<Arc<RenderImage>> {
        if self.element.ready_state() < HtmlMediaElement::HAVE_CURRENT_DATA {
            return None;
        }
        let (width, height) = self.dimensions();
        let fits = |room: Pixels, side: u32| f64::from(f32::from(room) * scale) / f64::from(side);
        let share = fits(area.width, width)
            .min(fits(area.height, height))
            .min(1.);
        if share <= 0. {
            return None;
        }
        self.copy(pixels(width, share), pixels(height, share))
            .inspect_err(|why| log::warn!("rho-ui: a video's picture doesn't draw: {why:?}"))
            .ok()
    }

    fn copy(&self, width: u32, height: u32) -> Result<Arc<RenderImage>, JsValue> {
        let canvas = self.canvas.canvas();
        if (canvas.width(), canvas.height()) != (width, height) {
            canvas.set_width(width);
            canvas.set_height(height);
        }
        self.canvas
            .draw_image_with_html_video_element_and_dw_and_dh(
                &self.element,
                0.,
                0.,
                width.into(),
                height.into(),
            )?;
        webp::read(&self.canvas, width, height)
    }
}

/// Gives it all back now: an element left to the browser keeps its decoder
/// and its file until some later clean-up.
impl Drop for Video {
    fn drop(&mut self) {
        let changed = self.changed.as_ref().unchecked_ref();
        for event in EVENTS {
            let _ = self
                .element
                .remove_event_listener_with_callback(event, changed);
        }
        if let Some(request) = self.request.take() {
            self.element.cancel(request);
        }
        self.pause();
        let _ = self.element.remove_attribute("src");
        self.element.load();
        self.element.remove();
        if let Some(address) = &self.address {
            let _ = Url::revoke_object_url(address);
        }
    }
}

fn no_room(why: &JsValue) -> Refused {
    log::warn!("rho-ui: the browser didn't take a video: {why:?}");
    Refused::NoRoom
}

fn format(why: &JsValue) -> Refused {
    log::warn!("rho-ui: the browser can't play a video: {why:?}");
    Refused::Format
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "exact to the millisecond for over four hours"
)]
fn milliseconds(seconds: f64) -> f32 {
    (seconds * 1000.) as f32
}

/// `share` of a picture's `side`, but at least a pixel.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a share of a u32, between none and all of it"
)]
fn pixels(side: u32, share: f64) -> u32 {
    ((f64::from(side) * share).round() as u32).max(1)
}
