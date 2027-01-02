//! A mounted cell owns its thumbnail, and a small cache keeps the last ones for
//! the next cell. Only the open viewer keeps a large image.

use std::{cell::RefCell, collections::VecDeque, io::Cursor, rc::Rc};

use ::image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use nsh_base::{button, theme};
use nsh_core::{
    ResizeMode,
    element::{ImageSrc, modal},
    prelude::*,
};
use rho_mobile_core::{Client, ImageError, ImageRef, WorkStep};
use rho_ui_core::shared::Pasted;
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::{
    design::{SIBLING, SMALL, quiet},
    live::Live,
    session::Open,
};

/// A small picture that never changes, as a source the system can cache: each
/// raw buffer is an image of its own to it, and every new view of one is empty
/// until it was decoded again.
pub(crate) fn still(width: u32, height: u32, rgba: &[u8]) -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut png = Vec::new();
    ::image::write_buffer_with_format(
        &mut Cursor::new(&mut png),
        rgba,
        width,
        height,
        ::image::ExtendedColorType::Rgba8,
        ::image::ImageFormat::Png,
    )
    .expect("a PNG holds any RGBA picture");
    format!("data:image/png;base64,{}", STANDARD.encode(png))
}

#[derive(Clone, Copy)]
struct Gallery {
    open: Open,
    shown: Signal<Option<Picture>>,
}

/// A picture to fetch: one a row shows, or one the list of things shared has
/// of a message that may not be loaded.
#[derive(Clone, PartialEq)]
pub(crate) enum Picture {
    Ref(ImageRef),
    Pasted(Pasted),
}

impl From<ImageRef> for Picture {
    fn from(image: ImageRef) -> Self {
        Self::Ref(image)
    }
}

impl Picture {
    async fn fetch(
        self,
        client: &Client,
        machine: &str,
        session: &str,
    ) -> Result<Vec<u8>, ImageError> {
        match self {
            Self::Ref(image) => client.image(machine, session, image).await,
            Self::Pasted(pasted) => client.shared_picture(machine, session, &pasted).await,
        }
    }
}

/// How a picture stands on a page. The viewer's has none.
pub(crate) struct Place {
    pub(crate) label: String,
    /// It fills its place, whatever its own shape.
    pub(crate) fills: bool,
    /// What holding it does, where no message around it says so.
    pub(crate) held: Option<Rc<dyn Fn()>>,
}

#[derive(Clone, Copy)]
pub(crate) struct Entry(pub Option<u32>);

/// The longest side a thumbnail is scaled to.
const THUMBNAIL: u32 = 640;

/// A picture as a message shows it.
#[derive(Clone, PartialEq)]
pub(crate) struct Thumbnail {
    src: ImageSrc,
    /// The full picture's width over its height.
    aspect: f32,
    bytes: usize,
}

impl Thumbnail {
    pub(crate) fn new(picture: &DynamicImage) -> Self {
        let aspect = picture.width() as f32 / picture.height() as f32;
        let small = if picture.width().max(picture.height()) > THUMBNAIL {
            picture.thumbnail(THUMBNAIL, THUMBNAIL).into_rgba8()
        } else {
            picture.to_rgba8()
        };
        let (width, height) = small.dimensions();
        let pixels = small.into_raw();
        Self {
            aspect,
            bytes: pixels.len(),
            src: ImageSrc::rgba(width, height, pixels),
        }
    }
}

/// A picture in the composer, under the name its sent message will give it.
#[derive(Clone)]
pub(crate) struct Attached {
    thumbnail: Thumbnail,
    content: (u64, u64),
}

impl Attached {
    pub(crate) fn new(picture: &DynamicImage, encoded: &[u8]) -> Self {
        Self {
            thumbnail: Thumbnail::new(picture),
            content: ImageRef::content(encoded),
        }
    }

    pub(crate) fn src(&self) -> ImageSrc {
        self.thumbnail.src.clone()
    }

    /// Lets the message that will hold this picture show it without loading it.
    pub(crate) fn keep(&self) {
        CACHE.with_borrow_mut(|cache| {
            cache.insert(Key::held(self.content), self.thumbnail.clone());
        });
    }
}

/// A held picture is known by its bytes, so the one just sent is the one its
/// saved message shows. A file is what it was when its message named it.
#[derive(PartialEq)]
struct Key(Option<(String, String)>, Picture);

impl Key {
    fn held((bytes, hash): (u64, u64)) -> Self {
        Self(
            None,
            Picture::Ref(ImageRef::Held {
                entry: 0,
                index: 0,
                bytes,
                hash,
            }),
        )
    }

    fn new(open: Open, source: &Picture) -> Self {
        match source {
            Picture::Ref(ImageRef::Held { bytes, hash, .. }) => Self::held((*bytes, *hash)),
            other => Self(Some(open.target.get_untracked()), other.clone()),
        }
    }
}

/// The last thumbnails shown, newest first, of every session.
#[derive(Default)]
struct Cache(VecDeque<(Key, Thumbnail)>);

impl Cache {
    /// Two screens of four square tiles, the largest a thumbnail gets:
    /// 12.5 MiB. A phone screenshot is under half of one.
    const BYTES: usize = 8 * 4 * (THUMBNAIL * THUMBNAIL) as usize;

    fn get(&mut self, key: &Key) -> Option<Thumbnail> {
        let at = self.0.iter().position(|(other, _)| other == key)?;
        let found = self.0.remove(at)?;
        self.0.push_front(found);
        Some(self.0[0].1.clone())
    }

    fn insert(&mut self, key: Key, thumbnail: Thumbnail) {
        self.0.retain(|(other, _)| *other != key);
        self.0.push_front((key, thumbnail));
        let mut total = 0;
        self.0.retain(|(_, thumbnail)| {
            total += thumbnail.bytes;
            total <= Self::BYTES
        });
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::default();
}

#[derive(Clone, Copy)]
pub(crate) struct Pictures {
    /// The last cut of the transcript: a number of its own, and the first
    /// entry whose files may read differently now.
    cut: Signal<(u64, u32)>,
}

impl Pictures {
    pub(crate) fn new() -> Self {
        Self {
            cut: signal((0, u32::MAX)),
        }
    }

    pub(crate) fn truncate(self, target: &(String, String), from: u32) {
        CACHE.with_borrow_mut(|cache| {
            cache.0.retain(|(Key(session, source), _)| {
                session.as_ref() != Some(target)
                    || matches!(source, Picture::Pasted(_))
                    || matches!(source, Picture::Ref(ImageRef::File { entry, .. }) if *entry < from)
            });
        });
        self.cut.update(|cut| *cut = (cut.0 + 1, from));
    }

    /// Changes when a cut takes in `entry`, and for no other.
    fn revision(self, entry: u32) -> Memo<u64> {
        let seen = std::cell::Cell::new(self.cut.get_untracked().0);
        computed(move || {
            let (cut, from) = self.cut.get();
            if entry >= from {
                seen.set(cut);
            }
            seen.get()
        })
    }
}

type Preview = Signal<Option<Result<Thumbnail, ImageError>>>;

fn preview(gallery: Gallery, source: Picture, cacheable: bool) -> Preview {
    let loaded = signal(None);
    effect(move || {
        if loaded.get().is_some() {
            return;
        }
        let cached = cacheable
            .then(|| CACHE.with_borrow_mut(|cache| cache.get(&Key::new(gallery.open, &source))))
            .flatten();
        if let Some(value) = cached {
            loaded.set(Some(Ok(value)));
            return;
        }
        if gallery.open.left() {
            return;
        }
        let (machine, session) = gallery.open.target.get_untracked();
        let client = gallery.open.client.get_untracked();
        let source = source.clone();
        spawn(async move {
            let key = Key::new(gallery.open, &source);
            let result = async {
                let permit = FETCH.acquire().await.expect("never closed");
                let bytes = source.fetch(&client, &machine, &session).await?;
                decode(permit, bytes, thumbnail).await
            }
            .await;
            if cacheable && let Ok(value) = &result {
                CACHE.with_borrow_mut(|cache| cache.insert(key, value.clone()));
            }
            loaded.set(Some(result));
        });
    });
    loaded
}

pub(crate) fn markdown(doc: nsh_base::TextViewElement) -> nsh_base::TextViewElement {
    use nsh_base::{TextViewImageContext, text_view::Image};
    let Some(gallery) = use_context::<Gallery>() else {
        return doc;
    };
    let hold = use_context::<crate::bot_chat::actions::Hold>();
    let entry = use_context::<Entry>().and_then(|e| e.0);
    gallery
        .open
        .pictures
        .revision(entry.unwrap_or_default())
        .get();
    let picture = move |src: &str| {
        Picture::Ref(ImageRef::File {
            entry: entry.unwrap_or_default(),
            src: src.into(),
        })
    };
    let owner = Owner::current();
    let previews = stored(std::collections::HashMap::<String, Preview>::new());
    let mark = use_context::<crate::bot_chat::PictureMark>();
    let first = std::cell::Cell::new(mark);
    let show = move |src: &str| {
        let Some(loaded) = previews.with(|map| map.get(src).copied()) else {
            return;
        };
        match loaded.get_untracked() {
            Some(Err(ImageError::Unread { .. })) => loaded.set(None),
            Some(Ok(_)) => {
                dismiss_keyboard();
                gallery.shown.set(Some(picture(src)));
            }
            None | Some(Err(ImageError::Refused { .. })) => (),
        }
    };
    doc.render_image(
        move |InContext(item, context): &InContext<Image, TextViewImageContext>| {
            let mark = first.take();
            let alt = if item.alt.is_empty() {
                "Image".to_owned()
            } else {
                item.alt.clone()
            };
            let frame = view()
                .when_some(hold, |v, hold| {
                    // TextView would take the tap, and with it the press. It
                    // still names and focuses a linked picture, no other.
                    let (src, link) = (item.src.clone(), context.link.clone());
                    v.focusable(link.is_none())
                        .when(link.is_none(), |v| v.role(AccessibilityRole::ImageButton))
                        .on_press_down(move || hold.press(true))
                        .on_press_up(move || hold.press(false))
                        .on_long_press(move || hold.show())
                        .on_press(move || match &link {
                            Some(link) => crate::transcript::open_link(&link.url),
                            None => show(&src),
                        })
                })
                .w(px(290.))
                .max_w_full()
                .items_center()
                .justify_center();
            let unlinked = context.link.is_none();
            let named = hold.is_some() && unlinked;
            let src = item.src.clone();
            if src.starts_with("https://")
                || src.starts_with("http://")
                || src.starts_with("data:image/")
            {
                let fallback = signal(false);
                let aspect = mark.map(|_| signal(None));
                let frame = frame.when(named, |v| v.label(alt.clone()));
                let frame = frame.child(dynamic(move || {
                    if fallback.get() {
                        return text(alt.clone()).text_color(quiet).into_element();
                    }
                    image(src.clone())
                        .w(px(290.))
                        .max_w_full()
                        .h(px(174.))
                        .object_fit(ResizeMode::Contain)
                        .when_some(aspect, |image, ratio| {
                            image.on_load(move |s: &Size<DevicePixels>| {
                                if s.width.0 > 0 && s.height.0 > 0 {
                                    ratio.set(Some(s.width.0 as f32 / s.height.0 as f32));
                                }
                            })
                        })
                        .on_error(move |_: &str| fallback.set(true))
                        .into_element()
                }));
                return frame
                    .when_some(mark.zip(aspect), |v, (mark, ratio)| {
                        mark.contained(v, move || ratio.get())
                    })
                    .into_element();
            }
            let loaded = previews.with(|map| {
                *map.entry(src.clone()).or_insert_with(|| {
                    owner.run(|| preview(gallery, picture(&src), entry.is_some()))
                })
            });
            // Sample follow mode when the picture arrives, never resize on scroll.
            let height = computed(move || {
                loaded.with(|result| match result {
                    Some(Ok(Thumbnail { aspect, .. }))
                        if *aspect < 1.
                            && !gallery.open.details.get_untracked()
                            && gallery.open.arrivals.with_untracked(|a| a.following()) =>
                    {
                        // Cap the portrait at the inverse of the 290 × 174 landscape frame.
                        px(290. / aspect.max(174. / 290.))
                    }
                    _ => px(174.),
                })
            });
            let name = alt.clone();
            frame
                .when(named, |v| {
                    // VoiceOver reads a failed picture's own text, with the error.
                    v.optional_label(move || {
                        let failed = loaded.with(|p| matches!(p, Some(Err(_))));
                        (!failed).then(|| name.clone().into())
                    })
                })
                .h(move || height.get())
                .child(dynamic(move || match loaded.get() {
                    None => text("…").text_color(quiet).into_element(),
                    Some(Ok(Thumbnail { src, .. })) => image(src)
                        .test_id("markdown-picture")
                        .size_full()
                        .object_fit(ResizeMode::Contain)
                        .into_element(),
                    Some(Err(error)) => view()
                        .items_center()
                        .child(text(alt.clone()).text_size(SMALL))
                        .child(
                            text(match error {
                                ImageError::Unread { message } if unlinked => {
                                    format!("{message} · Retry")
                                }
                                other => other.to_string(),
                            })
                            .text_color(quiet)
                            .text_size(SMALL),
                        )
                        .into_element(),
                }))
                .when_some(mark, |v, mark| {
                    mark.contained(v, move || {
                        loaded.with(|p| Some(p.as_ref()?.as_ref().ok()?.aspect))
                    })
                })
                .into_element()
        },
    )
    .on_image_press(move |item: &Image| show(&item.src))
}

pub(crate) fn showing() -> impl Fn() -> bool + Copy {
    let gallery = use_context::<Gallery>();
    move || gallery.is_some_and(|g| g.shown.with(Option::is_some))
}

pub(crate) fn viewer(open: Open) -> impl IntoElement {
    let shown = signal(None);
    let gallery = Gallery { open, shown };
    provide_context(gallery);
    let close = move || shown.set(None);
    dynamic(move || {
        let source = shown.get()?;
        let viewer = modal().status_bar(StatusBarStyle::Light);
        Some(
            viewer.on_cancel(close).child(
                view()
                    .flex_1()
                    .bg(AdaptiveColor::rgb(0x111215, 0x111215))
                    .child(pixels(gallery, source, None, false, None, px(11.)))
                    .child(
                        button()
                            .absolute()
                            .top(move || safe_area().top)
                            .left(|| safe_area().left + px(8.))
                            .size(px(48.))
                            .rounded_full()
                            .bg(AdaptiveColor::rgb(0x111215, 0x111215).opacity(0.65))
                            .items_center()
                            .justify_center()
                            .accessibility_label("Close")
                            .on_press(close)
                            .child(
                                text("×")
                                    .text_size(px(24.))
                                    .text_color(AdaptiveColor::rgb(0xffffff, 0xffffff)),
                            ),
                    ),
            ),
        )
    })
}

pub(crate) fn tool_tiles(steps: &[WorkStep]) -> Vec<impl IntoElement + use<>> {
    steps
        .iter()
        .filter_map(|step| match step {
            WorkStep::Tool(tool) if !tool.images.is_empty() => {
                Some(tiles(tool.images.clone(), false))
            }
            _ => None,
        })
        .collect()
}

pub(crate) fn tiles(images: Vec<ImageRef>, mine: bool) -> impl IntoElement {
    tile_group(images, mine, px(11.))
}

pub(crate) fn chat_tiles(images: Vec<ImageRef>) -> impl IntoElement {
    tile_group(images, true, px(20.))
}

fn tile_group(images: Vec<ImageRef>, mine: bool, radius: Points) -> impl IntoElement {
    let gallery = use_context::<Gallery>().unwrap();
    let count = images.len();
    let tile = move |(i, source): (usize, ImageRef)| {
        let frame = view().flex_1().test_id("picture-tile").justify_center();
        let frame = if mine {
            frame.items_end()
        } else {
            frame.items_start()
        };
        let place = Place {
            label: format!("Image {}", i + 1),
            fills: false,
            held: None,
        };
        let alone = count == 1;
        let mark = (i == 0).then(use_context::<crate::bot_chat::PictureMark>);
        frame.child(pixels(
            gallery,
            source.into(),
            Some(place),
            alone,
            mark.flatten(),
            radius,
        ))
    };
    let mut images = images.into_iter().enumerate();
    let mut group = view()
        .gap(SIBLING)
        .w_full()
        .max_w(px(if mine { 290. } else { 320. }));
    while let Some(first) = images.next() {
        let mut row = view()
            .flex_row()
            .gap(SIBLING)
            .h(px(if count == 1 && !mine { 236. } else { 174. }))
            .child(tile(first));
        if let Some(second) = images.next() {
            let mut column = view().flex_1().gap(SIBLING).child(tile(second));
            if images.len() == 1 {
                column = column.child(tile(images.next().unwrap()));
            }
            row = row.child(column);
        }
        group = group.child(row);
    }
    let outer = view().flex_row();
    (if mine { outer.justify_end() } else { outer }).child(group)
}

/// What a tile shows. A picture the session holds has its shape before its
/// pixels, so that its message has its size from the start.
#[derive(Clone, PartialEq)]
enum Tile {
    Loading { aspect: Option<f32> },
    Shown { src: ImageSrc, aspect: f32 },
    Failed(ImageError),
}

impl From<Result<Thumbnail, ImageError>> for Tile {
    fn from(result: Result<Thumbnail, ImageError>) -> Self {
        match result {
            Ok(Thumbnail { src, aspect, .. }) => Self::Shown { src, aspect },
            Err(error) => Self::Failed(error),
        }
    }
}

fn pixels(
    gallery: Gallery,
    picture: Picture,
    place: Option<Place>,
    single: bool,
    mark: Option<crate::bot_chat::PictureMark>,
    radius: Points,
) -> impl IntoElement {
    let hold = use_context::<crate::bot_chat::actions::Hold>();
    let client = use_context::<Live>().unwrap().client;
    let shown = signal(Tile::Loading { aspect: None });
    let source = picture.clone();
    let full = place.is_none();
    let fills = place.as_ref().is_some_and(|place| place.fills);
    let owner = Owner::current();
    let waits = signal(false);
    let load = move || {
        let key = Key::new(gallery.open, &source);
        if !full && let Some(kept) = CACHE.with_borrow_mut(|cache| cache.get(&key)) {
            shown.set(Ok(kept).into());
            return;
        }
        let source = source.clone();
        let (machine, session) = gallery.open.target.get_untracked();
        let client = client.get_untracked();
        let held = match &source {
            Picture::Ref(image) => client.held_image(&machine, &session, image),
            Picture::Pasted(_) => None,
        };
        shown.set(Tile::Loading {
            aspect: held.as_ref().and_then(|bytes| aspect(bytes.as_ref().ok()?)),
        });
        // The machine sends it once the session is followed again.
        if held.is_none() && gallery.open.left() {
            waits.set(true);
            return;
        }
        // The Retry button goes away as soon as loading starts. The
        // request belongs to the tile, not to the button that started it.
        owner.run(|| {
            spawn(async move {
                let result = async {
                    // Let another tile load while one source is slow. Recycled
                    // cells drop their wait; a decode already started holds
                    // its permit until done.
                    let permit = FETCH.acquire().await.expect("never closed");
                    let bytes = match held {
                        Some(bytes) => bytes?,
                        None => source.fetch(&client, &machine, &session).await?,
                    };
                    if full {
                        return decode(permit, bytes, |picture| {
                            let picture = picture.into_rgba8();
                            let (width, height) = picture.dimensions();
                            Tile::Shown {
                                src: ImageSrc::rgba(width, height, picture.into_raw()),
                                aspect: width as f32 / height as f32,
                            }
                        })
                        .await;
                    }
                    let kept = decode(permit, bytes, thumbnail).await?;
                    CACHE.with_borrow_mut(|cache| cache.insert(key, kept.clone()));
                    Ok(Ok(kept).into())
                }
                .await;
                shown.set(result.unwrap_or_else(Tile::Failed));
            });
        });
    };
    load();
    effect({
        let load = load.clone();
        move || {
            if waits.get() && !gallery.open.left() {
                waits.set(false);
                untracked(&load);
            }
        }
    });
    // A lone picture, or a tall one, keeps its shape. Others fill their tile.
    let frame = move |aspect: Option<f32>| match aspect {
        Some(aspect) if !fills && (single || aspect < 1.0) => view()
            .h_full()
            .min_w(px(44.))
            .min_h(px(44.))
            .max_w_full()
            .aspect_ratio(aspect),
        _ => view().size_full(),
    };
    let placeholder = move || {
        view()
            .size_full()
            .rounded(radius)
            .bg(|| theme().secondary)
            .items_center()
            .justify_center()
    };
    dynamic(move || match shown.get() {
        Tile::Loading { aspect } => {
            let circle = placeholder().child(
                image(asset!("rows/circle-dashed.svg"))
                    .size(px(22.))
                    .tint_color(quiet),
            );
            if full {
                circle.into_element()
            } else {
                frame(aspect).child(circle).into_element()
            }
        }
        Tile::Failed(ImageError::Refused { message }) => placeholder()
            .p(SIBLING)
            .child(text(message).text_size(SMALL).text_color(quiet))
            .into_element(),
        Tile::Failed(ImageError::Unread { .. }) => button()
            .size_full()
            .on_press(load.clone())
            .child(
                placeholder()
                    .flex_row()
                    .gap(SIBLING)
                    .child(
                        image(asset!("rows/rotate-cw.svg"))
                            .size(px(16.))
                            .tint_color(quiet),
                    )
                    .child(text("Retry").text_size(SMALL).text_color(quiet)),
            )
            .into_element(),
        Tile::Shown { src, .. } if full => scroll()
            .flex_1()
            .zoom_range(1., 12.)
            .center_content(true)
            .child(
                image(src)
                    .w(move || window().width)
                    .h(move || window().height)
                    .object_fit(ResizeMode::Contain),
            )
            .into_element(),
        Tile::Shown { src, aspect } => {
            let place = place.as_ref().expect("only the viewer has none");
            let held = place.held.clone();
            let show = picture.clone();
            let tile = button()
                .rounded(radius)
                .overflow_hidden()
                .accessibility_label(place.label.clone())
                .on_press(move || {
                    dismiss_keyboard();
                    gallery.shown.set(Some(show.clone()));
                })
                .when_some(place.held.clone(), |tile, held| {
                    tile.accessibility_actions(crate::shared::actions)
                        .on_accessibility_action(move |_: &str| held())
                })
                .when_some(hold, |tile, hold| {
                    tile.on_press_down(move || hold.press(true))
                        .on_press_up(move || hold.press(false))
                });
            frame(Some(aspect))
                .child(
                    tile.size_full().child(
                        view()
                            .size_full()
                            .when_some(hold, |b, h| b.on_long_press(move || h.show()))
                            .when_some(held, |b, held| b.on_long_press(move || held()))
                            .child(image(src).size_full()),
                    ),
                )
                .children(mark.map(crate::bot_chat::PictureMark::draw))
                .into_element()
        }
    })
}

/// `picture` filling its place, which opens it in the viewer.
pub(crate) fn filling(
    picture: Picture,
    label: String,
    held: impl Fn() + 'static,
    radius: Points,
) -> impl IntoElement {
    let gallery = use_context::<Gallery>().expect("a viewer around it");
    let place = Place {
        label,
        fills: true,
        held: Some(Rc::new(held)),
    };
    pixels(gallery, picture, Some(place), false, None, radius)
}

static FETCH: Semaphore = Semaphore::const_new(2);

/// Decodes `bytes` off the UI thread, one picture at a time, and makes of it
/// what `keep` does there. `fetch` is the turn that read them.
async fn decode<T: Send + 'static>(
    fetch: SemaphorePermit<'static>,
    bytes: Vec<u8>,
    keep: impl FnOnce(DynamicImage) -> T + Send + 'static,
) -> Result<T, ImageError> {
    static DECODE: Semaphore = Semaphore::const_new(1);
    let decode = DECODE.acquire().await.expect("never closed");
    tokio::task::spawn_blocking(move || {
        let _permits = (fetch, decode);
        decode_image(bytes).map(keep)
    })
    .await
    .map_err(|_| unreadable())?
}

fn thumbnail(picture: DynamicImage) -> Thumbnail {
    Thumbnail::new(&picture)
}

/// The shape of the picture `bytes` encode, from its header alone.
fn aspect(bytes: &[u8]) -> Option<f32> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    use ::image::metadata::Orientation::{Rotate90, Rotate90FlipH, Rotate270, Rotate270FlipH};
    let turned = matches!(
        decoder.orientation().ok()?,
        Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH
    );
    let (width, height) = if turned {
        (height, width)
    } else {
        (width, height)
    };
    (width > 0 && height > 0).then(|| width as f32 / height as f32)
}

fn unreadable() -> ImageError {
    ImageError::Refused {
        message: "Can't preview image".into(),
    }
}

fn decode_image(bytes: Vec<u8>) -> Result<DynamicImage, ImageError> {
    // Match Rho's image-preview allocation budget. The decoder alone
    // doesn't account for the buffer we hand to the renderer.
    const LIMIT: u64 = 80 << 20;
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| unreadable())?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(LIMIT);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| unreadable())?;
    let (w, h) = decoder.dimensions();
    let rgba = (u64::from(w) * u64::from(h)).saturating_mul(4);
    let size = decoder.total_bytes().max(rgba);
    if size > LIMIT {
        return Err(ImageError::Refused {
            message: format!("{} MiB · limit {} MiB", size.div_ceil(1 << 20), LIMIT >> 20),
        });
    }
    let orientation = decoder.orientation().map_err(|_| unreadable())?;
    let mut decoded = DynamicImage::from_decoder(decoder).map_err(|_| unreadable())?;
    decoded.apply_orientation(orientation);
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Many small pictures and few large ones take the same memory at most,
    /// and those shown last stay.
    #[test]
    fn the_cache_is_bounded_by_bytes() {
        let keep = |cache: &mut Cache, count: u64, side: u32| {
            let picture = Thumbnail::new(&DynamicImage::new_rgba8(side, side));
            for n in 0..count {
                cache.insert(Key::held((n, 0)), picture.clone());
                cache.get(&Key::held((0, 0)));
            }
            assert!(cache.get(&Key::held((0, 0))).is_some(), "shown last");
            cache.0.len()
        };
        assert_eq!(keep(&mut Cache::default(), 20, 4000), 8);
        assert_eq!(keep(&mut Cache::default(), 20, THUMBNAIL / 2), 20);
    }
}
