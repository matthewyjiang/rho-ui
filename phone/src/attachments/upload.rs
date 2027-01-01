use super::{Attachments, Item};
use crate::design::{SIBLING, SMALL, ink, quiet};
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{
    Client, PromptKey, RunningTurn, UploadError, UploadPart, UploadTicket, byte_count,
};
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
    Dispatched,
    Editing,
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
            let dir = entry.path();
            if let Ok(lock) = fs::File::open(dir.join("active"))
                && lock.try_lock().is_err()
            {
                continue;
            }
            let _ = fs::remove_dir_all(dir);
        }
    }
}

fn stage(root: &Path, items: Vec<Item>) -> io::Result<(TempDir, fs::File, Vec<UploadPart>)> {
    fs::create_dir_all(root)?;
    let dir = tempfile::Builder::new().prefix("batch-").tempdir_in(root)?;
    let lock = fs::File::create(dir.path().join("active"))?;
    lock.try_lock().map_err(io::Error::from)?;
    let mut parts = Vec::new();
    for (i, item) in items.into_iter().enumerate() {
        parts.push(match item {
            Item::Inline { attachment, .. } => UploadPart::Inline(attachment.as_ref().clone()),
            Item::File(file) => {
                let path = dir.path().join(i.to_string());
                fs::write(&path, &file.data)?;
                UploadPart::File {
                    path,
                    name: file.name,
                }
            }
        });
    }
    Ok((dir, lock, parts))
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
    #[expect(
        clippy::too_many_arguments,
        reason = "one send with where it goes and what keeps its key"
    )]
    pub async fn upload(
        self,
        client: &Client,
        machine: &str,
        session: &str,
        text: &str,
        reply: Option<&rho_mobile_core::Reply>,
        turn: Option<RunningTurn>,
        keep: impl FnOnce(PromptKey) -> bool,
    ) -> bool {
        let previous = self.transfer.get();
        if let State::Checking(ticket) = previous {
            return ticket.queryable() && client.upload_known(machine, session, &ticket).await;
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
            Ok(Ok((_dir, _lock, parts))) => {
                client
                    .upload(
                        machine,
                        session,
                        text,
                        reply,
                        parts,
                        turn,
                        async {
                            let _ = stop.await;
                        },
                        |progress| {
                            let Some((index, bytes)) = progress else {
                                self.transfer.set(State::Dispatched);
                                return;
                            };
                            self.transfer.set(State::Sending {
                                file: files[index as usize],
                                bytes,
                                cancel,
                            });
                        },
                        keep,
                    )
                    .await
            }
            _ => Err(UploadError::Refused("can’t prepare file".into())),
        };
        self.transfer.set(previous);
        let message = match result {
            Ok(()) => return true,
            Err(UploadError::Cancelled) => return false,
            Err(UploadError::Refused(reason)) => reason,
            Err(UploadError::Uncertain(ticket)) => {
                self.transfer.set(State::Checking(Arc::new(ticket)));
                return false;
            }
        };
        self.errors.set(vec![("Files".into(), message)]);
        false
    }
    pub fn cancel(self) {
        if let State::Sending { cancel, .. } = self.transfer.get()
            && let Some(send) = cancel.with(Option::take)
        {
            let _ = send.send(());
        }
    }
    pub fn uploading(self) -> bool {
        self.transfer.with(|s| matches!(s, State::Sending { .. }))
    }
    pub fn editing_uncertain(self) -> bool {
        self.transfer.with(|s| matches!(s, State::Editing))
    }
    pub fn unknown(
        self,
        busy: impl Fn() -> bool + Copy + 'static,
        edit: impl Fn() + Copy + 'static,
    ) -> impl IntoElement {
        when(
            move || self.uncertain(),
            move || {
                let red = || theme().destructive;
                view()
                    .flex_row()
                    .items_center()
                    .gap(SIBLING)
                    .child(
                        image(asset!("icons/circle-x.svg"))
                            .size(px(14.))
                            .tint_color(red),
                    )
                    .child(
                        text("Couldn’t confirm delivery")
                            .text_size(SMALL)
                            .text_color(red)
                            .flex_1(),
                    )
                    .child(
                        button()
                            .disabled(busy)
                            .h(px(44.))
                            .px(SIBLING)
                            .justify_center()
                            .on_press(move || {
                                self.transfer.set(State::Editing);
                                edit();
                            })
                            .child(text("Edit draft").text_size(SMALL).text_color(ink)),
                    )
            },
        )
    }
    pub fn uncheckable(self) -> bool {
        self.transfer
            .with(|s| matches!(s,State::Checking(t) if !t.queryable()))
    }
    pub(super) fn chip(self, i: usize, name: &str, len: u64) -> AnyElement {
        view()
            .w(px(154.))
            .flex_row()
            .items_center()
            .gap(SIBLING)
            .h(px(56.))
            .pl(SIBLING)
            .pr(px(20.) + SIBLING)
            .rounded(px(10.))
            .bg(|| theme().background)
            .child(
                image(asset!("icons/file.svg"))
                    .size(px(17.))
                    .tint_color(ink),
            )
            .child(
                view()
                    .flex_1()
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
                    ),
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
        let other = Item::File(PickedFile::new(
            "notes.bin",
            "application/octet-stream",
            vec![3, 4, 5].into(),
        ));
        let (batch, lock, parts) = stage(root, vec![file.clone(), other]).unwrap();
        clear_staging(root);
        let [
            UploadPart::File { path, name },
            UploadPart::File {
                path: second,
                name: other,
            },
        ] = parts.as_slice()
        else {
            panic!("not staged")
        };
        assert_eq!(name, "notes.bin");
        assert_eq!(other, name);
        assert_eq!(fs::read(path).unwrap(), [0, 1, 2]);
        assert_eq!(fs::read(second).unwrap(), [3, 4, 5]);
        drop(lock);
        drop(batch);
        assert!(!path.exists());
        let abandoned = stage(root, vec![file]).unwrap().0.keep();
        clear_staging(root);
        assert!(!abandoned.exists());
    }
}
