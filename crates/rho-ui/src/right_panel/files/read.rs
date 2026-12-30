//! What a read of a file in the Files surface finds: text, all of it or its
//! first part, a picture, or why neither shows.

use std::sync::Arc;

use rho_ui_core::{file_digest, HostFile};

use super::language;
use crate::{
    attachments::ImagePreview,
    unsaved_files::{Now, FILE_LIMIT},
};

/// How much of a longer text file a page shows until asked for all of it,
/// in bytes. A page has one thread, which Kit blocks to wrap a file that
/// replaces another in its editor: rho-ui's own Rust took a release build
/// 2.4 ms a KiB in Chromium, so 1.9 MB took 4.6 s, and this much 0.2 s.
pub(super) const PAGE_PART: usize = 96 << 10;

/// The most text a page wraps, colors or previews as Markdown, in bytes: it
/// took 0.6 s to wrap and 0.7 s to color. More of it shows plain.
pub(super) const PAGE_STYLED: usize = 256 << 10;

/// How much of a file is searched for a NUL to call it binary, as git
/// does.
pub(super) const BINARY_PROBE: usize = 8000;

/// What a read of the open file found.
#[derive(Debug)]
pub(super) enum Read {
    Text(Arc<str>),
    Image(ImagePreview),
    /// A PDF's first page.
    #[cfg_attr(
        target_family = "wasm",
        expect(dead_code, reason = "a page can't draw one")
    )]
    Pdf(ImagePreview),
    /// A PDF in a page, which has no `pdftocairo` to draw it with.
    PdfInPage,
    /// It holds a NUL, so it isn't text.
    Binary,
    /// Over [`FILE_LIMIT`].
    TooLarge,
    /// It isn't there, or isn't a file.
    Gone,
}

/// What a read of the open file came to.
pub(super) struct Found {
    pub(super) read: Read,
    pub(super) cut: Option<Cut>,
    /// The whole file, unless it is only shown, or [`Self::cut`].
    pub(super) now: Option<Now>,
}

impl Found {
    /// Something other than text.
    pub(super) fn other(read: Read) -> Self {
        Self {
            read,
            cut: None,
            now: None,
        }
    }
}

/// How much of a text file to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    /// All, as the desktop does.
    Whole,
    /// In a page, the first [`PAGE_PART`], or up to as much after the start
    /// of line `reach`, from 0.
    First { reach: u32 },
    /// In a page, all, once asked for.
    All,
}

/// That only the first part of a text file shows, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cut {
    pub(super) shown: usize,
    pub(super) of: usize,
}

pub(super) fn limit(path: &str) -> usize {
    match language(path).to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "pdf" => crate::pictures::FILE_LIMIT,
        _ => FILE_LIMIT,
    }
}

/// Whether the file at `path` previews as Markdown.
pub(super) fn is_markdown(path: &str) -> bool {
    matches!(
        language(path).to_ascii_lowercase().as_str(),
        "md" | "markdown" | "mdown"
    )
}

impl Read {
    /// The text it found, if it did.
    pub(super) fn text(&self) -> Option<&Arc<str>> {
        match self {
            Self::Text(text) => Some(text),
            Self::Image(_)
            | Self::Pdf(_)
            | Self::PdfInPage
            | Self::Binary
            | Self::TooLarge
            | Self::Gone => None,
        }
    }

    /// Whether `later`, of the same file, found the same to show, so the
    /// preview can stay as it is.
    pub(super) fn shows_as(&self, later: &Self) -> bool {
        match (self, later) {
            (Self::Image(old), Self::Image(new)) | (Self::Pdf(old), Self::Pdf(new)) => {
                old.image().id == new.image().id
            }
            (old, new) => old.text().is_some() && old.text() == new.text(),
        }
    }

    /// What `read` found, with `part` of it if it is text, and what that left
    /// out.
    pub(super) fn find(read: HostFile, part: Part) -> Result<Found, String> {
        let mut cut = None;
        let mut now = None;
        let read = match read {
            HostFile::Bytes(bytes)
                if matches!(
                    image::guess_format(&bytes),
                    Ok(image::ImageFormat::Png
                        | image::ImageFormat::Jpeg
                        | image::ImageFormat::Gif
                        | image::ImageFormat::WebP)
                ) =>
            {
                let preview = ImagePreview::from_file(bytes)?;
                let (width, height) = preview.pixels();
                let frame = u64::from(width) * u64::from(height) * 4;
                let budget = crate::decoded::FULL_PIXELS * 4;
                let frames = crate::pictures::frames(
                    preview.image().bytes(),
                    (width, height),
                    budget / frame + 1,
                );
                if frames > 1 && frame * frames > budget {
                    return Err(format!(
                        "Image preview needs at least {} bytes decoded. The limit is {} MiB.",
                        frame * frames,
                        budget >> 20
                    ));
                }
                Self::Image(preview)
            }
            HostFile::Bytes(bytes) if bytes.len() > FILE_LIMIT => {
                return Err(format!(
                    "Text previews are limited to {} MiB. This file is {} bytes.",
                    FILE_LIMIT >> 20,
                    bytes.len()
                ))
            }
            HostFile::Bytes(bytes) if bytes[..bytes.len().min(BINARY_PROBE)].contains(&0) => {
                now = Some(Now::Other(Some(file_digest(&bytes))));
                Self::Binary
            }
            HostFile::Bytes(bytes) => {
                let whole = std::str::from_utf8(&bytes);
                if whole.map_or(true, |text| part.end(text) == text.len()) {
                    now = Some(Now::of(&bytes));
                }
                let text = match now.as_ref().and_then(Now::text) {
                    Some(loaded) => Arc::clone(&loaded.text),
                    None => String::from_utf8_lossy(&bytes).into(),
                };
                let end = part.end(&text);
                cut = (end < text.len()).then_some(Cut {
                    shown: end,
                    of: text.len(),
                });
                Self::Text(if cut.is_some() {
                    text[..end].into()
                } else {
                    text
                })
            }
            HostFile::TooLarge => {
                now = Some(Now::Other(None));
                Self::TooLarge
            }
            HostFile::Gone => {
                now = Some(Now::Gone);
                Self::Gone
            }
        };
        Ok(Found { read, cut, now })
    }
}

impl Part {
    /// Whether text of `len` bytes, which it took, is too much for a page to
    /// style.
    pub(super) fn shows_plain(self, len: usize) -> bool {
        self != Self::Whole && len > PAGE_STYLED
    }

    /// Where it ends in `text`: after a whole line, unless that line alone
    /// is over [`PAGE_PART`].
    pub(super) fn end(self, text: &str) -> usize {
        let Self::First { reach } = self else {
            return text.len();
        };
        let from = match reach {
            0 => 0,
            line => text
                .match_indices('\n')
                .nth(usize::try_from(line).unwrap_or(usize::MAX) - 1)
                // Past the end, a link goes to the last line.
                .map_or(text.len(), |(at, _)| at + 1),
        };
        let end = from + PAGE_PART;
        if end >= text.len() {
            return text.len();
        }
        let end = text.floor_char_boundary(end);
        text[from..end].rfind('\n').map_or(end, |at| from + at)
    }
}

#[cfg(target_family = "wasm")]
pub(super) fn first_page(_: Vec<u8>) -> std::future::Ready<Result<Read, String>> {
    std::future::ready(Ok(Read::PdfInPage))
}

#[cfg(not(target_family = "wasm"))]
pub(super) async fn first_page(bytes: Vec<u8>) -> Result<Read, String> {
    const PAGE_SIDE: u32 = 4096;
    use futures::{AsyncReadExt as _, FutureExt as _};
    use std::{
        io::{Seek as _, Write as _},
        process::Stdio,
    };

    let mut input = tempfile::tempfile().map_err(|why| why.to_string())?;
    input
        .write_all(&bytes)
        .and_then(|()| input.rewind())
        .map_err(|why| why.to_string())?;
    let mut child = async_process::Command::new("pdftocairo")
        .args([
            "-png",
            "-singlefile",
            "-scale-to",
            &PAGE_SIDE.to_string(),
            "-",
            "-",
        ])
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|why| {
            if why.kind() == std::io::ErrorKind::NotFound {
                "Install Poppler (pdftocairo) on this computer to preview PDFs.".to_owned()
            } else {
                why.to_string()
            }
        })?;
    // One RGB page plus room for PNG framing. The two local PDF manuals
    // took 0.29–0.36 s at PAGE_SIDE; allow slow machines and dense pages.
    let limit = u64::from(PAGE_SIDE).pow(2) * 4;
    let render = async {
        let mut png = Vec::new();
        let stdout = child.stdout.take().ok_or("No PDF preview output.")?;
        stdout
            .take(limit + 1)
            .read_to_end(&mut png)
            .await
            .map_err(|why| why.to_string())?;
        if u64::try_from(png.len()).unwrap_or(u64::MAX) > limit {
            return Err(format!(
                "PDF preview exceeds the {} MiB image limit.",
                limit >> 20
            ));
        }
        if !child
            .status()
            .await
            .map_err(|why| why.to_string())?
            .success()
        {
            return Err("Could not render the first page of this PDF.".to_owned());
        }
        ImagePreview::from_file(png).map(Read::Pdf)
    };
    futures::select! {
        page = render.fuse() => page,
        _ = async_io::Timer::after(std::time::Duration::from_secs(15)).fuse() => Err("PDF preview took longer than 15 seconds.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file shows as text unless a NUL in its start says it is binary,
    /// as git tells them.
    #[test]
    fn a_read_tells_text_from_the_rest() {
        let bytes = |bytes: &[u8]| {
            let read = Read::find(HostFile::Bytes(bytes.to_vec()), Part::Whole);
            read.unwrap().read
        };
        assert!(matches!(bytes(b"fn main() {}\n"), Read::Text(text) if &*text == "fn main() {}\n"));
        assert!(matches!(bytes(b"\x7fELF\0\0"), Read::Binary));
        let late_nul = [vec![b'x'; BINARY_PROBE], vec![0]].concat();
        assert!(
            matches!(bytes(&late_nul), Read::Text(_)),
            "a NUL past the probe"
        );
    }

    /// A page's first part ends with a whole line, but for a line longer
    /// than the part, and holds the line a link asked for.
    #[test]
    fn a_first_part_ends_with_a_line_and_holds_the_one_asked_for() {
        let first = |reach| Part::First { reach };
        let lines = "0123456\n".repeat(PAGE_PART);
        assert_eq!(first(0).end(&lines), PAGE_PART - 1);
        let asked = u32::try_from(PAGE_PART).unwrap() / 2;
        assert_eq!(first(asked).end(&lines), PAGE_PART * 5 - 1);
        assert_eq!(first(u32::MAX).end(&lines), lines.len(), "past the end");
        assert_eq!(first(0).end(&lines[..PAGE_PART]), PAGE_PART, "it all fits");
        let long = format!("{}\n", "é".repeat(PAGE_PART));
        assert_eq!(first(0).end(&long), PAGE_PART);
        assert_eq!(first(0).end(&format!("x{long}")), PAGE_PART - 1);
        assert_eq!(Part::Whole.end(&lines), lines.len());
    }
}
