//! A file the person gave the page: chosen in the browser's picker, dropped
//! or pasted. In a browser this stands in for `selection.rs`. The page
//! never learns where the file is, and asks the browser for its bytes a
//! part at a time.

use std::{
    cell::RefCell,
    collections::HashMap,
    fmt, io,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use rho_protocol::methods::UploadFile;
use wasm_bindgen_futures::JsFuture;

use crate::{
    daemon::{page_upload::Slices, uploads::upload_extension},
    exec::on_io,
    prompt::GIVEN_TO_PAGE,
    AttachedFile, MAX_PROMPT_ATTACHMENT_BYTES,
};

thread_local! {
    /// The browser's side of each file still held here, by its ID, as a
    /// JavaScript value can't go where GPUI's executors take one.
    static FILES: RefCell<HashMap<u64, web_sys::File>> = RefCell::default();
}

/// A file the person gave the page. Cheap to clone; the browser can let the
/// file go once the last clone has.
#[derive(Clone, PartialEq, Eq)]
pub struct SelectedFile {
    source: Arc<Source>,
}

impl fmt::Debug for SelectedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SelectedFile").finish_non_exhaustive()
    }
}

/// Why a file given to the page can't be read.
#[derive(Clone, Copy, Debug, thiserror::Error)]
pub enum SelectionError {
    /// It was a folder.
    #[error("it's a folder; attach the files in it")]
    Folder,
    /// The browser refuses to read it, as once it changed.
    #[error("the browser couldn't read it; it may have changed or been deleted")]
    Unreadable,
}

impl SelectedFile {
    /// A larger file would not fit even as an image at 4:3 base64 expansion.
    pub const INLINE_BYTES: usize = MAX_PROMPT_ATTACHMENT_BYTES / 4 * 3;

    /// The file the browser calls `file`, which this reads nothing of yet.
    pub fn new(file: web_sys::File) -> Self {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a file's size is a whole number JavaScript holds exactly"
        )]
        let bytes = file.size() as u64;
        let source = Source::new(&file.name(), Kind::File { bytes });
        FILES.with_borrow_mut(|files| files.insert(source.id, file));
        Self {
            source: Arc::new(source),
        }
    }

    /// A folder called `name`, which reads as [`SelectionError::Folder`].
    pub fn folder(name: &str) -> Self {
        Self {
            source: Arc::new(Source::new(name, Kind::Folder)),
        }
    }

    /// Its name, on one line and without a path.
    pub fn name(&self) -> &str {
        &self.source.name
    }

    /// Its length in bytes when it was given.
    pub fn size(&self) -> u64 {
        self.source.bytes()
    }

    /// The whole file, to tell what it is, or `None` over
    /// [`Self::INLINE_BYTES`].
    ///
    /// # Errors
    ///
    /// Says why the browser can't read it.
    pub async fn read(&self) -> Result<Option<Vec<u8>>, SelectionError> {
        let Kind::File { bytes } = self.source.kind else {
            return Err(SelectionError::Folder);
        };
        match u32::try_from(bytes) {
            Ok(len) if usize::try_from(bytes).is_ok_and(|len| len <= Self::INLINE_BYTES) => {
                let whole = Upload(Arc::clone(&self.source));
                let bytes = whole.slice(0, len).await;
                bytes.map(Some).map_err(|_| SelectionError::Unreadable)
            }
            _ => Ok(None),
        }
    }

    /// The file sent whole as `text`.
    pub fn with_text(self, text: String) -> AttachedFile {
        AttachedFile::picked_text(self.source.uri(), text)
    }

    /// The file uploaded on Send.
    pub fn linked(self) -> AttachedFile {
        AttachedFile::selected(self.source)
    }
}

pub(crate) struct Source {
    id: u64,
    name: String,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    File { bytes: u64 },
    Folder,
}

/// One file is itself alone, as one given twice may have changed between.
impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Source {}

impl Drop for Source {
    fn drop(&mut self) {
        // Gone already as the page closes.
        let _ = FILES.try_with(|files| files.borrow_mut().remove(&self.id));
    }
}

impl Source {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    fn new(name: &str, kind: Kind) -> Self {
        static GIVEN: AtomicU64 = AtomicU64::new(0);
        Self {
            id: GIVEN.fetch_add(1, Ordering::Relaxed),
            name: if name.trim_matches('/').is_empty() {
                String::new()
            } else {
                crate::prompt::plain_name(name)
            },
            kind,
        }
    }

    fn bytes(&self) -> u64 {
        match self.kind {
            Kind::File { bytes } => bytes,
            Kind::Folder => 0,
        }
    }

    pub(crate) fn uri(&self) -> String {
        format!("{GIVEN_TO_PAGE}{}", self.name)
    }
}

pub(crate) struct Upload(pub(crate) Arc<Source>);

impl Upload {
    /// Whether the browser still reads the file.
    pub(crate) async fn readable(self) -> bool {
        self.slice(0, u32::from(self.0.bytes() > 0)).await.is_ok()
    }
}

impl Slices for Upload {
    fn name(&self) -> &str {
        self.0.name()
    }

    fn descriptor(&self) -> UploadFile {
        let extension = upload_extension(Path::new(&self.0.name));
        UploadFile {
            bytes: self.0.bytes(),
            extension,
        }
    }

    async fn slice(&self, offset: u64, len: u32) -> io::Result<Vec<u8>> {
        let id = self.0.id;
        on_io(async move {
            let file = FILES.with_borrow(|files| files.get(&id).cloned())?;
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "within the file's size, which JavaScript gave as a number"
            )]
            let (start, end) = (offset as f64, (offset + u64::from(len)) as f64);
            let part = file.slice_with_f64_and_f64(start, end).ok()?;
            let bytes = JsFuture::from(part.array_buffer()).await.ok()?;
            Some(js_sys::Uint8Array::new(&bytes).to_vec())
        })
        .await
        .ok()
        .flatten()
        .filter(|bytes| u32::try_from(bytes.len()) == Ok(len))
        .ok_or_else(|| io::ErrorKind::InvalidData.into())
    }
}
