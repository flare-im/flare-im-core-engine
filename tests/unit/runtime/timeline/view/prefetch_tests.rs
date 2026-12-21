//! Window prefetch: an open window downloads the pictures its rows show that are not on this
//! device yet, and each finished file revises its row so it carries `localPath`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;

use super::harness::{CONVERSATION, Harness, Setup, row};
use crate::domain::content::model::message_elem::{
    ImageElem, ImageGroupElem, ImageGroupThumbnailElem, ImageInfoElem,
};
use crate::domain::media::port::{
    MediaServiceAdapter, MessageMediaReference, ProcessedMedia, UploadProgressSink,
};
use crate::domain::{Elem, IMMessage, MediaCacheEntryVo, MediaCacheStore, MessageWriter};
use crate::domain::{UploadOptions, UploadedMedia};
use crate::error::{CoreSdkError, ErrorCode, Result};

/// Media service and cache in one: a download puts the file in the cache the rows read.
#[derive(Default)]
pub(super) struct Media {
    cached: Mutex<HashMap<String, String>>,
    /// (file id, conversation, seq) of each download asked for.
    asked: Mutex<Vec<(String, String, i64)>>,
    refused: Option<(&'static str, ErrorCode)>,
}

impl Media {
    pub(super) fn refusing(file_id: &'static str, code: ErrorCode) -> Self {
        Self {
            refused: Some((file_id, code)),
            ..Self::default()
        }
    }
}

#[async_trait]
impl MediaServiceAdapter for Media {
    async fn upload(
        &self,
        _: ProcessedMedia,
        _: Option<UploadOptions>,
        _: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia> {
        unreachable!("a window only downloads")
    }

    async fn cache_remote_media(
        &self,
        file_id: &str,
        _: i32,
        reference: Option<&MessageMediaReference>,
    ) -> Result<MediaCacheEntryVo> {
        let reference = reference.expect("a row's media is fetched by its message");
        self.asked.lock().unwrap().push((
            file_id.to_owned(),
            reference.conversation_id().to_owned(),
            reference.message_seq(),
        ));
        if let Some((refused, code)) = self.refused
            && refused == file_id
        {
            return Err(CoreSdkError::localized(code, "refused"));
        }
        let path = format!("/cache/{file_id}");
        self.cached
            .lock()
            .unwrap()
            .insert(file_id.to_owned(), path.clone());
        Ok(MediaCacheEntryVo {
            file_id: file_id.to_owned(),
            local_path: path,
            mime_type: "image/png".into(),
            size_bytes: 1,
            updated_at_ms: 0,
        })
    }
}

#[async_trait]
impl MediaCacheStore for Media {
    async fn get_cached(&self, _: &str) -> Result<Option<MediaCacheEntryVo>> {
        unreachable!()
    }

    async fn cached_file_path(&self, file_id: &str) -> Result<Option<String>> {
        Ok(self.cached.lock().unwrap().get(file_id).cloned())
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

fn picture(image_id: &str) -> ImageInfoElem {
    ImageInfoElem {
        uuid: image_id.into(),
        image_id: image_id.into(),
        url: String::new(),
        mime_type: "image/png".into(),
        size: 1,
        width: 0,
        height: 0,
        format: Default::default(),
        animated: false,
        blurhash: String::new(),
        local_path: None,
        placeholder_data_url: None,
    }
}

fn with_content(seq: u64, content: Elem) -> IMMessage {
    let mut message = row(seq);
    message.content = Some(content);
    message
}

fn image(source: &str, thumbnail: Option<&str>) -> Elem {
    Elem::Image(ImageElem {
        source: Some(picture(source)),
        thumbnail: thumbnail.map(picture),
        description: String::new(),
        duration_ms: None,
    })
}

pub(super) async fn window(media: Arc<Media>) -> Harness {
    let h = Harness::with_media(
        Setup {
            page_size: 40,
            max_seq: 4,
            visible_after_seq: 0,
            server: &[[1, 4]],
            local: &[[1, 4]],
            coverage: &[[1, 4]],
        },
        Some((media.clone(), media)),
    )
    .await;
    let album = Elem::ImageGroup(ImageGroupElem {
        thumbnails: vec![ImageGroupThumbnailElem {
            image_index: 1,
            thumbnail: picture("a2-thumb"),
        }],
        images: vec![picture("a1"), picture("a2")],
        description: String::new(),
        metadata: Default::default(),
    });
    h.stores
        .messages
        .save_batch(&[
            with_content(2, image("full", Some("thumb"))),
            with_content(3, image("bare", None)),
            with_content(4, album),
        ])
        .await
        .unwrap();
    h
}

/// Settles the window until `done` holds for its rows.
async fn settle_until(h: &Harness, done: impl Fn(&[IMMessage]) -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            h.settle().await;
            if done(&h.window_rows().await) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the window rows reach the expected state");
}

fn local_paths(rows: &[IMMessage]) -> Vec<(u64, Vec<Option<String>>)> {
    rows.iter()
        .filter_map(|row| {
            let paths = match row.content.as_ref()? {
                Elem::Image(image) => [&image.source, &image.thumbnail]
                    .into_iter()
                    .flatten()
                    .map(|info| info.local_path.clone())
                    .collect(),
                Elem::ImageGroup(album) => album
                    .images
                    .iter()
                    .chain(album.thumbnails.iter().map(|entry| &entry.thumbnail))
                    .map(|info| info.local_path.clone())
                    .collect(),
                _ => return None,
            };
            Some((row.conversation_seq, paths))
        })
        .collect()
}

fn cached(id: &str) -> Option<String> {
    Some(format!("/cache/{id}"))
}

#[tokio::test]
async fn an_open_window_fetches_what_its_rows_show_and_revises_each_row() {
    let media = Arc::new(Media::default());
    media
        .cached
        .lock()
        .unwrap()
        .insert("a1".into(), "/cache/a1".into());
    let h = window(media.clone()).await;

    h.open().await;
    settle_until(&h, |rows| {
        local_paths(rows)
            == vec![
                (2, vec![None, cached("thumb")]),
                (3, vec![cached("bare")]),
                (4, vec![cached("a1"), cached("a2"), cached("a2-thumb")]),
            ]
    })
    .await;

    // The thumbnail stands in for its picture, a picture without one is fetched itself, and a
    // copy already on this device is not fetched again; each by the message that shows it.
    let mut asked = media.asked.lock().unwrap().clone();
    asked.sort();
    assert_eq!(
        asked,
        vec![
            ("a2".to_owned(), CONVERSATION.to_owned(), 4),
            ("a2-thumb".to_owned(), CONVERSATION.to_owned(), 4),
            ("bare".to_owned(), CONVERSATION.to_owned(), 3),
            ("thumb".to_owned(), CONVERSATION.to_owned(), 2),
        ]
    );
}

#[tokio::test]
async fn a_refused_file_is_not_asked_for_again_by_later_updates() {
    let media = Arc::new(Media::refusing("a2-thumb", ErrorCode::PermissionDenied));
    let h = window(media.clone()).await;

    h.open().await;
    settle_until(&h, |rows| {
        local_paths(rows)[0].1 == vec![None, cached("thumb")]
    })
    .await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while media.asked.lock().unwrap().len() < 4 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    // Revising the album row (a1 arrived) publishes it again; the refusal stands.
    settle_until(&h, |rows| {
        local_paths(rows)[2].1 == vec![cached("a1"), cached("a2"), None]
    })
    .await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    let asked_thumbnail = media
        .asked
        .lock()
        .unwrap()
        .iter()
        .filter(|(id, ..)| id == "a2-thumb")
        .count();
    assert_eq!(asked_thumbnail, 1);
}

#[tokio::test]
async fn a_gallery_fetches_the_originals_around_its_picture_once() {
    let media = Arc::new(Media::default());
    let h = window(media.clone()).await;
    h.open().await;
    settle_until(&h, |rows| {
        local_paths(rows)[2].1 == vec![cached("a1"), cached("a2"), cached("a2-thumb")]
    })
    .await;
    let window_asks = media.asked.lock().unwrap().len();

    // Opened on the bare picture: its file and the album's are here already; the picture before
    // it still shows only its thumbnail, so its original is fetched and its row revised.
    let gallery = |message_id: &str| crate::domain::PrefetchGalleryRequest {
        view_id: h.view_id(),
        message_id: message_id.to_owned(),
    };
    h.view.prefetch_gallery(gallery("s3")).await.unwrap();
    settle_until(&h, |rows| {
        local_paths(rows)[0].1 == vec![cached("full"), cached("thumb")]
    })
    .await;
    // Paging back to it asks for nothing new.
    h.view.prefetch_gallery(gallery("m2")).await.unwrap();
    h.settle().await;
    let asked = media.asked.lock().unwrap()[window_asks..].to_vec();
    assert_eq!(asked, vec![("full".to_owned(), CONVERSATION.to_owned(), 2)]);

    let refusal = |result: Result<()>| result.unwrap_err().reason().to_owned();
    assert_eq!(
        refusal(h.view.prefetch_gallery(gallery("s9")).await),
        "sdk.view.message_not_in_view"
    );
    let closed = crate::domain::PrefetchGalleryRequest {
        view_id: "no-such-view".into(),
        message_id: "s3".into(),
    };
    assert_eq!(
        refusal(h.view.prefetch_gallery(closed).await),
        "sdk.view.not_open"
    );
}
