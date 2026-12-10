use super::*;
use crate::application::commands::extension::capability_host::LocationFix;
use flare_im_plugin_sdk_protocol::ui::UiLocationPrecision;

#[test]
fn a_coarse_fix_is_about_a_kilometre_and_a_fine_one_about_a_metre() {
    let fix = LocationFix {
        latitude: 31.230_416_7,
        longitude: 121.473_701_9,
        accuracy_m: Some(12.4),
    };
    assert_eq!(
        truncate_location(&fix, UiLocationPrecision::Coarse).unwrap(),
        json!({"latitude": 31.23, "longitude": 121.47, "accuracyM": 1000.0, "precision": "coarse"})
    );
    assert_eq!(
        truncate_location(&fix, UiLocationPrecision::Fine).unwrap(),
        json!({"latitude": 31.23042, "longitude": 121.4737, "accuracyM": 12.0, "precision": "fine"})
    );
    for bad in [
        LocationFix {
            latitude: 91.0,
            longitude: 0.0,
            accuracy_m: None,
        },
        LocationFix {
            latitude: f64::NAN,
            longitude: 0.0,
            accuracy_m: None,
        },
        LocationFix {
            latitude: 0.0,
            longitude: 0.0,
            accuracy_m: Some(-1.0),
        },
    ] {
        assert!(truncate_location(&bad, UiLocationPrecision::Fine).is_none());
    }
}

/// The kits' shared vectors (flare-im-design spec/capability-ui-vectors.json,
/// `jpegStripped`), so the kits' check and the engine's stay one rule.
#[test]
fn only_a_jpeg_with_image_data_alone_is_stripped() {
    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }
    let jfif = "FFE000104A46494600010100000100010000";
    let tables = "FFDB0004AAAAFFC0000500AAAAFFC4000400AA";
    let scan = "FFDA0002FFD9";
    let cases = [
        (format!("FFD8{jfif}{tables}{scan}"), true),
        // Fill bytes before a marker.
        (format!("FFD8FFFF{jfif}FFFF{tables}FFFF{scan}"), true),
        // An ICC profile and the Adobe segment are colour, not metadata.
        (
            format!("FFD8{jfif}FFE2000E4943435F50524F46494C4500{tables}{scan}"),
            true,
        ),
        (format!("FFD8FFEE000741646F6265{tables}{scan}"), true),
        // Exif, XMP, MPF, IPTC and comments are refused, before or after the tables.
        (
            format!("FFD8{jfif}FFE10008457869660000{tables}{scan}"),
            false,
        ),
        (
            format!("FFD8{jfif}{tables}FFE1000A687474703A2F2F6E73{scan}"),
            false,
        ),
        (
            format!("FFD8{jfif}FFE200084D5046000000{tables}{scan}"),
            false,
        ),
        (format!("FFD8{jfif}FFED00045043{tables}{scan}"), false),
        (format!("FFD8{jfif}FFFE0004AAAA{tables}{scan}"), false),
        // An APP0 that is not JFIF, a truncated header, no scan, not a JPEG.
        (format!("FFD8FFE000064A465858{tables}{scan}"), false),
        (format!("FFD8{jfif}FFDB0010AAAA"), false),
        (format!("FFD8{jfif}{tables}"), false),
        ("89504E470D0A1A0A".to_owned(), false),
        (String::new(), false),
    ];
    for (bytes, stripped) in cases {
        assert_eq!(jpeg_is_stripped(&hex(&bytes)), stripped, "{bytes}");
    }
}
