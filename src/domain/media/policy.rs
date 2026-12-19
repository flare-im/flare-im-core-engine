//! Shared media policy for picture variants, attachment planning and image copying.

use flare_im_core_protocol::common::ImageFormat;

use base64::Engine as _;
use std::{collections::HashSet, io::Cursor};

use super::model::attachment::{
    AttachmentCandidate, AttachmentMessageKind, AttachmentPlan, AttachmentPlanMessage,
    AttachmentRejection, AttachmentRejectionCode as Reason,
};
use super::pixel_size;

use super::port::{EncodedImage, ImageVariants, UploadInput, UploadInputKind};

pub(crate) fn copy_decode_error() -> crate::CoreSdkError {
    crate::CoreSdkError::localized(
        crate::ErrorCode::MessageFormatError,
        "flare.media.image_copy_decode_failed",
    )
}

/// Sizes and qualities of the pictures a send uploads.
pub struct ImageVariantPolicy;

/// Whether a send describes a single picture or one picture in a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageVariantMode {
    Single { send_original: bool },
    Group { send_original: bool },
}

impl From<bool> for ImageVariantMode {
    fn from(send_original: bool) -> Self {
        Self::Single { send_original }
    }
}

/// Which pictures a transcoder makes for one source, decided before it decodes anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageVariantPlan {
    /// A thumbnail of [`ImageVariantPolicy::THUMBNAIL_EDGE`]; without one the source is its own.
    pub thumbnail: bool,
    /// A copy compressed to [`ImageVariantPolicy::ORIGINAL_EDGE`] replaces the file, unless it
    /// turns out transparent or no smaller than the file.
    pub compress: bool,
}

impl ImageVariantPolicy {
    /// Long edge of the thumbnail a bubble draws (290 pt at 3x, rounded up).
    pub const THUMBNAIL_EDGE: u32 = 800;
    pub const THUMBNAIL_QUALITY: u8 = 75;
    /// Long edge a picture is compressed to, unless it is sent as is (「原图」).
    pub const ORIGINAL_EDGE: u32 = 2560;
    pub const ORIGINAL_QUALITY: u8 = 85;
    /// Blurhash components across and down.
    pub const BLURHASH_COMPONENTS: (u32, u32) = (4, 3);
    /// Long edge of the pixels a blurhash is computed from.
    pub const BLURHASH_SAMPLE_EDGE: u32 = 32;
    /// Largest picture decoded. The header is read first, so a crafted one cannot make the
    /// decoder allocate gigabytes; a larger picture goes as is.
    pub const MAX_SOURCE_PIXELS: u64 = 64_000_000;
    /// Largest file read into memory to decode.
    pub const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
    pub const MAX_CLIPBOARD_VARIANT_BYTES: usize = 32 * 1024 * 1024;

    /// An absent header means a confirmed oversize original or an undersize preview.
    pub fn copy_header(
        bytes: &[u8],
        preview_edge: Option<u32>,
    ) -> crate::error::Result<Option<ImageHeader>> {
        let header = super::admitted_image_header(bytes).ok_or_else(copy_decode_error)?;
        let suitable = match preview_edge {
            None => Self::admits_copy_source(header.width, header.height, None),
            Some(edge) => header.width.max(header.height) >= edge,
        };
        Ok(suitable.then_some(header))
    }

    /// `(width, height)` scaled down until the long edge is at most `edge`; never scaled up.
    pub fn fit(width: u32, height: u32, edge: u32) -> (u32, u32) {
        let long = width.max(height);
        if long <= edge || edge == 0 {
            return (width, height);
        }
        let scale = |side: u32| {
            let scaled = u64::from(side) * u64::from(edge) / u64::from(long);
            u32::try_from(scaled).unwrap_or(edge).max(1)
        };
        (scale(width), scale(height))
    }

    /// Whether a picture of this size is decoded at all.
    pub fn admits(width: u32, height: u32) -> bool {
        admits_pixels(width, height, Self::MAX_SOURCE_PIXELS)
    }

    /// A copy without an edge limit uses the original and has a lower pixel budget.
    /// A preview can use the normal decode budget before being resized to the requested edge.
    pub fn admits_copy_source(width: u32, height: u32, max_edge: Option<u32>) -> bool {
        let limit = if max_edge.is_none() {
            u64::from(MAX_IMAGE_PIXELS)
        } else {
            Self::MAX_SOURCE_PIXELS
        };
        admits_pixels(width, height, limit)
    }

    /// What to make for a picture with this header; `None` sends it as is (over the pixel budget).
    /// `send_original` is 「原图」. An animation keeps its file, and so does a JPEG already within
    /// the edge (no second lossy pass).
    pub fn plan(
        header: ImageHeader,
        mode: impl Into<ImageVariantMode>,
    ) -> Option<ImageVariantPlan> {
        if !Self::admits(header.width, header.height) {
            return None;
        }
        let long = header.width.max(header.height);
        let (send_original, thumbnail) = match mode.into() {
            ImageVariantMode::Single { send_original } => {
                (send_original, long > Self::THUMBNAIL_EDGE)
            }
            ImageVariantMode::Group { send_original } => {
                (send_original, !send_original && !header.animated)
            }
        };
        Some(ImageVariantPlan {
            thumbnail,
            compress: !send_original
                && !header.animated
                && !(header.format == ImageFormat::Jpeg && long <= Self::ORIGINAL_EDGE),
        })
    }

    /// What a transcoder made, as the send uploads it: the compressed copy counts only when smaller
    /// than the file (`file_len` bytes), and the size given is that of the picture the receiver
    /// gets. `decoded` is the upright size of the file.
    pub fn variants(
        file_len: usize,
        decoded: (u32, u32),
        blurhash: String,
        thumbnail: Option<EncodedImage>,
        compressed: Option<EncodedImage>,
    ) -> ImageVariants {
        let original = compressed.filter(|copy| copy.bytes.len() < file_len);
        let (width, height) = original
            .as_ref()
            .map_or(decoded, |copy| (copy.width, copy.height));
        ImageVariants {
            width,
            height,
            blurhash,
            thumbnail,
            original,
        }
    }
}

/// What a transcoder needs to know of a picture before decoding it: its format, whether it
/// declares animation and its upright size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageHeader {
    pub format: ImageFormat,
    pub animated: bool,
    pub width: u32,
    pub height: u32,
}

/// The format a picture starts with and whether it declares animation (GIF, APNG, animated
/// WebP); `None` for anything transcoders do not decode (HEIC, SVG, BMP, …).
pub fn sniff_image(bytes: &[u8]) -> Option<(ImageFormat, bool)> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some((ImageFormat::Jpeg, false))
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        // APNG puts its animation control chunk before the first image data.
        let before_data = bytes
            .windows(4)
            .position(|chunk| chunk == b"IDAT")
            .map_or(bytes, |end| &bytes[..end]);
        let animated = before_data.windows(4).any(|chunk| chunk == b"acTL");
        let format = if animated {
            ImageFormat::Apng
        } else {
            ImageFormat::Png
        };
        Some((format, animated))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some((ImageFormat::Gif, true))
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        let animated = bytes.get(12..16) == Some(b"VP8X")
            && bytes.get(20).is_some_and(|flags| flags & 0x02 != 0);
        Some((ImageFormat::Webp, animated))
    } else {
        None
    }
}

/// The bytes of a picture given inline (a base64 `data:` URL), within
/// [`ImageVariantPolicy::MAX_SOURCE_BYTES`]; `None` for any other source.
pub fn inline_picture_bytes(source: &UploadInput) -> Option<Vec<u8>> {
    if !matches!(source.kind, UploadInputKind::Bytes) {
        return None;
    }
    let (header, body) = source.locator.split_once(',')?;
    if !header.starts_with("data:") || !header.ends_with(";base64") {
        return None;
    }
    // Base64 is 4/3 of the bytes: refuse before decoding what would be too large.
    if body.len() as u64 / 4 * 3 > ImageVariantPolicy::MAX_SOURCE_BYTES {
        return None;
    }
    base64::engine::general_purpose::STANDARD.decode(body).ok()
}

const MAX_ATTACHMENTS: u32 = 9;
const MAX_IMAGE_BYTES: u32 = 20 * 1024 * 1024;
const MAX_IMAGE_PIXELS: u32 = 40_000_000;
const MAX_FILE_BYTES: u32 = 100 * 1024 * 1024;
pub const MAX_ATTACHMENT_HEADER_BYTES: usize = 1024 * 1024;

fn admits_pixels(width: u32, height: u32, limit: u64) -> bool {
    width > 0 && height > 0 && u64::from(width) * u64::from(height) <= limit
}

const DOCUMENT_EXTENSIONS: &[&str] = &[
    "pdf", "txt", "md", "csv", "json", "doc", "docx", "ppt", "pptx", "xls", "xlsx", "zip", "rar",
    "7z", "mp3", "m4a", "wav",
];

pub(crate) fn plan_attachments(candidates: &[AttachmentCandidate]) -> AttachmentPlan {
    let mut plan = AttachmentPlan::default();
    let mut names = HashSet::new();
    for (index, candidate) in (0..=u32::MAX).zip(candidates) {
        let result = if index >= MAX_ATTACHMENTS {
            Err((Reason::CountExceeded, Some(MAX_ATTACHMENTS)))
        } else {
            classify(candidate, &mut names)
        };
        match result {
            Ok(None) => plan.album.push(index),
            Ok(Some(kind)) => plan.messages.push(AttachmentPlanMessage { index, kind }),
            Err((reason_code, limit)) => plan.rejected.push(AttachmentRejection {
                index,
                reason_code,
                limit,
            }),
        }
    }
    plan
}

type Rejection = (Reason, Option<u32>);

fn classify(
    candidate: &AttachmentCandidate,
    names: &mut HashSet<String>,
) -> Result<Option<AttachmentMessageKind>, Rejection> {
    let name = candidate.name.to_ascii_lowercase();
    if name.trim().is_empty()
        || name
            .chars()
            .any(|ch| ch == '/' || ch == '\\' || ch.is_control())
    {
        return Err((Reason::NameInvalid, None));
    }
    if !names.insert(name.clone()) {
        return Err((Reason::NameDuplicate, None));
    }
    if candidate.size_bytes == 0 {
        return Err((Reason::Empty, None));
    }

    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    let mime = candidate
        .mime_type
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let head = &candidate.header[..candidate.header.len().min(MAX_ATTACHMENT_HEADER_BYTES)];
    let format = sniff_image(head);
    let image_extension = matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "webp");
    if image_extension || mime.starts_with("image/") || (ext.is_empty() && format.is_some()) {
        check_size(candidate.size_bytes, MAX_IMAGE_BYTES)?;
        let (format, _) = format.ok_or((Reason::TypeUnsupported, None))?;
        let sniffed_extension = match format {
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Gif => "gif",
            ImageFormat::Webp => "webp",
            _ => "png",
        };
        if image_extension
            && ext != sniffed_extension
            && !(ext == "jpeg" && sniffed_extension == "jpg")
        {
            return Err((Reason::TypeUnsupported, None));
        }
        let (width, height) =
            pixel_size(&mut Cursor::new(head)).ok_or((Reason::TypeUnsupported, None))?;
        if !admits_pixels(width, height, u64::from(MAX_IMAGE_PIXELS)) {
            return Err((Reason::TooManyPixels, Some(MAX_IMAGE_PIXELS)));
        }
        return Ok(None);
    }

    check_size(candidate.size_bytes, MAX_FILE_BYTES)?;
    if matches!(ext, "mp4" | "mov" | "m4v") || (ext.is_empty() && mime.starts_with("video/")) {
        return (head.len() >= 12 && head.get(4..8) == Some(b"ftyp"))
            .then_some(Some(AttachmentMessageKind::Video))
            .ok_or((Reason::TypeUnsupported, None));
    }
    if DOCUMENT_EXTENSIONS.contains(&ext) && !mime.starts_with("video/") && format.is_none() {
        return Ok(Some(AttachmentMessageKind::File));
    }
    Err((Reason::TypeUnsupported, None))
}

fn check_size(size: u64, max: u32) -> Result<(), Rejection> {
    (size <= u64::from(max))
        .then_some(())
        .ok_or((Reason::TooLarge, Some(max)))
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/media/policy/tests.rs"]
mod tests;
