use super::*;

#[derive(Default)]
struct RevokedMedia(std::sync::Mutex<Vec<String>>);

#[async_trait]
impl crate::domain::MediaCacheInvalidator for RevokedMedia {
    async fn invalidate(&self, file_id: &str) -> Result<()> {
        self.0.lock().unwrap().push(file_id.to_owned());
        if file_id == "cover-fails" {
            return Err(crate::error::CoreSdkError::system("cache unavailable"));
        }
        Ok(())
    }
}

#[tokio::test]
async fn media_revocation_applies_without_an_open_timeline_and_only_once_per_event() {
    use crate::content::ContentBuilder;
    use flare_im_core_protocol::common::{ImageInfo, Message, message_content::Content};
    let bus = EventBus::new();
    let deduper = EventDeduper::new(Some(64));
    let cache = Arc::new(RevokedMedia::default());
    let mut stores = crate::infrastructure::persistence::memory_im::in_memory_im_provider();
    stores.media_cache_invalidation = Some(cache.clone());
    for (seq, id, content) in [
        (
            1,
            "recall",
            ContentBuilder::image_with_thumbnail("original", "thumbnail"),
        ),
        (
            2,
            "delete",
            ContentBuilder::image_group(
                ["album-a", "album-b", "album-a"]
                    .into_iter()
                    .map(|id| ImageInfo {
                        image_id: id.into(),
                        ..Default::default()
                    })
                    .collect(),
            ),
        ),
        (3, "private", ContentBuilder::image("private-picture")),
        (4, "offline", ContentBuilder::video("offline-video")),
    ] {
        let mut built = content.build();
        if let Some(Content::Video(video)) = built.inner.content.as_mut() {
            video.cover = Some(ImageInfo {
                image_id: "cover-fails".into(),
                ..Default::default()
            });
        }
        let message = IMMessage::try_from(Message {
            server_id: id.to_owned(),
            client_msg_id: format!("client-{id}"),
            conversation_id: "closed-conversation".to_owned(),
            conversation_seq: seq,
            sender_id: "u2".to_owned(),
            message_type: built.message_type as i32,
            content: Some(built.inner),
            ..Default::default()
        })
        .unwrap();
        stores.messages.save_one(&message).await.unwrap();
    }
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        None,
        Some(stores.clone()),
        Arc::new(RwLock::new("u1".to_owned())),
        deduper.clone(),
        test_notification_pipeline(bus.clone()),
        MetricsRecorder::disabled(),
    );
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        deduper,
        test_notification_pipeline(bus),
    );
    let recall = |id: &str| {
        ProtoEventPayload::Recall(MessageRecallEvent {
            server_msg_id: id.to_owned(),
            ..Default::default()
        })
    };
    let delete = |id: &str, scope| {
        ProtoEventPayload::Delete(MessageDeleteEvent {
            server_msg_id: id.to_owned(),
            scope: Some(scope),
            target_user_id: (scope == 1).then(|| "u1".to_owned()),
            ..Default::default()
        })
    };
    let event = |seq, id: &str, payload| Event {
        event_id: format!("event-{id}"),
        conversation_id: "closed-conversation".to_owned(),
        conversation_seq: seq,
        payload: Some(payload),
        ..Default::default()
    };
    let events = [
        event(5, "recall", recall("recall")),
        event(6, "delete", delete("delete", 2)),
        event(7, "private", delete("private", 1)),
    ];
    for e in &events {
        dispatcher
            .dispatch(DownlinkPayload::Event(e.clone()))
            .await
            .unwrap();
    }
    assert_eq!(
        *cache.0.lock().unwrap(),
        ["original", "thumbnail", "album-a", "album-b"]
    );
    let offline = event(8, "offline", recall("offline"));
    let replay = [
        events[0].clone(),
        events[1].clone(),
        offline.clone(),
        offline,
    ];
    assert_eq!(
        sync_apply.apply_critical_events("u1", &replay).await,
        [5, 6, 8, 8]
    );
    assert_eq!(
        *cache.0.lock().unwrap(),
        [
            "original",
            "thumbnail",
            "album-a",
            "album-b",
            "cover-fails",
            "offline-video"
        ]
    );
    assert!(
        stores
            .messages
            .get("recall")
            .await
            .unwrap()
            .unwrap()
            .is_recalled
    );
    assert!(
        stores
            .messages
            .get("offline")
            .await
            .unwrap()
            .unwrap()
            .is_recalled
    );
    assert!(stores.messages.get("delete").await.unwrap().is_none());
    assert!(stores.messages.get("private").await.unwrap().is_none());
}
