//! A conversation's download, checked as it comes, and the local Save As
//! destination it goes to off the browser. The download never chooses the
//! path.

use std::fmt;
#[cfg(local)]
use std::{
    io::{self, Write as _},
    path::{Path, PathBuf},
};

pub use crate::daemon::export::Includes;
use sha2::{Digest as _, Sha256};
#[cfg(local)]
use tempfile::NamedTempFile;

/// Document type chosen before the local picker opens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    /// Standalone web page.
    Html,
    /// Markdown text.
    Markdown,
    /// JSON document.
    Json,
}

impl Format {
    /// No part of a remote title, path or session ID goes into the picker.
    pub fn suggested_name(self) -> &'static str {
        match self {
            Self::Html => "Conversation.html",
            Self::Markdown => "Conversation.md",
            Self::Json => "Conversation.json",
        }
    }

    #[cfg(local)]
    fn accepts(self, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            return false;
        };
        let Some((_, extension)) = self.suggested_name().rsplit_once('.') else {
            return false;
        };
        path.is_absolute()
            && path
                .as_os_str()
                .as_encoded_bytes()
                .ends_with(name.as_bytes())
            && path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case(extension))
            && !name.contains([':', '/', '\\'])
            && !name.chars().any(char::is_control)
            && !device_name(name)
    }
}

// DOS device names still name devices with an extension, even after a space.
#[cfg(local)]
fn device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

/// Safe to display: never includes the picked path, bytes or OS diagnostic.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SaveError {
    /// No transcript download on this connection.
    #[error("Update Rho on the session’s machine to export conversations.")]
    Unsupported,
    /// This client has no download permission.
    #[error(
        "This connection can’t export conversations. Connect directly to the session’s machine."
    )]
    Denied,
    /// No unique saved session matches the attachment.
    #[error("Couldn’t find the saved conversation. Reopen the session.")]
    Missing,
    /// The daemon is busy or stopping.
    #[error("The conversation is unavailable. Try again later.")]
    Unavailable,
    /// The daemon refused the request shape or session identifier.
    #[error("Rho rejected the export request. Check for updates.")]
    InvalidRequest,
    /// No actionable details were supplied.
    #[error("Couldn’t export this conversation.")]
    Failed,
    /// The daemon could not produce this document.
    #[error("Couldn’t export this conversation. Try another format.")]
    Render,
    /// The connection did not deliver a complete export.
    #[error("Download interrupted. Try again.")]
    Interrupted,
    /// A measured server budget would be exceeded.
    #[error("{budget}: {asked} exceeds the limit of {limit}.")]
    Limit {
        /// Resource being counted.
        budget: &'static str,
        /// Amount requested.
        asked: u64,
        /// Maximum allowed.
        limit: u64,
    },
    /// The destination name is taken.
    #[error("File exists. Choose another name.")]
    Exists,
    /// The picker returned an invalid name for the chosen format.
    #[error("Choose a name like {0}.")]
    Name(&'static str),
    /// The folder or file could not be written.
    #[error("Couldn't save the file. Check the folder and available space.")]
    Write,
    /// The browser couldn't hold it.
    #[error("The browser has no room for this export. Include less content.")]
    NoRoom,
    /// The next chunk would exceed the caller's output budget.
    #[error("Export size {attempted} bytes exceeds the {limit} byte limit. Include less content.")]
    TooLarge {
        /// Maximum admitted output in bytes.
        limit: u64,
        /// Bytes received including the rejected chunk.
        attempted: u128,
    },
    /// The transfer violated its integrity contract.
    #[error("The download didn't match the export. Try again.")]
    Incomplete,
}

/// Where a download's bytes go. Dropped, it must leave nothing behind.
pub trait Output {
    /// Adds `bytes`.
    ///
    /// # Errors
    /// Says why there is no room for them.
    fn write(&mut self, bytes: &[u8]) -> Result<(), SaveError>;

    /// Makes what was written last, once all of it is checked.
    ///
    /// # Errors
    /// Says why it can't be kept.
    fn sync(&mut self) -> Result<(), SaveError> {
        Ok(())
    }
}

/// Drop on cancellation or stream failure. Only `verify` can unlock publication.
pub struct Download<O> {
    output: O,
    limit: u64,
    pub(crate) format: Format,
    pub(crate) written: u64,
    hash: Sha256,
}

impl<O> fmt::Debug for Download<O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Download").finish_non_exhaustive()
    }
}

/// A file private to rho-ui until [`Verified::publish`] names it.
#[cfg(local)]
pub struct NewFile {
    file: NamedTempFile,
    destination: PathBuf,
}

#[cfg(local)]
impl fmt::Debug for NewFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewFile").finish_non_exhaustive()
    }
}

#[cfg(local)]
impl Output for NewFile {
    fn write(&mut self, bytes: &[u8]) -> Result<(), SaveError> {
        self.file.write_all(bytes).map_err(|_| SaveError::Write)
    }

    fn sync(&mut self) -> Result<(), SaveError> {
        self.file.as_file().sync_all().map_err(|_| SaveError::Write)
    }
}

#[cfg(local)]
impl Download<NewFile> {
    /// Start in the folder the person picked.
    ///
    /// # Errors
    /// Rejects invalid names and folders where staging fails.
    pub fn prepare(path: PathBuf, format: Format) -> Result<Self, SaveError> {
        Self::start(path, format, rho_protocol::TRANSCRIPT_MAX_BYTES)
    }

    fn start(path: PathBuf, format: Format, limit: u64) -> Result<Self, SaveError> {
        if !format.accepts(&path) {
            return Err(SaveError::Name(format.suggested_name()));
        }
        let folder = path.parent().ok_or(SaveError::Write)?;
        let file = NamedTempFile::new_in(folder).map_err(|_| SaveError::Write)?;
        let destination = path;
        Ok(Self::new(NewFile { file, destination }, format, limit))
    }
}

impl<O: Output> Download<O> {
    /// A download of at most `limit` bytes into `output`.
    pub fn new(output: O, format: Format, limit: u64) -> Self {
        Self {
            output,
            limit,
            format,
            written: 0,
            hash: Sha256::new(),
        }
    }

    /// # Errors
    /// Any overrun or write failure discards the whole download.
    pub(crate) fn append(mut self, bytes: &[u8]) -> Result<Self, SaveError> {
        let count = u64::try_from(bytes.len()).map_err(|_| SaveError::Incomplete)?;
        self.written = self
            .written
            .checked_add(count)
            .filter(|n| *n <= self.limit)
            .ok_or_else(|| SaveError::TooLarge {
                limit: self.limit,
                attempted: u128::from(self.written) + u128::from(count),
            })?;
        self.output.write(bytes)?;
        self.hash.update(bytes);
        Ok(self)
    }

    /// Call only after successful end of stream.
    ///
    /// # Errors
    /// Discards short, corrupt or unsynced output.
    pub(crate) fn verify(mut self, bytes: u64, sha256: [u8; 32]) -> Result<Verified<O>, SaveError> {
        if self.written != bytes || self.hash.finalize()[..] != sha256 {
            return Err(SaveError::Incomplete);
        }
        self.output.sync()?;
        Ok(Verified(self.output))
    }
}

/// Complete but still private. Recheck the session before publishing.
pub struct Verified<O>(O);

impl<O> fmt::Debug for Verified<O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Verified").finish_non_exhaustive()
    }
}

impl<O> Verified<O> {
    /// What the bytes went to.
    pub fn into_output(self) -> O {
        self.0
    }
}

#[cfg(local)]
impl Verified<NewFile> {
    /// # Errors
    /// A concurrent arrival, including a dangling symlink, wins the name.
    pub fn publish(self) -> Result<(), SaveError> {
        let NewFile { file, destination } = self.0;
        file.persist_noclobber(destination)
            .map(|_| ())
            .map_err(|error| {
                if error.error.kind() == io::ErrorKind::AlreadyExists {
                    SaveError::Exists
                } else {
                    SaveError::Write
                }
            })
    }
}

#[cfg(all(test, local))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_competing_save_wins_even_after_the_last_byte() {
        let dir = tempfile::tempdir().expect("folder");
        let path = dir.path().join("report.md");
        let stage = || {
            Download::start(path.clone(), Format::Markdown, 3)
                .expect("stage")
                .append(b"a")
                .expect("first")
                .append(b"bc")
                .expect("last")
                .verify(3, Sha256::digest(b"abc").into())
                .expect("complete")
        };
        let first = stage();
        let late = stage();
        assert!(!path.exists(), "no partial file");
        first.publish().expect("publish");
        assert_eq!(fs::read(&path).expect("saved"), b"abc");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                fs::metadata(&path)
                    .expect("private file")
                    .permissions()
                    .mode()
                    & 0o077,
                0
            );
        }
        fs::write(&path, b"new content").expect("another writer");
        assert!(matches!(late.publish(), Err(SaveError::Exists)));
        assert_eq!(fs::read(&path).expect("unchanged"), b"new content");
        assert_eq!(fs::read_dir(dir.path()).expect("clean").count(), 1);
    }

    #[test]
    fn incomplete_corrupt_and_cancelled_downloads_leave_nothing() {
        let dir = tempfile::tempdir().expect("folder");
        let stage =
            || Download::start(dir.path().join("out.html"), Format::Html, 3).expect("stage");
        drop(stage().append(b"a").expect("prefix"));
        assert!(matches!(
            stage().append(b"ab").expect("prefix").append(b"cd"),
            Err(SaveError::TooLarge {
                limit: 3,
                attempted: 4
            })
        ));
        assert!(matches!(
            stage()
                .append(b"a")
                .expect("short")
                .verify(3, Sha256::digest(b"a").into()),
            Err(SaveError::Incomplete)
        ));
        assert!(matches!(
            stage().append(b"abc").expect("all").verify(3, [0; 32]),
            Err(SaveError::Incomplete)
        ));
        assert_eq!(fs::read_dir(dir.path()).expect("clean").count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_link_is_not_an_available_name() {
        let dir = tempfile::tempdir().expect("folder");
        let path = dir.path().join("out.json");
        let stage = Download::start(path.clone(), Format::Json, 2).expect("stage");
        std::os::unix::fs::symlink("missing", &path).expect("dangling link");
        let result = stage
            .append(b"{}")
            .expect("all")
            .verify(2, Sha256::digest(b"{}").into())
            .expect("complete")
            .publish();
        assert!(matches!(result, Err(SaveError::Exists)));
        assert_eq!(
            fs::read_link(path).expect("unchanged"),
            Path::new("missing")
        );
        assert_eq!(fs::read_dir(dir.path()).expect("clean").count(), 1);
    }

    #[test]
    fn a_picked_name_must_still_be_a_document() {
        let dir = tempfile::tempdir().expect("folder");
        for name in [
            "file.html.exe",
            "file:stream.html",
            "Con .html",
            "lPt².html",
            "log\n.html",
            "data.json",
        ] {
            assert!(
                matches!(
                    Download::start(dir.path().join(name), Format::Html, 1),
                    Err(SaveError::Name(_))
                ),
                "{name:?}"
            );
        }
    }
}
