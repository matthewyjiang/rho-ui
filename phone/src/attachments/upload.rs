use super::{Attachments, Item};
use crate::design::{SIBLING, SMALL, ink, quiet};
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{Client, RunningTurn, UploadError, UploadPart, UploadTicket, byte_count};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::TempDir;
use tokio::sync::oneshot;

#[derive(Clone)]
pub(super) enum State {
    Idle,
    Sending {
        file: usize,
        bytes: u64,
        cancel: Stored<Option<oneshot::Sender<()>>>,
    },
    Checking(Arc<UploadTicket>),
}

fn root() -> io::Result<PathBuf> {
    #[cfg(target_os = "ios")]
    let base = std::env::temp_dir();
    #[cfg(not(target_os = "ios"))]
    let base = std::env::home_dir()
        .ok_or(io::ErrorKind::NotFound)?
        .join(".cache");
    Ok(base.join("rho-phone-uploads"))
}

pub(crate) fn cleanup() {
    if let Ok(root) = root() {
        clear_staging(&root);
    }
}

fn clear_staging(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with("batch-")
            && entry.file_type().is_ok_and(|ty| ty.is_dir())
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn stage(root: &Path, items: Vec<Item>) -> io::Result<(TempDir, Vec<UploadPart>)> {
    fs::create_dir_all(root)?;
    let dir = tempfile::Builder::new().prefix("batch-").tempdir_in(root)?;
    let mut parts = Vec::new();
    for (i, item) in items.into_iter().enumerate() {
        parts.push(match item {
            Item::Inline { attachment, .. } => UploadPart::Inline(attachment.as_ref().clone()),
            Item::File(file) => {
                let mut path = dir.path().join(i.to_string());
                if let Some(extension) = Path::new(&file.name).extension() {
                    path.set_extension(extension);
                }
                fs::write(&path, &file.data)?;
                UploadPart::File(path)
            }
        });
    }
    Ok((dir, parts))
}

impl Attachments {
    pub fn has_files(self) -> bool {
        self.items
            .with(|items| items.iter().any(|i| matches!(i, Item::File(_))))
    }
    pub fn uncertain(self) -> bool {
        self.transfer.with(|s| matches!(s, State::Checking(_)))
    }
    pub fn supported(self, client: &Client, machine: &str) -> bool {
        if self.uncertain() || !self.has_files() || client.uploads_files(machine) {
            return true;
        }
        self.errors
            .set(vec![("Files".into(), "update Rho to upload".into())]);
        false
    }
    pub async fn upload(
        self,
        client: &Client,
        machine: &str,
        session: &str,
        text: &str,
        turn: Option<RunningTurn>,
    ) -> bool {
        if let State::Checking(ticket) = self.transfer.get() {
            return client.upload_known(machine, session, &ticket).await;
        }
        self.errors.set(Vec::new());
        let items = self.items.get();
        let files: Vec<_> = items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| matches!(item, Item::File(_)).then_some(i))
            .collect();
        let (cancelled, stop) = oneshot::channel();
        let cancel = stored(Some(cancelled));
        self.transfer.set(State::Sending {
            file: files[0],
            bytes: 0,
            cancel,
        });
        let staged = tokio::task::spawn_blocking(move || stage(&root()?, items)).await;
        let result = match staged {
            Ok(Ok((_dir, parts))) => {
                client
                    .upload(
                        machine,
                        session,
                        text,
                        parts,
                        turn,
                        async {
                            let _ = stop.await;
                        },
                        |index, bytes| {
                            self.transfer.set(State::Sending {
                                file: files[index as usize],
                                bytes,
                                cancel,
                            });
                        },
                    )
                    .await
            }
            _ => Err(UploadError::Refused("can’t prepare file".into())),
        };
        self.transfer.set(State::Idle);
        let message = match result {
            Ok(()) => return true,
            Err(UploadError::Cancelled) => return false,
            Err(UploadError::Refused(reason)) => reason,
            Err(UploadError::Uncertain(ticket)) => {
                self.transfer.set(State::Checking(Arc::new(ticket)));
                "delivery unknown · check again".into()
            }
        };
        self.errors.set(vec![("Files".into(), message)]);
        false
    }
    pub fn cancel_button(self) -> impl IntoElement {
        when(
            move || self.transfer.with(|s| matches!(s, State::Sending { .. })),
            move || {
                button()
                    .focusable(false)
                    .accessibility_label("Cancel upload")
                    .h(px(44.))
                    .px(SIBLING)
                    .justify_center()
                    .on_press(move || {
                        if let State::Sending { cancel, .. } = self.transfer.get()
                            && let Some(send) = cancel.with(Option::take)
                        {
                            let _ = send.send(());
                        }
                    })
                    .child(text("Cancel").text_size(SMALL).text_color(ink))
            },
        )
    }
    pub(super) fn chip(self, i: usize, name: &str, len: u64) -> AnyElement {
        view()
            .w(px(124.))
            .h(px(56.))
            .justify_center()
            .px(SIBLING)
            .rounded(px(10.))
            .bg(|| theme().background)
            .child(
                text(name.to_owned())
                    .truncate()
                    .text_overflow(nsh_core::EllipsizeMode::Middle)
                    .text_color(ink)
                    .text_size(SMALL),
            )
            .child(
                text(move || match self.transfer.get() {
                    State::Sending { file, bytes, .. } if i == file => {
                        format!("{}%", bytes.saturating_mul(100) / len.max(1))
                    }
                    _ => byte_count(len),
                })
                .text_size(SMALL)
                .text_color(quiet),
            )
            .into_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::picker::PickedFile;
    #[test]
    fn staging_lasts_only_through_send_or_until_next_launch_after_a_crash() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        let file = Item::File(PickedFile::new(
            "notes.bin",
            "application/octet-stream",
            vec![0, 1, 2].into(),
        ));
        let (batch, parts) = stage(root, vec![file.clone()]).unwrap();
        let [UploadPart::File(path)] = parts.as_slice() else {
            panic!("not staged")
        };
        assert!(path.exists());
        drop(batch);
        assert!(!path.exists());
        let abandoned = stage(root, vec![file]).unwrap().0.keep();
        clear_staging(root);
        assert!(!abandoned.exists());
    }
}
