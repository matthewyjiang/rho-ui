//! The images a transcript shows, which the app fetches as each comes into
//! view ([`crate::Client::image`]), as rho-ui's desktop shows them: the
//! images an entry holds, a user message's attached images and the images
//! a tool call returned, and the files a message names, as in
//! `![alt](plot.png)`, read on the session's machine through its daemon
//! (rho-ui's `pictures.rs`). A row names its images by [`ImageRef`], so the
//! rows of a long transcript carry none of their bytes.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::Path,
};

use rho_ui_core::{Attachment, Entry, Host, HostFile, Image, ToolCall, ToolContent, UserMessage};

use crate::{event::ClientError, timeline::index};

/// The largest image file read, in bytes: what rho's own `read_file`
/// previews, as rho-ui's desktop reads a message's pictures.
// rho-ui-core: rho-ui's `pictures::FILE_LIMIT`, to share.
const FILE_LIMIT: u64 = 32 << 20;

/// An image a row shows, to fetch with [`crate::Client::image`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ImageRef {
    /// Image `index` of those entry `entry` holds, in order: a user
    /// message's attached images, or the images a tool call returned.
    Held {
        /// The entry.
        entry: u32,
        /// Which of its images.
        index: u32,
        /// Its size, in bytes.
        bytes: u64,
        /// A hash of its bytes, which tells it from another image that
        /// took its place, as after a rewind.
        hash: u64,
    },
    /// The file message `entry` names at `src`, as it is written: a path,
    /// from the session's folder when relative, or a `file://` URL. Each
    /// message reads its own, so a file written over between replies
    /// shows as it was when each named it.
    File {
        /// The message.
        entry: u32,
        /// Where it names the file.
        src: String,
    },
    /// A picture surface `surface` carries ([`crate::SurfaceNode::Picture`]).
    Surface {
        /// The surface.
        surface: String,
        /// A hash of the picture, which tells it from the surface's others.
        hash: u64,
    },
}

impl ImageRef {
    /// `bytes` and `hash` of the [`Self::Held`] picture `encoded` is, for the
    /// app to know a picture it sends once a message holds it.
    #[must_use]
    pub fn content(encoded: &[u8]) -> (u64, u64) {
        (
            u64::try_from(encoded.len()).unwrap_or(u64::MAX),
            digest(encoded),
        )
    }
}

/// Why [`crate::Client::image`] has no image to give. Its `Display`, in
/// rho-ui's words, is Swift's `description`, which the app shows in the
/// image's place.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum ImageError {
    /// It can't be shown: its address is a link of another kind, it is too
    /// large, or the machine's rho can't read files. Fetching it again
    /// won't help.
    #[error("{message}")]
    Refused {
        /// Why.
        message: String,
    },
    /// It couldn't be fetched yet: no file is there, or the machine didn't
    /// answer. Fetching it again may help, as once a turn that writes it
    /// ends.
    #[error("{message}")]
    Unread {
        /// Why.
        message: String,
    },
}

impl ImageError {
    pub(crate) fn refused(message: impl Into<String>) -> Self {
        Self::Refused {
            message: message.into(),
        }
    }

    pub(crate) fn unread(message: impl Into<String>) -> Self {
        Self::Unread {
            message: message.into(),
        }
    }
}

impl From<ClientError> for ImageError {
    /// The machine isn't connected, or the session isn't followed: once it
    /// is, the image may be fetched.
    fn from(error: ClientError) -> Self {
        Self::unread(error.to_string())
    }
}

/// The images user message `entry`, `message`, has attached.
pub(crate) fn attached(entry: usize, message: &UserMessage) -> Vec<ImageRef> {
    refs(entry, attached_images(message))
}

/// The images tool call `entry`, `tool`, returned.
pub(crate) fn returned(entry: usize, tool: &ToolCall) -> Vec<ImageRef> {
    refs(entry, returned_images(tool))
}

/// The bytes of image `index` of `entry`, of `entries`, if it is still the
/// one of `content` ([`ImageRef::content`]).
///
/// # Errors
///
/// [`ImageError::Unread`] if the entry holds no such image now.
pub(crate) fn held(
    entries: &[Entry],
    entry: u32,
    index: u32,
    content: (u64, u64),
) -> Result<Vec<u8>, ImageError> {
    let nth = usize::try_from(index).unwrap_or(usize::MAX);
    let image = match usize::try_from(entry).ok().and_then(|at| entries.get(at)) {
        Some(Entry::User(message)) => attached_images(message).nth(nth),
        Some(Entry::Tool(tool)) => returned_images(tool).nth(nth),
        _ => None,
    };
    image
        .filter(|image| ImageRef::content(image.bytes()) == content)
        .map(|image| image.bytes().to_vec())
        .ok_or_else(|| ImageError::unread("It's no longer in the session."))
}

/// Reads the picture a message names at `src` through `host`, the
/// session's machine's, from `folder` when relative; `None` from a rho
/// before 3.11, which reads no files for others.
///
/// # Errors
///
/// [`ImageError::Refused`] for an address of another kind, a file over
/// [`FILE_LIMIT`], or a machine that reads none; [`ImageError::Unread`]
/// when nothing is there, or the read failed.
pub(crate) async fn read_file(
    host: Option<Host>,
    folder: &Path,
    src: &str,
) -> Result<Vec<u8>, ImageError> {
    let path = file_path(src).map_err(ImageError::refused)?;
    let host =
        host.ok_or_else(|| ImageError::refused("Needs rho 3.11 or later on the machine."))?;
    match host.read(folder, &path, FILE_LIMIT).await {
        Ok(HostFile::Bytes(bytes)) => Ok(bytes),
        Ok(HostFile::TooLarge) => Err(ImageError::refused(format!(
            "It's over {} MiB.",
            FILE_LIMIT >> 20
        ))),
        Ok(HostFile::Gone) => Err(ImageError::unread("There's no file there.")),
        Err(why) => Err(ImageError::unread(why.to_string())),
    }
}

pub(crate) fn file_names(message: &UserMessage) -> Vec<String> {
    message
        .attachments()
        .iter()
        .filter_map(|attachment| {
            let Attachment::File(file) = attachment else {
                return None;
            };
            let name = file.name();
            (!name.is_empty()).then(|| name.to_owned())
        })
        .collect()
}

fn attached_images(message: &UserMessage) -> impl Iterator<Item = &Image> {
    message
        .attachments()
        .iter()
        .filter_map(|attachment| match attachment {
            Attachment::Image(image) => Some(image),
            Attachment::File(_) => None,
        })
}

fn returned_images(tool: &ToolCall) -> impl Iterator<Item = &Image> {
    tool.content().iter().filter_map(|content| match content {
        ToolContent::Image(image) => Some(image),
        ToolContent::Text(_) | ToolContent::Diff { .. } | ToolContent::Deferred(_) => None,
    })
}

fn refs<'a>(entry: usize, images: impl Iterator<Item = &'a Image>) -> Vec<ImageRef> {
    images
        .enumerate()
        .map(|(n, image)| {
            let (bytes, hash) = ImageRef::content(image.bytes());
            ImageRef::Held {
                entry: index(entry),
                index: index(n),
                bytes,
                hash,
            }
        })
        .collect()
}

pub(crate) fn digest(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// The path of the file a picture's `src` names: itself, or a `file://`
/// URL's path, with `%` escapes decoded.
///
/// # Errors
///
/// Says why when `src` is a link of another kind.
// rho-ui-core: rho-ui's `pictures::file_path`, `scheme` and
// `percent_decoded`, to share rather than repeat here.
fn file_path(src: &str) -> Result<String, String> {
    let elsewhere =
        || "Rho shows images from the session's machine, not another computer.".to_owned();
    let path = match src.strip_prefix("file://") {
        // `file://localhost/x` is `/x` on this host, as `file:///x` is,
        // and `file:///C:/x` is Windows' `C:/x`.
        Some(path) => {
            let path = path
                .strip_prefix("localhost")
                .filter(|path| path.starts_with(['/', '\\']))
                .unwrap_or(path);
            match path.as_bytes() {
                [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &path[1..],
                [] | [b'/' | b'\\', ..] => path,
                [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic() => path,
                // Its host.
                _ => return Err(elsewhere()),
            }
        }
        None => match scheme(src) {
            Some(scheme) => {
                return Err(format!("Rho shows images from files, not {scheme}: links."));
            }
            None => src,
        },
    };
    let path = percent_decoded(path).ok_or_else(|| "Its path isn't text.".to_owned())?;
    if path.is_empty() {
        return Err("It names no file.".to_owned());
    }
    // Windows reads `\??\UNC\host` as it does `\\?\UNC\host`.
    if matches!(
        path.as_bytes(),
        [b'/' | b'\\', b'/' | b'\\', ..] | [b'/' | b'\\', b'?', b'?', b'/' | b'\\', ..]
    ) {
        return Err(elsewhere());
    }
    Ok(path)
}

/// The scheme `src` starts with, as in `https:`, if it is a URL.
fn scheme(src: &str) -> Option<&str> {
    let (scheme, _) = src.split_once(':')?;
    let mut chars = scheme.chars();
    let starts = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    let rest = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    // One letter is a Windows drive, as in `C:\plot.png`.
    (starts && rest && scheme.len() > 1).then_some(scheme)
}

/// `path` with each `%XX` escape decoded; `None` if that isn't UTF-8.
fn percent_decoded(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let escaped = (byte == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        let (byte, read) = escaped.map_or((byte, 1), |escaped| (escaped, 3));
        decoded.push(byte);
        at += read;
    }
    String::from_utf8(decoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture names a file by its path or a `file://` URL, with `%`
    /// escapes; a link of another kind is refused with why, as rho-ui's
    /// desktop has it.
    #[test]
    fn a_picture_names_a_file() {
        let elsewhere = Err("Rho shows images from the session's machine, not another computer.");
        let cases = [
            ("file://localhost.example/a.png", elsewhere),
            ("file://host/a.png", elsewhere),
            ("%5C%5Chost/a.png", elsewhere),
            (r"\??\UNC\host\a.png", elsewhere),
            ("plot.png", Ok("plot.png")),
            ("out/my%20plot.png", Ok("out/my plot.png")),
            ("file:///tmp/a%25b.png", Ok("/tmp/a%b.png")),
            ("file://localhost/tmp/a.png", Ok("/tmp/a.png")),
            ("C:\\plots\\a.png", Ok("C:\\plots\\a.png")),
            ("file:///C:/plots/a.png", Ok("C:/plots/a.png")),
            ("100%.png", Ok("100%.png")),
            ("100%+5.png", Ok("100%+5.png")),
            (
                "https://example.com/a.png",
                Err("Rho shows images from files, not https: links."),
            ),
            ("file://", Err("It names no file.")),
        ];
        for (src, want) in cases {
            let want = want.map(str::to_owned).map_err(str::to_owned);
            assert_eq!(file_path(src), want, "{src}");
        }
    }
}
