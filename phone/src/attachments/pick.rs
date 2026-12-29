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

impl Source {
    pub(super) async fn pick(self) -> Result<Vec<PickedFile>, String> {
        match self {
            Self::Paste => unreachable!("paste comes from the editor"),
            Self::Library => {
                let mut request = PickRequest::new(true, 0);
                request.max_dimension = Some(DevicePixels(photo::MAX_SIDE as i32));
                Ok(pick_images(request).await)
            }
            Self::Camera => {
                let mut request = PhotoRequest::default();
                request.max_dimension = Some(DevicePixels(photo::MAX_SIDE as i32));
                camera::take_photo(request)
                    .await
                    .map(|photo| photo.into_iter().collect())
                    .map_err(|_| {
                        "Can’t open Camera. Check camera access in Settings or choose a picture."
                            .into()
                    })
            }
            Self::Files => {
                let request =
                    FilePickRequest::new(true, 0).max_size(attachment_limits().image_bytes);
                Ok(pick_files(request).await)
            }
        }
    }
}
