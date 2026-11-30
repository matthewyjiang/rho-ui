//! A project's own icon, which its badge shows in place of its initials:
//! the first of [`CANDIDATES`] at its root, looked for as T3 Code looks
//! (`ProjectFaviconResolver.ts` at v0.1.13), less the formats rho-ui
//! doesn't draw (`.icns`), T3's own settings (`t3.json`, an icon the user
//! picks) and its scan of `index.html` and the like for `<link rel="icon">`.
//!
//! [`crate::workspaces`] finds and reads it with the repository, here from
//! the files and on a remote machine with [`crate::repo::REMOTE_SCRIPT`]
//! and [`FETCH_SCRIPT`], so a changed or deleted icon shows within one
//! re-read. [`Drawing`] draws it.
//!
//! The file comes from a repository, so it is not trusted: it is read only
//! up to [`MAX_BYTES`].

mod draw;

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    io::Read as _,
    path::Path,
    sync::Arc,
};

use gpui_kit::SharedString;

use crate::folders;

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
    pub(crate) size: u64,
    /// What changes when the file does: here its size and modified time,
    /// there what `cksum` prints for it.
    pub(crate) stamp: String,
}

impl Spotted {
    /// The candidate `file` names, with `size` and `stamp` as a script
    /// printed them.
    pub(crate) fn parse(file: &[u8], size: &[u8], stamp: &[u8]) -> Option<Self> {
        let file = CANDIDATES
            .iter()
            .find(|candidate| candidate.as_bytes() == file)?;
        Some(Self {
            file,
            size: std::str::from_utf8(size).ok()?.trim().parse().ok()?,
            stamp: String::from_utf8_lossy(stamp).into_owned(),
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
        if spotted.size > MAX_BYTES {
            return Some(Self::TooBig {
                file: spotted.file,
                size: spotted.size,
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
    stamp: String,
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
    pub(crate) fn new(file: &'static str, stamp: String, bytes: Vec<u8>) -> Self {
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
        self.file == spotted.file && self.stamp == spotted.stamp
    }
}

/// The first of [`CANDIDATES`] that is a file at `root`, on this machine.
/// Does file I/O; call it off the UI thread.
pub(crate) fn spot_here(root: &Path) -> Option<Spotted> {
    CANDIDATES.iter().find_map(|file| {
        let metadata = std::fs::metadata(root.join(file)).ok()?;
        if !metadata.is_file() {
            return None;
        }
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .unwrap_or_default();
        Some(Spotted {
            file,
            size: metadata.len(),
            stamp: format!("{} {}", metadata.len(), modified.as_nanos()),
        })
    })
}

/// The icon of the project at `root`, on this machine, reading its bytes
/// only if they changed since `known`. Does file I/O; call it off the UI
/// thread.
pub(crate) fn read_here(root: &Path, known: Option<&ProjectIcon>) -> Option<ProjectIcon> {
    let spotted = spot_here(root)?;
    if let Some(settled) = ProjectIcon::settle(known, &spotted) {
        return Some(settled);
    }
    // Never more than a byte over the cap, if the file grew since.
    let mut bytes = Vec::new();
    std::fs::File::open(root.join(spotted.file))
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .ok()?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_BYTES {
        return Some(ProjectIcon::TooBig {
            file: spotted.file,
            size: spotted.size.max(MAX_BYTES + 1),
        });
    }
    Some(ProjectIcon::Read(Arc::new(IconFile::new(
        spotted.file,
        spotted.stamp,
        bytes,
    ))))
}

/// The POSIX `sh` script that prints the icon files given as its arguments
/// after the first, [`MAX_BYTES`], on a remote machine: after [`FETCHED`],
/// for each what `cksum` prints for it, ended by a NUL, then its bytes, or
/// an empty field alone for a file it can't read or one over the cap. It
/// reads no more of a file than one byte past the cap. Read with [`parse_fetched`].
pub(crate) const FETCH_SCRIPT: &str = r#"unset CDPATH
printf 'rho-ui-icons\0'
max=$1
shift
for file do
  stamp=$(dd bs=$((max + 1)) count=1 2>/dev/null < "$file" | cksum) && size=${stamp#* } && [ "$size" -gt 0 ] && [ "$size" -le "$max" ] || stamp=
  printf '%s\0' "$stamp"
  if [ -n "$stamp" ]; then dd bs=$((max + 1)) count=1 2>/dev/null < "$file"; fi
done
"#;

/// Printed before [`FETCH_SCRIPT`]'s fields, so whatever a login file
/// prints comes first and is skipped.
const FETCHED: &[u8] = b"rho-ui-icons\0";

/// The arguments of [`FETCH_SCRIPT`] for `files`.
pub(crate) fn fetch_args(
    files: impl IntoIterator<Item = std::path::PathBuf>,
) -> Vec<std::ffi::OsString> {
    std::iter::once(MAX_BYTES.to_string().into())
        .chain(files.into_iter().map(std::path::PathBuf::into_os_string))
        .collect()
}

/// A file [`FETCH_SCRIPT`] printed.
pub(crate) struct Fetched {
    /// What `cksum` printed for it, as [`Spotted::stamp`] there.
    pub(crate) stamp: String,
    pub(crate) bytes: Vec<u8>,
}

/// Each of the `count` files whose [`FETCH_SCRIPT`] printed `output`;
/// `None` for one it couldn't print. `None` if it printed something else,
/// as when a file changed while it was printed.
pub(crate) fn parse_fetched(output: &[u8], count: usize) -> Option<Vec<Option<Fetched>>> {
    let mut rest = folders::after(output, FETCHED)?;
    let mut files = Vec::with_capacity(count);
    for _ in 0..count {
        let end = rest.iter().position(|&byte| byte == 0)?;
        let stamp = std::str::from_utf8(&rest[..end]).ok()?.to_owned();
        rest = &rest[end + 1..];
        if stamp.is_empty() {
            files.push(None);
            continue;
        }
        let length: usize = stamp.rsplit(' ').next()?.parse().ok()?;
        let bytes = rest.get(..length)?.to_vec();
        rest = &rest[length..];
        files.push(Some(Fetched { stamp, bytes }));
    }
    rest.is_empty().then_some(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(file: &'static str, stamp: &str) -> ProjectIcon {
        ProjectIcon::Read(Arc::new(IconFile::new(file, stamp.to_owned(), Vec::new())))
    }

    /// A re-read keeps the icon it read while the file is unchanged, and
    /// reads again when it changed, moved to another candidate, or first
    /// shows; one over the cap is never read.
    #[test]
    fn a_reread_reads_an_icon_again_only_when_it_changed() {
        let spotted = |file, size, stamp: &str| Spotted {
            file,
            size,
            stamp: stamp.to_owned(),
        };
        let known = read("assets/icon.svg", "1 10");
        let too_big = ProjectIcon::TooBig {
            file: "assets/icon.svg",
            size: MAX_BYTES + 1,
        };
        for (spotted, known, settled) in [
            (
                spotted("assets/icon.svg", 10, "1 10"),
                Some(&known),
                Some(&known),
            ),
            (spotted("assets/icon.svg", 11, "2 11"), Some(&known), None),
            (spotted("favicon.svg", 10, "1 10"), Some(&known), None),
            (spotted("assets/icon.svg", 10, "1 10"), None, None),
            (
                spotted("assets/icon.svg", MAX_BYTES + 1, ""),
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
