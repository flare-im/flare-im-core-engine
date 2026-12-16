use super::{picture_variant_plan, pixel_size};
use crate::domain::media::{ImageHeader, ImageVariantPlan};
use flare_im_core_protocol::common::ImageFormat;
use std::io::Cursor;

fn size_of(bytes: Vec<u8>) -> Option<(u32, u32)> {
    pixel_size(&mut Cursor::new(bytes))
}

fn padded(mut bytes: Vec<u8>) -> Vec<u8> {
    bytes.resize(bytes.len().max(32), 0);
    bytes
}

#[test]
fn png_gif_and_bmp_headers_give_their_size() {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(1920u32.to_be_bytes());
    png.extend(1080u32.to_be_bytes());
    assert_eq!(size_of(png), Some((1920, 1080)));

    let mut gif = b"GIF89a".to_vec();
    gif.extend(320u16.to_le_bytes());
    gif.extend(200u16.to_le_bytes());
    assert_eq!(size_of(padded(gif)), Some((320, 200)));

    let mut bmp = b"BM".to_vec();
    bmp.resize(18, 0);
    bmp.extend(64i32.to_le_bytes());
    bmp.extend((-32i32).to_le_bytes());
    assert_eq!(size_of(padded(bmp)), Some((64, 32)));
}

#[test]
fn each_webp_flavour_gives_its_size() {
    let riff = |chunk: &[u8], body: &[u8]| {
        let mut bytes = b"RIFF\0\0\0\0WEBP".to_vec();
        bytes.extend(chunk);
        bytes.extend([0u8; 4]);
        bytes.extend(body);
        padded(bytes)
    };
    // Lossy: frame tag, start code, then 14-bit width and height.
    let mut lossy = vec![0, 0, 0, 0x9D, 0x01, 0x2A];
    lossy.extend(800u16.to_le_bytes());
    lossy.extend(600u16.to_le_bytes());
    assert_eq!(size_of(riff(b"VP8 ", &lossy)), Some((800, 600)));
    // Lossless: signature, then width-1 and height-1 in 14 bits each.
    let packed: u32 = 99 | (49 << 14);
    let mut lossless = vec![0x2F];
    lossless.extend(packed.to_le_bytes());
    assert_eq!(size_of(riff(b"VP8L", &lossless)), Some((100, 50)));
    // Extended: flags, then canvas width-1 and height-1 in 24 bits each.
    let extended = [0, 0, 0, 0, 0xFF, 0x0F, 0, 0x37, 0x04, 0];
    assert_eq!(size_of(riff(b"VP8X", &extended)), Some((4096, 1080)));
}

fn jpeg(orientation: Option<u16>) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8];
    if let Some(orientation) = orientation {
        let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
        tiff.extend(1u16.to_be_bytes());
        tiff.extend(0x0112u16.to_be_bytes());
        tiff.extend(3u16.to_be_bytes());
        tiff.extend(1u32.to_be_bytes());
        tiff.extend(orientation.to_be_bytes());
        tiff.extend([0, 0]);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(tiff);
        bytes.extend([0xFF, 0xE1]);
        bytes.extend(u16::try_from(app1.len() + 2).unwrap().to_be_bytes());
        bytes.extend(app1);
    }
    bytes.extend([0xFF, 0xDB, 0x00, 0x04, 0x00, 0x00]);
    bytes.extend([0xFF, 0xC0, 0x00, 0x11, 0x08]);
    bytes.extend(3000u16.to_be_bytes());
    bytes.extend(4000u16.to_be_bytes());
    bytes.extend([0u8; 10]);
    bytes
}

#[test]
fn a_jpeg_reads_its_frame_and_turns_with_its_exif_orientation() {
    assert_eq!(size_of(jpeg(None)), Some((4000, 3000)));
    assert_eq!(size_of(jpeg(Some(1))), Some((4000, 3000)));
    assert_eq!(size_of(jpeg(Some(6))), Some((3000, 4000)));
}

#[test]
fn unknown_or_truncated_images_give_nothing() {
    assert_eq!(size_of(b"not an image".to_vec()), None);
    assert_eq!(size_of(b"\x89PNG\r\n\x1a\n".to_vec()), None);
    assert_eq!(size_of(vec![0xFF, 0xD8, 0xFF, 0xE0]), None);
}

#[test]
fn a_picture_in_memory_is_planned_from_its_header() {
    let (header, plan) = picture_variant_plan(&jpeg(Some(6)), false).expect("a jpeg plans");
    // The upright size: a 4000x3000 frame turned by EXIF.
    assert_eq!(
        header,
        ImageHeader {
            format: ImageFormat::Jpeg,
            animated: false,
            width: 3000,
            height: 4000,
        }
    );
    assert_eq!(
        plan,
        ImageVariantPlan {
            thumbnail: true,
            compress: true,
        }
    );
    assert_eq!(
        picture_variant_plan(&jpeg(None), true).map(|(_, plan)| plan.compress),
        Some(false)
    );
    assert_eq!(picture_variant_plan(b"BM\0\0", false), None);
    assert_eq!(picture_variant_plan(&[0xFF, 0xD8, 0xFF, 0xE0], false), None);
}
