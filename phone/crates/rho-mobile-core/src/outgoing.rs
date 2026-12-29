//! What the app attaches to a prompt or a steer, checked before any of it
//! is written to the daemon.

use rho_ui_core::{
    check_attachment_total, mebibytes, AttachedFile, Attachment, Image, ImageFormat, Prompt,
    MAX_PROMPT_ATTACHMENT_BYTES, MAX_RESOURCE_TEXT_BYTES,
};

use crate::ClientError;

/// Something the composer sends with a message: image bytes in a format
/// the daemon takes, or a text file's whole contents as a resource.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum OutgoingAttachment {
    /// An image's encoded bytes and MIME type: PNG, JPEG, GIF or WebP.
    Image {
        /// The image file's bytes.
        bytes: Vec<u8>,
        /// Its MIME type, such as `image/jpeg`.
        mime_type: String,
    },
    /// A text file sent whole, as an MCP resource is.
    Resource {
        /// Where it came from, such as its `file://` URI.
        uri: String,
        /// Its whole text.
        text: String,
    },
}

/// The message limits a daemon reads, for the app to check what it picks
/// before it sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentLimits {
    /// The most every attachment in one message can come to once encoded.
    pub prompt_bytes: u64,
    /// The most one image's own bytes can come to while fitting the
    /// encoded limit alone; text and other attachments share the limit too.
    pub image_bytes: u64,
    /// The most text one resource carries.
    pub resource_text_bytes: u64,
}

/// The daemon's attachment limits.
#[uniffi::export]
pub fn attachment_limits() -> AttachmentLimits {
    let fit = |bytes: usize| u64::try_from(bytes).unwrap_or(u64::MAX);
    AttachmentLimits {
        prompt_bytes: fit(MAX_PROMPT_ATTACHMENT_BYTES),
        image_bytes: fit(MAX_PROMPT_ATTACHMENT_BYTES / 4 * 3),
        resource_text_bytes: fit(MAX_RESOURCE_TEXT_BYTES),
    }
}

/// How many bytes an image of `bytes` takes in a message once encoded, for
/// the app to total what it picks before sending. A text resource takes its
/// text's own bytes.
#[uniffi::export]
pub fn encoded_image_bytes(bytes: u64) -> u64 {
    bytes.div_ceil(3).saturating_mul(4)
}

/// A byte count in binary units, as the attachment errors write it.
#[uniffi::export]
pub fn byte_count(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        mebibytes(usize::try_from(bytes).unwrap_or(usize::MAX))
    } else if bytes >= 1 << 10 {
        format!("{} KiB", bytes >> 10)
    } else {
        format!("{bytes} bytes")
    }
}

/// `text` with `attachments` as rho-ui-core sends them, after checking
/// that one message can carry them.
pub(crate) fn prompt_for(
    text: &str,
    attachments: Vec<OutgoingAttachment>,
) -> Result<Prompt, ClientError> {
    let attachments = attachments
        .into_iter()
        .map(attachment_for)
        .collect::<Result<Vec<_>, _>>()?;
    checked_prompt(text, attachments)
}

pub(crate) fn checked_prompt(
    text: &str,
    attachments: Vec<Attachment>,
) -> Result<Prompt, ClientError> {
    check_attachment_total(&attachments).map_err(|_| ClientError::InvalidAttachment {
        message: format!(
            "it is {} encoded, over the {} the daemon reads in one message; \
             send fewer or smaller attachments",
            mebibytes(encoded_total(&attachments)),
            mebibytes(MAX_PROMPT_ATTACHMENT_BYTES),
        ),
    })?;
    Ok(Prompt::new(text.to_owned(), attachments))
}

/// The attachments' encoded total, as `check_attachment_total` counts it.
fn encoded_total(attachments: &[Attachment]) -> usize {
    // rho-ui-core: `Attachment::wire_bytes` is private; this restates its
    // count so the refusal says the same size the daemon would.
    attachments
        .iter()
        .map(|attachment| match attachment {
            Attachment::Image(image) => encoded_image_len(image.bytes().len()),
            Attachment::File(file) => file.text().map_or(0, str::len),
        })
        .sum()
}

fn encoded_image_len(bytes: usize) -> usize {
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    usize::try_from(encoded_image_bytes(bytes)).unwrap_or(usize::MAX)
}

pub(crate) fn attachment_for(attachment: OutgoingAttachment) -> Result<Attachment, ClientError> {
    match attachment {
        OutgoingAttachment::Image { bytes, mime_type } => {
            let format = match mime_type.to_ascii_lowercase().as_str() {
                "image/png" => ImageFormat::Png,
                "image/jpeg" => ImageFormat::Jpeg,
                "image/gif" => ImageFormat::Gif,
                "image/webp" => ImageFormat::Webp,
                other => {
                    return Err(ClientError::InvalidAttachment {
                        message: format!(
                            "Rho takes PNG, JPEG, GIF and WebP images, and this is {other}"
                        ),
                    });
                }
            };
            Ok(Attachment::Image(Image::new(format, bytes)))
        }
        OutgoingAttachment::Resource { uri, text } => {
            if uri.trim().is_empty() {
                return Err(ClientError::InvalidAttachment {
                    message: "the file has no URI".to_owned(),
                });
            }
            if text.len() > MAX_RESOURCE_TEXT_BYTES {
                return Err(ClientError::InvalidAttachment {
                    message: format!(
                        "the file is {}, over the {} a text resource carries",
                        byte_count(u64::try_from(text.len()).unwrap_or(u64::MAX)),
                        byte_count(u64::try_from(MAX_RESOURCE_TEXT_BYTES).unwrap_or(u64::MAX)),
                    ),
                });
            }
            Ok(Attachment::File(AttachedFile::resource(uri, text)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::byte_count;

    #[test]
    fn byte_counts_use_binary_units() {
        assert_eq!(byte_count(16 * 1024 * 1024), "16.0 MiB");
        assert_eq!(byte_count(200 << 10), "200 KiB");
        assert_eq!(byte_count(999), "999 bytes");
    }
}
