//! A project's own icon, which its badge shows in place of its initials:
//! the first of [`CANDIDATES`] at its root, looked for as T3 Code looks
//! (`ProjectFaviconResolver.ts` at v0.1.13), less the formats rho-ui
//! doesn't draw (`.icns`), T3's own settings (`t3.json`, an icon the user
//! picks) and its scan of `index.html` and the like for `<link rel="icon">`.
//!
//! [`crate::workspaces`] has the machine's daemon spot it with the
//! repository (`rho/git/repos`), and reads its bytes through the daemon
//! too when they changed ([`read`]), so a changed or deleted icon shows
//! within one re-read. [`Drawing`] draws it.
//!
//! The file comes from a repository, so it is not trusted: it is read only
//! up to [`MAX_BYTES`].

mod draw;

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::Path,
    sync::Arc,
};

use gpui_kit::SharedString;
use rho_ui_core::{GitIcon, Host, HostError, HostFile};

pub(crate) use draw::{Drawing, Scheme, Undrawn};

/// Where a project's icon may be, relative to its root, in T3 Code's order
/// (`FAVICON_CANDIDATES`, then its `FALLBACK_FAVICON_CANDIDATES`), without
/// its `.icns` files.
pub(crate) const CANDIDATES: &[&str] = &[
    "favicon.svg",
    "favicon.ico",
    "favicon.png",
    "public/favicon.svg",
    "public/favicon.ico",
    "public/favicon.png",
    "app/favicon.ico",
    "app/favicon.png",
    "app/icon.svg",
    "app/icon.png",
    "app/icon.ico",
    "src/favicon.ico",
    "src/favicon.svg",
    "src/app/favicon.ico",
    "src/app/icon.svg",
    "src/app/icon.png",
    "assets/icon.svg",
    "assets/icon.png",
    "assets/logo.svg",
    "assets/logo.png",
    ".idea/icon.svg",
    "web/favicon.png",
];

/// The most of an icon file that is read: T3 Code's client cap
/// (`PROJECT_FAVICON_MAX_SOURCE_BYTES`). 46 icons from GitHub at these
/// paths were 1.2 KiB at the median and 161 KiB at most (an Illustrator
/// export with a PNG in it); a 5.4 MiB SVG parsed in 89 ms and drew in
/// 58 ms, off the UI thread.
pub(crate) const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The candidate a read found at a project's root, before its bytes are
/// read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Spotted {
    /// One of [`CANDIDATES`].
    pub(crate) file: &'static str,
    pub(crate) stamp: Stamp,
}

/// What changes when an icon file does: its size and when it last
/// changed, where its machine says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub(crate) size: u64,
    pub(crate) modified_ns: Option<u64>,
}

impl Stamp {
    /// Whether a file of this stamp is unchanged since one of `read`: not
    /// when its machine names no time, as a rewrite may keep its size.
    fn unchanged_since(self, read: Self) -> bool {
        self.modified_ns.is_some() && self == read
    }
}

impl Spotted {
    /// The candidate the daemon spotted; `None` for one rho-ui didn't ask.
    pub(crate) fn from_git(icon: &GitIcon) -> Option<Self> {
        let file = CANDIDATES
            .iter()
            .find(|candidate| **candidate == icon.file)?;
        Some(Self {
            file,
            stamp: Stamp {
                size: icon.size,
                modified_ns: icon.modified_ns,
            },
        })
    }
}

/// A project's icon, as last read. Two are equal when they are the same
/// file, unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProjectIcon {
    Read(Arc<IconFile>),
    /// Over [`MAX_BYTES`], so not read; its badge says so.
    TooBig {
        file: &'static str,
        size: u64,
    },
}

impl ProjectIcon {
    /// What `spotted` makes of `known`, the icon last read for the same
    /// project: kept while the file is unchanged, too big when over
    /// [`MAX_BYTES`], and `None` when its bytes need reading.
    pub(crate) fn settle(known: Option<&Self>, spotted: &Spotted) -> Option<Self> {
        if spotted.stamp.size > MAX_BYTES {
            return Some(Self::TooBig {
                file: spotted.file,
                size: spotted.stamp.size,
            });
        }
        known
            .filter(|known| matches!(known, Self::Read(read) if read.is(spotted)))
            .cloned()
    }

    /// Why the badge shows initials, when the icon is too big to read.
    pub(crate) fn too_big(&self) -> Option<SharedString> {
        let Self::TooBig { file, size } = self else {
            return None;
        };
        Some(too_big_bytes(file, *size))
    }
}

fn too_big_bytes(file: &str, size: u64) -> SharedString {
    const MIB: u64 = 1024 * 1024;
    // Rounded up, so a size just over the cap doesn't read as the cap.
    let tenths = size.saturating_mul(10).div_ceil(MIB);
    format!(
        "{file} is {}.{} MiB; project icons are read up to {} MiB",
        tenths / 10,
        tenths % 10,
        MAX_BYTES / MIB
    )
    .into()
}

/// The image formats of [`CANDIDATES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Svg,
    Png,
    Ico,
}

impl Format {
    /// The format of `file`, one of [`CANDIDATES`], by its extension.
    fn of(file: &str) -> Self {
        match file.rsplit('.').next() {
            Some("svg") => Self::Svg,
            Some("ico") => Self::Ico,
            _ => Self::Png,
        }
    }
}

/// An icon file's bytes. Equal to another when it is the same file,
/// unchanged.
#[derive(Debug)]
pub(crate) struct IconFile {
    /// One of [`CANDIDATES`].
    pub(crate) file: &'static str,
    format: Format,
    stamp: Stamp,
    /// A hash of the bytes, which keys their drawings.
    hash: u64,
    /// Whether it draws differently for a dark theme: an SVG with
    /// `prefers-color-scheme` styles. The rest draw once for both.
    themed: bool,
    bytes: Vec<u8>,
}

impl PartialEq for IconFile {
    fn eq(&self, other: &Self) -> bool {
        self.file == other.file && self.stamp == other.stamp
    }
}

impl Eq for IconFile {}

impl IconFile {
    pub(crate) fn new(file: &'static str, stamp: Stamp, bytes: Vec<u8>) -> Self {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        let format = Format::of(file);
        let themed = format == Format::Svg
            && bytes
                .windows(b"prefers-color-scheme".len())
                .any(|window| window.eq_ignore_ascii_case(b"prefers-color-scheme"));
        Self {
            file,
            format,
            stamp,
            hash: hasher.finish(),
            themed,
            bytes,
        }
    }

    /// Whether it is the file `spotted` found, unchanged.
    fn is(&self, spotted: &Spotted) -> bool {
        self.file == spotted.file && spotted.stamp.unchanged_since(self.stamp)
    }
}

/// The icon `spotted` at the project `root`, read through `host`.
///
/// # Errors
///
/// Fails if the daemon can't read it this time.
pub(crate) async fn read(
    host: &Host,
    root: &Path,
    spotted: Spotted,
) -> Result<Option<ProjectIcon>, HostError> {
    Ok(match host.read(root, spotted.file, MAX_BYTES).await? {
        HostFile::Bytes(bytes) => Some(ProjectIcon::Read(Arc::new(IconFile::new(
            spotted.file,
            spotted.stamp,
            bytes,
        )))),
        // It grew since it was spotted.
        HostFile::TooLarge => Some(ProjectIcon::TooBig {
            file: spotted.file,
            size: spotted.stamp.size.max(MAX_BYTES + 1),
        }),
        HostFile::Gone => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(size: u64, modified_ns: Option<u64>) -> Stamp {
        Stamp { size, modified_ns }
    }

    fn read(file: &'static str, stamp: Stamp) -> ProjectIcon {
        ProjectIcon::Read(Arc::new(IconFile::new(file, stamp, Vec::new())))
    }

    /// A re-read keeps the icon it read while the file is unchanged, and
    /// reads again when it changed, moved to another candidate, first
    /// shows, or its machine names no time it changed; one over the cap is
    /// never read.
    #[test]
    fn a_reread_reads_an_icon_again_only_when_it_changed() {
        let spotted = |file, size, modified_ns| Spotted {
            file,
            stamp: stamp(size, modified_ns),
        };
        let known = read("assets/icon.svg", stamp(10, Some(1)));
        let timeless = read("assets/icon.svg", stamp(10, None));
        let too_big = ProjectIcon::TooBig {
            file: "assets/icon.svg",
            size: MAX_BYTES + 1,
        };
        for (spotted, known, settled) in [
            (
                spotted("assets/icon.svg", 10, Some(1)),
                Some(&known),
                Some(&known),
            ),
            (spotted("assets/icon.svg", 11, Some(2)), Some(&known), None),
            (spotted("favicon.svg", 10, Some(1)), Some(&known), None),
            (spotted("assets/icon.svg", 10, Some(1)), None, None),
            (spotted("assets/icon.svg", 10, None), Some(&timeless), None),
            (
                spotted("assets/icon.svg", MAX_BYTES + 1, None),
                Some(&known),
                Some(&too_big),
            ),
        ] {
            assert_eq!(
                ProjectIcon::settle(known, &spotted).as_ref(),
                settled,
                "{spotted:?}"
            );
        }
    }
}
