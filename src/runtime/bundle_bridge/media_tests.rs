use super::{sniff_content_type, valid_content_type};

#[test]
fn image_types_are_read_from_the_first_bytes() {
    assert_eq!(
        sniff_content_type(b"\x89PNG\r\n\x1a\n\0\0"),
        Some("image/png")
    );
    assert_eq!(
        sniff_content_type(&[0xFF, 0xD8, 0xFF, 0xE0]),
        Some("image/jpeg")
    );
    assert_eq!(sniff_content_type(b"GIF89a.."), Some("image/gif"));
    assert_eq!(
        sniff_content_type(b"RIFF\0\0\0\0WEBPVP8 "),
        Some("image/webp")
    );
    assert_eq!(sniff_content_type(b"%PDF-1.7"), None);
    assert_eq!(sniff_content_type(b""), None);
}

#[test]
fn only_plain_recorded_types_reach_a_data_address() {
    assert!(valid_content_type("application/pdf"));
    assert!(valid_content_type("image/svg+xml"));
    assert!(!valid_content_type("text/html;charset=utf-8"));
    assert!(!valid_content_type("image"));
    assert!(!valid_content_type("a/b/c"));
    assert!(!valid_content_type("Image/PNG"));
    assert!(!valid_content_type(&format!("a/{}", "b".repeat(80))));
}
