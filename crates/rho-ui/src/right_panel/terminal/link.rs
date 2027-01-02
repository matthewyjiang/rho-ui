//! The web page a cell of the terminal links to: the address an OSC 8
//! hyperlink gives, else the `http` or `https` URL written there, over the
//! rows it wraps onto. No other scheme links, as anyone may have written
//! what a terminal shows ([`web_link`]).

use rho_ui_core::text_links;
use std::ops::Range;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    anchored, deferred, div, fill, px, rems, Anchor, App, Bounds, Context, Hsla,
    InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Pixels, Point as Position,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use libghostty_vt::{
    error::{Error, Result},
    grid_ref::GridRef,
    point::{Coordinate, Point, Space},
    screen::{CellContentTag, CellWide},
    Terminal,
};

use super::{mouse, Grid, TerminalView};
use crate::keys::main_modifier;

/// The longest address found, in cells or bytes: what RFC 9110 (section
/// 4.1) asks every program to take at least. It bounds the search in a line
/// with no blank; a longer address doesn't link.
const LONGEST: usize = 8000;

/// A link on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Link {
    pub(super) url: String,
    /// The cells it covers in each row on screen it is in, top first.
    pub(super) cells: Vec<(u16, Range<u16>)>,
}

/// Cells, and what was read of each.
type Cells<T> = Vec<(Coordinate, T)>;

/// A way along the text.
#[derive(Clone, Copy)]
enum Way {
    Back,
    On,
}

impl Link {
    /// The link at cell `at` of the screen `terminal` shows.
    pub(super) fn at(terminal: &Terminal<'_, '_>, at: Coordinate) -> Option<Self> {
        let cell = terminal.grid_ref(Point::Viewport(at)).ok()?;
        let screen = terminal.point_from_grid_ref(&cell, Space::Screen).ok()??;
        let (url, cells) = if cell.cell().ok()?.has_hyperlink().ok()? {
            hyperlink(terminal, &cell, screen)?
        } else {
            written(terminal, screen)?
        };
        text_links::web_url(&url)?;
        Some(Self {
            url,
            cells: rows(terminal, &cells, screen.y - at.y),
        })
    }
}

/// The hyperlink of `cell`, at `at`: its address, and the cells beside it
/// with the same one.
fn hyperlink(
    terminal: &Terminal<'_, '_>,
    cell: &GridRef<'_>,
    at: Coordinate,
) -> Option<(String, Vec<Coordinate>)> {
    let url = address(cell)?;
    let same = |at: Coordinate| {
        let cell = terminal.grid_ref(Point::Screen(at)).ok()?;
        (address(&cell)? == url).then_some(())
    };
    let (before, after) = around(terminal, at, same);
    let cells = before.into_iter().rev().map(|(at, ())| at);
    let cells = cells
        .chain([at])
        .chain(after.into_iter().map(|(at, ())| at))
        .collect();
    Some((url, cells))
}

/// The address of `cell`'s hyperlink. `None` for one that could show as an
/// address it isn't: with other than printable ASCII, which is all OSC 8
/// allows, or with anything before its host that could hide it: a user's
/// name, or the slashes a browser skips.
fn address(cell: &GridRef<'_>) -> Option<String> {
    let mut bytes = vec![0; 256];
    let len = match cell.hyperlink_uri(&mut bytes) {
        Err(Error::OutOfSpace { required }) if required <= LONGEST => {
            bytes.resize(required, 0);
            cell.hyperlink_uri(&mut bytes)
        }
        read => read,
    };
    bytes.truncate(len.ok()?);
    let url = String::from_utf8(bytes).ok()?;
    let (_, rest) = url.split_once("://")?;
    let named = rest.split(['/', '?', '#', '\\']).next()?.contains('@');
    let hidden = named || !rest.starts_with(starts_host);
    (!hidden && url.bytes().all(|byte| byte.is_ascii_graphic())).then_some(url)
}

/// The URL written at `at`, and its cells.
fn written(terminal: &Terminal<'_, '_>, at: Coordinate) -> Option<(String, Vec<Coordinate>)> {
    let read = |at: Coordinate| url_char(terminal, at).ok().flatten();
    let here = read(at)?;
    let (before, after) = around(terminal, at, read);
    let hovered = before.len();
    let text: Cells<Shows> = before
        .into_iter()
        .rev()
        .chain([(at, here)])
        .chain(after)
        .collect();
    let mut chars = Vec::with_capacity(text.len());
    // The character each cell shows: a wide one's blank half, its own, or
    // none where that one is no part of a URL.
    let shows: Vec<Option<usize>> = text
        .iter()
        .map(|(_, shows)| {
            if let Shows::Char(c) = shows {
                chars.push(*c);
            }
            chars.len().checked_sub(1)
        })
        .collect();
    let found = url_in(&chars, (*shows.get(hovered)?)?)?;
    if found.len() > LONGEST {
        return None;
    }
    let cells = text
        .iter()
        .zip(shows)
        .filter(|(_, shows)| shows.is_some_and(|shows| found.contains(&shows)))
        .map(|((at, _), _)| *at)
        .collect();
    Some((chars[found].iter().collect(), cells))
}

/// What a cell of a URL shows.
#[derive(Clone, Copy)]
enum Shows {
    Char(char),
    /// Nothing of its own: a wide character's other half.
    Rest,
}

/// What the cell at `at` shows, or `None` where a URL can't go on.
fn url_char(terminal: &Terminal<'_, '_>, at: Coordinate) -> Result<Option<Shows>> {
    let cell = terminal.grid_ref(Point::Screen(at))?.cell()?;
    if matches!(cell.wide()?, CellWide::SpacerTail | CellWide::SpacerHead) {
        return Ok(Some(Shows::Rest));
    }
    if cell.content_tag()? != CellContentTag::Codepoint {
        return Ok(None);
    }
    Ok(char::from_u32(cell.codepoint()?)
        .filter(|&c| c.is_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c))
        .map(Shows::Char))
}

/// The cells before `at`, nearest first, and after it that `read` takes, up
/// to the first each way that it doesn't, or [`LONGEST`].
fn around<T>(
    terminal: &Terminal<'_, '_>,
    at: Coordinate,
    read: impl Fn(Coordinate) -> Option<T>,
) -> (Cells<T>, Cells<T>) {
    let walk = |way: Way| {
        let mut from = at;
        std::iter::from_fn(|| {
            from = step(terminal, from, way)?;
            Some((from, read(from)?))
        })
        .take(LONGEST)
        .collect()
    };
    (walk(Way::Back), walk(Way::On))
}

/// The cell next to `at` that way, onto the next row only where the line
/// wrapped.
fn step(terminal: &Terminal<'_, '_>, at: Coordinate, way: Way) -> Option<Coordinate> {
    let last = terminal.cols().ok()?.checked_sub(1)?;
    let row = || terminal.grid_ref(Point::Screen(at)).ok()?.row().ok();
    match way {
        Way::Back if at.x > 0 => Some(Coordinate { x: at.x - 1, ..at }),
        Way::Back => (at.y > 0 && row()?.is_wrap_continuation().ok()?).then(|| Coordinate {
            x: last,
            y: at.y - 1,
        }),
        Way::On if at.x < last => Some(Coordinate { x: at.x + 1, ..at }),
        Way::On => row()?
            .is_wrapped()
            .ok()?
            .then_some(Coordinate { x: 0, y: at.y + 1 }),
    }
}

/// `cells`, in order, as a range of columns for each row on screen, whose
/// first row is `top`.
fn rows(terminal: &Terminal<'_, '_>, cells: &[Coordinate], top: u32) -> Vec<(u16, Range<u16>)> {
    let shown = terminal.rows().unwrap_or(0);
    let mut rows: Vec<(u16, Range<u16>)> = Vec::new();
    for cell in cells {
        let row = cell.y.checked_sub(top).and_then(|row| row.try_into().ok());
        let Some(row) = row.filter(|&row: &u16| row < shown) else {
            continue;
        };
        match rows.last_mut() {
            Some((last, columns)) if *last == row => columns.end = cell.x + 1,
            _ => rows.push((row, cell.x..cell.x + 1)),
        }
    }
    rows
}

/// Where the URL over character `at` of `text`, which holds no blank, is.
fn url_in(text: &[char], at: usize) -> Option<Range<usize>> {
    let starts = |from: usize, scheme: &str| {
        let mut rest = text[from..].iter();
        scheme
            .chars()
            .all(|c| rest.next().is_some_and(|r| r.eq_ignore_ascii_case(&c)))
    };
    let mut from = 0;
    loop {
        let (start, scheme) = (from..=at).find_map(|from| {
            ["https://", "http://"]
                .into_iter()
                .find(|scheme| starts(from, scheme))
                .map(|scheme| (from, scheme.len()))
        })?;
        let mut rest = &text[start..];
        if text[..start].last() == Some(&'\'') {
            rest = rest.split(|&c| c == '\'').next().unwrap_or(rest);
        }
        let end = start + url_len(rest);
        if at < end {
            let host = text[start..end].get(scheme)?;
            return starts_host(*host).then_some(start..end);
        }
        // Past the scheme at least, as no `/` is left out.
        from = end;
    }
}

/// Whether a URL's host can start with `c`.
fn starts_host(c: char) -> bool {
    c.is_alphanumeric() || c == '['
}

/// How much of `text`, from a URL's scheme on, is the URL: up to a bracket
/// that closes one opened before it, without the punctuation that ends a
/// sentence.
fn url_len(text: &[char]) -> usize {
    let (mut round, mut square) = (0_usize, 0_usize);
    let closed = text.iter().position(|c| {
        let depth = match c {
            '(' | ')' => &mut round,
            '[' | ']' => &mut square,
            _ => return false,
        };
        if matches!(c, '(' | '[') {
            *depth += 1;
            return false;
        }
        let outside = *depth == 0;
        *depth = depth.saturating_sub(1);
        outside
    });
    text[..closed.unwrap_or(text.len())]
        .iter()
        .rposition(|c| !".,;:!?'*".contains(*c))
        .map_or(0, |last| last + 1)
}

impl TerminalView {
    /// The link a click at `position` with `modifiers` held opens: Ctrl, or
    /// Cmd on macOS, and Shift too where a program takes the mouse.
    pub(super) fn link_at(
        &self,
        position: Position<Pixels>,
        modifiers: Modifiers,
        cx: &App,
    ) -> Option<Link> {
        let grid = self
            .layout
            .filter(|grid| main_modifier(modifiers, cx) && grid.has_cell(position))?;
        if mouse::tracking(&self.terminal) && !modifiers.shift {
            return None;
        }
        Link::at(&self.terminal, grid.coordinate(position))
    }

    /// Notes the link a click would open now, to draw it.
    pub(super) fn follow_link(&mut self, window: &mut Window, cx: &mut App) {
        let link = self
            .pointer
            // The pointer may have moved while another tab was on screen.
            .filter(|&pointer| window.is_window_active() && pointer == window.mouse_position())
            .and_then(|pointer| self.link_at(pointer, window.modifiers(), cx));
        if link.as_ref() == self.link.as_ref().map(|(link, _)| link) {
            return;
        }
        self.link = link.map(|link| {
            let url = SharedString::from(link.url.clone());
            let tooltip = Tooltip::element(move |_, _| {
                div()
                    .id("terminal-link-address")
                    .aria_label(url.clone())
                    .test_support()
                    .max_w(rems(30.))
                    // Room for the longest host, 253 characters.
                    .line_clamp(6)
                    .child(url.clone())
            })
            .build(window, cx);
            (link, tooltip)
        });
    }

    /// Redraws for modifiers pressed or let go of, which may show or hide the
    /// link under the pointer.
    pub(super) fn follow_modifiers(&self, cx: &mut Context<'_, Self>) {
        if self.pointer.is_some() {
            cx.notify();
        }
    }

    /// Follows the pointer to where it is on the grid, or off it, redrawing
    /// where a link may show or go.
    pub(super) fn follow_pointer(
        &mut self,
        pointer: Option<Position<Pixels>>,
        modifiers: Modifiers,
        cx: &mut Context<'_, Self>,
    ) {
        self.pointer = pointer;
        if main_modifier(modifiers, cx) || self.link.is_some() {
            cx.notify();
        }
    }

    /// The address of the link a click would open now, under its last row, or
    /// over its first where the window ends, so it covers neither the link
    /// nor the pointer.
    pub(super) fn link_address(&self) -> Option<impl IntoElement> {
        let ((link, tooltip), grid) = self.link.as_ref().zip(self.layout)?;
        let link = link
            .cells
            .iter()
            .map(|(row, columns)| row_bounds(&grid, *row, columns))
            .reduce(|link, row| link.union(&row))?;
        Some(deferred(
            anchored()
                .attach(link, Anchor::BottomLeft)
                .snap_to_window()
                .child(tooltip.clone()),
        ))
    }
}

/// Where `grid` draws `columns` of `row`.
fn row_bounds(grid: &Grid, row: u16, columns: &Range<u16>) -> Bounds<Pixels> {
    let first = grid.cell_bounds(columns.start, row);
    let last = grid.cell_bounds(columns.end.saturating_sub(1), row);
    first.union(&last)
}

/// Draws a line in `color` under a link's `cells`.
#[expect(
    clippy::disallowed_methods,
    reason = "an underline is a pixel thick, a stroke"
)]
pub(super) fn underline(
    cells: &[(u16, Range<u16>)],
    grid: &Grid,
    color: Hsla,
    window: &mut Window,
) {
    for (row, columns) in cells {
        let mut line = row_bounds(grid, *row, columns);
        line.origin.y = line.bottom() - px(1.);
        line.size.height = px(1.);
        window.paint_quad(fill(line, color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A URL ends where the text around it goes on: at a sentence's
    /// punctuation and a bracket opened before it, but not at its own.
    #[test]
    fn a_url_leaves_the_text_around_it() {
        let cases = [
            ("http://localhost:5173/", Some("http://localhost:5173/")),
            ("(https://a.dev/x),", Some("https://a.dev/x")),
            ("[docs](https://a.dev/x).", Some("https://a.dev/x")),
            (
                "https://a.dev/Rust_(language)",
                Some("https://a.dev/Rust_(language)"),
            ),
            (
                "url='HTTPS://a.dev/?q=1&r=2#s'",
                Some("HTTPS://a.dev/?q=1&r=2#s"),
            ),
            ("http://[::1]:8000/", Some("http://[::1]:8000/")),
            (
                "https://web.dev/http://a.dev/",
                Some("https://web.dev/http://a.dev/"),
            ),
            (
                "[https://a.dev/x](https://b.dev/x)",
                Some("https://b.dev/x"),
            ),
            ("https://a.dev/x](https:/", Some("https://a.dev/x")),
            ("'https://a.dev/x','b'", Some("https://a.dev/x")),
            ("file:///etc/passwd", None),
            ("https://", None),
        ];
        for (text, want) in cases {
            let chars: Vec<char> = text.chars().collect();
            let at = text.rfind("//").expect("a case has a scheme");
            let found = url_in(&chars, at).map(|url| chars[url].iter().collect::<String>());
            assert_eq!(found.as_deref(), want, "{text}");
        }
        let chars: Vec<char> = "(https://a.dev),".chars().collect();
        for outside in [0, chars.len() - 1] {
            assert_eq!(url_in(&chars, outside), None, "{outside}");
        }
    }

    /// A link covers every row its line wraps onto, scrolled partly off
    /// or not, and a program's hyperlink gives its own address, whatever its
    /// text says, if it is a web page.
    #[test]
    fn a_link_is_found_from_any_of_its_cells() {
        let mut terminal = Terminal::new(10, 3).unwrap();
        terminal.vt_write(b"go http://a.dev/long/path now\r\n");
        let at = |terminal: &Terminal<'_, '_>, x, y| Link::at(terminal, Coordinate { x, y });
        // The 29 characters fill three rows, and the newline scrolled the
        // first off.
        let link = at(&terminal, 2, 0).expect("the second row is the link");
        assert_eq!(link.url, "http://a.dev/long/path");
        assert_eq!(link.cells, [(0, 0..10), (1, 0..5)]);
        assert_eq!(at(&terminal, 4, 1), Some(link));
        assert_eq!(at(&terminal, 7, 1), None, "past its end");

        terminal.reset();
        terminal.vt_write("\u{ff1a}http://b".as_bytes());
        assert_eq!(at(&terminal, 1, 0), None, "half of a wide colon");
        let link = at(&terminal, 2, 0).expect("the link starts after it");
        assert_eq!(link.cells, [(0, 2..10)]);

        for (address, links) in [
            ("https://b.dev/", true),
            ("https://b.dev/@c", true),
            ("https://b.dev@c.dev/", false),
            ("https:///b.dev@c.dev/", false),
            ("file:///etc/passwd", false),
        ] {
            terminal.reset();
            let text = "http://a";
            terminal.vt_write(format!("\x1b]8;;{address}\x1b\\{text}\x1b]8;;\x1b\\").as_bytes());
            let want = links.then(|| Link {
                url: address.to_owned(),
                cells: vec![(0, 0..8)],
            });
            assert_eq!(at(&terminal, 3, 0), want, "{address}");
        }
    }
}
