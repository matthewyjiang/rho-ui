use crate::design::{BODY, SIBLING, SMALL, ink, quiet};
use crate::images::Attached;
use nsh_base::{button, menu, menu_item, theme};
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
pub(crate) mod upload;

#[derive(Clone)]
enum Item {
    Inline {
        attachment: Arc<OutgoingAttachment>,
        preview: Option<Attached>,
        selected_bytes: u64,
    },
    File(PickedFile),
}
impl Item {
    fn inline(&self) -> Option<&Arc<OutgoingAttachment>> {
        match self {
            Self::Inline { attachment, .. } => Some(attachment),
            Self::File(_) => None,
        }
    }
    fn selected_bytes(&self) -> u64 {
        match self {
            Self::File(f) => f.data.len() as u64,
            Self::Inline { selected_bytes, .. } => *selected_bytes,
        }
    }
    fn size(&self) -> u64 {
        match self.inline().map(AsRef::as_ref) {
            Some(OutgoingAttachment::Resource { text, .. }) => text.len() as u64,
            Some(OutgoingAttachment::Image { bytes, .. }) => {
                encoded_image_bytes(bytes.len() as u64)
            }
            None => 0,
        }
    }
}

fn over(size: u64, limit: u64) -> String {
    let limit = byte_count(limit);
    let requested = byte_count(size);
    if requested == limit {
        format!("{size} bytes · limit {limit}")
    } else {
        format!("{requested} · limit {limit}")
    }
}

fn unsupported_picture(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"\0\0\0\x0cjP  \r\n\x87\n") || bytes.starts_with(b"\xff\x4f\xff\x51") {
        return true;
    }
    let [a, b, c, d, b'f', b't', b'y', b'p', rest @ ..] = bytes else {
        return false;
    };
    let size = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
    let brands = rest.get(..size.saturating_sub(8)).unwrap_or(rest);
    brands.as_chunks::<4>().0.iter().any(|brand| {
        matches!(
            brand,
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" | b"avif" | b"avis"
        )
    })
}

fn prepare(source: Source, file: &PickedFile) -> Result<Item, String> {
    use ::image::ImageFormat::{Gif, Jpeg, Png, WebP};

    let limits = attachment_limits();
    if file.status != PickedStatus::Read {
        return Err(over(
            file.len,
            if matches!(source, Source::Files) {
                pick::FILE_BYTES
            } else {
                limits.image_bytes
            },
        ));
    }
    let selected_bytes = if matches!(source, Source::Files) {
        file.data.len() as u64
    } else {
        0
    };
    let format = ::image::guess_format(&file.data).ok();
    if matches!(source, Source::Files)
        && !file.mime.starts_with("image/")
        && !matches!(format, Some(Gif | Jpeg | Png | WebP))
    {
        if unsupported_picture(&file.data) {
            return Err("unsupported picture".into());
        }
        let Some(text) = std::str::from_utf8(&file.data)
            .ok()
            .filter(|s| !s.contains('\0') && s.len() as u64 <= limits.resource_text_bytes)
        else {
            if format.is_some() {
                return Err("unsupported picture".into());
            }
            return Ok(Item::File(file.clone()));
        };
        let name = &file.name;
        if name.is_empty() || name.contains(char::is_control) {
            return Err("rename this file".into());
        }
        if name.contains(['?', '#']) {
            return Ok(Item::File(file.clone()));
        }
        return Ok(Item::Inline {
            attachment: Arc::new(OutgoingAttachment::Resource {
                uri: format!("file:///{name}"),
                text: text.into(),
            }),
            selected_bytes,
            preview: None,
        });
    }
    let (attachment, preview) = photo::normalize(&file.data)?;
    Ok(Item::Inline {
        attachment: Arc::new(attachment),
        selected_bytes,
        preview: Some(preview),
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Attachments {
    pub missing: Signal<bool>,
    changed: Stored<Box<dyn Fn()>>,
    items: Signal<Vec<Item>>,
    loading: Signal<bool>,
    errors: Signal<Vec<(String, String)>>,
    owner: Owner,
    transfer: Signal<upload::State>,
}
impl Attachments {
    pub fn new() -> Self {
        Self {
            missing: signal(false),
            changed: stored(Box::new(|| {}) as Box<dyn Fn()>),
            items: signal_with(Vec::new(), SignalEquals::Never),
            loading: signal(false),
            errors: signal(Vec::new()),
            owner: Owner::current(),
            transfer: signal_with(upload::State::Idle, SignalEquals::Never),
        }
    }
    pub fn on_change(self, missing: bool, save: impl Fn() + 'static) {
        self.missing.set(missing);
        self.changed.with(|f| *f = Box::new(save));
    }
    fn edited(self) {
        self.missing.set(false);
        self.changed.with(|save| save());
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
            .with(|items| items.iter().filter_map(Item::inline).cloned().collect())
    }
    /// The messages about to hold these pictures show them as they are here.
    pub(crate) fn keep_pictures(self) {
        self.items.with(|items| {
            for item in items {
                if let Item::Inline {
                    preview: Some(picture),
                    ..
                } = item
                {
                    picture.keep();
                }
            }
        });
    }
    pub fn clear(self) {
        self.missing.set(false);
        self.transfer.set(upload::State::Idle);
        self.items.set(Vec::new());
        self.errors.set(Vec::new());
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
                        self.errors.set(vec![("Camera".into(), message)]);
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
        if event.files.is_empty() && event.too_large.is_empty() {
            return;
        }
        let files = event
            .files
            .iter()
            .map(|f| PickedFile::new(f.name.clone(), f.mime.clone(), f.data.clone().into()))
            .chain(
                event
                    .too_large
                    .iter()
                    .map(|f| PickedFile::too_large(&f.name, &f.mime, f.len)),
            )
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
        self.errors.set(Vec::new());
        let mut total = self.items.with(|i| i.iter().map(Item::size).sum::<u64>());
        // NSH delivers a whole batch in memory. Repeated picks share that same budget.
        let mut selected_bytes = self
            .items
            .with(|items| items.iter().map(Item::selected_bytes).sum::<u64>());
        let limit = attachment_limits().prompt_bytes;
        for mut file in files {
            file.name = file
                .name
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_owned();
            let name = if file.name.is_empty() || file.name.contains(char::is_control) {
                "File".to_owned()
            } else {
                file.name.clone()
            };
            let result = tokio::task::spawn_blocking(move || {
                #[cfg(target_os = "ios")]
                let file = if matches!(source, Source::Library) && file.status == PickedStatus::Read
                {
                    photo::library(file, nsh_platform_ios::prepare_image)?
                } else {
                    file
                };
                prepare(source, &file)
            })
            .await
            .unwrap_or_else(|_| Err("couldn’t read file".into()));
            match result {
                Ok(item) if selected_bytes + item.selected_bytes() > pick::BUDGET => {
                    self.errors.update(|errors| {
                        errors.push((
                            name,
                            over(selected_bytes + item.selected_bytes(), pick::BUDGET),
                        ))
                    })
                }
                Ok(item) if total + item.size() < limit => {
                    selected_bytes += item.selected_bytes();
                    total += item.size();
                    self.items.update(|i| i.push(item));
                    self.edited();
                }
                refused => {
                    let reason = match refused {
                        Ok(item) => over(total + item.size(), limit),
                        Err(message) => message,
                    };
                    self.errors.update(|errors| errors.push((name, reason)));
                }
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
                        .px(px(10.))
                        .gap(px(10.))
                        .h(px(44.))
                        .child(image(src).size(px(18.)).tint_color(ink))
                        .child(text(label).text_size(BODY).text_color(ink)),
                )
        };
        let rule = || view().h(px(1.)).bg(|| theme().border);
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
            .child(rule())
            .child(choice(Source::Camera, "Camera", asset!("icons/camera.svg")))
            .child(rule())
            .child(choice(Source::Files, "Files", asset!("icons/file.svg")))
    }

    pub fn warning(self) -> impl IntoElement {
        dynamic(move || {
            let errors = self.errors.get();
            let red = || theme().destructive;
            (!errors.is_empty()).then(|| {
                view()
                    .pb(SIBLING)
                    .gap(SIBLING)
                    .children(errors.into_iter().map(|(name, reason)| {
                        view()
                            .flex_row()
                            .items_center()
                            .child(
                                image(asset!("icons/circle-x.svg"))
                                    .size(px(14.))
                                    .tint_color(red)
                                    .mr(SIBLING),
                            )
                            .child(
                                text(name)
                                    .flex_shrink(1.)
                                    .number_of_lines(1)
                                    .text_overflow(nsh_core::EllipsizeMode::Middle)
                                    .text_size(SMALL)
                                    .text_color(red),
                            )
                            .child(
                                text(format!(": {reason}"))
                                    .number_of_lines(1)
                                    .text_size(SMALL)
                                    .text_color(red),
                            )
                    }))
            })
        })
    }

    fn tile(
        self,
        preview: AnyElement,
        i: usize,
        locked: impl Fn() -> bool + Copy + 'static,
    ) -> impl IntoElement {
        view().test_id("attachment").child(preview).child(when(
            move || !locked(),
            move || {
                button()
                    .absolute()
                    .top(px(0.))
                    .right(px(0.))
                    .size(px(44.))
                    .focusable(false)
                    .accessibility_label(format!("Remove attachment {}", i + 1))
                    .disabled(move || self.loading())
                    .on_press(move || {
                        self.items.update(|items| {
                            items.remove(i);
                        });
                        self.edited();
                        self.errors.set(Vec::new());
                    })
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
            },
        ))
    }

    pub fn strip(self, locked: impl Fn() -> bool + Copy + 'static) -> impl IntoElement {
        view().child(dynamic(move || {
            self.items.with(|items| {
                (!items.is_empty()).then(|| {
                    scroll().horizontal().h(px(56.)).child(
                        view().flex_row().gap(SIBLING).px(SIBLING).children(
                            items.iter().enumerate().map(|(i, item)| {
                                let preview = match item {
                                    Item::Inline {
                                        preview: Some(picture),
                                        ..
                                    } => image(picture.src())
                                        .size(px(56.))
                                        .rounded(px(10.))
                                        .into_element(),
                                    Item::Inline { attachment, .. } => {
                                        let OutgoingAttachment::Resource { uri, text } =
                                            attachment.as_ref()
                                        else {
                                            unreachable!()
                                        };
                                        self.chip(
                                            i,
                                            uri.trim_start_matches("file:///"),
                                            text.len() as u64,
                                        )
                                    }
                                    Item::File(file) => {
                                        self.chip(i, &file.name, file.data.len() as u64)
                                    }
                                };
                                self.tile(preview, i, locked)
                            }),
                        ),
                    )
                })
            })
        }))
    }
}
