//! Reads a picture from a file of a session's machine.

use std::path::Path;

use gpui_kit::{App, BackgroundExecutor};
use rho_ui_core::{Host, HostFile};

use super::{still, Load, FILE_LIMIT};
use crate::{
    attachments::ImagePreview,
    decoded,
    folders::{self, NoHost, ReadError},
};

impl Load {
    /// How many bytes its file takes, if it has it.
    pub(crate) fn held(&self) -> usize {
        match self {
            Self::Read(preview) => preview.image().bytes().len(),
            _ => 0,
        }
    }

    /// Frees what GPUI decoded of it.
    pub(crate) fn release(&self, cx: &mut App) {
        if let Self::Read(preview) = self {
            decoded::release(&preview.image(), cx);
        }
    }
}

/// The picture in the file at `path`, from `folder` when relative, read
/// through `host`.
pub(super) async fn read_file(
    host: Result<Host, NoHost>,
    folder: &Path,
    path: &str,
    executor: &BackgroundExecutor,
) -> Load {
    match folders::read_file(host, folder, path, FILE_LIMIT).await {
        Ok(HostFile::Bytes(bytes)) => preview(bytes, path, executor).await,
        Ok(HostFile::TooLarge) => {
            Load::Failed(format!("It's over {} MiB.", FILE_LIMIT >> 20).into())
        }
        Ok(HostFile::Gone) => Load::Unread("There's no file there.".into()),
        Err(why @ ReadError::NoHost(NoHost::Older { .. })) => Load::Failed(why.to_string().into()),
        Err(why) => Load::Unread(why.to_string().into()),
    }
}

/// Whether `path` is a video's, which a message shows only as an MP4.
pub(super) fn is_video(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mp4"))
}

/// The first picture of the video at `path`, as [`read_file`] reads one.
pub(super) async fn read_video(
    host: Result<Host, NoHost>,
    folder: &Path,
    path: &str,
    executor: &BackgroundExecutor,
) -> Load {
    let bytes = match folders::read_file(host, folder, path, still::LIMIT).await {
        Ok(HostFile::Bytes(bytes)) => bytes,
        Ok(HostFile::TooLarge) => return Load::Failed("It's too large to play here.".into()),
        Ok(HostFile::Gone) => return Load::Unread("There's no file there.".into()),
        Err(why) => return Load::Unread(why.to_string().into()),
    };
    match still::of(bytes, executor).await {
        Some(picture) => preview(picture, path, executor).await,
        None => Load::Failed("It can't be played here.".into()),
    }
}

/// `bytes`, of the file at `path`, read as the image they are, off the UI
/// thread.
pub(super) async fn preview(bytes: Vec<u8>, path: &str, executor: &BackgroundExecutor) -> Load {
    executor
        .spawn(async move { ImagePreview::from_file(bytes) })
        .await
        .map_or_else(
            |why| Load::Failed(why.into()),
            |preview| Load::Read(preview.named(path)),
        )
}
