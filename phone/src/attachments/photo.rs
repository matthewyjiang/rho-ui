use std::io::Cursor;

use image::codecs::gif::GifDecoder;
use image::codecs::jpeg::{JpegDecoder, JpegEncoder};
use image::codecs::png::{PngDecoder, PngEncoder};
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, Limits};
use rho_mobile_core::{OutgoingAttachment, attachment_limits, byte_count};

// Match the desktop attachment preview (pictures::MAX_SIDE) before decoding pixels.
pub(super) const MAX_SIDE: u32 = 4096;
const UNREADABLE: &str = "Couldn’t read this picture. Try a JPEG or PNG.";
const ANIMATED: &str = "Animated pictures aren’t supported. Choose a still picture.";

/// Only freshly encoded pixels leave the phone, never the original file or its metadata.
pub(super) fn normalize(bytes: &[u8]) -> Result<(OutgoingAttachment, image::RgbaImage), String> {
    let limit = attachment_limits().image_bytes;
    check_size(bytes, limit)?;
    let format = image::guess_format(bytes).map_err(|_| UNREADABLE)?;
    let input = Cursor::new(bytes);
    let pixels = match format {
        ImageFormat::Jpeg => upright(JpegDecoder::new(input).map_err(|_| UNREADABLE)?)?,
        ImageFormat::Png => {
            let decoder =
                PngDecoder::with_limits(input, Limits::default()).map_err(|_| UNREADABLE)?;
            if decoder.is_apng().map_err(|_| UNREADABLE)? {
                return Err(ANIMATED.into());
            }
            upright(decoder)?
        }
        ImageFormat::WebP => {
            let decoder = WebPDecoder::new(input).map_err(|_| UNREADABLE)?;
            if decoder.has_animation() {
                return Err(ANIMATED.into());
            }
            upright(decoder)?
        }
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(input).map_err(|_| UNREADABLE)?;
            check_dimensions(&decoder)?;
            decoder
                .set_limits(Limits::default())
                .map_err(|_| UNREADABLE)?;
            let mut frames = decoder.into_frames();
            let frame = frames.next().ok_or(UNREADABLE)?.map_err(|_| UNREADABLE)?;
            if frames.next().transpose().map_err(|_| UNREADABLE)?.is_some() {
                return Err(ANIMATED.into());
            }
            DynamicImage::ImageRgba8(frame.into_buffer())
        }
        _ => return Err(UNREADABLE.into()),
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
    encoded.map_err(|_| "Couldn’t prepare this picture.")?;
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

fn upright(mut decoder: impl ImageDecoder) -> Result<DynamicImage, String> {
    check_dimensions(&decoder)?;
    let orientation = decoder.orientation().map_err(|_| UNREADABLE)?;
    let mut pixels = DynamicImage::from_decoder(decoder).map_err(|_| UNREADABLE)?;
    pixels.apply_orientation(orientation);
    Ok(pixels)
}

fn check_dimensions(decoder: &impl ImageDecoder) -> Result<(), String> {
    let (width, height) = decoder.dimensions();
    if width.max(height) > MAX_SIDE {
        return Err(format!(
            "This picture is {width} × {height} px. Choose one up to {MAX_SIDE} px per side."
        ));
    }
    Ok(())
}

fn check_size(bytes: &[u8], limit: u64) -> Result<(), String> {
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if size >= limit {
        return Err(format!(
            "This picture is {}. Choose one under {}.",
            byte_count(size),
            byte_count(limit)
        ));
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
