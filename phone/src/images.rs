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

pub(crate) fn viewer(open: Open) -> impl IntoElement {
    let shown = signal(None);
    let gallery = Gallery { open, shown };
    provide_context(gallery);
    let close = move || shown.set(None);
    dynamic(move || {
        let source = shown.get()?;
        Some(
            modal().on_cancel(close).child(
                view()
                    .flex_1()
                    .bg(AdaptiveColor::rgb(0x111215, 0x111215))
                    .child(pixels(gallery, source, None))
                    .child(
                        button()
                            .absolute()
                            .top(move || safe_area().top)
                            .left(px(8.))
                            .size(px(48.))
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
    let gallery = use_context::<Gallery>().unwrap();
    let count = images.len();
    let tile = move |(i, source): (usize, ImageRef)| {
        let frame = view().flex_1().test_id("picture-tile").justify_center();
        let frame = if mine {
            frame.items_end()
        } else {
            frame.items_start()
        };
        frame.child(pixels(gallery, source, Some((i + 1, count))))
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

fn pixels(gallery: Gallery, picture: ImageRef, tile: Option<(usize, usize)>) -> impl IntoElement {
    let client = use_context::<Live>().unwrap().client;
    let loaded = signal(None);
    let source = picture.clone();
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
    let placeholder = || {
        view()
            .size_full()
            .rounded(px(11.))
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
                .rounded(px(11.))
                .overflow_hidden()
                .accessibility_label(format!("Image {position}"))
                .on_press(move || {
                    dismiss_keyboard();
                    gallery.shown.set(Some(show.clone()));
                });
            let tile = if count == 1 || aspect < 1.0 {
                tile.h_full()
                    .min_w(px(44.))
                    .min_h(px(44.))
                    .max_w_full()
                    .aspect_ratio(aspect)
            } else {
                tile.size_full()
            };
            tile.child(image(src).size_full()).into_element()
        }
    })
}

async fn fetch(
    client: Arc<Client>,
    machine: String,
    session: String,
    source: ImageRef,
    full: bool,
) -> Result<(ImageSrc, f32), ImageError> {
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

#[cfg(test)]
mod tests {
    /// A screenshot from a tool is not a message the bot sent. It belongs
    /// only in Details, where it can still be opened and dismissed.
    #[test]
    fn tool_pictures_stay_in_details() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::two_bots();
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Pine")?;
        app.wait_for("label:Settled")?;
        app.press("label:Pine")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "pictures")?;
        app.press("id:send")?;
        app.wait_for("label:Send")?;
        assert_eq!(app.screen().count("id:picture-tile")?, 0);
        app.press("id:chat-details")?;
        app.wait_for("label:Image 1")?;
        app.press("label:Image 1")?;
        app.wait_for("label:Close")?;
        app.press("label:Close")?;
        app.press("id:done")?;
        app.wait_for_gone("id:done", std::time::Duration::from_secs(5))?;
        assert_eq!(app.screen().count("id:picture-tile")?, 0);
        Ok(())
    }
}
