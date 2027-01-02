//! A surface's images, videos and sounds.
//!
//! An image draws a picture from a `data:` URL, or from a file on the
//! session's machine, as a reply's does ([`crate::pictures`]). Any other
//! address would be a request the model chose and nobody clicked: that, a
//! video or a sound is a chip that opens an `http` or `https` link in the
//! browser.
//!
//! An image's box has its size before the picture is there, and keeps it
//! whatever comes of it, so nothing around it moves.

use rho_ui_core::text_links;
use std::collections::{HashMap, HashSet};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    avatar::Avatar, button::Button, h_flex, spinner::Spinner, tooltip::Tooltip, ActiveTheme as _,
    Icon, Sizable as _,
};
use gpui_kit::{
    div, px, relative, rems, size, AnyElement, App, Div, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use rho_ui_core::{
    surface::{Align, ImageFit, ImageSize, Media, MediaKind},
    Image,
};

use super::{emit, render::Canvas, Handle, Part, SurfaceEvent, SurfacePanel};
use crate::attachments::{ImagePreview, Preview};
use crate::decoded::{self, Shape};
use crate::design::space;
use crate::lightbox;
use crate::pictures::{self, Load, Slot};

/// The pictures a panel's images show from `data:` URLs, decoded once
/// each, by URL; `None` for a URL that holds no picture this app draws.
#[derive(Default)]
pub(super) struct Embedded(HashMap<String, Option<Preview>>);

impl Embedded {
    /// Keeps the pictures of `urls`, decoding the new ones, and frees
    /// those of any other URL.
    pub(super) fn keep(&mut self, urls: &HashSet<&str>, cx: &mut App) {
        let gone: Vec<String> = self
            .0
            .keys()
            .filter(|url| !urls.contains(url.as_str()))
            .cloned()
            .collect();
        for url in gone {
            if let Some(Some(preview)) = self.0.remove(&url) {
                preview.release(cx);
            }
        }
        for url in urls {
            if !self.0.contains_key(*url) {
                let preview = Image::from_data_url(url).and_then(|image| Preview::of_image(&image));
                self.0.insert((*url).to_owned(), preview);
            }
        }
    }

    /// Frees every picture, as the panel goes.
    pub(super) fn release(&mut self, cx: &mut App) {
        for preview in self.0.drain().filter_map(|(_, preview)| preview) {
            preview.release(cx);
        }
    }

    fn get(&self, url: &str) -> Option<&ImagePreview> {
        self.0.get(url)?.as_ref()?.image()
    }
}

impl SurfacePanel {
    /// Draws `media` where `align`, its column's, puts it. Anywhere but in a
    /// column that is `Start`, which leaves it as wide as it is.
    pub(super) fn render_media(
        &self,
        media: &Media,
        align: Align,
        canvas: &Canvas<'_>,
        cx: &App,
    ) -> AnyElement {
        let shown = self.media(media, align, canvas, cx);
        match align {
            Align::Start | Align::Stretch => shown,
            Align::Center | Align::End => aligned(div().w_full(), align)
                .child(shown)
                .into_any_element(),
        }
    }

    fn media(&self, media: &Media, align: Align, canvas: &Canvas<'_>, cx: &App) -> AnyElement {
        let id = self.id(Part::Control(&media.target));
        let (icon, what) = match media.kind {
            MediaKind::Image => (Lucide::Image, "Image"),
            MediaKind::Video => (Lucide::Film, "Video"),
            MediaKind::Audio => (Lucide::Music, "Audio"),
        };
        let file = text_links::file_path(&media.url).ok();
        let name = if !media.description.is_empty() {
            media.description.clone()
        } else if media.url.starts_with("data:") {
            what.to_owned()
        } else {
            let address = file.as_ref().unwrap_or(&media.url);
            let last = address.rsplit(['/', '\\']).next();
            last.unwrap_or(what).to_owned()
        };
        if media.kind == MediaKind::Image {
            let look = Look {
                id: id.clone(),
                name: name.clone().into(),
                size: media.size,
                fit: media.fit,
                align,
                in_dialog: canvas.in_dialog,
            };
            if let Some(preview) = self.embedded.get(&media.url) {
                let shape = look.shape(cx);
                let image = decoded::playing(&preview.image(), shape, decoded::broken);
                return look.frame(look.read(preview, image, cx));
            }
            if file.is_some() {
                let slot = Slot {
                    pictures: self.files.clone(),
                    entry: 0,
                    src: media.url.clone(),
                };
                return FromFile { slot, look }.into_any_element();
            }
        }
        chip(id, icon, name, &media.url, canvas.panel, cx)
    }
}

/// An image from a file, which is read once this is drawn.
#[derive(IntoElement)]
struct FromFile {
    slot: Slot,
    look: Look,
}

impl RenderOnce for FromFile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { slot, look } = self;
        let shown = match slot.load(cx) {
            Load::Read(preview) => {
                let image = slot.image(&preview, look.shape(cx));
                look.read(&preview, image, cx)
            }
            Load::Reading | Load::Held(_) => look.reading(cx),
            Load::Failed(why) => look.failed(why, cx),
            Load::Unread(why) => slot
                .retries(&why, |why| look.failed(why, cx))
                .into_any_element(),
        };
        look.frame(shown)
    }
}

/// How an image shows, whatever its picture.
struct Look {
    id: SharedString,
    /// What it shows, in words.
    name: SharedString,
    size: ImageSize,
    fit: ImageFit,
    /// Where the picture stands in its box, sideways.
    align: Align,
    in_dialog: bool,
}

/// The room an image takes: at most this wide, in rems, and narrower where
/// there is less, always this many times as wide as tall.
#[derive(Clone, Copy)]
struct Room {
    width: f32,
    aspect: f32,
}

impl Room {
    const fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            aspect: width / height,
        }
    }

    /// An element of the room's size, in one of its width.
    fn full(self) -> Div {
        div().w_full().aspect_ratio(self.aspect)
    }
}

impl Look {
    fn room(&self) -> Room {
        match self.size {
            ImageSize::Icon | ImageSize::Avatar => Room::new(1.25, 1.25),
            ImageSize::SmallFeature => Room::new(8., 5.),
            ImageSize::MediumFeature => Room::new(16., 10.),
            ImageSize::LargeFeature => Room::new(28., 16.),
            ImageSize::Header => Room::new(36., 10.),
        }
    }

    /// Whether it is as small as a line of text, with no room for one.
    fn is_glyph(&self) -> bool {
        matches!(self.size, ImageSize::Icon | ImageSize::Avatar)
    }

    /// How its picture takes the room that `read` gives it.
    fn shape(&self, cx: &App) -> Shape {
        Shape {
            fit: match self.fit {
                ImageFit::Cover => ObjectFit::Cover,
                ImageFit::None => ObjectFit::None,
                ImageFit::Contain | ImageFit::Fill | ImageFit::ScaleDown => ObjectFit::Contain,
            },
            radius: cx.theme().radius,
        }
    }

    /// The image's box, around what one of the methods below draws.
    fn frame(&self, shown: AnyElement) -> AnyElement {
        let frame = div()
            .id(self.id.clone())
            .test_support()
            .aria_label(self.name.clone())
            .flex_shrink_0()
            .child(shown);
        if self.size == ImageSize::Avatar {
            // As wide as Kit's avatar, so that a click beside it does nothing.
            return h_flex().child(frame).into_any_element();
        }
        frame
            .w(rems(self.room().width))
            .max_w_full()
            .into_any_element()
    }

    /// The picture `preview`, which `image` draws over the room it is given.
    /// A click enlarges it, but in a dialog, over which the lightbox can't
    /// open.
    fn read(&self, preview: &ImagePreview, image: impl IntoElement, cx: &App) -> AnyElement {
        if self.size == ImageSize::Avatar {
            let avatar = Avatar::new()
                .small()
                .name(self.name.clone())
                .src(decoded::source(&preview.image()));
            return self.said(avatar);
        }
        let room = self.room();
        let (width, height) = pictures::sides(preview.pixels());
        let aspect = width / height;
        #[expect(
            clippy::disallowed_methods,
            reason = "a picture is sized from its own pixels"
        )]
        let own = size(px(width), px(height));
        // A2UI's default is `fill`, which stretches a picture out of
        // proportion: it shows as `scaleDown`, and so does `contain`, which
        // blurs a small one.
        let (place, shown) = match self.fit {
            ImageFit::Cover => (div().w_full(), room.full()),
            // Cut off where the room ends.
            ImageFit::None => (
                div().w_full().max_w(own.width),
                div()
                    .w_full()
                    .h(own.height)
                    .max_h(rems(room.width / room.aspect)),
            ),
            ImageFit::Contain | ImageFit::Fill | ImageFit::ScaleDown => (
                div()
                    .w(relative((aspect / room.aspect).min(1.)))
                    .max_w(own.width),
                div().w_full().aspect_ratio(aspect),
            ),
        };
        let shown = shown.relative().overflow_hidden().child(image);
        let shown = if self.is_glyph() {
            self.said(shown)
        } else {
            // A white screenshot has no edge of its own on a white page.
            let edge = div()
                .absolute()
                .inset_0()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(cx.theme().border);
            let shown = shown.child(edge);
            if self.in_dialog {
                self.said(shown)
            } else {
                lightbox::opens("picture", preview, self.name.clone(), shown)
                    .labelled(self.name.clone())
                    .into_any_element()
            }
        };
        aligned(room.full(), self.align)
            .overflow_hidden()
            .child(place.child(shown))
            .into_any_element()
    }

    /// `shown`, a picture that isn't a button, with its name for a screen
    /// reader.
    fn said(&self, shown: impl IntoElement) -> AnyElement {
        div()
            .id("picture")
            .test_support()
            .role(Role::Image)
            .aria_label(self.name.clone())
            .size_full()
            .child(shown)
            .into_any_element()
    }

    fn reading(&self, cx: &App) -> AnyElement {
        if self.size == ImageSize::Avatar {
            // Its name's initials.
            return Avatar::new()
                .small()
                .name(self.name.clone())
                .into_any_element();
        }
        self.blank(cx)
            .id("picture-loading")
            .test_support()
            .child(Spinner::new().xsmall())
            .into_any_element()
    }

    /// The picture can't be shown, as `why` says.
    fn failed(&self, why: SharedString, cx: &App) -> AnyElement {
        let icon = Icon::new(Lucide::ImageOff);
        let label = SharedString::from(format!("{}: {why}", self.name));
        let shown = if self.size == ImageSize::Avatar {
            Avatar::new()
                .small()
                .placeholder(icon)
                .text_color(cx.theme().muted_foreground)
                .into_any_element()
        } else if self.is_glyph() {
            self.blank(cx).child(icon.xsmall()).into_any_element()
        } else {
            self.blank(cx)
                .p_2()
                .gap(space::PART)
                .text_xs()
                .text_center()
                .child(icon.small().flex_shrink_0())
                .child(div().w_full().line_clamp(3).child(why))
                .into_any_element()
        };
        div()
            .id("picture-failed")
            .test_support()
            .role(Role::Image)
            .aria_label(label.clone())
            // Which picture it is, and all of a long reason.
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            .child(shown)
            .into_any_element()
    }

    /// The room of a picture that isn't there, with what says so in its
    /// middle.
    fn blank(&self, cx: &App) -> Div {
        self.room()
            .full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded(cx.theme().radius)
            .bg(cx.theme().muted)
            .text_color(cx.theme().muted_foreground)
    }
}

/// `row` with what it holds at the top, and at the side `align` says.
fn aligned(row: Div, align: Align) -> Div {
    let row = row.flex().items_start();
    match align {
        Align::Start | Align::Stretch => row,
        Align::Center => row.justify_center(),
        Align::End => row.justify_end(),
    }
}

/// A chip naming media this app does not draw, which opens it as
/// a link in the form's text does when its URL is a web one.
fn chip(
    id: SharedString,
    icon: Lucide,
    name: String,
    url: &str,
    panel: &Handle,
    cx: &App,
) -> AnyElement {
    let chip = if let Some(url) = text_links::web_url(url) {
        let (panel, url) = (panel.clone(), url.to_owned());
        Button::new(id)
            .outline()
            .accessibility_label(name.clone())
            .icon(Icon::new(icon))
            .label(name)
            .child(
                Icon::new(Lucide::ArrowUpRight)
                    .xsmall()
                    .text_color(cx.theme().muted_foreground),
            )
            .on_click(move |_, _, cx| emit(&panel, SurfaceEvent::Link(url.clone()), cx))
            .into_any_element()
    } else {
        h_flex()
            .min_w_0()
            .items_center()
            .gap(space::SIBLING)
            .px_3()
            .py_2()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .text_sm()
            .text_color(cx.theme().foreground)
            .child(
                Icon::new(icon)
                    .small()
                    .flex_shrink_0()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(div().min_w_0().child(name.clone()))
            .id(id)
            .test_support()
            .aria_label(name)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Unavailable"),
            )
            .into_any_element()
    };
    h_flex().child(chip).into_any_element()
}
