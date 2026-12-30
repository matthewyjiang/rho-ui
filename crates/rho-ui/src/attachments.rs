//! Attachments as the composer and the transcript draw them, as GPUI Kit
//! attachment cards: a file as a chip with an icon for its kind, and an
//! image as a square tile as tall as a chip, or in the transcript, larger
//! and in its own proportions. Also reads what the user attaches,
//! from the clipboard or from disk.

use std::{ffi::OsStr, io::Cursor, path::Path, sync::Arc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::attachment::{
    Attachment as Card, AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentTitle,
};
use gpui_kit::component::Icon;
use gpui_kit::{rems, App, Axis, ParentElement as _, SharedString, Styled as _};
use image::ImageDecoder as _;
use rho_ui_core::{Attachment, Image, ImageFormat};

use rho_ui_core::{mebibytes, SelectedFile, MAX_ATTACHED_TEXT_CHARS};

use crate::decoded;

/// A file to attach that hasn't been read yet: its path, or in a browser,
/// which gives a page none, the file itself.
#[cfg(not(target_family = "wasm"))]
pub(crate) type Picked = std::path::PathBuf;
#[cfg(target_family = "wasm")]
pub(crate) type Picked = SelectedFile;

/// The name of `picked`, for a message about it.
pub(crate) fn picked_name(picked: &Picked) -> String {
    #[cfg(not(target_family = "wasm"))]
    let name = picked.file_name().unwrap_or(picked.as_os_str());
    #[cfg(target_family = "wasm")]
    let name = OsStr::new(picked.name());
    name.to_string_lossy().into_owned()
}

/// Whether this is the web page: the browser gives it files without their
/// paths, and decodes WebP images for it.
pub(crate) const IN_PAGE: bool = cfg!(target_family = "wasm");

/// The most one image may take decoded in a browser, where the page ends
/// for good at 4 GiB and GPUI keeps every frame of a GIF: four times a
/// still's at full resolution, and room for a message of several.
const PAGE_DECODED: u64 = 256 << 20;

/// Whether `bytes`, an image of `width` × `height` px, passes
/// [`PAGE_DECODED`]. Decodes a GIF's frames up to that, one at a time.
fn past_page_memory(bytes: &[u8], width: u32, height: u32) -> bool {
    if decoded::large(width, height) {
        return false;
    }
    let most = PAGE_DECODED / (u64::from(width) * u64::from(height) * 4);
    crate::pictures::frames(bytes, (width, height), most + 1) > most
}

/// The narrowest and widest a tile gets, as width over height: a phone's
/// 9:19.5 screenshot (0.46) and a 32:9 ultrawide one (3.56) both show
/// whole, and a thinner image is cropped to fit.
const ASPECT_RANGE: (f64, f64) = (0.25, 4.);

/// An attachment ready to draw.
#[derive(Clone, Debug)]
pub(crate) enum Preview {
    Image(ImagePreview),
    File {
        name: SharedString,
        /// How it goes: as text, and how long, or by its path.
        detail: SharedString,
        /// Its tooltip: where it is, or why an image shows as a chip.
        tooltip: SharedString,
        /// What kind of file it is, by its name.
        icon: Lucide,
        /// The image it stands for, as one too large to preview.
        image: Option<Image>,
    },
}

/// A pathless resource can label a chip without supplying a filename for upload.
pub(crate) fn file_label(file: &rho_ui_core::AttachedFile) -> SharedString {
    let name = file.name();
    if !name.is_empty() {
        return name.to_owned().into();
    }
    let uri = file.uri().split(['?', '#']).next().unwrap_or_default();
    let Ok(url) = url::Url::parse(uri) else {
        return "File".into();
    };
    if uri.contains(char::is_control) || uri.contains('\\') || url.scheme() == "file" {
        return "File".into();
    }
    if url.cannot_be_a_base()
        && !url.path().is_empty()
        && url
            .path()
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
    {
        return uri.to_owned().into();
    }
    if let Some(host) = url.host_str().filter(|_| matches!(url.path(), "" | "/")) {
        return host.to_owned().into();
    }
    "File".into()
}

impl Preview {
    /// The preview of `attachment`; `None` for an image whose header
    /// doesn't read as its format.
    pub(crate) fn new(attachment: &Attachment) -> Option<Self> {
        match attachment {
            Attachment::Image(image) => Self::of_image(image),
            Attachment::File(file) => {
                let name = file_label(file);
                Some(Self::File {
                    detail: match file.text() {
                        Some(text) => match text.lines().count() {
                            0 | 1 => "1 line".into(),
                            lines => format!("{lines} lines").into(),
                        },
                        None => "Sent by path".into(),
                    },
                    tooltip: if file.name().is_empty() || file.uri().contains(['?', '#', '@']) {
                        name.clone()
                    } else {
                        file.place().into()
                    },
                    icon: file_icon(&name),
                    name,
                    image: None,
                })
            }
        }
    }

    /// The preview of `image`: a tile, or for one too large to decode
    /// safely, or in a browser, with more frames than fit
    /// [`PAGE_DECODED`], a chip saying it is too large to preview; for a GIF
    /// none of whose frames decode, a chip saying it can't be. `None` when
    /// its header doesn't read as its format.
    pub(crate) fn of_image(image: &Image) -> Option<Self> {
        let (width, height) = dimensions(image.format(), image.bytes())?;
        let most = if let Err(why) = decoded::check_size(image.bytes(), width, height) {
            why
        } else if !decoded::draws(image.bytes()) {
            return Some(Self::unreadable(Some(image.clone())));
        } else if IN_PAGE && past_page_memory(image.bytes(), width, height) {
            format!("{} of frames", mebibytes(PAGE_DECODED))
        } else {
            return Some(Self::Image(ImagePreview::new(image, width, height)));
        };
        let format = image.format().name();
        Some(Self::File {
            name: "Too large to preview".into(),
            detail: format!("{format} image, {width} × {height} px (max {most})").into(),
            tooltip: format!("Rho UI previews images up to {most}; this one is sent all the same.")
                .into(),
            icon: Lucide::FileImage,
            image: Some(image.clone()),
        })
    }

    /// The preview of an image that doesn't read as its format: `image`,
    /// where the chip has to know it again.
    pub(crate) fn unreadable(image: Option<Image>) -> Self {
        Self::File {
            name: "Image".into(),
            detail: "Can’t be previewed".into(),
            tooltip: "Can’t be previewed".into(),
            icon: Lucide::FileImage,
            image,
        }
    }

    /// Says why a file goes by its path, `why`, where it would only say
    /// that it does.
    pub(crate) fn linked_because(mut self, why: &str) -> Self {
        if let Self::File { detail, .. } = &mut self {
            *detail = format!("By path: {why}").into();
        }
        self
    }

    /// Says it holds only the first `bytes` of the text it stood for, as a
    /// resource cut to fit does.
    pub(crate) fn cut(mut self, bytes: usize) -> Self {
        if let Self::File { detail, .. } = &mut self {
            *detail = format!("{detail}, cut to {} KiB", bytes >> 10).into();
        }
        self
    }

    /// What it is, for screen readers, such as "PNG image, 1920 × 1080".
    pub(crate) fn label(&self) -> SharedString {
        match self {
            Self::Image(image) => image.label.clone(),
            Self::File { name, detail, .. } => format!("{name}, {detail}").into(),
        }
    }

    /// As a Kit attachment card in Kit's own geometry: an image as a
    /// square tile as tall as a file chip, cropped to fill it, and a file as
    /// a chip whose tooltip says where it is, or for an image too large to
    /// preview, why. Give a row of them one size, and it lines up.
    pub(crate) fn card(&self) -> Card {
        self.card_with_target(None)
    }

    pub(crate) fn card_with_target(&self, target: Option<&SharedString>) -> Card {
        match self {
            Self::Image(image) => Card::new().axis(Axis::Vertical).media(image.media()),
            Self::File {
                name,
                detail,
                tooltip,
                icon,
                image: _,
            } => Card::new()
                .tooltip(tooltip.clone())
                .media(AttachmentMedia::new().child(Icon::new(*icon)))
                .content(
                    AttachmentContent::new()
                        .title(AttachmentTitle::new(name.clone()))
                        .description(AttachmentDescription::new(target.map_or_else(
                            || detail.clone(),
                            |machine| format!("Uploads to {machine}").into(),
                        ))),
                ),
        }
    }

    /// The image, if this is one.
    pub(crate) fn image(&self) -> Option<&ImagePreview> {
        match self {
            Self::Image(image) => Some(image),
            Self::File { .. } => None,
        }
    }

    /// Whether it was made from `image`. Cheap when it was: clones of an
    /// image share its bytes, which compare by address first.
    pub(crate) fn shows(&self, image: &Image) -> bool {
        let source = match self {
            Self::Image(preview) => &preview.source,
            Self::File { image, .. } => image,
        };
        source.as_ref() == Some(image)
    }

    /// Frees what GPUI decoded of an image, once nothing draws it.
    pub(crate) fn release(&self, cx: &mut App) {
        if let Self::Image(image) = self {
            decoded::release(&image.image, cx);
        }
    }
}

/// An image ready to draw: a GPUI image of its bytes, its size, and its
/// proportions for a tile.
#[derive(Clone, Debug)]
pub(crate) struct ImagePreview {
    /// The image it was made from, sharing its bytes, to tell whether it
    /// still shows the same one; see [`Preview::shows`]. `None` for a file's
    /// picture, whose bytes it doesn't keep twice.
    source: Option<Image>,
    image: Arc<gpui_kit::Image>,
    /// Its size in pixels, neither of them zero.
    width: u32,
    height: u32,
    /// Width over height, within [`ASPECT_RANGE`].
    aspect: f32,
    /// What it is, such as "PNG image, 1920 × 1080".
    label: SharedString,
    /// What the file it was read from is called, if it was from one.
    name: Option<SharedString>,
}

impl ImagePreview {
    /// The preview of `image`, `width` × `height` px as its header says.
    /// Copies its bytes, which GPUI then hashes, so callers build one once.
    fn new(image: &Image, width: u32, height: u32) -> Self {
        Self {
            source: Some(image.clone()),
            ..Self::drawn(image.format(), image.bytes().to_vec(), width, height)
        }
    }

    /// The preview of `bytes`, an image of `format` `width` × `height` px
    /// as its header says.
    fn drawn(format: ImageFormat, bytes: Vec<u8>, width: u32, height: u32) -> Self {
        let aspect = (f64::from(width) / f64::from(height)).clamp(ASPECT_RANGE.0, ASPECT_RANGE.1);
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a ratio within ASPECT_RANGE fits f32 with room to spare"
        )]
        let aspect = aspect as f32;
        Self {
            source: None,
            image: Arc::new(gpui_kit::Image::from_bytes(gpui_format(format), bytes)),
            width,
            height,
            aspect,
            label: format!("{} image, {width} × {height}", format.name()).into(),
            name: None,
        }
    }

    /// The preview of a file's `bytes`, read as the image they are.
    ///
    /// # Errors
    ///
    /// Says why when they aren't an image rho shows, or would take too much memory.
    pub(crate) fn from_file(bytes: Vec<u8>) -> Result<Self, String> {
        let format = match sniff(&bytes) {
            Sniffed::Image(format) => format,
            Sniffed::OtherImage(mime_type) => {
                return Err(format!(
                    "Rho UI shows PNG, JPEG, GIF and WebP images, and this is {mime_type}."
                ))
            }
            Sniffed::NotImage => return Err("It isn't an image.".to_owned()),
        };
        let (width, height) = dimensions(format, &bytes)
            .ok_or_else(|| format!("Its {} data doesn't read.", format.name()))?;
        decoded::check_size(&bytes, width, height)
            .map_err(|why| format!("It's {width} × {height} px. Rho UI can decode up to {why}."))?;
        if !decoded::draws(&bytes) {
            return Err(format!("Its {} data doesn't decode.", format.name()));
        }
        Ok(Self::drawn(format, bytes, width, height))
    }

    /// [`Self::from_file`], of a picture a forge's page shows: no WebP.
    pub(crate) fn from_forge(bytes: Vec<u8>) -> Result<Self, String> {
        if matches!(sniff(&bytes), Sniffed::Image(ImageFormat::Webp)) {
            return Err("Rho UI doesn't show WebP images here.".to_owned());
        }
        Self::from_file(bytes)
    }

    /// The preview, of a file called `name`.
    pub(crate) fn named(self, name: &str) -> Self {
        Self {
            name: Some(name.to_owned().into()),
            ..self
        }
    }

    /// What to save it as: what its file is called, ending as an image of
    /// its kind does unless it ends as one already.
    pub(crate) fn file_name(&self) -> String {
        let name = self
            .name
            .as_deref()
            .and_then(|path| path.rsplit('/').next())
            .filter(|name| !name.is_empty())
            .unwrap_or("image");
        let extension = match self.image.format() {
            gpui_kit::ImageFormat::Jpeg => "jpg",
            gpui_kit::ImageFormat::Gif => "gif",
            gpui_kit::ImageFormat::Webp => "webp",
            _ => "png",
        };
        let ends = |known: &&str| {
            Path::new(name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case(known))
        };
        if ["png", "jpg", "jpeg", "gif", "webp"].iter().any(ends) {
            name.to_owned()
        } else {
            format!("{name}.{extension}")
        }
    }

    /// The image, for GPUI to draw.
    pub(crate) fn image(&self) -> Arc<gpui_kit::Image> {
        Arc::clone(&self.image)
    }

    /// Its width and height in pixels.
    pub(crate) fn pixels(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// What it is, such as "PNG image, 1920 × 1080".
    pub(crate) fn label(&self) -> SharedString {
        self.label.clone()
    }

    /// The image as a Kit image tile `height` rems tall and as wide as its
    /// proportions make it.
    pub(crate) fn tile(&self, height: f32) -> Card {
        Card::new()
            .axis(Axis::Vertical)
            .w(rems(height * self.aspect))
            .h(rems(height))
            .media(self.media().size_full())
    }

    /// The image in a card, or that it doesn't decode.
    fn media(&self) -> AttachmentMedia {
        AttachmentMedia::new()
            .src(decoded::source(&self.image))
            .overlay(decoded::or_broken(&self.image))
    }
}

/// The icon for a file named `name`, by its extension. Only the icon
/// rests on this guess: what the file holds decides how it is sent. Each
/// icon but `File` and `FileText` ships in `ExtraIcons`.
pub(crate) fn file_icon(name: &str) -> Lucide {
    let extension = Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "c" | "cc" | "cpp" | "cs" | "css" | "go" | "h" | "hpp" | "html" | "java" | "js" | "jsx"
        | "kt" | "lua" | "php" | "py" | "rb" | "rs" | "sh" | "sql" | "swift" | "ts" | "tsx"
        | "zig" => Lucide::FileCode,
        "json" | "jsonl" | "ron" | "toml" | "xml" | "yaml" | "yml" => Lucide::FileBraces,
        "csv" | "ods" | "tsv" | "xls" | "xlsx" => Lucide::FileSpreadsheet,
        "7z" | "bz2" | "gz" | "rar" | "tar" | "tgz" | "xz" | "zip" | "zst" => Lucide::FileArchive,
        "avif" | "bmp" | "gif" | "heic" | "ico" | "jpeg" | "jpg" | "png" | "svg" | "tif"
        | "tiff" | "webp" => Lucide::FileImage,
        "doc" | "docx" | "log" | "md" | "odt" | "org" | "pdf" | "rst" | "rtf" | "tex" | "txt" => {
            Lucide::FileText
        }
        _ => Lucide::File,
    }
}

/// The width and height in pixels of `bytes`, an image of `format`, as its
/// header says; `None` when the header doesn't read as that format, or
/// gives it no pixels.
fn dimensions(format: ImageFormat, bytes: &[u8]) -> Option<(u32, u32)> {
    let (width, height) = if IN_PAGE && format == ImageFormat::Webp {
        webp_dimensions(bytes)?
    } else {
        let reader = image::ImageReader::with_format(Cursor::new(bytes), decoder(format));
        let mut decoder = reader.into_decoder().ok()?;
        let (width, height) = decoder.dimensions();
        if decoded::large(width, height)
            && decoder
                .orientation()
                .is_ok_and(|orientation| orientation.to_exif() >= 5)
        {
            (height, width)
        } else {
            (width, height)
        }
    };
    (width > 0 && height > 0).then_some((width, height))
}

/// The width and height of `bytes`, as its first chunk says, if they are a
/// WebP. A page leaves the rest of the file to the browser.
pub(crate) fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !matches!(sniff(bytes), Sniffed::Image(ImageFormat::Webp)) {
        return None;
    }
    let number = |at: usize| {
        let bytes = bytes.get(at..)?.first_chunk()?;
        Some(u32::from_le_bytes(*bytes))
    };
    match bytes.get(12..16)? {
        b"VP8 " => number(26).map(|sides| (sides & 0x3fff, sides >> 16 & 0x3fff)),
        b"VP8L" => number(21).map(|sides| ((sides & 0x3fff) + 1, (sides >> 14 & 0x3fff) + 1)),
        b"VP8X" => Some((
            (number(24)? & 0xff_ffff) + 1,
            // Its last three bytes, as nothing may follow them.
            (number(26)? >> 8) + 1,
        )),
        _ => None,
    }
}

/// What a file's first bytes say it is.
enum Sniffed {
    /// An image rho takes.
    Image(ImageFormat),
    /// An image of another kind, by its MIME type.
    OtherImage(&'static str),
    NotImage,
}

fn sniff(bytes: &[u8]) -> Sniffed {
    match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => Sniffed::Image(ImageFormat::Png),
        Ok(image::ImageFormat::Jpeg) => Sniffed::Image(ImageFormat::Jpeg),
        Ok(image::ImageFormat::Gif) => Sniffed::Image(ImageFormat::Gif),
        Ok(image::ImageFormat::WebP) => Sniffed::Image(ImageFormat::Webp),
        Ok(other) => Sniffed::OtherImage(other.to_mime_type()),
        Err(_) => Sniffed::NotImage,
    }
}

/// The image a clipboard entry holds, in the format its bytes are, which
/// may not be the one the copying app named. A BMP goes as a PNG of its
/// pixels: GPUI's Windows clipboard gives a copy offered only as a bitmap
/// (`CF_DIB`) as one, and rho takes no BMP.
///
/// # Errors
///
/// Says why when the bytes are not an image rho takes.
pub(crate) fn from_clipboard(image: &gpui_kit::Image) -> Result<Image, String> {
    if image::guess_format(&image.bytes).is_ok_and(|format| format == image::ImageFormat::Bmp) {
        return bmp_as_png(&image.bytes);
    }
    match sniff(&image.bytes) {
        Sniffed::Image(format) => Ok(Image::new(format, image.bytes.as_slice())),
        Sniffed::OtherImage(mime_type) => Err(format!(
            "Rho takes PNG, JPEG, GIF and WebP images, and this is {mime_type}"
        )),
        Sniffed::NotImage => Err("the clipboard's image data isn't an image".to_owned()),
    }
}

/// `bmp` re-encoded as a PNG. A 32-bit bitmap's fourth byte, which
/// screenshots leave 0, is read as padding, so the PNG is opaque.
fn bmp_as_png(bmp: &[u8]) -> Result<Image, String> {
    let pixels = image::load_from_memory_with_format(bmp, image::ImageFormat::Bmp)
        .map_err(|_| "its BMP data doesn't read".to_owned())?;
    let mut png = Vec::new();
    pixels
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|error| format!("it didn't convert to PNG: {error}"))?;
    Ok(Image::new(ImageFormat::Png, png))
}

/// A file read to attach: the attachment, and for a file that goes by its
/// path only because of a limit or a fault, why, so the user can see it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReadFile {
    pub(crate) attachment: Attachment,
    /// The limit it passed, and by how much, such as "250000 characters,
    /// over the 200000 sent whole". `None` for a file sent whole, or one
    /// that goes by its path because it isn't text.
    pub(crate) why_linked: Option<String>,
}

impl ReadFile {
    fn whole(attachment: Attachment) -> Self {
        Self {
            attachment,
            why_linked: None,
        }
    }

    fn linked(file: SelectedFile, why: Option<String>) -> Self {
        Self {
            attachment: Attachment::File(file.linked()),
            why_linked: why,
        }
    }
}

/// The file at `path` as an attachment: an image rho takes as an image, a
/// text file of at most [`MAX_ATTACHED_TEXT_CHARS`] whole, and any other
/// file, or one too large to send, as a link to it, saying why when a
/// limit or a fault made it one. Blocking: run it off the UI thread.
///
/// # Errors
///
/// Says why when `path` isn't a file that can be read.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn read(path: &Path) -> Result<ReadFile, String> {
    if path.is_symlink() {
        // Preserve the local spelling for symlinks, but never make a
        // resolved target into an upload source.
        let original = std::path::absolute(path).map_err(|error| error.to_string())?;
        if original.to_string_lossy().contains(['\n', '\r']) {
            return Err("its path has a line break in it".into());
        }
        let resolved =
            rho_ui_core::platform::canonicalize(&original).map_err(|error| error.to_string())?;
        let mut read = classify(&resolved)?;
        if let Attachment::File(file) = &mut read.attachment {
            *file = match file.text() {
                Some(text) => rho_ui_core::AttachedFile::with_text(&original, text),
                None => rho_ui_core::AttachedFile::linked(&original),
            };
        }
        return Ok(read);
    }
    classify(path)
}

#[cfg(not(target_family = "wasm"))]
fn classify(path: &Path) -> Result<ReadFile, String> {
    let mut file = SelectedFile::read(path).map_err(|error| error.to_string())?;
    let bytes = file.take_bytes();
    Ok(sort(file, bytes))
}

/// The file given to the page as an attachment, as on the desktop.
///
/// # Errors
///
/// Says why when the browser can't read it.
#[cfg(target_family = "wasm")]
pub(crate) async fn read(file: SelectedFile) -> Result<ReadFile, String> {
    let bytes = file.read().await.map_err(|error| error.to_string())?;
    Ok(sort(file, bytes))
}

/// `file` as what its `bytes` make it; `None` for one too large to hold.
fn sort(file: SelectedFile, bytes: Option<Vec<u8>>) -> ReadFile {
    let Some(bytes) = bytes else {
        let why = format!(
            "{}, over the {} a message carries",
            mebibytes(file.size()),
            mebibytes(SelectedFile::INLINE_BYTES)
        );
        return ReadFile::linked(file, Some(why));
    };
    if let Sniffed::Image(format) = sniff(&bytes) {
        if dimensions(format, &bytes).is_some() {
            return ReadFile::whole(Attachment::Image(Image::new(format, bytes)));
        }
        let why = format!("its {} data doesn't read", format.name());
        return ReadFile::linked(file, Some(why));
    }
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => {
            let chars = text.chars().count();
            if chars <= MAX_ATTACHED_TEXT_CHARS {
                let file = file.with_text(text);
                return ReadFile::whole(Attachment::File(file));
            }
            let why = format!("{chars} characters, over the {MAX_ATTACHED_TEXT_CHARS} sent whole");
            ReadFile::linked(file, Some(why))
        }
        _ => ReadFile::linked(file, None),
    }
}

fn decoder(format: ImageFormat) -> image::ImageFormat {
    match format {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Gif => image::ImageFormat::Gif,
        ImageFormat::Webp => image::ImageFormat::WebP,
    }
}

fn gpui_format(format: ImageFormat) -> gpui_kit::ImageFormat {
    match format {
        ImageFormat::Png => gpui_kit::ImageFormat::Png,
        ImageFormat::Jpeg => gpui_kit::ImageFormat::Jpeg,
        ImageFormat::Gif => gpui_kit::ImageFormat::Gif,
        ImageFormat::Webp => gpui_kit::ImageFormat::Webp,
    }
}

/// A `width` × `height` PNG of one colour, encoded for real.
#[cfg(test)]
pub(crate) fn png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::RgbaImage::from_pixel(width, height, image::Rgba(rgba))
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("encode a PNG");
    bytes
}

/// A 4 × 4 GIF of `frames` frames, encoded for real.
#[cfg(test)]
pub(crate) fn gif(frames: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::codecs::gif::GifEncoder::new(&mut bytes)
        .encode_frames((0..frames).map(|_| image::Frame::new(image::RgbaImage::new(4, 4))))
        .expect("encode a GIF");
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn png(width: u32, height: u32) -> Vec<u8> {
        super::png(width, height, [0, 0, 0, 255])
    }

    /// A WebP's size is read from each kind of first chunk, and from none cut
    /// short: a page reads it this way, and the desktop app by its decoder.
    #[test]
    fn a_webp_says_its_size_in_its_first_chunk() {
        let webp = |chunk: &[u8]| [b"RIFF\0\0\0\0WEBP", chunk].concat();
        let mut lossless = Cursor::new(Vec::new());
        image::RgbaImage::new(300, 5)
            .write_to(&mut lossless, image::ImageFormat::WebP)
            .unwrap();
        for bytes in [
            webp(b"VP8 \x0a\0\0\0\x10\0\0\x9d\x01\x2a\x2c\x01\x05\0"),
            webp(b"VP8X\x0a\0\0\0\0\0\0\0\x2b\x01\0\x04\0\0"),
            lossless.into_inner(),
        ] {
            assert_eq!(webp_dimensions(&bytes), Some((300, 5)), "{bytes:?}");
            assert_eq!(webp_dimensions(&bytes[..24]), None, "{bytes:?}");
        }
        let mislabelled = b"\xff\xd8\xff\xfe\0\x20\0\0\0\0\0\0VP8X\x0a\0\0\0\0\0\0\0\0\0\0\0\0\0";
        assert_eq!(webp_dimensions(mislabelled), None);
    }

    /// A resource without a path still needs a readable chip, not its credentials.
    #[test]
    fn pathless_resource_chips() {
        for (uri, want) in [
            ("docs://guide", "guide"),
            ("docs:%2Fhome%2Fprivate.txt", "File"),
            ("docs:notes", "docs:notes"),
            ("https://host", "host"),
            ("docs:notes?private#section", "docs:notes"),
            ("https://user:secret@host?token=x#section", "host"),
            ("file:///private?folder/notes", "File"),
        ] {
            let file = rho_ui_core::AttachedFile::resource(uri.to_owned(), "text");
            let Some(Preview::File { name, tooltip, .. }) = Preview::new(&Attachment::File(file))
            else {
                panic!("expected file chip");
            };
            assert_eq!(name.as_ref(), want, "{uri}");
            assert_eq!(tooltip, name);
        }
    }

    fn image_preview(attachment: &Attachment) -> ImagePreview {
        match Preview::new(attachment) {
            Some(Preview::Image(preview)) => preview,
            other => panic!("an image preview: {other:?}"),
        }
    }

    #[test]
    fn a_pasted_image_is_read_by_its_bytes_not_its_label() {
        let pasted = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Jpeg, png(4, 2));
        let image = from_clipboard(&pasted).expect("a PNG is taken");
        assert_eq!(image.format(), ImageFormat::Png);
    }

    /// A picture is saved as the kind of image it is, whatever the agent
    /// called its file.
    #[test]
    fn a_picture_is_saved_as_an_image() {
        let picture = ImagePreview::from_file(png(4, 2)).unwrap();
        assert_eq!(picture.file_name(), "image.png");
        let cases = [
            ("out/plot one.PNG", "plot one.PNG"),
            ("evil.exe", "evil.exe.png"),
            ("out/", "image.png"),
        ];
        for (path, want) in cases {
            assert_eq!(picture.clone().named(path).file_name(), want, "{path}");
        }
    }

    #[test]
    fn a_thin_image_is_cropped_to_the_aspect_range() {
        let image = Attachment::Image(Image::new(ImageFormat::Png, png(100, 1)));
        let preview = image_preview(&image);
        assert!((preview.aspect - 4.).abs() < f32::EPSILON, "{preview:?}");
    }

    /// A panorama still opens at its original size from an attachment or file.
    #[test]
    fn a_panorama_keeps_its_pixels() {
        let bytes = png(9000, 10);
        let image = Attachment::Image(Image::new(ImageFormat::Png, bytes.clone()));
        assert_eq!(image_preview(&image).pixels(), (9000, 10));
        assert_eq!(
            ImagePreview::from_forge(bytes)
                .expect("a PR panorama")
                .pixels(),
            (9000, 10)
        );
    }

    /// A GIF cut short in its first frame says it can't be shown, rather
    /// than drawing nothing: attached, and as a file.
    #[test]
    fn a_gif_without_a_whole_frame_says_so() {
        let mut bytes = gif(1);
        bytes.truncate(bytes.len() - 4);
        let image = Attachment::Image(Image::new(ImageFormat::Gif, bytes.as_slice()));
        assert!(
            matches!(Preview::new(&image), Some(Preview::File { .. })),
            "a chip"
        );
        assert_eq!(
            ImagePreview::from_file(bytes).err().as_deref(),
            Some("Its GIF data doesn't decode.")
        );
    }

    /// Binary files and text too long to send go by their path, the long
    /// text saying why, and a directory is refused. The UI tests own images and short text.
    #[test]
    fn a_file_is_read_as_what_it_is() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            fs::write(&path, bytes).expect("write a test file");
            path
        };
        let binary = write("tool.bin", b"\x7fELF\0\0\0");
        let long = write(
            "big.log",
            "x".repeat(MAX_ATTACHED_TEXT_CHARS + 1).as_bytes(),
        );

        // Only the limit says why; a binary file goes by path as a rule.
        for (linked, says_why) in [(&binary, false), (&long, true)] {
            let Ok(ReadFile {
                attachment: Attachment::File(file),
                why_linked,
            }) = read(linked)
            else {
                panic!("{} is a file", linked.display());
            };
            assert_eq!(file.text(), None, "{} goes by path", linked.display());
            assert_eq!(why_linked.is_some(), says_why, "{}", linked.display());
        }
        #[cfg(unix)]
        {
            let alias = dir.path().join("alias.bin");
            std::os::unix::fs::symlink(&binary, &alias).unwrap();
            let selected = read(&alias).expect("a local symbolic link");
            assert_eq!(
                selected.attachment,
                Attachment::File(rho_ui_core::AttachedFile::linked(&alias))
            );
        }
        assert!(read(dir.path()).is_err());
    }
}
