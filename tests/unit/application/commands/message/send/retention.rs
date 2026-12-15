use super::*;
use flare_im_core_protocol::common::{
    ContentVisibility, MessageRetentionLifecycle, MessageRetentionState, RetentionMode,
};
use serde_json::{Value, json};

fn retained(message: &IMMessage) -> IMMessage {
    let mut draft = serde_json::to_value(message).unwrap();
    draft["retentionPolicy"] = json!("afterRead");
    serde_json::from_value(draft).unwrap()
}

#[tokio::test]
async fn retained_image_uses_no_upload_or_reusable_source() {
    let harness = TestHarness::new(MediaResult::Failed);
    harness.media.finish_upload().await;
    let locator = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let draft = with_upload(
        bare_message(ContentBuilder::image(locator).build()),
        MediaSource::Blob(locator.into()),
    );
    harness
        .usecase
        .submit(retained(&draft).into(), SendMedia::UploadIfNeeded(None))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), harness.tasks.settle())
        .await
        .unwrap();
    assert!(!*harness.media.started_rx.borrow());
    let entries = harness.queue.enqueued().await;
    assert_eq!(entries.len(), 1);
    let message = &entries[0];
    assert!(message.local_state.pending_uploads.is_empty());
    assert!(!serde_json::to_string(message).unwrap().contains("iVBOR"));
    assert!(
        message
            .encoded_content
            .windows(8)
            .any(|w| w == b"\x89PNG\r\n\x1a\n")
    );
    let policy = message.retention_policy.as_ref().unwrap();
    assert_eq!(policy.expire_after_seconds, Some(0));
    assert_eq!(policy.mode(), RetentionMode::AfterRead);
}

#[tokio::test]
async fn retained_text_preserves_ten_second_policy_and_no_preview() {
    let harness = TestHarness::new(MediaResult::Failed);
    let draft = retained(&bare_message(ContentBuilder::text("private text").build()));
    harness
        .usecase
        .submit(draft.into(), SendMedia::UploadIfNeeded(None))
        .await
        .unwrap();
    let entries = harness.queue.enqueued().await;
    let message = &entries[0];
    let policy = message.retention_policy.as_ref().unwrap();
    assert_eq!(policy.expire_after_seconds, Some(10));
    assert_eq!(policy.mode(), RetentionMode::AfterRead);
    assert_eq!(
        policy.visibility_after_expiration(),
        ContentVisibility::Purged
    );
    assert!(message.text_preview.is_empty());
    assert!(
        message
            .encoded_content
            .windows(12)
            .any(|w| w == b"private text")
    );
}

#[tokio::test]
async fn retained_expired_projection_rejects_stale_available_visibility_and_hides_content() {
    let harness = TestHarness::new(MediaResult::Failed);
    let mut message = bare_message(ContentBuilder::text("secret").build());
    message.server_id = "retained".into();
    message.retention_state = Some(MessageRetentionState {
        lifecycle: MessageRetentionLifecycle::Expired as i32,
        content_visibility: ContentVisibility::Available as i32,
        expired_at: Some(2000),
        ..Default::default()
    });
    harness.messages.save_one(&message).await.unwrap();
    let stored = harness.messages.get("retained").await.unwrap().unwrap();
    let projection = serde_json::to_value(&stored).unwrap();
    assert_eq!(projection["retentionState"]["lifecycle"], "expired");
    assert_eq!(projection["retentionState"]["expiredAt"], 2000);
    assert_eq!(projection["content"], Value::Null);
    assert!(stored.encoded_content.is_empty());
    assert!(
        harness
            .messages
            .search("secret", 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!projection.to_string().contains("secret"));
}

#[test]
fn retained_unknown_policy_cannot_silently_send_an_ordinary_message() {
    let mut draft =
        serde_json::to_value(bare_message(ContentBuilder::text("hidden").build())).unwrap();
    draft["retentionPolicy"] = json!("bad-mode");
    assert!(serde_json::from_value::<IMMessage>(draft).is_err());
}

#[tokio::test]
async fn retained_invalid_sources_cannot_upload_or_fall_back_to_a_regular_image() {
    let harness = TestHarness::new(MediaResult::Failed);
    harness.media.finish_upload().await;
    for source in [
        MediaSource::Blob("data:image/png;base64,aGVsbG8=".into()),
        MediaSource::Blob("data:image/jpeg;base64,(".into()),
        MediaSource::Path("local.png".into()),
        MediaSource::Uploaded {
            id: "remote-id".into(),
        },
    ] {
        let draft = with_upload(
            bare_message(ContentBuilder::image(source.locator()).build()),
            source,
        );
        let result = harness
            .usecase
            .submit(retained(&draft).into(), SendMedia::UploadIfNeeded(None))
            .await;
        assert!(result.is_err());
    }
    assert!(harness.queue.enqueued().await.is_empty());
    assert!(!*harness.media.started_rx.borrow());
}
