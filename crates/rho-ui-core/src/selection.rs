//! A native file selection is authority to read one file, not a URI.

use std::{
    fs::{File, Metadata, OpenOptions},
    future::Future,
    io::{self, Read},
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    task::{ready, Context, Poll},
    time::SystemTime,
};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;

use blocking::{unblock, Task};
use rho_protocol::{methods::UploadFile, UploadSource};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, ReadBuf};

use crate::{daemon::uploads::upload_extension, AttachedFile, MAX_PROMPT_ATTACHMENT_BYTES};

/// A file the user picked, pasted or dropped here. Keep only the link
/// (not the classification bytes) when the file can't go inline.
pub struct SelectedFile {
    source: Arc<Source>,
    sample: Option<Vec<u8>>,
}

impl std::fmt::Debug for SelectedFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SelectedFile").finish_non_exhaustive()
    }
}

/// The selected file isn't safe to read, or changed during selection.
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("couldn't read a stable regular file; select it again")]
pub struct SelectionError;

impl SelectedFile {
    /// A larger file would not fit even as an image at 4:3 base64 expansion.
    pub const INLINE_BYTES: usize = MAX_PROMPT_ATTACHMENT_BYTES / 4 * 3;

    /// Capture a native selection for classification. Run off the UI thread.
    /// Sampled files also get a private content fingerprint. An unread large
    /// file relies on file identity, length and filesystem change timestamps.
    /// Never call this on a path from a message, resource or daemon.
    ///
    /// # Errors
    ///
    /// Rejects links, non-files and inaccessible or changing sources.
    pub fn read(path: &Path) -> Result<Self, SelectionError> {
        Self::capture(path, None).map_err(|_| SelectionError)
    }

    /// Read a private staged copy, suggesting the picker name for remote uploads only.
    ///
    /// # Errors
    ///
    /// Rejects the same sources as [`Self::read`].
    pub fn read_staged(path: &Path, name: String) -> Result<Self, SelectionError> {
        if name.is_empty() || name.contains(['/', '\\']) || name.contains(char::is_control) {
            return Err(SelectionError);
        }
        Self::capture(path, Some(name)).map_err(|_| SelectionError)
    }

    fn capture(path: &Path, staged_name: Option<String>) -> io::Result<Self> {
        let path = std::path::absolute(path)?;
        if path.to_string_lossy().contains(['\r', '\n']) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let (file, stamp) = open(&path)?;
        let mut source = Source {
            path,
            staged_name,
            stamp,
            fingerprint: None,
        };
        let sample = if usize::try_from(source.stamp.bytes).is_ok_and(|n| n <= Self::INLINE_BYTES) {
            let bytes = source.read_sample(&file)?;
            source.fingerprint = Some(Sha256::digest(&bytes).into());
            Some(bytes)
        } else {
            None
        };
        Ok(Self {
            source: Arc::new(source),
            sample,
        })
    }

    /// The whole file for classification, once, or `None` over the inline limit.
    pub fn take_bytes(&mut self) -> Option<Vec<u8>> {
        self.sample.take()
    }

    /// Its selected length in bytes, including for an unread large file.
    pub fn size(&self) -> u64 {
        self.source.stamp.bytes
    }

    /// Use the ordinary local file URI for an inline document.
    pub fn with_text(self, text: String) -> AttachedFile {
        AttachedFile::with_text(&self.source.path, text)
    }

    /// Go by path locally, or upload on explicit remote Send.
    pub fn linked(self) -> AttachedFile {
        AttachedFile::selected(self.source)
    }
}

#[derive(PartialEq, Eq)]
pub(crate) struct Source {
    pub(crate) path: PathBuf,
    staged_name: Option<String>,
    stamp: Stamp,
    fingerprint: Option<[u8; 32]>,
}

#[derive(PartialEq, Eq)]
struct Stamp {
    volume: u64,
    index: u64,
    bytes: u64,
    modified: SystemTime,
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(windows)]
    changed: i64,
}

fn open(path: &Path) -> io::Result<(File, Stamp)> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    let file = options.open(path)?;
    let stamp = stamp(&file)?;
    Ok((file, stamp))
}

fn stamp(file: &File) -> io::Result<Stamp> {
    let meta: Metadata = file.metadata()?;
    if !meta.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    #[cfg(unix)]
    let (volume, index) = (meta.dev(), meta.ino());
    #[cfg(windows)]
    let (volume, index) = {
        use std::os::windows::fs::MetadataExt as _;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || !winapi_util::file::typ(file)?.is_disk()
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let info = winapi_util::file::information(file)?;
        (info.volume_serial_number(), info.file_index())
    };
    Ok(Stamp {
        volume,
        index,
        bytes: meta.len(),
        modified: meta.modified()?,
        #[cfg(unix)]
        changed: (meta.ctime(), meta.ctime_nsec()),
        #[cfg(windows)]
        changed: change_time(file)?,
    })
}

// LastWriteTime can be restored after an in-place edit. Like Unix ctime,
// ChangeTime records changes to the file's metadata too.
#[cfg(windows)]
fn change_time(file: &File) -> io::Result<i64> {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO,
    };
    let mut info = FILE_BASIC_INFO::default();
    let size = u32::try_from(std::mem::size_of_val(&info)).expect("FILE_BASIC_INFO fits DWORD");
    // SAFETY: file owns a live handle; info is the writable buffer of
    // the exact type and size required by FileBasicInfo.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            std::ptr::from_mut(&mut info).cast(),
            size,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.ChangeTime)
}

impl Source {
    pub(crate) fn name(&self) -> &str {
        self.staged_name
            .as_deref()
            .or_else(|| self.path.file_name()?.to_str())
            .unwrap_or_default()
    }

    pub(crate) fn uri(&self) -> String {
        crate::platform::file_uri(&self.path)
    }

    fn read_sample(&self, file: &File) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        file.take(self.stamp.bytes + 1).read_to_end(&mut bytes)?;
        self.verify(file)?;
        if u64::try_from(bytes.len()).ok() != Some(self.stamp.bytes) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(bytes)
    }

    fn verify(&self, file: &File) -> io::Result<()> {
        if stamp(file)? != self.stamp || open(&self.path)?.1 != self.stamp {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

pub(crate) struct Upload(pub(crate) Arc<Source>);

impl Upload {
    /// Whether it still reads as the file that was selected.
    pub(crate) async fn readable(self) -> bool {
        self.open().await.is_ok()
    }
}

impl UploadSource for Upload {
    type Reader = Reader;

    fn descriptor(&self) -> UploadFile {
        let extension = upload_extension(
            self.0
                .staged_name
                .as_deref()
                .map_or(self.0.path.as_path(), Path::new),
        );
        UploadFile {
            bytes: self.0.stamp.bytes,
            extension,
        }
    }

    fn name(&self) -> Option<&str> {
        let name = self.0.name();
        (!name.is_empty()).then_some(name)
    }

    async fn open(self) -> io::Result<Reader> {
        unblock(move || {
            let (file, stamp) = open(&self.0.path)?;
            if stamp != self.0.stamp {
                return Err(io::ErrorKind::InvalidData.into());
            }
            // Verify a bounded sample before releasing any of its bytes.
            // Keep just this file, not samples for the rest of the batch.
            let sample = if let Some(expected) = self.0.fingerprint {
                let bytes = self.0.read_sample(&file)?;
                if <[u8; 32]>::from(Sha256::digest(&bytes)) != expected {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                bytes.into()
            } else {
                bytes::Bytes::new()
            };
            Ok(Reader {
                sample,
                source: self.0,
                file: Arc::new(file),
                pending: None,
            })
        })
        .await
    }
}

// Stream larger files one requested chunk at a time. On both paths the
// protocol probes EOF after the last acknowledgement; revalidate then too.
pub(crate) struct Reader {
    sample: bytes::Bytes,
    source: Arc<Source>,
    file: Arc<File>,
    pending: Option<Task<io::Result<Vec<u8>>>>,
}

impl AsyncRead for Reader {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let len = buf.remaining();
        if len == 0 {
            return Poll::Ready(Ok(()));
        }
        if !this.sample.is_empty() {
            buf.put_slice(&this.sample.split_to(len.min(this.sample.len())));
            return Poll::Ready(Ok(()));
        }
        let pending = this.pending.get_or_insert_with(|| {
            let file = Arc::clone(&this.file);
            let source = Arc::clone(&this.source);
            unblock(move || {
                let mut bytes = vec![0; len];
                let count = (&*file).read(&mut bytes)?;
                source.verify(&file)?;
                bytes.truncate(count);
                Ok(bytes)
            })
        });
        let bytes = ready!(Pin::new(pending).poll(cx));
        this.pending = None;
        let bytes = bytes?;
        if bytes.len() > len {
            return Poll::Ready(Err(io::ErrorKind::InvalidInput.into()));
        }
        buf.put_slice(&bytes);
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::SelectedFile;

    /// On a coarse filesystem an in-place edit can leave every timestamp
    /// unchanged. Only the sampled bytes distinguish this revision.
    #[test]
    fn changed_sample_is_rejected_even_when_metadata_matches() {
        use rho_protocol::UploadSource as _;
        use tokio::io::AsyncReadExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("picked");
        std::fs::write(&path, b"one").unwrap();
        let mut picked = SelectedFile::read(&path).unwrap();
        let modified = path.metadata().unwrap().modified().unwrap();
        std::fs::write(&path, b"two").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        // Simulate a change timestamp indistinguishable from the original.
        std::sync::Arc::get_mut(&mut picked.source).unwrap().stamp = super::open(&path).unwrap().1;
        smol::block_on(async {
            let mut bytes = Vec::new();
            let error = match picked.linked().upload().unwrap().open().await {
                Ok(mut reader) => reader.read_to_end(&mut bytes).await.unwrap_err(),
                Err(error) => error,
            };
            assert!(bytes.is_empty(), "changed bytes reached the protocol");
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        });
    }

    /// Classify at most one inline file; don't follow a link to get the sample.
    #[test]
    fn classification_keeps_large_files_unread() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("document");
        let file = std::fs::File::create(&path).unwrap();
        let size = u64::try_from(SelectedFile::INLINE_BYTES).unwrap() + 1;
        file.set_len(size).unwrap();
        drop(file);
        let mut picked = SelectedFile::read(&path).unwrap();
        assert_eq!(picked.size(), size);
        assert!(picked.take_bytes().is_none());
        std::fs::write(&path, b"notes").unwrap();
        let mut picked = SelectedFile::read(&path).unwrap();
        assert_eq!(picked.take_bytes().unwrap(), b"notes");
        assert_eq!(picked.with_text("notes".to_owned()).text(), Some("notes"));
        assert!(SelectedFile::read(dir.path()).is_err());
        #[cfg(unix)]
        {
            let alias = dir.path().join("alias");
            std::os::unix::fs::symlink(&path, &alias).unwrap();
            assert!(SelectedFile::read(&alias).is_err());
        }
    }
}
