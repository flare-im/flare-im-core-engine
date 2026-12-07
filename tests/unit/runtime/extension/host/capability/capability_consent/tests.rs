use super::*;
use flare_im_plugin_sdk_protocol::ui::{LocationOnceParams, RtcSessionParams, UiRtcMedia};

#[test]
fn the_manifest_major_is_the_compatibility_class_of_the_version() {
    assert_eq!(manifest_major("2.4.1"), "2");
    assert_eq!(manifest_major("v10.0.0-rc.1"), "10");
    assert_eq!(manifest_major("0.9.3"), "0.9");
    assert_eq!(manifest_major("0.10.0+build.7"), "0.10");
    assert_eq!(manifest_major("1"), "1");
    assert_eq!(manifest_major("nightly"), "raw-nightly");
    assert_eq!(manifest_major("  "), "unknown");
}

#[test]
fn a_fine_location_and_screen_sharing_are_more_sensitive() {
    let coarse = NativeParams::LocationOnce(LocationOnceParams {
        precision: UiLocationPrecision::Coarse,
    });
    let fine = NativeParams::LocationOnce(LocationOnceParams {
        precision: UiLocationPrecision::Fine,
    });
    assert_eq!(
        consent_level(NativeCapability::LocationOnce, Some(&coarse)),
        0
    );
    assert_eq!(
        consent_level(NativeCapability::LocationOnce, Some(&fine)),
        1
    );
    let screen = NativeParams::RtcSession(RtcSessionParams {
        media: vec![UiRtcMedia::Audio, UiRtcMedia::Screen],
    });
    assert_eq!(
        consent_level(NativeCapability::RtcSession, Some(&screen)),
        2
    );
    assert_eq!(consent_level(NativeCapability::DocumentCapture, None), 0);
}
