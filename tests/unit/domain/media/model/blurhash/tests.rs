use super::*;
use crate::domain::content::model::message_elem::ImageElem;
use base64::Engine as _;

#[test]
fn a_blurhash_has_the_policy_components_and_the_reference_encoding() {
    // Expected values come from a straight port of the woltapp/blurhash TypeScript encoder.
    let white = vec![255u8; 8 * 6 * 3];
    assert_eq!(blurhash(8, 6, &white), "LsTSUA_3fQ_3~qt7fQt7fQfQfQfQ");
    let mut split = vec![0u8; 8 * 6 * 3];
    for (index, pixel) in split.chunks_mut(3).enumerate() {
        if index % 8 < 4 {
            pixel.copy_from_slice(&[220, 40, 40]);
        } else {
            pixel.copy_from_slice(&[40, 40, 220]);
        }
    }
    assert_eq!(blurhash(8, 6, &split), "L~IwCl|o$0W]w~wun~a~fQfQfQfQ");
}

#[test]
fn pixels_that_do_not_match_the_size_have_no_blurhash() {
    assert_eq!(blurhash(4, 4, &[0; 10]), "");
    assert_eq!(blurhash(0, 4, &[]), "");
}

#[test]
fn decoding_gives_back_the_colours_a_hash_was_made_from() {
    let mut split = vec![0u8; 32 * 24 * 3];
    for (index, pixel) in split.chunks_mut(3).enumerate() {
        let colour = if index % 32 < 16 {
            [220, 40, 40]
        } else {
            [40, 40, 220]
        };
        pixel.copy_from_slice(&colour);
    }
    let hash = blurhash(32, 24, &split);
    let decoded = decode_blurhash(&hash, 8, 6).expect("decodes");
    assert_eq!(decoded.len(), 8 * 6 * 3);
    // The left edge stays red and the right edge blue, as blurred as 4x3 waves allow.
    let left = &decoded[..3];
    let right = &decoded[7 * 3..8 * 3];
    assert!(left[0] > left[2] + 60, "left {left:?}");
    assert!(right[2] > right[0] + 60, "right {right:?}");

    let white = decode_blurhash(&format!("L0TSUA{}", "fQ".repeat(11)), 2, 2).unwrap();
    assert!(white.iter().all(|&channel| channel >= 250), "{white:?}");
}

#[test]
fn a_malformed_hash_decodes_to_nothing() {
    assert_eq!(decode_blurhash("", 4, 3), None);
    assert_eq!(decode_blurhash("L0TSUA", 4, 3), None);
    assert_eq!(
        decode_blurhash(&format!("L0TSUA{}", "fQ".repeat(10)), 4, 3),
        None
    );
    assert_eq!(
        decode_blurhash(&format!("L0TS\"A{}", "fQ".repeat(11)), 4, 3),
        None
    );
    assert_eq!(blurhash_placeholder("nope", 4032, 3024), None);
}

#[test]
fn the_placeholder_is_a_tiny_bitmap_shaped_like_the_picture() {
    let hash = format!("L0TSUA{}", "fQ".repeat(11));
    let url = blurhash_placeholder(&hash, 4032, 3024).expect("placeholder");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(
            url.strip_prefix("data:image/bmp;base64,")
                .expect("bmp data url"),
        )
        .unwrap();
    let le32 = |at: usize| i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    assert_eq!(&bytes[..2], b"BM");
    assert_eq!((le32(18), le32(22)), (16, -12));
    // 16 pixels of 3 bytes fill whole 4-byte rows.
    assert_eq!(bytes.len(), 54 + 16 * 3 * 12);
    assert_eq!(le32(2) as usize, bytes.len());
    assert!(bytes[54..].iter().all(|&channel| channel >= 250));

    // Portrait and tiny pictures reach the edge on their long side; unknown sizes are 4:3.
    let size = |url: String| {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(url.trim_start_matches("data:image/bmp;base64,"))
            .unwrap();
        let le32 = |at: usize| i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        (le32(18), -le32(22))
    };
    assert_eq!(
        size(blurhash_placeholder(&hash, 3024, 4032).unwrap()),
        (12, 16)
    );
    assert_eq!(size(blurhash_placeholder(&hash, 10, 5).unwrap()), (16, 8));
    assert_eq!(size(blurhash_placeholder(&hash, 0, 0).unwrap()), (16, 12));
    assert_eq!(
        size(blurhash_placeholder(&hash, 100_000, 10).unwrap()),
        (16, 1)
    );
    // 5 pixels across pad each row to 16 bytes.
    let narrow = blurhash_placeholder(&hash, 5, 16).unwrap();
    assert_eq!(size(narrow.clone()), (5, 16));
    let narrow = base64::engine::general_purpose::STANDARD
        .decode(narrow.trim_start_matches("data:image/bmp;base64,"))
        .unwrap();
    assert_eq!(narrow.len(), 54 + 16 * 16);
}

#[test]
fn rows_get_a_placeholder_for_every_picture_with_a_blurhash() {
    let hash = format!("L0TSUA{}", "fQ".repeat(11));
    let picture = |blurhash: &str| ImageInfoElem {
        uuid: String::new(),
        image_id: "file-1".into(),
        url: String::new(),
        mime_type: "image/jpeg".into(),
        size: 1,
        width: 4032,
        height: 3024,
        format: flare_im_core_protocol::common::ImageFormat::Jpeg,
        animated: false,
        blurhash: blurhash.into(),
        local_path: None,
        placeholder_data_url: None,
    };
    let mut content = Elem::Image(ImageElem {
        source: Some(picture(&hash)),
        thumbnail: Some(picture("")),
        description: String::new(),
        duration_ms: None,
    });
    fill_picture_placeholders(&mut content);
    let Elem::Image(image) = content else {
        unreachable!()
    };
    let source = image.source.unwrap().placeholder_data_url.unwrap();
    assert!(source.starts_with("data:image/bmp;base64,Qk"));
    // An old message without a blurhash has nothing to draw before its picture.
    assert_eq!(image.thumbnail.unwrap().placeholder_data_url, None);
}
