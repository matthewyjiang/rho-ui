//! A mounted cell owns its thumbnail. Only the open viewer keeps a large image.

use std::{io::Cursor, sync::Arc};

use ::image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use nsh_base::{button, theme};
use nsh_core::{
    ResizeMode,
    element::{ImageSrc, modal},
    prelude::*,
};
use rho_mobile_core::{Client, ImageError, ImageRef, WorkStep};
use tokio::sync::Semaphore;

use crate::{
    design::{SIBLING, SMALL, quiet},
    live::Live,
    session::Open,
};

#[derive(Clone, Copy)]
struct Gallery {
    open: Open,
    shown: Signal<Option<ImageRef>>,
}

#[derive(Clone, Copy)]
pub(crate) struct Entry(pub Option<u32>);

type Thumbnail = (ImageSrc, f32);
type Thumbnails = std::collections::VecDeque<(ImageRef, Thumbnail)>;

#[derive(Clone, Copy)]
pub(crate) struct Pictures {
    generation: Signal<u64>,
    cache: Stored<Thumbnails>,
}

impl Pictures {
    pub(crate) fn new() -> Self {
        Self {
            generation: signal(0),
            cache: stored(Default::default()),
        }
    }

    pub(crate) fn truncate(self, from: u32) {
        self.cache.with(|cache| {
            cache.retain(|(key, _)| matches!(key, ImageRef::File {entry,..} if *entry < from))
        });
        self.generation.update(|n| *n += 1);
    }
}

type Preview = Signal<Option<Result<Thumbnail, ImageError>>>;

fn preview(gallery: Gallery, source: ImageRef, cacheable: bool) -> Preview {
    let loaded = signal(None);
    effect(move || {
        let generation = gallery.open.pictures.generation.get_untracked();
        if loaded.get().is_some() {
            return;
        }
        let cached = gallery.open.pictures.cache.with(|cache| {
            cache
                .iter()
                .find(|(key, _)| cacheable && key == &source)
                .map(|(_, image)| image.clone())
        });
        if let Some(value) = cached {
            loaded.set(Some(Ok(value)));
            return;
        }
        let (machine, session) = gallery.open.target.get_untracked();
        let client = gallery.open.client.get_untracked();
        let source = source.clone();
        spawn(async move {
            let result = fetch(client, machine, session, source.clone(), false).await;
            if generation != gallery.open.pictures.generation.get_untracked() {
                return;
            }
            if cacheable && let Ok(value) = &result {
                gallery.open.pictures.cache.with(|cache| {
                    // Two screens at four tiles per screen. At 640² RGBA this retains at most 12.5 MiB.
                    cache.push_front((source, value.clone()));
                    cache.truncate(8);
                });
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
    gallery.open.pictures.generation.get();
    let hold = use_context::<crate::bot_chat::actions::Hold>();
    let entry = use_context::<Entry>().and_then(|e| e.0);
    let picture = move |src: &str| ImageRef::File {
        entry: entry.unwrap_or_default(),
        src: src.into(),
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
                    Some(Ok((_, aspect)))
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
                    Some(Ok((src, _))) => image(src)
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
                        loaded.with(|p| Some(p.as_ref()?.as_ref().ok()?.1))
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
                    .child(pixels(gallery, source, None, px(11.)))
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
        frame.child(pixels(gallery, source, Some((i + 1, count)), radius))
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

fn pixels(
    gallery: Gallery,
    picture: ImageRef,
    tile: Option<(usize, usize)>,
    radius: Points,
) -> impl IntoElement {
    let hold = use_context::<crate::bot_chat::actions::Hold>();
    let client = use_context::<Live>().unwrap().client;
    let loaded = signal(None);
    let source = picture.clone();
    let mark =
        use_context::<crate::bot_chat::PictureMark>().filter(|_| tile.is_some_and(|(i, _)| i == 1));
    let full = tile.is_none();
    let owner = Owner::current();
    let load = move || {
        loaded.set(None);
        let source = source.clone();
        let (machine, session) = gallery.open.target.get_untracked();
        let client = client.get_untracked();
        // The Retry button goes away as soon as loading starts. The
        // request belongs to the tile, not to the button that started it.
        owner.run(|| {
            spawn(async move {
                let result = fetch(client, machine, session, source, full).await;
                loaded.set(Some(result));
            });
        });
    };
    load();
    let placeholder = move || {
        view()
            .size_full()
            .rounded(radius)
            .bg(|| theme().secondary)
            .items_center()
            .justify_center()
    };
    dynamic(move || match loaded.get() {
        None => placeholder()
            .child(
                image(asset!("rows/circle-dashed.svg"))
                    .size(px(22.))
                    .tint_color(quiet),
            )
            .into_element(),
        Some(Err(ImageError::Refused { message })) => placeholder()
            .p(SIBLING)
            .child(text(message).text_size(SMALL).text_color(quiet))
            .into_element(),
        Some(Err(ImageError::Unread { .. })) => button()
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
        Some(Ok((src, _))) if full => scroll()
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
        Some(Ok((src, aspect))) => {
            let (position, count) = tile.unwrap();
            let show = picture.clone();
            let tile = button()
                .rounded(radius)
                .overflow_hidden()
                .accessibility_label(format!("Image {position}"))
                .on_press(move || {
                    dismiss_keyboard();
                    gallery.shown.set(Some(show.clone()));
                })
                .when_some(hold, |tile, hold| {
                    tile.on_press_down(move || hold.press(true))
                        .on_press_up(move || hold.press(false))
                });
            let frame = if count == 1 || aspect < 1.0 {
                view()
                    .h_full()
                    .min_w(px(44.))
                    .min_h(px(44.))
                    .max_w_full()
                    .aspect_ratio(aspect)
            } else {
                view().size_full()
            };
            frame
                .child(
                    tile.size_full().child(
                        view()
                            .size_full()
                            .when_some(hold, |b, h| b.on_long_press(move || h.show()))
                            .child(image(src).size_full()),
                    ),
                )
                .children(mark.map(crate::bot_chat::PictureMark::draw))
                .into_element()
        }
    })
}

async fn fetch(
    client: Arc<Client>,
    machine: String,
    session: String,
    source: ImageRef,
    full: bool,
) -> Result<Thumbnail, ImageError> {
    // Let another tile load while one source is slow. Recycled cells drop
    // their wait; a decode already started holds its permit until done.
    static FETCH: Semaphore = Semaphore::const_new(2);
    static DECODE: Semaphore = Semaphore::const_new(1);
    let fetch = FETCH.acquire().await.expect("never closed");
    let bytes = client.image(&machine, &session, source).await?;
    let decode = DECODE.acquire().await.expect("never closed");
    let rgba = tokio::task::spawn_blocking(move || {
        let _permits = (fetch, decode);
        decode_image(bytes, full)
    })
    .await
    .map_err(|_| unreadable())??;
    let aspect = rgba.width() as f32 / rgba.height() as f32;
    Ok((
        ImageSrc::rgba(rgba.width(), rgba.height(), rgba.into_raw()),
        aspect,
    ))
}

fn unreadable() -> ImageError {
    ImageError::Refused {
        message: "Can't preview image".into(),
    }
}

fn decode_image(bytes: Vec<u8>, full: bool) -> Result<::image::RgbaImage, ImageError> {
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
    if !full && w.max(h) > 640 {
        decoded = decoded.thumbnail(640, 640);
    }
    decoded.apply_orientation(orientation);
    Ok(decoded.into_rgba8())
}
