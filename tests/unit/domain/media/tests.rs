use super::*;

#[test]
fn media_destination_descriptor_is_typed_and_supports_path_payload() {
    let inline = MediaDestinationDescriptor::inline_display();
    assert_eq!(inline.kind, MediaDestinationKind::InlineDisplay);
    assert!(inline.path.is_none());

    let path = MediaDestinationDescriptor::path("/tmp/photo.jpg");
    assert_eq!(path.kind, MediaDestinationKind::Path);
    assert_eq!(path.path.as_deref(), Some("/tmp/photo.jpg"));

    let json = serde_json::to_value(MediaDestinationDescriptor::save_to_device())
        .expect("destination json");
    assert_eq!(json["kind"], "saveToDevice");
    assert!(json.get("path").is_none());
}
