//! Copying a picture on a plain http address, in Chromium. It gives such a
//! page no clipboard, but its copy command copies the picture that a page
//! of only a picture shows, as its own menu does, so a hidden frame shows
//! one. Firefox's copies nothing then, and says it did; Safari's copies no
//! picture. The frame has to be there before the click: Chromium lets only
//! those that were copy for it.

use std::{cell::RefCell, future::Future, rc::Rc, time::Duration};

use gpui_kit::{App, Task};
use wasm_bindgen::{JsCast as _, JsValue};
use web_sys::{Blob, HtmlDocument, HtmlElement, HtmlIFrameElement, HtmlImageElement, Url};

use super::copy_image::said;

/// How long a copy waits for the frame to show its picture, looking this
/// often: a small one takes it about 0.1 s. Chromium allows the copy for 5 s
/// after the click.
const LOADS_WITHIN: Duration = Duration::from_secs(4);
const LOOK_EVERY: Duration = Duration::from_millis(20);

/// How often a copy is tried. Chromium refuses a frame that the click hasn't
/// reached yet, 15 of 750 new ones, each of which copied 20 ms later.
const TRIES: usize = 10;

/// How long the frame stays after a copy. Chromium still reads the picture
/// from it: removed at once, 162 of 300 copies were lost, and none of 750
/// after 0.2 s.
const STAYS: Duration = Duration::from_secs(1);

/// A hidden frame that shows a picture, until it is dropped.
pub(crate) struct Frame(Rc<Held>);

struct Held {
    frame: HtmlIFrameElement,
    picture: RefCell<Picture>,
}

enum Picture {
    Loading,
    /// The frame shows this address, or is about to.
    At(String),
    Failed(String),
}

impl Drop for Held {
    fn drop(&mut self) {
        self.frame.remove();
        if let Picture::At(url) = self.picture.get_mut() {
            let _ = Url::revoke_object_url(url);
        }
    }
}

impl Frame {
    /// Whether this browser copies so. The browsers of Chromium's kind all
    /// name Chrome, and Chrome on an iPhone, which is Safari, doesn't.
    pub(crate) fn works() -> bool {
        web_sys::window()
            .and_then(|window| window.navigator().user_agent().ok())
            .is_some_and(|agent| agent.contains("Chrome/"))
    }

    pub(crate) fn of(
        picture: impl Future<Output = Result<Blob, JsValue>> + 'static,
    ) -> Result<Self, JsValue> {
        let held = Rc::new(Held {
            frame: hidden()?,
            picture: RefCell::new(Picture::Loading),
        });
        let shows = Rc::downgrade(&held);
        wasm_bindgen_futures::spawn_local(async move {
            let picture = picture.await;
            let Some(held) = shows.upgrade() else {
                return;
            };
            let url = picture.and_then(|it| Url::create_object_url_with_blob(&it));
            held.picture.replace(match url {
                Ok(url) => {
                    held.frame.set_src(&url);
                    Picture::At(url)
                }
                Err(why) => Picture::Failed(said(&why)),
            });
        });
        Ok(Self(held))
    }

    /// Once the app is done with the click, as the frame takes the focus
    /// for a moment, which the app hears of.
    pub(crate) fn copy(&self, cx: &App) -> Task<Result<(), String>> {
        let held = Rc::clone(&self.0);
        cx.spawn(async move |cx| {
            let mut waited = Duration::ZERO;
            while held.is_loading() && waited < LOADS_WITHIN {
                cx.background_executor().timer(LOOK_EVERY).await;
                waited += LOOK_EVERY;
            }
            let mut copied = held.copy();
            for _ in 1..TRIES {
                if copied.is_ok() {
                    break;
                }
                cx.background_executor().timer(LOOK_EVERY).await;
                copied = held.copy();
            }
            let stays = cx.background_executor().timer(STAYS);
            cx.spawn(async move |_| {
                stays.await;
                drop(held);
            })
            .detach();
            copied
        })
    }
}

impl Held {
    fn is_loading(&self) -> bool {
        !matches!(*self.picture.borrow(), Picture::Failed(_)) && self.shown().is_none()
    }

    fn copy(&self) -> Result<(), String> {
        if let Picture::Failed(why) = &*self.picture.borrow() {
            return Err(why.clone());
        }
        let (shown, image) = self.shown().ok_or("It's still loading. Try again.")?;
        if image.natural_width() == 0 {
            return Err("Its data doesn't decode.".to_owned());
        }
        let page = web_sys::window().and_then(|window| window.document());
        let focused = page.and_then(|page| page.active_element());
        if let Some(window) = self.frame.content_window() {
            let _ = window.focus();
        }
        let copied = shown.exec_command("copy") == Ok(true);
        if let Some(focused) = focused.and_then(|it| it.dyn_into::<HtmlElement>().ok()) {
            let _ = focused.focus();
        }
        copied
            .then_some(())
            .ok_or("The browser refused.".to_owned())
    }

    /// The frame's page and the picture in it, once it has loaded. A frame
    /// has classes of its own, which a checked cast says these aren't.
    fn shown(&self) -> Option<(HtmlDocument, HtmlImageElement)> {
        let shown: HtmlDocument = self.frame.content_document()?.unchecked_into();
        let image = shown.images().item(0)?;
        let image: HtmlImageElement = image.unchecked_into();
        image.complete().then_some((shown, image))
    }
}

fn hidden() -> Result<HtmlIFrameElement, JsValue> {
    let document = web_sys::window().and_then(|window| window.document());
    let document = document.ok_or("no document")?;
    let frame: HtmlIFrameElement = document.create_element("iframe")?.unchecked_into();
    let style = "position:fixed;left:-9px;top:0;width:1px;height:1px;border:0;opacity:0";
    frame.set_attribute("style", style)?;
    frame.set_attribute("aria-hidden", "true")?;
    frame.set_tab_index(-1);
    document.body().ok_or("no body")?.append_child(&frame)?;
    Ok(frame)
}
