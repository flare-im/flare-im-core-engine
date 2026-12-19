//! Native picture variants: JPEG, PNG, WebP and the first frame of a GIF are decoded, turned
//! upright, resized and encoded as JPEG by [`ImageVariantPolicy`]. Anything else (HEIC, SVG) and
//! anything over the size budget yields `None`, and the send uploads the file as it is.

use std::borrow::Cow;
use std::io::{Cursor, Read};

use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbImage};

use flare_im_core_protocol::common::ImageFormat as Format;

use crate::domain::media::port::{EncodedImage, ImageVariants, UploadInput, UploadInputKind};
use crate::domain::media::{
    ImageVariantMode, ImageVariantPolicy, blurhash, inline_picture_bytes, picture_variant_plan,
};

/// The variants of a local picture; `None` when it cannot be read or decoded here.
pub(crate) fn image_variants(
    source: &UploadInput,
    mode: impl Into<ImageVariantMode>,
) -> Option<ImageVariants> {
    variants_of(&source_bytes(source)?, mode)
}

pub(crate) fn source_bytes(source: &UploadInput) -> Option<Vec<u8>> {
    match source.kind {
        UploadInputKind::Path => {
            let file = std::fs::File::open(&source.locator).ok()?;
            if file.metadata().ok()?.len() > ImageVariantPolicy::MAX_SOURCE_BYTES {
                return None;
            }
            let mut bytes = Vec::new();
            let len = file
                .take(ImageVariantPolicy::MAX_SOURCE_BYTES + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            (u64::try_from(len).ok()? <= ImageVariantPolicy::MAX_SOURCE_BYTES).then_some(bytes)
        }
        _ => inline_picture_bytes(source),
    }
}

pub(crate) fn variants_of(
    bytes: &[u8],
    mode: impl Into<ImageVariantMode>,
) -> Option<ImageVariants> {
    let (header, plan) = picture_variant_plan(bytes, mode)?;
    let picture = decode(bytes, header.format, ImageVariantPolicy::admits)?;
    let decoded = (picture.width(), picture.height());
    let compress = plan.compress && !has_transparency(&picture);
    let rgb = flatten_on_white(picture);

    let compressed = if compress {
        shrink(&rgb, ImageVariantPolicy::ORIGINAL_EDGE)
    } else {
        Cow::Borrowed(&rgb)
    };
    let small = shrink(&compressed, ImageVariantPolicy::THUMBNAIL_EDGE);
    let thumbnail = plan
        .thumbnail
        .then(|| encode(&small, ImageVariantPolicy::THUMBNAIL_QUALITY))
        .flatten();
    let sample = shrink(&small, ImageVariantPolicy::BLURHASH_SAMPLE_EDGE);
    let compressed = compress
        .then(|| encode(&compressed, ImageVariantPolicy::ORIGINAL_QUALITY))
        .flatten();
    Some(ImageVariantPolicy::variants(
        bytes.len(),
        decoded,
        blurhash(sample.width(), sample.height(), sample.as_raw()),
        thumbnail,
        compressed,
    ))
}

pub(crate) fn image_to_png(
    bytes: &[u8],
    preview_edge: Option<u32>,
) -> crate::Result<Option<EncodedImage>> {
    use crate::domain::media::copy_decode_error;
    if u64::try_from(bytes.len()).map_or(true, |len| len > ImageVariantPolicy::MAX_SOURCE_BYTES) {
        return Err(crate::CoreSdkError::localized(
            crate::ErrorCode::ResourceExhausted,
            "flare.media.image_copy_download_failed",
        ));
    }
    let Some(header) = ImageVariantPolicy::copy_header(bytes, preview_edge)? else {
        return Ok(None);
    };
    let admits = |width, height| {
        ImageVariantPolicy::admits_copy_source(width, height, preview_edge)
            && preview_edge.is_none_or(|edge| width.max(height) >= edge)
    };
    let mut picture = decode(bytes, header.format, admits).ok_or_else(copy_decode_error)?;
    if let Some(edge) = preview_edge {
        let (width, height) = ImageVariantPolicy::fit(picture.width(), picture.height(), edge);
        if (width, height) != (picture.width(), picture.height()) {
            picture = picture.resize_exact(width, height, FilterType::Triangle);
        }
    }
    let mut png = Cursor::new(Vec::new());
    picture
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|_| copy_decode_error())?;
    Ok(Some(EncodedImage {
        bytes: png.into_inner(),
        width: picture.width(),
        height: picture.height(),
    }))
}

fn decode(bytes: &[u8], format: Format, admits: impl Fn(u32, u32) -> bool) -> Option<DynamicImage> {
    let format = match format {
        Format::Jpeg => ImageFormat::Jpeg,
        Format::Gif => ImageFormat::Gif,
        Format::Webp => ImageFormat::WebP,
        _ => ImageFormat::Png,
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(decode_limits());
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if !admits(width, height) {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    Some(picture)
}

fn decode_limits() -> Limits {
    let mut limits = Limits::default();
    // RGBA16 of the largest admitted picture, the widest buffer a decoder asks for.
    limits.max_alloc = Some(ImageVariantPolicy::MAX_SOURCE_PIXELS * 8);
    limits
}

fn has_transparency(picture: &DynamicImage) -> bool {
    match picture {
        DynamicImage::ImageLumaA8(image) => image.pixels().any(|pixel| pixel.0[1] < u8::MAX),
        DynamicImage::ImageRgba8(image) => image.pixels().any(|pixel| pixel.0[3] < u8::MAX),
        DynamicImage::ImageLumaA16(image) => image.pixels().any(|pixel| pixel.0[1] < u16::MAX),
        DynamicImage::ImageRgba16(image) => image.pixels().any(|pixel| pixel.0[3] < u16::MAX),
        DynamicImage::ImageRgba32F(image) => image.pixels().any(|pixel| pixel.0[3] < 1.0),
        _ => false,
    }
}

/// RGB8, transparent parts laid on white (JPEG has no alpha).
fn flatten_on_white(picture: DynamicImage) -> RgbImage {
    if !picture.color().has_alpha() {
        return picture.into_rgb8();
    }
    let rgba = picture.into_rgba8();
    let mut rgb = RgbImage::new(rgba.width(), rgba.height());
    for (target, source) in rgb.pixels_mut().zip(rgba.pixels()) {
        let alpha = u16::from(source.0[3]);
        for channel in 0..3 {
            let blended = (u16::from(source.0[channel]) * alpha + 255 * (255 - alpha)) / 255;
            target.0[channel] = u8::try_from(blended).unwrap_or(u8::MAX);
        }
    }
    rgb
}

fn shrink(picture: &RgbImage, edge: u32) -> Cow<'_, RgbImage> {
    let (width, height) = ImageVariantPolicy::fit(picture.width(), picture.height(), edge);
    if (width, height) == picture.dimensions() {
        return Cow::Borrowed(picture);
    }
    Cow::Owned(image::imageops::resize(
        picture,
        width,
        height,
        FilterType::Triangle,
    ))
}

fn encode(picture: &RgbImage, quality: u8) -> Option<EncodedImage> {
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality)
        .encode_image(picture)
        .ok()?;
    Some(EncodedImage {
        bytes,
        width: picture.width(),
        height: picture.height(),
    })
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/platform/media/image_variants/tests.rs"]
mod tests;
