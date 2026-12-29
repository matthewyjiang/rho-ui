use crate::design::{BODY, SIBLING, SMALL, ink, quiet};
use nsh_base::{button, menu, menu_item, theme};
use nsh_core::element::ImageSrc;
use nsh_core::{
    picker::{PickedFile, PickedStatus},
    prelude::*,
};
use pick::Source;
use rho_mobile_core::{OutgoingAttachment, attachment_limits, byte_count, encoded_image_bytes};
use std::sync::Arc;
mod photo;
mod pick;
#[cfg(test)]
mod tests;

#[derive(Clone)]
struct Item {
    attachment: Arc<OutgoingAttachment>,
    preview: Option<ImageSrc>,
}
impl Item {
    fn size(&self) -> u64 {
        match self.attachment.as_ref() {
            OutgoingAttachment::Resource { text, .. } => text.len() as u64,
            OutgoingAttachment::Image { bytes, .. } => encoded_image_bytes(bytes.len() as u64),
        }
    }
}

fn prepare(source: Source, file: PickedFile) -> Result<Item, String> {
    let limits = attachment_limits();
    if file.status != PickedStatus::Read {
        return Err(format!(
            "This file is {}. Choose one under {}.",
            byte_count(file.len),
            byte_count(limits.image_bytes)
        ));
    }
    if matches!(source, Source::Files)
        && !file.mime.starts_with("image/")
        && ::image::guess_format(&file.data).is_err()
    {
        let text = std::str::from_utf8(&file.data)
            .ok()
            .filter(|s| !s.contains('\0'))
            .ok_or("Choose a picture or a text file.")?;
        if file.len > limits.resource_text_bytes {
            return Err(format!(
                "This text file is {}. Choose one up to {}.",
                byte_count(file.len),
                byte_count(limits.resource_text_bytes)
            ));
        }
        let name = file.name.rsplit(['/', '\\']).next().unwrap_or_default();
        if name.is_empty() || name.contains(['?', '#']) || name.contains(char::is_control) {
            return Err("Rename this file and try again.".into());
        }
        return Ok(Item {
            attachment: Arc::new(OutgoingAttachment::Resource {
                uri: format!("file:///{name}"),
                text: text.into(),
            }),
            preview: None,
        });
    }
    let (attachment, preview) = photo::normalize(&file.data)?;
    Ok(Item {
        attachment: Arc::new(attachment),
        preview: Some(ImageSrc::rgba(
            preview.width(),
            preview.height(),
            preview.into_raw(),
        )),
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Attachments {
    items: Signal<Vec<Item>>,
    loading: Signal<bool>,
    error: Signal<String>,
    owner: Owner,
}
impl Attachments {
    pub fn new() -> Self {
        Self {
            items: signal_with(Vec::new(), SignalEquals::Never),
            loading: signal(false),
            error: signal(String::new()),
            owner: Owner::current(),
        }
    }
    #[cfg(test)]
    pub(crate) async fn add_photo(self) {
        let file = PickedFile::new("map.jpg", "image/jpeg", photo::tagged_photo().into());
        self.receive(Source::Library, vec![file]).await;
    }
    pub fn loading(self) -> bool {
        self.loading.get()
    }
    pub fn is_empty(self) -> bool {
        self.items.with(Vec::is_empty)
    }
    pub fn snapshot(self) -> Vec<Arc<OutgoingAttachment>> {
        self.items
            .with(|items| items.iter().map(|i| i.attachment.clone()).collect())
    }
    pub fn clear(self) {
        self.items.set(Vec::new());
        self.error.set(String::new());
    }
    fn start(self, source: Source) {
        if self.loading() {
            return;
        }
        self.loading.set(true);
        self.owner.run(|| {
            spawn(async move {
                match source.pick().await {
                    Ok(files) => self.receive(source, files).await,
                    Err(message) => {
                        self.error.set(message);
                        self.loading.set(false);
                    }
                }
            })
        });
    }
    pub fn paste(self, event: &PasteEvent) {
        if self.loading() {
            return;
        }
        if let Some(file) = event.too_large.first() {
            self.error.set(format!(
                "This picture is {}. Choose one under {}.",
                byte_count(file.len),
                byte_count(attachment_limits().image_bytes)
            ));
            return;
        }
        if event.files.is_empty() {
            return;
        }
        let files = event
            .files
            .iter()
            .map(|f| PickedFile::new(f.name.clone(), f.mime.clone(), f.data.clone().into()))
            .collect();
        self.loading.set(true);
        self.owner.run(|| {
            spawn(async move {
                self.receive(Source::Paste, files).await;
            })
        });
    }
    async fn receive(self, source: Source, files: Vec<PickedFile>) {
        self.loading.set(true);
        self.error.set(String::new());
        let mut total = self.items.with(|i| i.iter().map(Item::size).sum::<u64>());
        let limit = attachment_limits().prompt_bytes;
        for file in files {
            let result = tokio::task::spawn_blocking(move || prepare(source, file))
                .await
                .unwrap_or_else(|_| Err("Couldn’t prepare the attachment.".into()));
            match result {
                Ok(item) => {
                    let size = total + item.size();
                    if size >= limit {
                        self.error.set(format!(
                            "This would be {}. Keep attachments under {}.",
                            byte_count(size),
                            byte_count(limit)
                        ));
                    } else {
                        self.items.update(|i| i.push(item));
                        total = size;
                    }
                }
                Err(message) => self.error.set(message),
            }
        }
        self.loading.set(false);
    }

    pub fn add(self, locked: impl Fn() -> bool + Copy + 'static) -> impl IntoElement {
        let choice = move |source, label: &'static str, src| {
            menu_item()
                .on_select(move || {
                    if !locked() {
                        self.start(source)
                    }
                })
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(10.))
                        .h(px(44.))
                        .child(image(src).size(px(18.)).tint_color(ink))
                        .child(text(label).text_size(BODY).text_color(ink)),
                )
        };
        menu()
            .presentation(nsh_base::MenuPresentation::Popover)
            .popup_style(|s| {
                s.bg(|| theme().secondary)
                    .border_1()
                    .border_color(|| theme().border)
                    .rounded(px(14.))
                    .p(px(4.))
                    .min_w(px(166.))
            })
            .trigger(
                button()
                    .test_id("attach")
                    .focusable(false)
                    .disabled(locked)
                    .accessibility_label("Add attachment")
                    .size(px(44.))
                    .items_center()
                    .justify_center()
                    .child(
                        image(asset!("icons/plus.svg"))
                            .size(px(20.))
                            .tint_color(quiet),
                    ),
            )
            .child(choice(
                Source::Library,
                "Photo Library",
                asset!("icons/image.svg"),
            ))
            .child(choice(Source::Camera, "Camera", asset!("icons/camera.svg")))
            .child(choice(Source::Files, "Files", asset!("icons/file.svg")))
    }

    pub fn warning(self) -> impl IntoElement {
        dynamic(move || {
            let error = self.error.get();
            (!error.is_empty()).then(|| {
                text(error)
                    .text_size(SMALL)
                    .text_color(|| theme().destructive)
                    .p(SIBLING)
            })
        })
    }
    pub fn strip(self, locked: impl Fn() -> bool + Copy + 'static) -> impl IntoElement {
        view().child(dynamic(move || {
            self.items.with(|items| {
                (!items.is_empty()).then(|| {
                    scroll().horizontal().h(px(68.)).child(
                        view().flex_row().gap(SIBLING).p(SIBLING).children(
                            items.iter().enumerate().map(|(i, item)| {
                                let preview = match item.attachment.as_ref() {
                                    OutgoingAttachment::Image { .. } => {
                                        image(item.preview.clone().unwrap())
                                            .size(px(56.))
                                            .rounded(px(10.))
                                            .into_element()
                                    }
                                    OutgoingAttachment::Resource {
                                        uri,
                                        text: contents,
                                    } => view()
                                        .w(px(124.))
                                        .h(px(56.))
                                        .justify_center()
                                        .px(SIBLING)
                                        .rounded(px(10.))
                                        .bg(|| theme().background)
                                        .child(
                                            text(uri.trim_start_matches("file:///").to_owned())
                                                .truncate()
                                                .text_color(ink)
                                                .text_size(SMALL),
                                        )
                                        .child(
                                            text(byte_count(contents.len() as u64))
                                                .text_size(SMALL)
                                                .text_color(quiet),
                                        )
                                        .into_element(),
                                };
                                button()
                                    .accessibility_label(format!("Remove attachment {}", i + 1))
                                    .disabled(move || locked() || self.loading())
                                    .on_press(move || {
                                        self.items.update(|items| {
                                            items.remove(i);
                                        });
                                        self.error.set(String::new());
                                    })
                                    .child(preview)
                                    .child(
                                        view()
                                            .absolute()
                                            .top(px(1.))
                                            .right(px(1.))
                                            .rounded(px(10.))
                                            .bg(|| theme().background)
                                            .size(px(18.))
                                            .items_center()
                                            .justify_center()
                                            .child(text("×").text_color(ink).text_size(SMALL)),
                                    )
                            }),
                        ),
                    )
                })
            })
        }))
    }
}
