use std::io::Cursor;

use image::codecs::gif::GifDecoder;
use image::codecs::jpeg::{JpegDecoder, JpegEncoder};
use image::codecs::png::{PngDecoder, PngEncoder};
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, Limits};
use rho_mobile_core::{OutgoingAttachment, attachment_limits};

use rho_ui_core::scaling;
pub(super) use rho_ui_core::scaling::TEXTURE as MAX_SIDE;
const DECODED_LIMIT: u64 = 80 << 20;
const UNREADABLE: &str = "unreadable picture";
const ANIMATED: &str = "animation unsupported";

/// Only freshly encoded pixels leave the phone, never the original file or its metadata.
pub(super) fn normalize(bytes: &[u8]) -> Result<(OutgoingAttachment, image::RgbaImage), String> {
    let limit = attachment_limits().image_bytes;
    check_size(bytes, limit)?;
    let format = image::guess_format(bytes).map_err(|_| UNREADABLE)?;
    let input = Cursor::new(bytes);
    let pixels = match format {
        ImageFormat::Jpeg => {
            let decoder = JpegDecoder::new(input).map_err(|_| UNREADABLE)?;
            #[cfg(target_os = "ios")]
            let scaled;
            #[cfg(target_os = "ios")]
            let decoder = {
                let (w, h) = decoder.dimensions();
                if u64::from(w) * u64::from(h) > DECODED_LIMIT / 4 {
                    use nsh_core::{picker::PickRequest, prelude::DevicePixels};
                    let mut request = PickRequest::new(false, 1);
                    request.max_dimension = Some(DevicePixels(MAX_SIDE as i32));
                    scaled = nsh_platform_ios::prepare_image(bytes.to_vec(), "photo.jpg", &request)
                        .ok_or(UNREADABLE)?;
                    check_size(&scaled.data, limit)?;
                    JpegDecoder::new(Cursor::new(scaled.data.as_ref())).map_err(|_| UNREADABLE)?
                } else {
                    decoder
                }
            };
            upright(decoder)?
        }
        ImageFormat::Png => png(bytes)?,
        ImageFormat::WebP => {
            let decoder = WebPDecoder::new(input).map_err(|_| UNREADABLE)?;
            if decoder.has_animation() {
                return Err(ANIMATED.into());
            }
            upright(decoder)?
        }
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(input).map_err(|_| UNREADABLE)?;
            check_dimensions(&mut decoder)?;

            let mut frames = decoder.into_frames();
            let frame = frames.next().ok_or(UNREADABLE)?.map_err(|_| UNREADABLE)?;
            if frames.next().transpose().map_err(|_| UNREADABLE)?.is_some() {
                return Err(ANIMATED.into());
            }
            DynamicImage::ImageRgba8(frame.into_buffer())
        }
        _ => return Err(UNREADABLE.into()),
    };

    let pixels = if scaling::reduced(pixels.width(), pixels.height()) {
        pixels.thumbnail(MAX_SIDE, MAX_SIDE)
    } else {
        pixels
    };
    // Keep screenshots and transparency lossless. Don't shrink text to fit the message.
    let mut bytes = Vec::new();
    let (encoded, mime_type) = if format == ImageFormat::Jpeg {
        let encoder = JpegEncoder::new_with_quality(&mut bytes, 90);
        (pixels.write_with_encoder(encoder), "image/jpeg")
    } else {
        (
            pixels.write_with_encoder(PngEncoder::new(&mut bytes)),
            "image/png",
        )
    };
    encoded.map_err(|_| "can’t encode picture")?;
    check_size(&bytes, limit)?;
    let preview = pixels.thumbnail(128, 128).into_rgba8();
    Ok((
        OutgoingAttachment::Image {
            bytes,
            mime_type: mime_type.into(),
        },
        preview,
    ))
}

fn png(bytes: &[u8]) -> Result<DynamicImage, String> {
    let mut limits = Limits::default();
    limits.max_alloc = Some(DECODED_LIMIT);
    let decoder = PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(|_| UNREADABLE)?;
    if decoder.is_apng().map_err(|_| UNREADABLE)? {
        return Err(ANIMATED.into());
    }
    let (width, height) = decoder.dimensions();
    if !scaling::reduced(width, height) || scaling::streaming_png(bytes).is_none() {
        return upright(decoder);
    }
    drop(decoder);
    if u64::from(width) > scaling::ROW_PIXELS {
        return Err(format!(
            "{width} pixels per row · limit {}",
            scaling::ROW_PIXELS
        ));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > scaling::STREAM_PIXELS {
        return Err(format!(
            "{pixels} pixels · limit {}",
            scaling::STREAM_PIXELS
        ));
    }
    scaling::png_preview(bytes)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| UNREADABLE.into())
}

fn upright(mut decoder: impl ImageDecoder) -> Result<DynamicImage, String> {
    check_dimensions(&mut decoder)?;
    let orientation = decoder.orientation().map_err(|_| UNREADABLE)?;
    let mut pixels = DynamicImage::from_decoder(decoder).map_err(|_| UNREADABLE)?;
    pixels.apply_orientation(orientation);
    Ok(pixels)
}

fn check_dimensions(decoder: &mut impl ImageDecoder) -> Result<(), String> {
    // Same decoded buffer budget as the conversation viewer, including RGBA expansion.
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    let bytes_per_pixel = decoder
        .total_bytes()
        .checked_div(pixels)
        .ok_or(UNREADABLE)?
        .max(4);
    let max_pixels = DECODED_LIMIT / bytes_per_pixel;
    if pixels > max_pixels {
        return Err(format!("{pixels} pixels · limit {max_pixels}"));
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(DECODED_LIMIT);
    decoder.set_limits(limits).map_err(|_| UNREADABLE.into())
}
fn check_size(bytes: &[u8], limit: u64) -> Result<(), String> {
    if bytes.len() as u64 >= limit {
        return Err(super::over(bytes.len() as u64, limit));
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn tagged_photo() -> Vec<u8> {
    use image::ImageEncoder;

    // Little-endian TIFF: rotate 90° clockwise, GPS IFD at 38, coordinates at 92 and 116.
    let mut exif = b"II*\0\x08\0\0\0\x02\0".to_vec();
    exif.extend([0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
    exif.extend([0x25, 0x88, 4, 0, 1, 0, 0, 0, 38, 0, 0, 0]);
    exif.extend([0, 0, 0, 0, 4, 0]);
    exif.extend([1, 0, 2, 0, 2, 0, 0, 0, b'N', 0, 0, 0]);
    exif.extend([2, 0, 5, 0, 3, 0, 0, 0, 92, 0, 0, 0]);
    exif.extend([3, 0, 2, 0, 2, 0, 0, 0, b'E', 0, 0, 0]);
    exif.extend([4, 0, 5, 0, 3, 0, 0, 0, 116, 0, 0, 0]);
    exif.extend([0; 4]);
    for value in [1_u32, 0, 0, 2, 0, 0] {
        exif.extend(value.to_le_bytes());
        exif.extend(1_u32.to_le_bytes());
    }
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new(&mut bytes);
    encoder.set_exif_metadata(exif).expect("JPEG supports EXIF");
    encoder
        .encode(&[0, 255], 2, 1, image::ExtendedColorType::L8)
        .expect("two grayscale pixels");
    bytes
}
