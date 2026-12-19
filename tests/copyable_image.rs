use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use flare_im_core_engine::client::api::CopyableImageRequest;
use flare_im_core_engine::client::{IMClient, LoginDbKind};
use flare_im_core_engine::model::media::port::{
    ClipboardImageTicket, MediaServiceAdapter, MessageMediaReference,
};
use flare_im_core_engine::model::message::{IMMessage, MessageStatus, MessageType};
use flare_im_core_engine::model::{Elem, MediaResolvedAccess};
use flare_im_core_engine::prelude::SdkConfigOverlay;
use flare_im_core_engine::storage::{StoreProvider, in_memory_im_provider};
use flare_im_core_engine::{ErrorCode, Result};
use flare_im_core_protocol::common::{MessageRetentionPolicy, RetentionMode};
use image::{DynamicImage, Frame, GrayImage, ImageFormat, ImageReader, Luma, Rgba, RgbaImage};
use serde_json::json;

#[path = "copyable_image/bounded_read.rs"]
mod bounded_read;

#[derive(Default)]
struct CachedImages {
    root: PathBuf,
    reads: Mutex<Vec<(String, i64)>>,
    variants: Mutex<Vec<(&'static str, String, i64)>>,
}

#[async_trait]
impl MediaServiceAdapter for CachedImages {
    async fn upload(
        &self,
        _: flare_im_core_engine::model::media::port::ProcessedMedia,
        _: Option<flare_im_core_engine::client::UploadOptions>,
        _: Option<flare_im_core_engine::model::media::port::UploadProgressSink>,
    ) -> Result<flare_im_core_engine::model::UploadedMedia> {
        panic!("copy never uploads")
    }

    async fn resolve_media_access_with_reference(
        &self,
        file_id: &str,
        _: i32,
        reference: Option<&MessageMediaReference>,
    ) -> Result<MediaResolvedAccess> {
        let reference = reference.unwrap();
        assert_eq!(reference.conversation_id(), "conversation");
        self.reads
            .lock()
            .unwrap()
            .push((file_id.into(), reference.message_seq()));
        let path = self.root.join(file_id);
        Ok(MediaResolvedAccess {
            source: "local".into(),
            local_path: Some(path.display().to_string()),
            remote: None,
        })
    }

    async fn resolve_clipboard_image(
        &self,
        file_id: &str,
        reference: &MessageMediaReference,
    ) -> Result<Option<ClipboardImageTicket>> {
        assert_eq!(reference.conversation_id(), "conversation");
        let mut calls = self.variants.lock().unwrap();
        let seq = reference.message_seq();
        calls.push(("resolve", file_id.into(), seq));
        assert_eq!(file_id, "over-limit");
        assert!([3, 4].contains(&seq));
        if !calls.contains(&("prepare", file_id.into(), seq)) {
            return Ok(None);
        }
        Ok(Some(ClipboardImageTicket {
            url: "https://private.invalid/signed".into(),
            expires_at_ms: u64::MAX,
            byte_size: std::fs::metadata(self.root.join("historical"))
                .unwrap()
                .len()
                .try_into()
                .unwrap(),
            width: 2560,
            height: 1,
        }))
    }

    async fn prepare_clipboard_image(
        &self,
        file_id: &str,
        reference: &MessageMediaReference,
    ) -> Result<()> {
        self.variants
            .lock()
            .unwrap()
            .push(("prepare", file_id.into(), reference.message_seq()));
        Ok(())
    }

    async fn read_clipboard_image(&self, ticket: &ClipboardImageTicket) -> Result<Vec<u8>> {
        assert_eq!(ticket.url, "https://private.invalid/signed");
        Ok(std::fs::read(self.root.join("historical")).unwrap())
    }
}

fn image_info(id: &str) -> serde_json::Value {
    json!({"imageId": id, "uuid": "", "url": "", "mimeType": "", "size": 0, "width": 0, "height": 0})
}

fn message(id: &str, seq: u64, kind: MessageType, content: serde_json::Value) -> IMMessage {
    IMMessage {
        server_id: id.into(),
        client_msg_id: format!("local-{id}"),
        conversation_id: "conversation".into(),
        conversation_seq: seq,
        message_type: kind,
        content: Some(serde_json::from_value::<Elem>(content).unwrap()),
        status: MessageStatus::Sent,
        ..Default::default()
    }
}

fn png(root: &Path, id: &str, width: u32, color: [u8; 4]) {
    let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(width, 1, Rgba(color)));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png).unwrap();
    std::fs::write(root.join(id), bytes.into_inner()).unwrap();
}

async fn prepared_client(root: &Path, stores: StoreProvider, cache: Arc<CachedImages>) -> IMClient {
    let client = IMClient::builder()
        .stores(stores.clone())
        .media_service(cache)
        .build()
        .unwrap();
    client
        .init(
            None,
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    client
        .prepare("copy-test", LoginDbKind::provided(stores))
        .await
        .unwrap();
    client
}

#[tokio::test]
async fn copies_requested_album_and_quoted_images_and_blocks_restricted_content() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&root).unwrap();
    png(&root, "first", 1, [1, 2, 3, 255]);
    png(&root, "second", 2, [4, 5, 6, 255]);
    let mut gif = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
        for color in [[255, 0, 0, 255], [0, 0, 255, 255]] {
            encoder
                .encode_frame(Frame::new(RgbaImage::from_pixel(1, 1, Rgba(color))))
                .unwrap();
        }
    }
    std::fs::write(root.join("animated"), gif).unwrap();
    std::fs::write(root.join("broken"), b"invalid image").unwrap();
    let album = json!({"contentType":"image_group","images":[image_info("first"),image_info("second")],"description":"","metadata":{}});
    let quoted = json!({"contentType":"image","description":"","source":image_info("animated")});
    let fallback = json!({"contentType":"image","description":"","source":image_info("broken"),"thumbnail":image_info("second")});
    let mut once = message("once", 3, MessageType::Image, quoted.clone());
    once.retention_policy = Some(MessageRetentionPolicy {
        mode: RetentionMode::AfterRead.into(),
        ..Default::default()
    });
    let mut recalled = message("recalled", 6, MessageType::Image, quoted.clone());
    recalled.is_recalled = true;
    let mut expired = message("expired", 7, MessageType::Image, quoted.clone());
    expired.retention_policy = Some(MessageRetentionPolicy {
        mode: RetentionMode::TimeToLive.into(),
        expire_at: Some(1),
        ..Default::default()
    });
    let stores = in_memory_im_provider();
    stores.messages.save_batch(&[
        message("album", 1, MessageType::ImageGroup, album),
        message("original", 2, MessageType::Image, quoted.clone()),
        once,
        message("quote", 4, MessageType::Quote, json!({
            "contentType":"quote","quotedMessageId":"original","quotedSenderId":"sender","quotedTextPreview":"","quotedContent":quoted,
            "currentContent":{"contentType":"image","description":"","source":image_info("first")}
        })),
        message("fallback", 5, MessageType::Image, fallback),
        recalled,
        expired,
    ]).await.unwrap();
    let cache = Arc::new(CachedImages {
        root: root.clone(),
        ..Default::default()
    });
    let client = prepared_client(&root, stores, cache.clone()).await;
    let media = client.connected_apis().await.unwrap().media_api;

    for (id, index, quoted, width, color) in [
        ("album", Some(1), false, 2, [4, 5, 6, 255]),
        ("quote", None, true, 1, [255, 0, 0, 255]),
    ] {
        let response = media
            .copyable_image(CopyableImageRequest {
                message_id: id.into(),
                image_index: index,
                quoted,
            })
            .await
            .unwrap();
        assert_eq!((response.width, response.height), (width, 1));
        let decoded = image::load_from_memory_with_format(&response.bytes, ImageFormat::Png)
            .unwrap()
            .into_rgba8();
        assert_eq!(decoded.get_pixel(0, 0).0, color);
    }
    for (id, reason) in [
        ("once", "flare.media.image_copy_after_read"),
        ("recalled", "flare.media.image_copy_recalled"),
        ("expired", "flare.media.image_copy_expired"),
    ] {
        let error = media
            .copyable_image(CopyableImageRequest {
                message_id: id.into(),
                image_index: None,
                quoted: false,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), Some(ErrorCode::PermissionDenied));
        assert_eq!(error.as_localized().unwrap().reason, reason);
    }
    let broken = media
        .copyable_image(CopyableImageRequest {
            message_id: "fallback".into(),
            image_index: None,
            quoted: false,
        })
        .await
        .unwrap_err();
    assert_eq!(broken.code(), Some(ErrorCode::MessageFormatError));
    assert!(cache.variants.lock().unwrap().is_empty());
    assert_eq!(
        cache.reads.lock().unwrap().as_slice(),
        [
            ("second".into(), 1),
            ("animated".into(), 2),
            ("broken".into(), 5),
        ]
    );
    client.uninit().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn copies_original_at_pixel_limit_and_uses_only_the_referenced_preview_above_it() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&root).unwrap();
    for (id, width) in [("at-limit", 8000), ("over-limit", 8001)] {
        GrayImage::from_pixel(width, 5000, Luma([23]))
            .save_with_format(root.join(id), ImageFormat::Png)
            .unwrap();
    }
    png(&root, "preview", 3000, [4, 5, 6, 255]);
    png(&root, "small", 800, [20, 21, 22, 255]);
    png(&root, "historical", 2560, [30, 31, 32, 128]);
    let stores = in_memory_im_provider();
    stores
        .messages
        .save_batch(&[
            message(
                "at-boundary",
                1,
                MessageType::Image,
                json!({"contentType":"image","description":"","source":image_info("at-limit"),"thumbnail":image_info("preview")}),
            ),
            message(
                "with-preview",
                2,
                MessageType::ImageGroup,
                json!({"contentType":"image_group","images":[image_info("at-limit"),image_info("over-limit")],
                    "thumbnails":[{"imageIndex":1,"thumbnail":image_info("preview")}],"description":"","metadata":{}}),
            ),
            message(
                "without-preview",
                3,
                MessageType::Image,
                json!({"contentType":"image","description":"","source":image_info("over-limit")}),
            ),
            message(
                "small-preview",
                4,
                MessageType::Image,
                json!({"contentType":"image","description":"","source":image_info("over-limit"),"thumbnail":image_info("small")}),
            ),
        ])
        .await
        .unwrap();
    let cache = Arc::new(CachedImages {
        root: root.clone(),
        ..Default::default()
    });
    let client = prepared_client(&root, stores, cache.clone()).await;
    let media = client.connected_apis().await.unwrap().media_api;
    let copy = |id: &str, image_index| {
        media.copyable_image(CopyableImageRequest {
            message_id: id.into(),
            image_index,
            quoted: false,
        })
    };

    let original = copy("at-boundary", None).await.unwrap();
    assert_eq!((original.width, original.height), (8000, 5000));
    let reader = ImageReader::with_format(Cursor::new(original.bytes), ImageFormat::Png);
    assert_eq!(reader.into_dimensions().unwrap(), (8000, 5000));

    let preview = copy("with-preview", Some(1)).await.unwrap();
    assert_eq!((preview.width, preview.height), (2560, 1));
    let decoded = image::load_from_memory_with_format(&preview.bytes, ImageFormat::Png)
        .unwrap()
        .into_rgba8();
    assert_eq!(decoded.dimensions(), (2560, 1));
    assert_eq!(decoded.get_pixel(0, 0).0, [4, 5, 6, 255]);

    for id in ["without-preview", "small-preview", "without-preview"] {
        let historical = copy(id, None).await.unwrap();
        assert_eq!((historical.width, historical.height), (2560, 1));
        let decoded = image::load_from_memory_with_format(&historical.bytes, ImageFormat::Png)
            .unwrap()
            .into_rgba8();
        assert_eq!(decoded.get_pixel(0, 0).0, [30, 31, 32, 128]);
    }
    assert_eq!(
        cache.variants.lock().unwrap().as_slice(),
        [
            ("resolve", "over-limit".into(), 3),
            ("prepare", "over-limit".into(), 3),
            ("resolve", "over-limit".into(), 3),
            ("resolve", "over-limit".into(), 4),
            ("prepare", "over-limit".into(), 4),
            ("resolve", "over-limit".into(), 4),
            ("resolve", "over-limit".into(), 3),
        ]
    );
    assert_eq!(
        cache.reads.lock().unwrap().as_slice(),
        [
            ("at-limit".into(), 1),
            ("over-limit".into(), 2),
            ("preview".into(), 2),
            ("over-limit".into(), 3),
            ("over-limit".into(), 4),
            ("small".into(), 4),
            ("over-limit".into(), 3),
        ]
    );
    client.uninit().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
