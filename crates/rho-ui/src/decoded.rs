//! The pictures GPUI keeps decoded, held to [`BUDGET`].
//!
//! GPUI decodes an image the first time it draws it, four bytes a pixel and
//! every frame of an animation, and keeps that for good: a 12-megapixel
//! photo of 30 KB takes 48 MB until the app ends. So every picture from a
//! session or a pull request is drawn from [`source`], which counts where it
//! shows. One no longer drawn stays decoded while there is room, the one
//! left first going first, and decodes again when it is next drawn. One on
//! screen is never let go, so nothing drawn goes blank.
//!
//! [`near`] keeps a picture the user hasn't scrolled to from being decoded
//! at all.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::{
    canvas, AnyElement, App, Bounds, Context, Entity, Global, Image, ImageSource, IntoElement,
    Pixels, RenderImage, Styled as _, Subscription, Window,
};

/// The most bytes pictures may take decoded before those off screen go: five
/// photos of 4000 by 3000, at 48 MB each, or a dozen screenshots of a
/// 2880 by 1800 display. Going back to one that went costs decoding it
/// again, 0.4 to 0.8 s for such a photo in the web page.
const BUDGET: u64 = 256 << 20;

/// The decoded pictures, by their image's ID, which its bytes make: the
/// same picture in two places is one.
struct Decoded {
    pictures: HashMap<u64, Picture>,
    /// How many times a picture went off screen, to tell which did first.
    left: u64,
    /// [`BUDGET`], but in a UI test that sets its own.
    budget: u64,
}

impl Global for Decoded {}

impl Default for Decoded {
    fn default() -> Self {
        Self {
            pictures: HashMap::new(),
            left: 0,
            budget: BUDGET,
        }
    }
}

struct Picture {
    image: Arc<Image>,
    /// What it takes, once decoded.
    bytes: Option<u64>,
    /// How many places draw it.
    places: usize,
    /// [`Decoded::left`] when the last of them went.
    left: u64,
    /// Whether to let it go once they have ([`release`]).
    done: bool,
}

/// One place that draws a picture. GPUI keeps it as the state of the
/// element that does, for as long as that is drawn, also by a view that is
/// drawn again from its cache.
struct Place {
    image: u64,
    _released: Subscription,
}

impl Place {
    fn new(image: &Arc<Image>, cx: &mut Context<'_, Self>) -> Self {
        let picture = cx
            .default_global::<Decoded>()
            .pictures
            .entry(image.id())
            .or_insert_with(|| Picture {
                image: Arc::clone(image),
                bytes: None,
                places: 0,
                left: 0,
                done: false,
            });
        picture.places += 1;
        picture.done = false;
        Self {
            image: image.id(),
            _released: cx.on_release(|this, cx| this.leave(cx)),
        }
    }

    fn leave(&self, cx: &mut App) {
        let decoded = cx.default_global::<Decoded>();
        decoded.left += 1;
        if let Some(picture) = decoded.pictures.get_mut(&self.image) {
            picture.places -= 1;
            picture.left = decoded.left;
        }
        trim(cx);
    }
}

/// Lets go of the pictures off screen that are still being decoded, as
/// nobody waits for them, of those [`release`] named, and of those that
/// went off screen first until the rest fit in [`BUDGET`].
fn trim(cx: &mut App) {
    let decoded = cx.default_global::<Decoded>();
    let budget = decoded.budget;
    let mut taken: u64 = decoded.pictures.values().filter_map(|p| p.bytes).sum();
    let mut off_screen: Vec<(u64, u64, bool, Option<u64>)> = decoded
        .pictures
        .iter()
        .filter(|(_, picture)| picture.places == 0)
        .map(|(&id, picture)| (picture.left, id, picture.done, picture.bytes))
        .collect();
    off_screen.sort_unstable();
    let mut gone = Vec::new();
    for (_, id, done, bytes) in off_screen {
        if bytes.is_none() || done || taken > budget {
            taken -= bytes.unwrap_or_default();
            gone.extend(decoded.pictures.remove(&id));
        }
    }
    for picture in gone {
        picture.image.remove_asset(cx);
    }
}

/// `image` for GPUI to draw, counted while it does.
pub(crate) fn source(image: &Arc<Image>) -> ImageSource {
    let image = Arc::clone(image);
    ImageSource::from(move |window: &mut Window, cx: &mut App| show(&image, window, cx).map(Ok))
}

/// Counts `image` as drawn by the element being laid out or painted, and
/// gives it decoded, once it is.
fn show(image: &Arc<Image>, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    let _: Entity<Place> = window.use_keyed_state(("decoded-picture", image.id()), cx, |_, cx| {
        Place::new(image, cx)
    });
    let drawn = Arc::clone(image).use_render_image(window, cx)?;
    let picture = cx
        .default_global::<Decoded>()
        .pictures
        .get_mut(&image.id())
        .filter(|picture| picture.bytes.is_none());
    if let Some(picture) = picture {
        picture.bytes = Some(size_of(&drawn));
        trim(cx);
    }
    Some(drawn)
}

/// Counts `image` as drawn beside an element that draws it itself.
pub(crate) fn counted(image: &Arc<Image>) -> impl IntoElement {
    let image = Arc::clone(image);
    canvas(
        move |_, window, cx| _ = show(&image, window, cx),
        |_, (), _, _| {},
    )
    .absolute()
    .size_0()
}

/// Lets go of `image`, as what held it is gone: at once, or once it is off
/// screen.
pub(crate) fn release(image: &Arc<Image>, cx: &mut App) {
    let decoded = cx.default_global::<Decoded>();
    if let Some(picture) = decoded.pictures.get_mut(&image.id()) {
        picture.done = true;
    }
    trim(cx);
}

/// What `image` takes, with every frame of an animation.
fn size_of(image: &RenderImage) -> u64 {
    (0..image.frame_count())
        .filter_map(|frame| image.as_bytes(frame))
        .map(|bytes| u64::try_from(bytes.len()).unwrap_or(u64::MAX))
        .sum()
}

/// Draws `picture` over the room its parent gives, once that is within half
/// a window of the window: a message is laid out whole, with the pictures
/// far above and below what shows of it.
pub(crate) fn near(
    picture: impl FnOnce() -> AnyElement + 'static,
) -> impl IntoElement + gpui_kit::Styled {
    canvas(
        move |bounds: Bounds<Pixels>, window, cx| {
            let window_size = window.viewport_size();
            let seen = Bounds {
                origin: gpui_kit::Point::default(),
                size: window_size,
            };
            if !seen.dilate(window_size.height / 2.).intersects(&bounds) {
                return None;
            }
            let mut picture = picture();
            picture.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
            Some(picture)
        },
        |_, picture, window, cx| {
            if let Some(mut picture) = picture {
                picture.paint(window, cx);
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use gpui_kit::{AppContext as _, ImageFormat, TestAppContext};

    use super::*;

    /// Past the budget, the picture that left the screen first goes, not
    /// the first one shown, and none on screen.
    #[test]
    fn the_picture_out_of_sight_longest_goes_first() {
        let cx = TestAppContext::single();
        let [a, b, c, d] =
            [1, 2, 3, 4].map(|n| Arc::new(Image::from_bytes(ImageFormat::Png, vec![n])));
        // Shows `image`, which takes one byte decoded.
        let show = |image: &Arc<Image>| {
            cx.update(|cx| {
                let place = cx.new(|cx| Place::new(image, cx));
                let pictures = &mut cx.default_global::<Decoded>().pictures;
                pictures.get_mut(&image.id()).expect("it shows").bytes = Some(1);
                trim(cx);
                place
            })
        };
        let kept = |image: &Arc<Image>| {
            cx.update(|cx| {
                let pictures = &cx.default_global::<Decoded>().pictures;
                pictures.contains_key(&image.id())
            })
        };
        cx.update(|cx| test::set_budget(3, cx));
        let (first, _on_screen, third) = (show(&a), show(&b), show(&c));
        cx.update(|_| drop(third));
        cx.update(|_| drop(first));
        assert!(kept(&a) && kept(&c), "both off screen fit");
        let _fourth = show(&d);
        assert_eq!([&a, &b, &c, &d].map(kept), [true, true, false, true]);
    }
}

#[cfg(test)]
pub(crate) mod test {
    use super::*;

    /// Lets pictures take `bytes` decoded.
    pub(crate) fn set_budget(bytes: u64, cx: &mut App) {
        cx.default_global::<Decoded>().budget = bytes;
    }

    /// How many pictures are decoded, on screen or not.
    pub(crate) fn count(cx: &mut App) -> usize {
        let pictures = cx.default_global::<Decoded>().pictures.values();
        pictures.filter(|picture| picture.bytes.is_some()).count()
    }
}
