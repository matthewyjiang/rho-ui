use crate::{Look, Material, Rgb, Shape};

/// Body swatches in editor order.
pub const BODIES: [(&str, Rgb); 9] = [
    ("Red", [0xf2, 0x38, 0x4b]),
    ("Orange", [0xf8, 0xa0, 0x1c]),
    ("Green", [0x1f, 0xbf, 0x68]),
    ("Teal", [0x14, 0xb3, 0xa5]),
    ("Blue", [0x1f, 0x7c, 0xf2]),
    ("Purple", [0x8b, 0x5c, 0xf6]),
    ("Pink", [0xec, 0x48, 0x99]),
    ("White", [0xf4, 0xf4, 0xf4]),
    ("Black", [0x25, 0x26, 0x2b]),
];

/// Eye swatches in editor order.
pub const EYES: [(&str, Rgb); 2] = [("White", [0xff, 0xff, 0xff]), ("Black", [0x1c, 0x1d, 0x21])];

/// Suggested eyes until the user picks an eye colour.
#[must_use]
pub fn automatic_eyes(body: Rgb, material: Material) -> Rgb {
    let [r, g, b] = body.map(f32::from);
    let brightness = 0.299 * r + 0.587 * g + 0.114 * b;
    // Reflections wash out white eyes, except on nearly black bodies.
    let shiny = matches!(material, Material::Metal | Material::Glass);
    let dark = brightness > 255. * if shiny { 0.2 } else { 0.62 };
    EYES[usize::from(dark)].1
}

impl Default for Look {
    fn default() -> Self {
        let body = BODIES[1].1;
        let material = Material::Flat;
        Self {
            shape: Shape::Cat,
            material,
            body,
            eyes: automatic_eyes(body, material),
            depth: 6,
        }
    }
}
