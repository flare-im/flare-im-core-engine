use super::*;
use flare_im_core_protocol::common::ImageFormat;

#[test]
fn fitting_scales_the_long_edge_down_and_never_up() {
    assert_eq!(ImageVariantPolicy::fit(4032, 3024, 2560), (2560, 1920));
    assert_eq!(ImageVariantPolicy::fit(3024, 4032, 800), (600, 800));
    assert_eq!(ImageVariantPolicy::fit(640, 480, 800), (640, 480));
    // A long strip keeps at least one pixel across.
    assert_eq!(ImageVariantPolicy::fit(100_000, 10, 800), (800, 1));
}

#[test]
fn only_pictures_within_the_pixel_budget_are_decoded() {
    assert!(ImageVariantPolicy::admits(4032, 3024));
    assert!(ImageVariantPolicy::admits(8000, 8000));
    assert!(!ImageVariantPolicy::admits(8001, 8000));
    assert!(!ImageVariantPolicy::admits(0, 100));
    assert!(!ImageVariantPolicy::admits(u32::MAX, u32::MAX));
}

#[test]
fn original_copy_has_a_lower_pixel_budget_than_preview_and_send() {
    let edge = Some(ImageVariantPolicy::ORIGINAL_EDGE);
    assert!(ImageVariantPolicy::admits_copy_source(8000, 5000, None));
    assert!(!ImageVariantPolicy::admits_copy_source(8001, 5000, None));
    assert!(ImageVariantPolicy::admits_copy_source(8000, 8000, edge));
    assert!(!ImageVariantPolicy::admits_copy_source(8001, 8000, edge));
    assert!(ImageVariantPolicy::admits(8000, 8000));
}

fn header(format: ImageFormat, animated: bool, width: u32, height: u32) -> ImageHeader {
    ImageHeader {
        format,
        animated,
        width,
        height,
    }
}

#[test]
fn the_plan_compresses_large_or_lossless_stills_and_keeps_animation_and_originals() {
    let plan = |format, animated, width, height, send_original| {
        ImageVariantPolicy::plan(header(format, animated, width, height), send_original)
    };
    let both = Some(ImageVariantPlan {
        thumbnail: true,
        compress: true,
    });
    assert_eq!(plan(ImageFormat::Jpeg, false, 4032, 3024, false), both);
    // 「原图」 keeps the file and still gets a thumbnail.
    assert_eq!(
        plan(ImageFormat::Jpeg, false, 4032, 3024, true),
        Some(ImageVariantPlan {
            thumbnail: true,
            compress: false,
        })
    );
    // A JPEG within the edge is not compressed twice; a PNG of the same size is.
    assert_eq!(
        plan(ImageFormat::Jpeg, false, 2000, 1500, false).map(|plan| plan.compress),
        Some(false)
    );
    assert_eq!(
        plan(ImageFormat::Png, false, 2000, 1500, false).map(|plan| plan.compress),
        Some(true)
    );
    assert_eq!(
        plan(ImageFormat::Gif, true, 1000, 800, false),
        Some(ImageVariantPlan {
            thumbnail: true,
            compress: false,
        })
    );
    assert_eq!(
        plan(ImageFormat::Webp, false, 640, 480, false),
        Some(ImageVariantPlan {
            thumbnail: false,
            compress: true,
        })
    );
    assert_eq!(plan(ImageFormat::Jpeg, false, 9000, 9000, false), None);
    assert_eq!(plan(ImageFormat::Jpeg, false, 0, 0, false), None);
}

#[test]
fn a_compressed_copy_counts_only_when_smaller_and_its_size_is_reported() {
    let copy = |len: usize, width, height| EncodedImage {
        bytes: vec![0; len],
        width,
        height,
    };
    let kept = ImageVariantPolicy::variants(
        100,
        (4032, 3024),
        "h".into(),
        None,
        Some(copy(60, 2560, 1920)),
    );
    assert_eq!((kept.width, kept.height), (2560, 1920));
    assert!(kept.original.is_some());
    let dropped = ImageVariantPolicy::variants(
        100,
        (3000, 2000),
        "h".into(),
        None,
        Some(copy(100, 2560, 1707)),
    );
    assert_eq!((dropped.width, dropped.height), (3000, 2000));
    assert!(dropped.original.is_none());
}

#[test]
fn sniffing_names_the_format_and_animation_from_the_first_bytes() {
    assert_eq!(
        sniff_image(&[0xFF, 0xD8, 0xFF, 0xE0]),
        Some((ImageFormat::Jpeg, false))
    );
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR";
    assert_eq!(sniff_image(png), Some((ImageFormat::Png, false)));
    let apng = [&png[..], b"....acTL....IDAT"].concat();
    assert_eq!(sniff_image(&apng), Some((ImageFormat::Apng, true)));
    let late_actl = [&png[..], b"....IDAT....acTL"].concat();
    assert_eq!(sniff_image(&late_actl), Some((ImageFormat::Png, false)));
    assert_eq!(sniff_image(b"GIF89a"), Some((ImageFormat::Gif, true)));
    let mut webp = b"RIFF\0\0\0\0WEBPVP8X\0\0\0\0\x02".to_vec();
    assert_eq!(sniff_image(&webp), Some((ImageFormat::Webp, true)));
    webp[20] = 0;
    assert_eq!(sniff_image(&webp), Some((ImageFormat::Webp, false)));
    assert_eq!(sniff_image(b"\0\0\0\x18ftypheic"), None);
    assert_eq!(sniff_image(b"BM\0\0"), None);
}
