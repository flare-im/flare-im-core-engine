use super::*;
use crate::domain::MediaDestinationDescriptor;

#[test]
fn sink_capabilities_match_destination_descriptors() {
    let save_only = MediaSinkCapabilities::save_to_device();

    assert!(save_only.supports(&MediaDestinationDescriptor::save_to_device()));
    assert!(!save_only.supports(&MediaDestinationDescriptor::inline_display()));
    assert!(!save_only.supports(&MediaDestinationDescriptor::bytes()));
}
