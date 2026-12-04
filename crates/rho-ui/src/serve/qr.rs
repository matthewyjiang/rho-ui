//! The QR code `rho-ui serve` prints under its URL, for a phone's camera
//! to open the URL, token and all, that nobody wants to type.

use std::fmt::Write as _;

use qrcode::{render::unicode::Dense1x2, EcLevel, QrCode};

/// Black on white, from the 256-colour cube, which terminal themes don't
/// remap: a camera wants dark modules on light ones and a light quiet zone,
/// on a dark terminal as on a light one.
const COLOURS: &str = "\x1b[38;5;16;48;5;231m";
const RESET: &str = "\x1b[0m";

/// `url` as a QR code drawn in half blocks, two rows of modules a line,
/// quiet zone included, each line in [`COLOURS`] and ending in a newline.
pub(super) fn render(url: &str) -> String {
    // A screen doesn't smudge, so the lowest error correction will do, and
    // it keeps the code, and so the block of text, smallest.
    let code = QrCode::with_error_correction_level(url, EcLevel::L)
        .expect("a URL of `rho-ui serve`, ~100 bytes, fits a QR code's 2953");
    let art: String = code.render::<Dense1x2>().build();
    art.lines().fold(String::new(), |mut out, line| {
        let _ = writeln!(out, "{COLOURS}{line}{RESET}");
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pixels a module takes on the decoder's screen.
    const SCALE: usize = 4;
    /// The terminal's own background shown around the code, in modules.
    const MARGIN: usize = 4;

    /// `art`'s modules, row by row, `true` for dark, as a terminal shows
    /// them with the colours each line sets: a half block's glyph in the
    /// foreground, the rest in the background.
    fn modules(art: &str) -> Vec<Vec<bool>> {
        let mut rows = Vec::new();
        for line in art.lines() {
            let body = line
                .strip_prefix(COLOURS)
                .and_then(|line| line.strip_suffix(RESET))
                .unwrap_or_else(|| panic!("a line that doesn't set its colours: {line:?}"));
            let (top, bottom): (Vec<bool>, Vec<bool>) = body
                .chars()
                .map(|cell| match cell {
                    ' ' => (false, false),
                    '▀' => (true, false),
                    '▄' => (false, true),
                    '█' => (true, true),
                    other => panic!("not a half block: {other:?}"),
                })
                .unzip();
            rows.extend([top, bottom]);
        }
        rows
    }

    /// A terminal's own background.
    #[derive(Clone, Copy)]
    enum Terminal {
        Dark,
        Light,
    }

    /// What a decoder reads off `terminal` showing `art`.
    fn decode(art: &str, terminal: Terminal) -> Vec<String> {
        let modules = modules(art);
        let width = (modules[0].len() + 2 * MARGIN) * SCALE;
        let height = (modules.len() + 2 * MARGIN) * SCALE;
        let mut image = rqrr::PreparedImage::prepare_from_bitmap(width, height, |x, y| {
            let (column, row) = (
                (x / SCALE).checked_sub(MARGIN),
                (y / SCALE).checked_sub(MARGIN),
            );
            row.zip(column)
                .and_then(|(row, column)| modules.get(row)?.get(column).copied())
                .unwrap_or(matches!(terminal, Terminal::Dark))
        });
        image
            .detect_grids()
            .iter()
            .map(|grid| grid.decode().expect("a QR code that decodes").1)
            .collect()
    }

    #[test]
    fn decodes_to_the_url_on_dark_and_light_terminals() {
        let url = format!(
            "http://100.64.12.34:8765/#token={}",
            "0123456789abcdef".repeat(4)
        );
        let art = render(&url);
        assert_eq!(decode(&art, Terminal::Dark), [url.as_str()]);
        assert_eq!(decode(&art, Terminal::Light), [url.as_str()]);
    }
}
