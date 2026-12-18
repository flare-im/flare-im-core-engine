use flare_im_core_engine::client::IMClient;
use flare_im_core_engine::client::api::{
    AttachmentCandidate, AttachmentSource, PlanAttachmentsRequest,
};

fn candidate(name: &str, mime: &str, size_bytes: u64, header: &[u8]) -> AttachmentCandidate {
    AttachmentCandidate {
        name: name.into(),
        mime_type: Some(mime.into()),
        size_bytes,
        header: header.to_vec(),
        source: AttachmentSource::Drop,
    }
}

fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut header = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header
}

#[tokio::test]
async fn plans_mixed_attachments_with_input_order_and_limits() {
    let png = png_header(320, 240);
    let mut screenshot = candidate("Screenshot", "", 100, &png);
    screenshot.source = AttachmentSource::Paste;
    let candidates = vec![
        screenshot,
        candidate("a.png", "image/png", 100, &png),
        candidate("movie.mov", "video/quicktime", 100, b"\0\0\0\x18ftypqt  "),
        candidate("b.png", "", 100, &png),
        candidate("huge.pdf", "application/pdf", 104_857_601, b"%PDF"),
        candidate("c.png", "", 100, &png),
        candidate("app.exe", "", 100, b"MZ"),
        candidate("wide.png", "", 100, &png_header(8001, 5000)),
        candidate("notes.txt", "text/plain", 4, b"note"),
        candidate("10.png", "", 100, &png),
    ];
    let client = IMClient::new();
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    client
        .init(
            None,
            Some(flare_im_core_engine::prelude::SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    client
        .prepare(
            "attachment-test",
            flare_im_core_engine::client::LoginDbKind::provided(
                flare_im_core_engine::storage::in_memory_im_provider(),
            ),
        )
        .await
        .unwrap();
    let plan = client
        .connected_apis()
        .await
        .unwrap()
        .media_api
        .plan_attachments(PlanAttachmentsRequest { candidates })
        .await
        .unwrap();
    client.uninit().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(plan.album, [0, 1, 3, 5]);
    assert_eq!(
        plan.messages
            .iter()
            .map(|item| item.index)
            .collect::<Vec<_>>(),
        [2, 8]
    );
    assert_eq!(
        plan.rejected
            .iter()
            .map(|item| (item.index, item.reason_code.as_str(), item.limit))
            .collect::<Vec<_>>(),
        [
            (4, "flare.media.attachment_too_large", Some(104_857_600)),
            (6, "flare.media.attachment_type_unsupported", None),
            (
                7,
                "flare.media.attachment_too_many_pixels",
                Some(40_000_000)
            ),
            (9, "flare.media.attachment_count_exceeded", Some(9)),
        ],
    );
}
