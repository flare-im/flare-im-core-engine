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

#[test]
fn only_plain_addresses_on_the_media_origin_become_cache_keys() {
    let base = "https://im.example.com/core";
    let avatar = "https://im.example.com/flare-media/avatars/app/u1/a.png";
    assert_eq!(
        public_media_cache_key(avatar, base).as_deref(),
        Some(avatar)
    );
    assert_eq!(
        public_media_cache_key(&format!(" {avatar} "), base).as_deref(),
        Some(avatar)
    );
    for refused in [
        "https://im.example.com/flare-media/a.png?X-Amz-Signature=abc",
        "https://im.example.com/flare-media/a.png#frag",
        "https://user:pw@im.example.com/a.png",
        "https://cdn.example.net/a.png",
        "http://im.example.com/a.png",
        "https://im.example.com:8443/a.png",
        "https://im.example.com/",
        "file:///tmp/a.png",
        "not a url",
    ] {
        assert_eq!(public_media_cache_key(refused, base), None, "{refused}");
    }
    assert_eq!(public_media_cache_key(avatar, "not a base"), None);
}
