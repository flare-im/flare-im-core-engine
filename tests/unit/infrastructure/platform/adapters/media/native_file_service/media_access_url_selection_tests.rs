use super::*;

#[test]
fn pick_download_url_prefers_core_media_url_over_cdn_hint() {
    let access = MediaAccessUrl {
        url: "http://127.0.0.1:29000/flare-media/private.png?X-Amz-Signature=ok".to_string(),
        cdn_url: Some("http://127.0.0.1:29000/flare-media/private.png".to_string()),
    };

    assert_eq!(
        pick_download_url(&access),
        "http://127.0.0.1:29000/flare-media/private.png?X-Amz-Signature=ok"
    );
}

#[test]
fn pick_download_url_uses_cdn_hint_only_when_core_url_is_absent() {
    let access = MediaAccessUrl {
        url: " ".to_string(),
        cdn_url: Some("http://127.0.0.1:29000/flare-media/public.png".to_string()),
    };

    assert_eq!(
        pick_download_url(&access),
        "http://127.0.0.1:29000/flare-media/public.png"
    );
}
