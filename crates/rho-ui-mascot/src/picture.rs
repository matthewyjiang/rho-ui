//! The PNG Rho keeps for a bot's Discord profile.
use crate::Look;
use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder as _, RgbaImage};

/// A 256 px PNG with room for Discord’s round crop.
///
/// # Errors
/// Returns an error if the frame is malformed or PNG encoding fails.
pub fn discord_png(look: &Look) -> Result<Vec<u8>, String> {
    // Match Rho's bundled faces: a 232 px viewport in a transparent
    // 256 px square so Discord's round crop keeps the ears and leaves.
    let frame = crate::still(look, 232);
    let face = RgbaImage::from_raw(frame.width, frame.height, frame.rgba)
        .ok_or("The bot picture had the wrong size.")?;
    let mut canvas = RgbaImage::new(256, 256);
    image::imageops::replace(&mut canvas, &face, 12, 12);
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&canvas, 256, 256, ExtendedColorType::Rgba8)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}
