//! Conversation avatars: an open list caches the avatar addresses its rows show and revises the
//! rows so they carry `avatarLocalPath`; a later list reads the copy without going online.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;

use super::harness::{CONVERSATION, Harness, Setup};
use crate::domain::media::port::{MediaServiceAdapter, ProcessedMedia, UploadProgressSink};
use crate::domain::{
    ConversationReader, ConversationWriter, MediaCacheEntryVo, MediaCacheStore,
    OpenConversationListViewRequest, UploadOptions, UploadedMedia, ViewDelta, ViewSnapshot,
};
use crate::error::Result;
use crate::events::SdkEvent;

const AVATAR: &str = "https://im.example.com/media/avatars/c1.png";

/// Media service and cache in one: a public address it is asked for lands in the cache.
#[derive(Default)]
struct Avatars {
    cached: Mutex<HashMap<String, String>>,
    asked: Mutex<Vec<String>>,
}

#[async_trait]
impl MediaServiceAdapter for Avatars {
    async fn upload(
        &self,
        _: ProcessedMedia,
        _: Option<UploadOptions>,
        _: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia> {
        unreachable!("a list only downloads")
    }

    async fn cache_public_url(&self, url: &str) -> Result<MediaCacheEntryVo> {
        self.asked.lock().unwrap().push(url.to_owned());
        let path = "/cache/avatar".to_owned();
        self.cached
            .lock()
            .unwrap()
            .insert(url.to_owned(), path.clone());
        Ok(MediaCacheEntryVo {
            file_id: url.to_owned(),
            local_path: path,
            mime_type: "image/png".into(),
            size_bytes: 1,
            updated_at_ms: 0,
        })
    }
}

#[async_trait]
impl MediaCacheStore for Avatars {
    async fn get_cached(&self, _: &str) -> Result<Option<MediaCacheEntryVo>> {
        unreachable!()
    }

    async fn cached_file_path(&self, key: &str) -> Result<Option<String>> {
        Ok(self.cached.lock().unwrap().get(key).cloned())
    }

    async fn put_bytes(&self, _: &str, _: &[u8], _: &str) -> Result<MediaCacheEntryVo> {
        unreachable!()
    }

    async fn remove(&self, _: &str) -> Result<()> {
        unreachable!()
    }

    async fn staging_dir(&self) -> Result<PathBuf> {
        unreachable!()
    }

    async fn put_file(&self, _: &str, _: &Path, _: &str, _: bool) -> Result<MediaCacheEntryVo> {
        unreachable!()
    }
}

fn list_request() -> OpenConversationListViewRequest {
    OpenConversationListViewRequest {
        conversation_limit: 20,
    }
}

#[tokio::test]
async fn an_open_list_caches_the_avatars_its_rows_show_and_revises_the_rows() {
    let media = Arc::new(Avatars::default());
    let h = Harness::with_media(
        Setup {
            page_size: 20,
            max_seq: 0,
            visible_after_seq: 0,
            server: &[],
            local: &[],
            coverage: &[],
        },
        Some((media.clone(), media.clone())),
    )
    .await;
    let mut conversation = h
        .stores
        .conversations
        .get(CONVERSATION)
        .await
        .unwrap()
        .unwrap();
    conversation.avatar_url = AVATAR.into();
    h.stores
        .conversations
        .save_one(&conversation)
        .await
        .unwrap();
    let mut events = h.bus.subscribe_raw();

    let opened = h.view.open_conversation_list(list_request()).await.unwrap();
    let ViewSnapshot::ConversationList(snapshot) = &opened.snapshot else {
        panic!("a list view opens with a list snapshot");
    };
    assert_eq!(snapshot.conversations[0].avatar_local_path, None);

    let revised = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            while let Ok(event) = events.try_recv() {
                if let SdkEvent::View(update) = event
                    && update.view_id == opened.view_id
                    && let Some(ViewDelta::ConversationList { ops, .. }) = update.delta
                    && let Some(row) = ops.into_iter().find_map(|op| op.item)
                {
                    return row;
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the list revises the row once its avatar is cached");
    assert_eq!(revised.avatar_local_path.as_deref(), Some("/cache/avatar"));
    assert_eq!(media.asked.lock().unwrap().as_slice(), [AVATAR]);

    // A later list carries the copy at once and asks nothing again.
    let again = h.view.open_conversation_list(list_request()).await.unwrap();
    let ViewSnapshot::ConversationList(snapshot) = &again.snapshot else {
        panic!("a list view opens with a list snapshot");
    };
    assert_eq!(
        snapshot.conversations[0].avatar_local_path.as_deref(),
        Some("/cache/avatar")
    );
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(media.asked.lock().unwrap().len(), 1);
}
