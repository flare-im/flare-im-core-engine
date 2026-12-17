use super::*;

use base64::Engine as _;
use image::{ImageEncoder, Rgb, Rgba, RgbaImage};

/// A photo-like picture: a gradient with noise, so JPEG and PNG sizes behave like real ones.
fn photo(width: u32, height: u32) -> RgbImage {
    let mut seed = 0x2545_f491_u32;
    RgbImage::from_fn(width, height, |x, y| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let noise = (seed & 0x1f) as u8;
        Rgb([
            ((x * 255 / width) as u8).saturating_add(noise),
            ((y * 255 / height) as u8).saturating_add(noise),
            noise.wrapping_mul(5),
        ])
    })
}

fn jpeg(picture: &RgbImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 95)
        .encode_image(picture)
        .unwrap();
    bytes
}

fn png_rgba(picture: &RgbaImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(
            picture.as_raw(),
            picture.width(),
            picture.height(),
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    bytes
}

fn decoded_size(encoded: &EncodedImage) -> (u32, u32) {
    assert!(
        encoded.bytes.starts_with(&[0xFF, 0xD8]),
        "variants are JPEG"
    );
    let picture = image::load_from_memory(&encoded.bytes).unwrap();
    assert_eq!(
        (picture.width(), picture.height()),
        (encoded.width, encoded.height)
    );
    (encoded.width, encoded.height)
}

#[test]
fn a_large_photo_gets_a_thumbnail_and_a_compressed_original() {
    let source = jpeg(&photo(4032, 3024));
    let variants = variants_of(&source, false).unwrap();
    let thumbnail = variants.thumbnail.as_ref().unwrap();
    let original = variants.original.as_ref().unwrap();
    assert_eq!(decoded_size(thumbnail), (800, 600));
    assert_eq!(decoded_size(original), (2560, 1920));
    assert_eq!((variants.width, variants.height), (2560, 1920));
    assert!(original.bytes.len() < source.len());
    assert!(thumbnail.bytes.len() < original.bytes.len());
    assert_eq!(variants.blurhash.len(), 28);
}

#[test]
fn sending_the_original_keeps_the_file_and_its_size() {
    let variants = variants_of(&jpeg(&photo(4032, 3024)), true).unwrap();
    assert!(variants.original.is_none());
    assert_eq!((variants.width, variants.height), (4032, 3024));
    assert_eq!(
        decoded_size(variants.thumbnail.as_ref().unwrap()),
        (800, 600)
    );
}

#[test]
fn a_small_jpeg_goes_as_is_and_is_its_own_thumbnail() {
    let variants = variants_of(&jpeg(&photo(640, 480)), false).unwrap();
    assert!(variants.original.is_none());
    assert!(variants.thumbnail.is_none());
    assert_eq!((variants.width, variants.height), (640, 480));
    assert_eq!(variants.blurhash.len(), 28);
}

#[test]
fn an_opaque_png_is_compressed_to_jpeg() {
    let noisy = photo(3000, 2000);
    let opaque = RgbaImage::from_fn(3000, 2000, |x, y| {
        let [r, g, b] = noisy.get_pixel(x, y).0;
        Rgba([r, g, b, u8::MAX])
    });
    let variants = variants_of(&png_rgba(&opaque), false).unwrap();
    assert_eq!(
        decoded_size(variants.original.as_ref().unwrap()),
        (2560, 1706)
    );
    assert_eq!((variants.width, variants.height), (2560, 1706));
}

#[test]
fn a_transparent_png_keeps_its_file_and_gets_a_flattened_thumbnail() {
    let cutout = RgbaImage::from_fn(1200, 1200, |x, _| {
        Rgba([200, 30, 30, if x < 600 { 0 } else { u8::MAX }])
    });
    let variants = variants_of(&png_rgba(&cutout), false).unwrap();
    assert!(variants.original.is_none());
    let thumbnail = image::load_from_memory(&variants.thumbnail.unwrap().bytes)
        .unwrap()
        .into_rgb8();
    let left = thumbnail.get_pixel(10, 10).0;
    assert!(
        left.iter().all(|&channel| channel > 240),
        "transparency lies on white: {left:?}"
    );
}

#[test]
fn an_animated_gif_keeps_its_file_and_takes_the_thumbnail_from_the_first_frame() {
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        let frames = [Rgba([255, 0, 0, 255]), Rgba([0, 0, 255, 255])]
            .map(|color| image::Frame::new(RgbaImage::from_pixel(1000, 800, color)));
        encoder.encode_frames(frames).unwrap();
    }
    let variants = variants_of(&bytes, false).unwrap();
    assert!(variants.original.is_none());
    assert_eq!((variants.width, variants.height), (1000, 800));
    let thumbnail = image::load_from_memory(&variants.thumbnail.unwrap().bytes)
        .unwrap()
        .into_rgb8();
    assert_eq!(thumbnail.dimensions(), (800, 640));
    let [r, _, b] = thumbnail.get_pixel(400, 320).0;
    assert!(r > 200 && b < 60, "first frame is red");
}

#[test]
fn a_picture_this_platform_does_not_decode_goes_as_is() {
    let heic = b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00mif1heic";
    assert!(variants_of(heic, false).is_none());
    assert!(variants_of(b"not a picture", false).is_none());
}

#[test]
fn a_header_over_the_pixel_budget_is_refused_before_decoding() {
    // A PNG signature and IHDR claiming 20000 x 20000, with no pixel data behind it.
    let mut header = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    header.extend_from_slice(&20_000u32.to_be_bytes());
    header.extend_from_slice(&20_000u32.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    let started = std::time::Instant::now();
    assert!(variants_of(&header, false).is_none());
    assert!(started.elapsed() < std::time::Duration::from_millis(100));
}

#[test]
fn local_files_and_data_urls_are_read_and_other_sources_are_not() {
    let picture = jpeg(&photo(1600, 1200));
    let dir = std::env::temp_dir().join(format!("flare-variants-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("photo.jpg");
    std::fs::write(&path, &picture).unwrap();
    let from_path = image_variants(&UploadInput::path(path.to_string_lossy()), false).unwrap();
    assert_eq!(
        decoded_size(from_path.thumbnail.as_ref().unwrap()),
        (800, 600)
    );
    let data = format!(
        "data:image/jpeg;name=photo.jpg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&picture)
    );
    assert!(image_variants(&UploadInput::bytes(data, Default::default()), false).is_some());
    assert!(image_variants(&UploadInput::uri("content://media/1"), false).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Measures a real photo: `FLARE_PICTURE_SAMPLE=/path/photo.jpg cargo test --release --lib
/// measures_a_sample_picture -- --ignored --nocapture`. Prints sizes and the time per run.
#[test]
#[ignore = "needs FLARE_PICTURE_SAMPLE and a release build"]
fn measures_a_sample_picture() {
    let path = std::env::var("FLARE_PICTURE_SAMPLE").expect("FLARE_PICTURE_SAMPLE");
    let input = std::fs::metadata(&path).unwrap().len();
    let source = UploadInput::path(path.clone());
    let runs = 5;
    let started = std::time::Instant::now();
    let mut variants = None;
    for _ in 0..runs {
        variants = image_variants(&source, false);
    }
    let per_run = started.elapsed() / runs;
    let variants = variants.expect("the sample makes variants");
    let size = |encoded: &Option<EncodedImage>| {
        encoded
            .as_ref()
            .map(|e| format!("{}x{} {} bytes", e.width, e.height, e.bytes.len()))
    };
    println!(
        "sample {path}: {input} bytes -> thumbnail {:?}, original {:?}, blurhash {}, {per_run:?} per run",
        size(&variants.thumbnail),
        size(&variants.original),
        variants.blurhash,
    );
}

#[test]
fn a_small_static_group_picture_has_a_thumbnail_without_upscaling() {
    let source = jpeg(&photo(640, 480));
    let variants = variants_of(
        &source,
        ImageVariantMode::Group {
            send_original: false,
        },
    )
    .unwrap();
    assert!(variants.original.is_none());
    assert_eq!(decoded_size(&variants.thumbnail.unwrap()), (640, 480));
    assert!(
        variants_of(
            &source,
            ImageVariantMode::Group {
                send_original: true
            }
        )
        .unwrap()
        .thumbnail
        .is_none()
    );
}
