//! Whether a small mark in a color of the user's choice can be seen on the
//! page, for any UI over rho-ui-core.

/// The least contrast a filled mark has without an edge. Below it, as with
/// white on white or near-black on a dark page, the mark vanishes; the faces'
/// own colors stay above it on light and dark pages.
const SEEN: f32 = 1.5;

/// The color of a thin edge for a mark of color `fill` on a page of color
/// `page`, red, green and blue each; `None` when the mark shows without one.
/// The edge is the page's color, three tenths of the way to black or white,
/// whichever is farther. The fill stays as it is.
#[must_use]
pub fn edge(fill: [u8; 3], page: [u8; 3]) -> Option<[u8; 3]> {
    if contrast(fill, page) >= SEEN {
        return None;
    }
    let far = if contrast(page, [0; 3]) > contrast(page, [u8::MAX; 3]) {
        0
    } else {
        u8::MAX
    };
    Some(page.map(|part| {
        // A mean of two bytes fits the lower one.
        let [_, mixed] = ((7 * u16::from(part) + 3 * u16::from(far)) / 10).to_be_bytes();
        mixed
    }))
}

/// The contrast of two colors, as WCAG 2 defines it.
fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// A color's relative luminance, as WCAG 2 defines it.
fn luminance(color: [u8; 3]) -> f32 {
    let [r, g, b] = color.map(|part| {
        let part = f32::from(part) / 255.;
        if part <= 0.04045 {
            part / 12.92
        } else {
            ((part + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_mark_that_would_vanish_has_an_edge_and_the_edge_shows() {
        let (light, dark) = ([0xff; 3], [0x1c, 0x1d, 0x21]);
        let faces = [
            [0x8b, 0x5c, 0xf6],
            [0xf8, 0xa0, 0x1c],
            [0xec, 0x48, 0x99],
            [0x14, 0xb3, 0xa5],
            [0x1f, 0x7c, 0xf2],
            [0x1f, 0xbf, 0x68],
        ];
        let (white, ink) = ([0xff; 3], [0x10, 0x11, 0x14]);
        for (page, other) in [(light, ink), (dark, white)] {
            for fill in faces.into_iter().chain([other]) {
                assert_eq!(edge(fill, page), None, "{fill:x?} on {page:x?}");
            }
        }
        assert!(edge(white, light).is_some());
        assert!(edge(ink, dark).is_some());
        // A theme's page may have any color.
        for grey in 0..=u8::MAX {
            let page = [grey; 3];
            let edge = edge(page, page).expect("a mark of the page's color");
            assert!(contrast(edge, page) >= SEEN, "{edge:x?} on {page:x?}");
        }
    }
}
