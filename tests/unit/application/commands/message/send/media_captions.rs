use super::{MediaResult, SendMedia, TestHarness};
use crate::application::commands::message::draft::Draft;
use crate::application::commands::session::SessionOperation;
use crate::domain::content::Elem;
use crate::domain::content::policy::preview_storage::decode_or_user_text;
use crate::domain::conversation::model::ConversationType;
use crate::domain::media::MediaSource;
use crate::domain::{Conversation, ConversationWriter, IMMessage, UploadedMedia};
use crate::infrastructure::persistence::MemoryUserProfileStore;
use crate::infrastructure::persistence::sqlite::{
    SqliteConversationRepo, SqliteMessageRepo, init_schema,
};
use crate::infrastructure::protocol::wire::content::build_draft;
use crate::runtime::executor::PlatformClock;
use crate::runtime::session::guard::SessionGuard;
use std::sync::Arc;
use tokio::sync::RwLock;

#[tokio::test]
async fn image_and_video_captions_survive_failed_upload_sqlite_resend_and_wire_decode() {
    for (description, expected) in [
        (Some("  一行\n  two  "), "一行\n  two"),
        (None, ""),
        (Some(" \t"), ""),
    ] {
        for kind in ["image", "video"] {
            check_retry(kind, description, expected).await;
        }
    }
}

async fn sqlite_sender() -> (TestHarness, Draft) {
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    init_schema(&pool).await.unwrap();
    let conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    conversations
        .save_one(&Conversation {
            conversation_id: "conv-media".into(),
            conversation_type: ConversationType::Group,
            channel_id: "channel".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let harness = TestHarness::with_stores(
        MediaResult::Failed,
        Arc::new(SqliteMessageRepo::new(pool)),
        conversations.clone(),
    );
    let builder = Draft::new(
        SessionOperation::new(Arc::new(SessionGuard::new(
            Arc::new(RwLock::new("hugo".into())),
            "draft",
        ))),
        conversations,
        Arc::new(MemoryUserProfileStore::new()),
        build_draft::<PlatformClock>,
    );
    (harness, builder)
}

async fn check_retry(kind: &str, description: Option<&str>, expected: &str) {
    let (harness, builder) = sqlite_sender().await;
    let (name, mime) = if kind == "image" {
        ("lake.png", "image/png")
    } else {
        ("lake.mp4", "video/mp4")
    };
    let path = format!("/tmp/{name}");
    let source = MediaSource::Path(path.clone());
    let draft = if kind == "image" {
        builder
            .create_image("conv-media", source, description, false)
            .await
    } else {
        builder
            .create_video("conv-media", source, description)
            .await
    }
    .unwrap();
    let id = draft.client_msg_id.clone();
    assert_media(&draft, kind, &id, &path, expected);
    harness.media.finish_upload().await;
    let failed = submit_and_read(&harness, draft).await;
    assert!(failed.local_state.failed);
    assert!(harness.queue.enqueued().await.is_empty());
    assert_media(&failed, kind, &id, &path, expected);

    *harness.media.result.lock().await = MediaResult::Uploaded(UploadedMedia {
        file_id: "uploaded-id".into(),
        file_name: name.into(),
        mime_type: mime.into(),
        size: 100,
        url: None,
        cdn_url: None,
    });
    let sent = submit_and_read(&harness, failed).await;
    assert_eq!(sent.local_state.upload_progress, 100);
    assert_media(&sent, kind, &id, "uploaded-id", expected);
    let [queued]: [IMMessage; 1] = harness.queue.enqueued().await.try_into().unwrap();
    let received = IMMessage::try_from(queued.to_proto()).unwrap();
    assert_media(&received, kind, &id, "uploaded-id", expected);
}

async fn submit_and_read(harness: &TestHarness, message: IMMessage) -> IMMessage {
    let id = message.client_msg_id.clone();
    let receipt = harness
        .usecase
        .submit(message.into(), SendMedia::UploadIfNeeded(None))
        .await
        .unwrap();
    assert_eq!(receipt.key.client_msg_id, id);
    harness.tasks.settle().await;
    let rows = harness
        .messages
        .get_by_conversation("conv-media", 0, 10)
        .await
        .unwrap();
    let [row]: [IMMessage; 1] = rows.try_into().expect("retry updates the same SQLite row");
    let summary = harness
        ._conversations
        .get("conv-media")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(summary.last_message_id.as_deref(), Some(id.as_str()));
    assert_eq!(summary.last_message_preview, row.text_for_storage());
    row
}

fn assert_media(message: &IMMessage, kind: &str, id: &str, locator: &str, expected: &str) {
    assert_eq!(message.client_msg_id, id);
    let (source, caption) = match message.content.as_ref().unwrap() {
        Elem::Image(image) if kind == "image" => {
            (&image.source.as_ref().unwrap().image_id, &image.description)
        }
        Elem::Video(video) if kind == "video" => (&video.video_id, &video.description),
        _ => panic!("expected {kind}"),
    };
    assert_eq!(source, locator);
    assert_eq!(caption, expected);
    let preview = decode_or_user_text(&message.text_for_storage().unwrap());
    assert_eq!(preview.k, format!("im.preview.{kind}"));
    assert_eq!(
        preview.a.description.as_deref(),
        (!expected.is_empty()).then_some(expected)
    );
}
