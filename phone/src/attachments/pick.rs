use super::photo;
use nsh_core::{
    picker::{FilePickRequest, PickRequest, PickedFile},
    prelude::*,
};
use nsh_extra::camera::{self, PhotoRequest};
use rho_mobile_core::attachment_limits;

#[derive(Clone, Copy)]
pub(super) enum Source {
    Library,
    Camera,
    Files,
    Paste,
}

// Files has a byte cap. Photos only has a count limit, not a bound on original bytes.
pub(super) const BUDGET: u64 = 80 << 20;
// A Files pick may hold four scans or PDFs; NSH reads every selected file before returning.
pub(super) const FILE_BYTES: u64 = BUDGET / 4;
fn batch_limit() -> u32 {
    (BUDGET / attachment_limits().image_bytes) as u32
}
pub(super) fn library_request(ios: bool) -> PickRequest {
    let mut request = PickRequest::new(true, batch_limit());
    if !ios {
        request.max_dimension = Some(DevicePixels(photo::MAX_SIDE as i32));
    }
    request
}

impl Source {
    pub(super) async fn pick(self) -> Result<Vec<PickedFile>, String> {
        match self {
            Self::Paste => unreachable!("paste comes from the editor"),
            Self::Library => Ok(pick_images(library_request(cfg!(target_os = "ios"))).await),
            Self::Camera => {
                let mut request = PhotoRequest::default();
                request.max_dimension = Some(DevicePixels(photo::MAX_SIDE as i32));
                camera::take_photo(request)
                    .await
                    .map(|photo| photo.into_iter().collect())
                    .map_err(|_| "check access in Settings".into())
            }
            Self::Files => {
                let request =
                    FilePickRequest::new(true, (BUDGET / FILE_BYTES) as u32).max_size(FILE_BYTES);
                Ok(pick_files(request).await)
            }
        }
    }
}
