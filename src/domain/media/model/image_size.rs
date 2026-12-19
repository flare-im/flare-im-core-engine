//! 本地图片的像素宽高，从文件头读：PNG、GIF、BMP、WebP、JPEG（按 EXIF 方向转过来）。
//!
//! 宿主按本地路径发图通常不带宽高，发出去是 0，收到的一端只能先按未知比例占位。
//! 只读文件头；认不出的格式（HEIC 等）、截断的文件一律 `None`，从不报错。

use std::io::{Read, Seek, SeekFrom};

use crate::domain::media::{ImageHeader, ImageVariantPlan, ImageVariantPolicy, sniff_image};

/// JPEG 段数上限：防止在垃圾数据上一直 seek。
const MAX_JPEG_SEGMENTS: usize = 256;

/// 读图片的显示宽高（像素）；不是认得的格式、或宽高为 0 时返回 `None`。
pub fn pixel_size<R: Read + Seek>(reader: &mut R) -> Option<(u32, u32)> {
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut head = Vec::with_capacity(30);
    reader.by_ref().take(30).read_to_end(&mut head).ok()?;
    let bytes = |at: usize, len: usize| head.get(at..at + len);
    let be32 = |at: usize| Some(u32::from_be_bytes(bytes(at, 4)?.try_into().ok()?));
    let le16 = |at: usize| {
        Some(u32::from(u16::from_le_bytes(
            bytes(at, 2)?.try_into().ok()?,
        )))
    };
    let le_i32 = |at: usize| Some(i32::from_le_bytes(bytes(at, 4)?.try_into().ok()?));
    let (width, height) = if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        (be32(16)?, be32(20)?)
    } else if head.starts_with(b"GIF8") {
        (le16(6)?, le16(8)?)
    } else if head.starts_with(b"BM") {
        // A top-down bitmap stores a negative height.
        (le_i32(18)?.unsigned_abs(), le_i32(22)?.unsigned_abs())
    } else if head.starts_with(b"RIFF") && bytes(8, 4) == Some(b"WEBP".as_slice()) {
        webp(&head)?
    } else if head.starts_with(&[0xFF, 0xD8]) {
        jpeg(reader)?
    } else {
        return None;
    };
    (width > 0 && height > 0).then_some((width, height))
}

/// What a send makes of a picture in memory, read from its header: the header and the plan of
/// [`ImageVariantPolicy`]. `None` sends the picture as is (a format transcoders do not decode, a
/// header that does not read, a size over the budget). Every platform's transcoder starts here.
pub fn picture_variant_plan(
    bytes: &[u8],
    mode: impl Into<crate::domain::media::ImageVariantMode>,
) -> Option<(ImageHeader, ImageVariantPlan)> {
    let header = admitted_image_header(bytes)?;
    Some((header, ImageVariantPolicy::plan(header, mode)?))
}

/// Dimensions and format of an admitted image, before giving input to a decoder.
pub fn admitted_image_header(bytes: &[u8]) -> Option<ImageHeader> {
    let (format, animated) = sniff_image(bytes)?;
    let (width, height) = pixel_size(&mut std::io::Cursor::new(bytes))?;
    ImageVariantPolicy::admits(width, height).then_some(ImageHeader {
        format,
        animated,
        width,
        height,
    })
}

fn webp(head: &[u8]) -> Option<(u32, u32)> {
    let byte = |at: usize| head.get(at).copied().map(u32::from);
    match head.get(12..16)? {
        b"VP8 " => Some((
            (byte(26)? | byte(27)? << 8) & 0x3FFF,
            (byte(28)? | byte(29)? << 8) & 0x3FFF,
        )),
        b"VP8L" => {
            let (b0, b1, b2, b3) = (byte(21)?, byte(22)?, byte(23)?, byte(24)?);
            Some((
                1 + (b0 | (b1 & 0x3F) << 8),
                1 + (b1 >> 6 | b2 << 2 | (b3 & 0x0F) << 10),
            ))
        }
        b"VP8X" => Some((
            1 + (byte(24)? | byte(25)? << 8 | byte(26)? << 16),
            1 + (byte(27)? | byte(28)? << 8 | byte(29)? << 16),
        )),
        _ => None,
    }
}

/// 走 JPEG 段直到帧头（SOFn）；途中的 EXIF 说图存成横躺（方向 5–8）时宽高对调。
fn jpeg<R: Read + Seek>(reader: &mut R) -> Option<(u32, u32)> {
    let mut pos = 2u64;
    let mut turned = false;
    for _ in 0..MAX_JPEG_SEGMENTS {
        reader.seek(SeekFrom::Start(pos)).ok()?;
        let mut marker = [0u8; 4];
        reader.read_exact(&mut marker).ok()?;
        if marker[0] != 0xFF {
            return None;
        }
        if marker[1] == 0xFF {
            pos += 1;
            continue;
        }
        let length = u64::from(u16::from_be_bytes([marker[2], marker[3]]));
        if length < 2 {
            return None;
        }
        match marker[1] {
            0xD9 | 0xDA => return None,
            0xC0..=0xCF if !matches!(marker[1], 0xC4 | 0xC8 | 0xCC) => {
                if length < 7 {
                    return None;
                }
                let mut frame = [0u8; 5];
                reader.read_exact(&mut frame).ok()?;
                let height = u32::from(u16::from_be_bytes([frame[1], frame[2]]));
                let width = u32::from(u16::from_be_bytes([frame[3], frame[4]]));
                return Some(if turned {
                    (height, width)
                } else {
                    (width, height)
                });
            }
            0xE1 => turned |= exif_turned(reader, length).unwrap_or(false),
            _ => {}
        }
        pos += 2 + length;
    }
    None
}

/// APP1 段（读到长度之后）是 EXIF、且 IFD0 的方向（0x0112）是 5–8 时为真。
fn exif_turned<R: Read>(reader: &mut R, length: u64) -> Option<bool> {
    let mut app1 = Vec::new();
    reader
        .take(length.checked_sub(2)?)
        .read_to_end(&mut app1)
        .ok()?;
    let tiff = app1.strip_prefix(b"Exif\0\0")?;
    let big_endian = match tiff.get(0..2)? {
        b"MM" => true,
        b"II" => false,
        _ => return None,
    };
    let u16_at = |at: usize| {
        let raw: [u8; 2] = tiff.get(at..at + 2)?.try_into().ok()?;
        Some(if big_endian {
            u16::from_be_bytes(raw)
        } else {
            u16::from_le_bytes(raw)
        })
    };
    let raw: [u8; 4] = tiff.get(4..8)?.try_into().ok()?;
    let ifd = usize::try_from(if big_endian {
        u32::from_be_bytes(raw)
    } else {
        u32::from_le_bytes(raw)
    })
    .ok()?;
    // `u16_at(ifd)` fails past the block's end, so every offset below stays small.
    for entry in 0..usize::from(u16_at(ifd)?) {
        let at = ifd + 2 + entry * 12;
        if u16_at(at)? == 0x0112 {
            return Some(matches!(u16_at(at + 8)?, 5..=8));
        }
    }
    Some(false)
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/media/model/image_size/tests.rs"]
mod tests;
