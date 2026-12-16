//! A picture goes out as a thumbnail and a compressed copy, made by the platform's transcoder.

use super::{JoinedTasks, SendDurability, SendMedia, with_upload};
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use tokio::sync::RwLock;

use crate::application::commands::message::send::MessageSendUseCase;
use crate::content::{ContentBuilder, MessageBuilder};
use crate::domain::content::Elem;
use crate::domain::content::model::message_elem::ImageInfoElem;
use crate::domain::media::MediaSource;
use crate::domain::media::port::{
    EncodedImage, ImageVariants, MediaServiceAdapter, MediaTranscoder, ProcessedMedia, UploadInput,
    UploadProgressSink,
};
use crate::domain::message::model::IMMessage;
use crate::domain::session::port::CurrentUser;
use crate::domain::{UploadOptions, UploadPhase, UploadProgress, UploadedMedia};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::EventBus;
use crate::extension::middleware::MiddlewareChain;
use crate::infrastructure::persistence::memory_im::{MemoryConversationStore, MemoryMessageStore};

/// What one upload carried: the file name, and the bytes when the core made them.
#[derive(Debug, Clone, PartialEq)]
struct Upload {
    name: String,
    locator: String,
    payload: Option<Vec<u8>>,
}

/// Answers each upload with the next id, reporting half and then all of it.
#[derive(Default)]
struct RecordingMedia {
    uploads: Mutex<Vec<Upload>>,
}

#[async_trait]
impl MediaServiceAdapter for RecordingMedia {
    async fn upload(
        &self,
        media: ProcessedMedia,
        _: Option<UploadOptions>,
        progress: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia> {
        let report = |phase, uploaded_bytes| {
            if let Some(progress) = &progress {
                progress(UploadProgress {
                    file_name: media.metadata.file_name.clone(),
                    upload_id: "upload".into(),
                    phase,
                    uploaded_bytes,
                    total_bytes: 100,
                    chunk_index: None,
                    total_chunks: None,
                });
            }
        };
        report(UploadPhase::Uploading, 50);
        let mut uploads = self.uploads.lock().unwrap();
        uploads.push(Upload {
            name: media.metadata.file_name.clone(),
            locator: media.source.locator.clone(),
            payload: media.payload.clone(),
        });
        let file_id = format!("file-{}", uploads.len());
        drop(uploads);
        report(UploadPhase::Finished, 100);
        Ok(UploadedMedia {
            file_id,
            file_name: media.metadata.file_name,
            mime_type: if media.payload.is_some() {
                "image/jpeg".into()
            } else {
                "image/png".into()
            },
            size: 1,
            url: None,
            cdn_url: None,
        })
    }
}

enum Outcome {
    Variants { send_original_keeps_file: bool },
    Undecodable,
    Fails,
}

struct FakeTranscoder {
    outcome: Outcome,
    asked: Mutex<Vec<(String, bool)>>,
}

#[async_trait]
impl MediaTranscoder for FakeTranscoder {
    async fn image_variants(
        &self,
        source: &UploadInput,
        send_original: bool,
    ) -> Result<Option<ImageVariants>> {
        self.asked
            .lock()
            .unwrap()
            .push((source.locator.clone(), send_original));
        let thumbnail = Some(EncodedImage {
            bytes: vec![1; 10],
            width: 800,
            height: 600,
        });
        match self.outcome {
            Outcome::Variants {
                send_original_keeps_file,
            } if send_original && send_original_keeps_file => Ok(Some(ImageVariants {
                width: 4032,
                height: 3024,
                blurhash: "L0TSUA".into(),
                thumbnail,
                original: None,
            })),
            Outcome::Variants { .. } => Ok(Some(ImageVariants {
                width: 2560,
                height: 1920,
                blurhash: "L0TSUA".into(),
                thumbnail,
                original: Some(EncodedImage {
                    bytes: vec![2; 90],
                    width: 2560,
                    height: 1920,
                }),
            })),
            Outcome::Undecodable => Ok(None),
            Outcome::Fails => Err(CoreSdkError::localized(ErrorCode::InternalError, "boom")),
        }
    }
}

struct Sent {
    message: IMMessage,
    uploads: Vec<Upload>,
    asked: Vec<(String, bool)>,
    progress: Vec<(u64, u64, bool)>,
}

async fn send_picture(outcome: Outcome, send_original: bool) -> Sent {
    let media = Arc::new(RecordingMedia::default());
    let transcoder = Arc::new(FakeTranscoder {
        outcome,
        asked: Mutex::default(),
    });
    let queue = Arc::new(super::CapturingReliableQueue::default());
    let tasks: &'static JoinedTasks = Box::leak(Box::default());
    let current_user: Arc<dyn CurrentUser> = Arc::new(RwLock::new("hugo".to_string()));
    let bus = EventBus::new();
    let usecase = Arc::new(
        MessageSendUseCase::new(
            &crate::runtime::executor::PlatformClock,
            <crate::runtime::executor::PlatformClock as crate::domain::message::port::MessageIdentity>::next_client_id,
            Arc::new(crate::runtime::media::upload_progress::ProgressWorker(bus.clone())),
            tasks,
            crate::runtime::assembler::platform::prepare_local_media_preview,
            crate::infrastructure::protocol::wire::outbound::validate_outbound_message,
            Arc::new(MemoryMessageStore::new()),
            Arc::new(MemoryConversationStore::new()),
            Arc::new(MiddlewareChain::new()),
            current_user,
            Some((queue.clone(), SendDurability::Volatile)),
            media.clone(),
            bus,
        )
        .with_transcoder(Some(transcoder.clone())),
    );
    let path = "/tmp/flare-photo.png";
    let built = MessageBuilder::new("conv-media", "hugo")
        .single_chat()
        .channel("peer-1")
        .content(ContentBuilder::image(path).build())
        .build()
        .expect("message");
    let mut message = with_upload(
        IMMessage::try_from(built).unwrap(),
        MediaSource::Path(path.into()),
    );
    message.local_state.send_original = send_original;
    let progress = Arc::new(Mutex::new(Vec::new()));
    let seen = progress.clone();
    let on_progress: crate::domain::UploadProgressCallback =
        Arc::new(move |update: UploadProgress| {
            seen.lock().unwrap().push((
                update.uploaded_bytes,
                update.total_bytes,
                matches!(update.phase, UploadPhase::Finished),
            ));
        });
    usecase
        .submit(message.into(), SendMedia::UploadIfNeeded(Some(on_progress)))
        .await
        .unwrap();
    tasks.settle().await;
    let [message]: [IMMessage; 1] = queue.enqueued().await.try_into().expect("one message");
    Sent {
        message,
        uploads: media.uploads.lock().unwrap().clone(),
        asked: transcoder.asked.lock().unwrap().clone(),
        progress: progress.lock().unwrap().clone(),
    }
}

fn pictures(message: &IMMessage) -> (ImageInfoElem, ImageInfoElem) {
    match message.content.as_ref().unwrap() {
        Elem::Image(image) => (
            image.source.clone().unwrap(),
            image.thumbnail.clone().unwrap(),
        ),
        other => panic!("expected an image, got {other:?}"),
    }
}

#[tokio::test]
async fn a_picture_goes_up_as_its_thumbnail_then_its_compressed_copy() {
    let sent = send_picture(
        Outcome::Variants {
            send_original_keeps_file: true,
        },
        false,
    )
    .await;
    assert_eq!(sent.asked, vec![("/tmp/flare-photo.png".to_owned(), false)]);
    let names: Vec<_> = sent
        .uploads
        .iter()
        .map(|upload| upload.name.as_str())
        .collect();
    assert_eq!(names, ["flare-photo-thumb.jpg", "flare-photo.jpg"]);
    assert_eq!(sent.uploads[0].payload, Some(vec![1; 10]));
    assert_eq!(sent.uploads[1].payload, Some(vec![2; 90]));

    let (source, thumbnail) = pictures(&sent.message);
    assert_eq!(
        (source.image_id.as_str(), source.width, source.height),
        ("file-2", 2560, 1920)
    );
    assert_eq!(
        (
            thumbnail.image_id.as_str(),
            thumbnail.width,
            thumbnail.height
        ),
        ("file-1", 800, 600)
    );
    assert_eq!(source.blurhash, "L0TSUA");
    assert_eq!(thumbnail.blurhash, "L0TSUA");
    // The decoded message the receiver gets carries both files and the sizes.
    let received = IMMessage::try_from(sent.message.to_proto()).unwrap();
    let facts = |info: ImageInfoElem| (info.image_id, info.width, info.height, info.blurhash);
    let (received_source, received_thumbnail) = pictures(&received);
    assert_eq!(facts(received_source), facts(source));
    assert_eq!(facts(received_thumbnail), facts(thumbnail));

    // One bar over both files, weighed by size (10 + 90): only the picture's finish finishes it.
    assert_eq!(
        sent.progress,
        vec![
            (5, 100, false),
            (10, 100, false),
            (55, 100, false),
            (100, 100, true)
        ]
    );
}

#[tokio::test]
async fn sending_the_original_uploads_the_picked_file_after_the_thumbnail() {
    let sent = send_picture(
        Outcome::Variants {
            send_original_keeps_file: true,
        },
        true,
    )
    .await;
    assert_eq!(sent.asked, vec![("/tmp/flare-photo.png".to_owned(), true)]);
    assert_eq!(sent.uploads.len(), 2);
    assert_eq!(sent.uploads[0].name, "flare-photo-thumb.jpg");
    assert_eq!(sent.uploads[1].payload, None);
    assert_eq!(sent.uploads[1].locator, "/tmp/flare-photo.png");
    let (source, thumbnail) = pictures(&sent.message);
    assert_eq!((source.width, source.height), (4032, 3024));
    assert_eq!(source.image_id, "file-2");
    assert_eq!(thumbnail.image_id, "file-1");
}

#[tokio::test]
async fn a_picture_without_variants_goes_as_is_and_is_its_own_thumbnail() {
    for outcome in [Outcome::Undecodable, Outcome::Fails] {
        let sent = send_picture(outcome, false).await;
        assert_eq!(sent.uploads.len(), 1);
        assert_eq!(sent.uploads[0].locator, "/tmp/flare-photo.png");
        let (source, thumbnail) = pictures(&sent.message);
        assert_eq!(source.image_id, "file-1");
        assert_eq!(thumbnail.image_id, "file-1");
        assert_eq!(source.blurhash, "");
    }
}
