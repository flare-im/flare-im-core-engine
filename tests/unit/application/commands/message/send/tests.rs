use super::{
    ImageFormat, MessageSendUseCase, SendDurability, SendMedia, attach_local_media_preview,
    pending_input, processed_media_from_source, uploaded_media_display_url,
    uploaded_media_to_image_descriptor,
};
use async_trait::async_trait;
use flare_im_core_protocol::common::ImageInfo;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock, oneshot, watch};

use crate::content::ContentBuilder;
use crate::content::MessageBuilder;
use crate::domain::ReliableSendQueuePort;
use crate::domain::content::Elem;
use crate::domain::media::MediaSource;
use crate::domain::media::port::{
    MediaServiceAdapter, ProcessedMedia, UploadInputKind, UploadProgressSink,
};
use crate::domain::message::model::{IMMessage, MessageStatus, SendAck};
use crate::domain::session::port::{
    BoxFutureResult, CurrentUser, TaskFuture, TaskHandle, TaskSpawner,
};
use crate::domain::{ConversationStore, MessageStore};
use crate::domain::{
    MediaAccessUrl, MediaCacheEntryVo, MediaResolvedAccess, UploadOptions, UploadedMedia,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::{EventBus, MessageEvent, SdkEvent};
use crate::extension::middleware::MiddlewareChain;
use crate::infrastructure::persistence::memory_im::{MemoryConversationStore, MemoryMessageStore};

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[path = "media_captions.rs"]
mod media_captions;

#[path = "retention.rs"]
mod retention;

#[path = "variants.rs"]
mod variants;

struct TestHarness {
    usecase: Arc<MessageSendUseCase>,
    messages: Arc<dyn MessageStore>,
    _conversations: Arc<dyn ConversationStore>,
    queue: Arc<CapturingReliableQueue>,
    media: Arc<ControlledMediaService>,
    tasks: &'static JoinedTasks,
}

/// Runs the tasks a send starts after it returns, and lets a test wait for them.
#[derive(Default)]
struct JoinedTasks(std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>);

impl JoinedTasks {
    async fn settle(&self) {
        loop {
            let running = std::mem::take(&mut *self.0.lock().expect("tasks"));
            if running.is_empty() {
                return;
            }
            for task in running {
                task.await.expect("send task");
            }
        }
    }
}

impl TaskSpawner for JoinedTasks {
    fn spawn(&self, _name: &'static str, task: BoxFutureResult) {
        self.detach(Box::pin(async move {
            let _ = task.await;
        }));
    }

    fn detach(&self, task: TaskFuture) {
        self.0.lock().expect("tasks").push(tokio::spawn(task));
    }

    fn track(&self, task: TaskFuture) -> Box<dyn TaskHandle> {
        Box::new(crate::runtime::executor::spawn_background_task(task))
    }
}

impl TestHarness {
    fn new(media_result: MediaResult) -> Self {
        Self::with_stores(
            media_result,
            Arc::new(MemoryMessageStore::new()),
            Arc::new(MemoryConversationStore::new()),
        )
    }

    fn with_stores(
        media_result: MediaResult,
        messages: Arc<dyn MessageStore>,
        conversations: Arc<dyn ConversationStore>,
    ) -> Self {
        let queue = Arc::new(CapturingReliableQueue::default());
        let media = Arc::new(ControlledMediaService::new(media_result));
        let current_user_id: Arc<dyn CurrentUser> = Arc::new(RwLock::new("hugo".to_string()));
        let bus = EventBus::new();
        let tasks: &'static JoinedTasks = Box::leak(Box::default());
        let usecase = Arc::new(MessageSendUseCase::new(
            &crate::runtime::executor::PlatformClock,
            <crate::runtime::executor::PlatformClock as crate::domain::message::port::MessageIdentity>::next_client_id,
            Arc::new(crate::runtime::media::upload_progress::ProgressWorker(bus.clone())),
            tasks,
            crate::runtime::assembler::platform::prepare_local_media_preview,
        crate::infrastructure::protocol::wire::outbound::validate_outbound_message,
            messages.clone(),
            conversations.clone(),
            Arc::new(MiddlewareChain::new()),
            current_user_id,
            Some((queue.clone(), SendDurability::Volatile)),
            media.clone(),
            bus,
        ));
        Self {
            usecase,
            messages,
            _conversations: conversations,
            queue,
            media,
            tasks,
        }
    }
}

#[tokio::test]
async fn submission_without_an_outbox_fails_before_materializing_a_message() {
    let mut harness = TestHarness::new(MediaResult::Failed);
    Arc::get_mut(&mut harness.usecase)
        .expect("unshared use case")
        .outbox = None;
    let message = local_file_message(MediaSource::Path("/tmp/unavailable-file".into()));
    let client_msg_id = message.client_msg_id.clone();
    let error = harness
        .usecase
        .submit(message.into(), SendMedia::UploadIfNeeded(None))
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some(ErrorCode::ConfigurationError));
    assert!(
        harness
            .messages
            .get_by_client_msg_id(&client_msg_id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(harness.queue.enqueued().await.is_empty());
}

/// A slow upload must not hold the caller: a browser runs one call at a time, so a send that
/// waited for its upload kept every other call (a draft save, a text send) waiting behind it and
/// was cut off by the call's deadline. The send returns with the upload still running, a text
/// sent meanwhile goes to the outbox at once, and the file follows when its upload lands.
#[tokio::test]
async fn a_media_send_returns_while_its_upload_runs_and_a_text_goes_out_meanwhile() {
    let harness = TestHarness::new(MediaResult::Uploaded(UploadedMedia {
        file_id: "remote-zip".into(),
        file_name: "demo.zip".into(),
        mime_type: "application/zip".into(),
        size: 100,
        url: None,
        cdn_url: None,
    }));
    let file = local_file_message(MediaSource::Path("/tmp/demo.zip".into()));
    let text = bare_message(ContentBuilder::text("while the file uploads").build());

    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        harness
            .usecase
            .submit(file.clone().into(), SendMedia::UploadIfNeeded(None)),
    )
    .await
    .expect("the send returns before the upload ends")
    .expect("media send accepted");
    harness.media.wait_until_upload_started().await;
    harness
        .usecase
        .submit(text.clone().into(), SendMedia::UploadIfNeeded(None))
        .await
        .expect("text send");
    let queued = harness.queue.enqueued().await;
    assert_eq!(
        queued.len(),
        1,
        "only the text is queued while the file uploads"
    );
    assert_eq!(queued[0].client_msg_id, text.client_msg_id);

    harness.media.finish_upload().await;
    harness.tasks.settle().await;
    let queued = harness.queue.enqueued().await;
    assert_eq!(queued.len(), 2);
    assert_eq!(queued[1].client_msg_id, file.client_msg_id);
    assert_eq!(file_of(&queued[1]).file_id, "remote-zip");
}

/// An uploaded id that looks like a path goes out as it is: only declared local sources upload.
#[tokio::test]
async fn an_uploaded_id_that_looks_like_a_path_is_sent_without_upload() {
    let harness = TestHarness::new(MediaResult::Failed);
    harness.media.finish_upload().await;
    let message = bare_message(ContentBuilder::file("/srv/media/uploaded-id").build());

    harness
        .usecase
        .submit(message.into(), SendMedia::UploadIfNeeded(None))
        .await
        .expect("sent without uploading");

    let queued = harness.queue.enqueued().await;
    assert_eq!(queued.len(), 1);
    assert_eq!(file_of(&queued[0]).file_id, "/srv/media/uploaded-id");
}

#[tokio::test]
async fn submission_discards_server_and_projection_state_from_the_input() {
    let harness = TestHarness::new(MediaResult::Failed);
    let mut input = local_file_message(MediaSource::Path("/tmp/draft".into()));
    input.server_id = "server-owned".into();
    input.conversation_seq = 90;
    input.status = MessageStatus::Recalled;
    input.is_recalled = true;
    input.is_read = true;
    input.version = 80;
    input.local_state.failed = true;

    harness
        .usecase
        .submit(input.into(), SendMedia::Ready)
        .await
        .unwrap();
    let [message]: [IMMessage; 1] = harness.queue.enqueued().await.try_into().unwrap();
    assert!(message.server_id.is_empty());
    assert_eq!(message.conversation_seq, 0);
    assert_eq!(message.status, MessageStatus::Created);
    assert!(!message.is_recalled);
    assert!(!message.is_read);
    assert_eq!(message.version, 0);
    assert!(!message.local_state.failed);
}

#[derive(Clone)]
enum MediaResult {
    Uploaded(UploadedMedia),
    Failed,
}

struct ControlledMediaService {
    result: Mutex<MediaResult>,
    started_tx: watch::Sender<bool>,
    started_rx: watch::Receiver<bool>,
    release_tx: Mutex<Option<oneshot::Sender<()>>>,
    release_rx: Mutex<Option<oneshot::Receiver<()>>>,
}

impl ControlledMediaService {
    fn new(result: MediaResult) -> Self {
        let (release_tx, release_rx) = oneshot::channel();
        let (started_tx, started_rx) = watch::channel(false);
        Self {
            result: Mutex::new(result),
            started_tx,
            started_rx,
            release_tx: Mutex::new(Some(release_tx)),
            release_rx: Mutex::new(Some(release_rx)),
        }
    }

    async fn wait_until_upload_started(&self) {
        let mut started_rx = self.started_rx.clone();
        if *started_rx.borrow() {
            return;
        }
        let _ = started_rx.changed().await;
    }

    async fn finish_upload(&self) {
        if let Some(tx) = self.release_tx.lock().await.take() {
            let _ = tx.send(());
        }
    }
}

#[async_trait]
impl MediaServiceAdapter for ControlledMediaService {
    async fn upload(
        &self,
        media: ProcessedMedia,
        _options: Option<UploadOptions>,
        progress: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia> {
        if let Some(progress) = &progress {
            progress(crate::domain::UploadProgress {
                file_name: media.source.locator.clone(),
                upload_id: "upload-test".to_string(),
                phase: crate::domain::UploadPhase::Uploading,
                uploaded_bytes: 50,
                total_bytes: 100,
                chunk_index: Some(1),
                total_chunks: Some(2),
            });
        }
        let _ = self.started_tx.send(true);
        if let Some(rx) = self.release_rx.lock().await.take() {
            let _ = rx.await;
        }
        match &*self.result.lock().await {
            MediaResult::Uploaded(uploaded) => {
                if let Some(progress) = &progress {
                    progress(crate::domain::UploadProgress {
                        file_name: uploaded.file_name.clone(),
                        upload_id: "upload-test".to_string(),
                        phase: crate::domain::UploadPhase::Finished,
                        uploaded_bytes: 100,
                        total_bytes: 100,
                        chunk_index: Some(2),
                        total_chunks: Some(2),
                    });
                }
                Ok(uploaded.clone())
            }
            MediaResult::Failed => Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                "controlled upload failed",
            )),
        }
    }

    async fn delete_file(&self, _file_id: &str, _hard_delete: bool) -> Result<bool> {
        Ok(true)
    }

    async fn get_file_url(&self, file_id: &str, _expires_in: i32) -> Result<MediaAccessUrl> {
        Ok(MediaAccessUrl {
            url: format!("https://media.example/{file_id}"),
            cdn_url: None,
        })
    }

    async fn get_temp_url_for_file_download(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<MediaAccessUrl> {
        self.get_file_url(file_id, expires_in).await
    }

    async fn resolve_media_access(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<MediaResolvedAccess> {
        Ok(MediaResolvedAccess {
            source: "remote".to_string(),
            local_path: None,
            remote: Some(self.get_file_url(file_id, expires_in).await?),
        })
    }

    async fn cache_remote_media(
        &self,
        file_id: &str,
        expires_in: i32,
        _reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaCacheEntryVo> {
        Ok(MediaCacheEntryVo {
            file_id: file_id.to_string(),
            local_path: String::new(),
            mime_type: String::new(),
            size_bytes: 0,
            updated_at_ms: expires_in as i64,
        })
    }
}

#[derive(Default)]
struct CapturingReliableQueue {
    enqueued: Mutex<Vec<IMMessage>>,
}

impl CapturingReliableQueue {
    async fn enqueued(&self) -> Vec<IMMessage> {
        self.enqueued.lock().await.clone()
    }
}

#[async_trait]
impl ReliableSendQueuePort for CapturingReliableQueue {
    async fn enqueue(&self, message: IMMessage) -> Result<()> {
        self.enqueued.lock().await.push(message);
        Ok(())
    }

    async fn on_ack(&self, _ack: SendAck) -> Result<()> {
        Ok(())
    }

    async fn reset_pending_on_login(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
}

fn bare_message(content: crate::content::BuiltContent) -> IMMessage {
    IMMessage::try_from(
        MessageBuilder::new("conv-media", "hugo")
            .single_chat()
            .channel("peer-1")
            .content(content)
            .build()
            .expect("message"),
    )
    .unwrap()
}

/// Declares `source` a local source of `message`, as `MessageBuildApi::create_*` does.
fn with_upload(mut message: IMMessage, source: MediaSource) -> IMMessage {
    message.local_state.pending_uploads.push(source);
    message
}

fn file_of(message: &IMMessage) -> &crate::domain::content::model::message_elem::FileElem {
    match message.content.as_ref().expect("content") {
        Elem::File(file) => file,
        other => panic!("expected file, got {other:?}"),
    }
}

#[test]
fn image_group_progress_advances_across_images() {
    use super::{image_group_progress, upload_progress_percent};
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    let callback: crate::domain::UploadProgressCallback =
        Arc::new(move |progress: crate::domain::UploadProgress| {
            sink.lock().unwrap().push((
                upload_progress_percent(&progress),
                matches!(progress.phase, crate::domain::UploadPhase::Finished),
            ));
        });
    let step = |index, phase, uploaded| {
        image_group_progress(callback.clone(), index, 2)(crate::domain::UploadProgress {
            file_name: String::new(),
            upload_id: String::new(),
            phase,
            uploaded_bytes: uploaded,
            total_bytes: 10,
            chunk_index: None,
            total_chunks: None,
        })
    };
    step(0, crate::domain::UploadPhase::Uploading, 5);
    step(0, crate::domain::UploadPhase::Finished, 10);
    step(1, crate::domain::UploadPhase::Uploading, 5);
    step(1, crate::domain::UploadPhase::Finished, 10);
    assert_eq!(
        seen.lock().unwrap().clone(),
        vec![(25, false), (50, false), (75, false), (100, true)]
    );
}

#[test]
fn a_pending_file_shows_its_name_size_and_type_before_upload() {
    let locator = "data:application/pdf;name=%E6%8A%A5%E5%91%8A%20v2.pdf;size=1234;base64,AAAA";
    let mut message = with_upload(
        bare_message(ContentBuilder::file(locator).build()),
        MediaSource::Blob(locator.into()),
    );
    attach_local_media_preview(
        &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
        &mut message,
    );
    let file = file_of(&message);
    assert_eq!(file.file_name, "报告 v2.pdf");
    assert_eq!(file.file_size, 1234);
    assert_eq!(file.mime_type, "application/pdf");
}

#[test]
fn a_data_url_without_a_declared_size_is_measured() {
    // "hello" → aGVsbG8=（5 字节）
    let locator = "data:text/plain;name=a.txt;base64,aGVsbG8=";
    let mut message = with_upload(
        bare_message(ContentBuilder::file(locator).build()),
        MediaSource::Blob(locator.into()),
    );
    attach_local_media_preview(
        &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
        &mut message,
    );
    let file = file_of(&message);
    assert_eq!(file.file_size, 5);
    assert_eq!(file.file_name, "a.txt");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_local_path_gives_the_real_name_and_size() {
    let dir = std::env::temp_dir().join(format!("flare-local-facts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("季度报表.xlsx");
    std::fs::write(&path, [0u8; 10]).unwrap();
    let mut message = with_upload(
        bare_message(ContentBuilder::file(path.to_str().unwrap()).build()),
        MediaSource::Path(path.to_str().unwrap().into()),
    );
    attach_local_media_preview(
        &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
        &mut message,
    );
    let file = file_of(&message);
    assert_eq!(file.file_name, "季度报表.xlsx");
    assert_eq!(file.file_size, 10);
    assert_eq!(
        file.mime_type,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn declared_metadata_is_not_overwritten() {
    let mut message = local_file_message(MediaSource::Blob(
        "data:image/png;name=other.png;size=9;base64,AAAA".into(),
    ));
    attach_local_media_preview(
        &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
        &mut message,
    );
    let file = file_of(&message);
    assert_eq!(file.file_name, "demo.png");
    assert_eq!(file.file_size, 100);
}

#[test]
fn a_pending_image_and_video_carry_size_and_type() {
    let locator = "data:image/png;name=p.png;size=77;base64,AAAA";
    let mut image = with_upload(
        bare_message(ContentBuilder::image(locator).build()),
        MediaSource::Blob(locator.into()),
    );
    attach_local_media_preview(
        &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
        &mut image,
    );
    let Some(Elem::Image(image)) = image.content.as_ref() else {
        panic!("expected image")
    };
    let source = image.source.as_ref().expect("source");
    assert_eq!((source.size, source.mime_type.as_str()), (77, "image/png"));

    let locator = "data:video/mp4;name=v.mp4;size=88;base64,AAAA";
    let mut video = with_upload(
        bare_message(ContentBuilder::video(locator).build()),
        MediaSource::Blob(locator.into()),
    );
    attach_local_media_preview(
        &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
        &mut video,
    );
    let Some(Elem::Video(video)) = video.content.as_ref() else {
        panic!("expected video")
    };
    let source = video.source.as_ref().expect("source");
    assert_eq!((source.size, source.mime_type.as_str()), (88, "video/mp4"));
}

/// 写一个本测试独占的临时文件（并行测试互不踩）。
#[cfg(not(target_arch = "wasm32"))]
fn temp_media_file(test: &str, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "flare-local-duration-{test}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn video_of(message: &IMMessage) -> &crate::domain::content::model::message_elem::VideoElem {
    match message.content.as_ref().expect("content") {
        Elem::Video(video) => video,
        other => panic!("expected video, got {other:?}"),
    }
}

/// 宿主按本地路径建视频消息不带时长（Flutter `createMedia(path, 'video')`），
/// 以前各端气泡都是 00:00：上屏的乐观消息和上传后真正发出去的消息都要带容器时长，
/// 且落在各端读的 `content.source.durationMs`（毫秒）。
#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn a_local_mp4_video_built_without_duration_goes_out_with_its_container_duration() {
    use crate::content::MessageBuilderService;
    let path = temp_media_file(
        "video-send",
        "clip.mp4",
        &crate::infrastructure::platform::media::duration::mp4::tests::tiny_mp4(1000, 4000),
    );
    let message = with_upload(
        MessageBuilderService::build_video(
            "conv-media",
            "hugo",
            path.to_str().unwrap(),
            "",
            Some("peer-1"),
        )
        .expect("video message"),
        MediaSource::Path(path.to_str().unwrap().into()),
    );
    assert!(
        video_of(&message).source.is_none(),
        "builder carries no duration"
    );
    let client_msg_id = message.client_msg_id.clone();
    let harness = TestHarness::new(MediaResult::Uploaded(UploadedMedia {
        file_id: "remote-video-1".to_string(),
        file_name: "clip.mp4".to_string(),
        mime_type: "video/mp4".to_string(),
        size: 208,
        url: None,
        cdn_url: None,
    }));

    harness
        .usecase
        .submit(message.into(), SendMedia::UploadIfNeeded(None))
        .await
        .expect("a media send returns before its upload");
    harness.media.wait_until_upload_started().await;
    let optimistic = harness
        .messages
        .get_by_client_msg_id(&client_msg_id)
        .await
        .expect("store read")
        .expect("optimistic message");
    let source = video_of(&optimistic)
        .source
        .as_ref()
        .expect("preview source");
    assert_eq!(source.duration_ms, 4000, "uploading bubble shows 0:04");

    harness.media.finish_upload().await;
    harness.tasks.settle().await;
    let queued = harness.queue.enqueued().await;
    assert_eq!(queued.len(), 1);
    let video = video_of(&queued[0]);
    assert_eq!(video.video_id, "remote-video-1");
    assert_eq!(
        video.source.as_ref().expect("uploaded source").duration_ms,
        4000,
        "the upload result must not drop the duration read before upload"
    );
    let wire = serde_json::to_value(queued[0].content.as_ref().unwrap()).unwrap();
    assert_eq!(wire["source"]["durationMs"], 4000);
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_local_m4a_voice_gets_its_container_duration() {
    let path = temp_media_file(
        "audio",
        "voice.m4a",
        &crate::infrastructure::platform::media::duration::mp4::tests::tiny_mp4(44_100, 44_100 * 7),
    );
    let mut message = with_upload(
        bare_message(ContentBuilder::audio(path.to_str().unwrap()).build()),
        MediaSource::Path(path.to_str().unwrap().into()),
    );
    attach_local_media_preview(
        &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
        &mut message,
    );
    let Some(Elem::Audio(audio)) = message.content.as_ref() else {
        panic!("expected audio")
    };
    assert_eq!(audio.source.as_ref().expect("source").duration_ms, 7000);
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

fn audio_of(message: &IMMessage) -> &crate::domain::content::model::message_elem::AudioElem {
    match message.content.as_ref().expect("content") {
        Elem::Audio(audio) => audio,
        other => panic!("expected audio, got {other:?}"),
    }
}

/// kit 录的语音是 16kHz 单声道 pcm16 `.wav`，宿主只给路径不给时长：
/// 上屏和上传后发出去的消息都要带从 WAV 头算出来的 `content.source.durationMs`。
#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn a_local_wav_voice_built_without_duration_goes_out_with_its_duration() {
    use crate::content::MessageBuilderService;
    let path = temp_media_file(
        "voice-send",
        "flare-voice.wav",
        &crate::infrastructure::platform::media::duration::wav::tests::tiny_wav(32_000, 80_000),
    );
    let message = with_upload(
        MessageBuilderService::build_audio(
            "conv-media",
            "hugo",
            path.to_str().unwrap(),
            Some("peer-1"),
        )
        .expect("audio message"),
        MediaSource::Path(path.to_str().unwrap().into()),
    );
    assert!(
        audio_of(&message).source.is_none(),
        "builder carries no duration"
    );
    let client_msg_id = message.client_msg_id.clone();
    let harness = TestHarness::new(MediaResult::Uploaded(UploadedMedia {
        file_id: "remote-voice-1".to_string(),
        file_name: "flare-voice.wav".to_string(),
        mime_type: "audio/wav".to_string(),
        size: 80_044,
        url: None,
        cdn_url: None,
    }));

    harness
        .usecase
        .submit(message.into(), SendMedia::UploadIfNeeded(None))
        .await
        .expect("a media send returns before its upload");
    harness.media.wait_until_upload_started().await;
    let optimistic = harness
        .messages
        .get_by_client_msg_id(&client_msg_id)
        .await
        .expect("store read")
        .expect("optimistic message");
    assert_eq!(
        audio_of(&optimistic).source.as_ref().unwrap().duration_ms,
        2500,
        "uploading voice bubble shows 2.5s"
    );

    harness.media.finish_upload().await;
    harness.tasks.settle().await;
    let queued = harness.queue.enqueued().await;
    assert_eq!(queued.len(), 1);
    let audio = audio_of(&queued[0]);
    assert_eq!(audio.audio_id, "remote-voice-1");
    assert_eq!(audio.source.as_ref().unwrap().duration_ms, 2500);
    let wire = serde_json::to_value(queued[0].content.as_ref().unwrap()).unwrap();
    assert_eq!(wire["source"]["durationMs"], 2500);
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_declared_duration_is_kept_and_an_unreadable_file_leaves_zero() {
    let mp4 = temp_media_file(
        "declared",
        "clip.mp4",
        &crate::infrastructure::platform::media::duration::mp4::tests::tiny_mp4(1000, 4000),
    );
    let mut declared = with_upload(
        bare_message(
            ContentBuilder::video(mp4.to_str().unwrap())
                .video_source(flare_im_core_protocol::common::VideoInfo {
                    uuid: mp4.to_str().unwrap().to_string(),
                    duration_ms: 1234,
                    ..Default::default()
                })
                .build(),
        ),
        MediaSource::Path(mp4.to_str().unwrap().into()),
    );
    attach_local_media_preview(
        &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
        &mut declared,
    );
    assert_eq!(
        video_of(&declared).source.as_ref().unwrap().duration_ms,
        1234
    );

    let webm = temp_media_file(
        "declared",
        "clip.webm",
        &[0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x81],
    );
    let mut unreadable = with_upload(
        bare_message(ContentBuilder::video(webm.to_str().unwrap()).build()),
        MediaSource::Path(webm.to_str().unwrap().into()),
    );
    attach_local_media_preview(
        &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
        &mut unreadable,
    );
    let source = video_of(&unreadable).source.as_ref().unwrap();
    assert_eq!(source.duration_ms, 0);
    assert_eq!(source.url, webm.to_str().unwrap(), "still previewable");
    std::fs::remove_dir_all(mp4.parent().unwrap()).ok();
}

fn local_file_message(source: MediaSource) -> IMMessage {
    let message = MessageBuilder::new("conv-media", "hugo")
        .single_chat()
        .channel("peer-1")
        .content(
            ContentBuilder::file(source.locator())
                .file_name("demo.png")
                .mime_type("image/png")
                .file_size(100)
                .build(),
        )
        .build()
        .expect("message");
    with_upload(IMMessage::try_from(message).unwrap(), source)
}

fn local_image_group_message(paths: &[&str]) -> IMMessage {
    let images = paths
        .iter()
        .map(|path| ImageInfo {
            uuid: (*path).to_string(),
            image_id: (*path).to_string(),
            url: String::new(),
            mime_type: "image/png".to_string(),
            size: 100,
            width: 0,
            height: 0,
            format: ImageFormat::Png as i32,
            animated: false,
            blurhash: String::new(),
        })
        .collect();
    let message = MessageBuilder::new("conv-media", "hugo")
        .single_chat()
        .channel("peer-1")
        .content(
            ContentBuilder::image_group_with_details(images, "album", Default::default()).build(),
        )
        .build()
        .expect("message");
    paths
        .iter()
        .fold(IMMessage::try_from(message).unwrap(), |message, path| {
            with_upload(message, MediaSource::Path((*path).to_string()))
        })
}

#[test]
fn local_sources_read_as_the_kind_they_declare() {
    let input = |source: MediaSource| source.upload_source().expect("local source");
    assert_eq!(
        input(MediaSource::Path("/tmp/demo.png".into())).locator,
        "/tmp/demo.png"
    );
    assert_eq!(
        input(MediaSource::Path(r"C:\data\demo.png".into())).locator,
        r"C:\data\demo.png"
    );
    let file_url = input(MediaSource::Uri("file:///tmp/demo.png".into()));
    assert!(matches!(file_url.kind, UploadInputKind::Path));
    assert_eq!(file_url.locator, "/tmp/demo.png");
    assert_eq!(
        input(MediaSource::Uri("file:///C:/data/demo.png".into())).locator,
        "C:/data/demo.png"
    );
    assert!(matches!(
        input(MediaSource::Uri("content://media/external/images/1".into())).kind,
        UploadInputKind::Uri
    ));
    assert!(matches!(
        input(MediaSource::Uri("ph://asset-id".into())).kind,
        UploadInputKind::Asset
    ));
    assert!(matches!(
        input(MediaSource::Blob("blob:https://example.com/id".into())).kind,
        UploadInputKind::Blob
    ));
    assert!(matches!(
        input(MediaSource::Blob("data:image/png;base64,AAA".into())).kind,
        UploadInputKind::Bytes
    ));
}

/// An uploaded id is never uploaded again, whatever it looks like; only declared sources are.
#[test]
fn only_declared_local_sources_are_uploaded() {
    let pending = [MediaSource::Path("/tmp/local.png".into())];
    assert!(pending_input(&pending, "/tmp/local.png").is_some());
    assert!(pending_input(&pending, "/tmp/uploaded-id-that-looks-like-a-path").is_none());
    assert!(pending_input(&[], "/tmp/local.png").is_none());
    assert!(
        pending_input(
            &[MediaSource::Uploaded {
                id: "/tmp/local.png".into()
            }],
            "/tmp/local.png"
        )
        .is_none()
    );
    assert!(pending_input(&pending, "").is_none());
}

#[test]
fn data_media_source_builds_payload_and_metadata_for_web_upload() {
    let source =
        MediaSource::Blob("data:image/png;name=real%20image.png;size=3;base64,QUJD".into())
            .upload_source()
            .expect("data source");

    let media = processed_media_from_source(source).expect("processed media");

    assert_eq!(media.payload.as_deref(), Some(&b"ABC"[..]));
    assert_eq!(media.metadata.file_name, "real image.png");
    assert_eq!(media.metadata.mime_type, "image/png");
    assert_eq!(media.metadata.size, 3);
}

#[test]
fn uploaded_image_descriptor_keeps_stable_metadata() {
    let uploaded = UploadedMedia {
        file_id: "img-1".to_string(),
        file_name: "demo.png".to_string(),
        mime_type: "image/png".to_string(),
        size: 123,
        url: Some("https://origin.example.com/demo.png".to_string()),
        cdn_url: Some("https://cdn.example.com/demo.png".to_string()),
    };

    let source = uploaded_media_to_image_descriptor(&uploaded).expect("image descriptor");

    assert_eq!(source.uuid, "img-1");
    assert_eq!(source.image_id, "img-1");
    assert_eq!(source.url, "");
    assert_eq!(source.mime_type, "image/png");
    assert_eq!(source.size, 123);
    assert_eq!(source.format, ImageFormat::Png);
    assert!(!source.animated);
}

/// An uploaded file goes out as its id alone: the upload response's `url` expires (presigned) and its `cdn_url`
/// is unsigned, so neither may be stamped into a message everyone keeps. Readers resolve the id.
#[test]
fn uploaded_media_goes_out_as_its_id_not_the_upload_response_address() {
    let uploaded = UploadedMedia {
        file_id: "img-1".to_string(),
        file_name: "demo.png".to_string(),
        mime_type: "image/png".to_string(),
        size: 123,
        url: Some("https://origin.example.com/demo.png?X-Amz-Signature=abc".to_string()),
        cdn_url: Some("https://cdn.example.com/media/demo.png".to_string()),
    };

    let source = uploaded_media_to_image_descriptor(&uploaded).expect("image descriptor");

    assert_eq!(source.image_id, "img-1");
    assert_eq!(source.url, "");
    assert_eq!(uploaded_media_display_url(&uploaded), "");
}

#[test]
fn uploaded_media_display_url_ignores_local_upload_locator() {
    let uploaded = UploadedMedia {
        file_id: "file-1".to_string(),
        file_name: "demo.txt".to_string(),
        mime_type: "text/plain".to_string(),
        size: 12,
        url: Some("/tmp/demo.txt".to_string()),
        cdn_url: None,
    };

    assert_eq!(uploaded_media_display_url(&uploaded), "");
}

#[test]
fn attach_local_media_preview_keeps_optimistic_sources_renderable() {
    let mut file = local_file_message(MediaSource::Path("/tmp/demo.png".into()));
    attach_local_media_preview(
        &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
        &mut file,
    );
    let Elem::File(file_content) = file.content.as_ref().expect("file content") else {
        panic!("expected file content")
    };
    assert_eq!(file_content.file_id, "/tmp/demo.png");
    assert_eq!(file_content.url, "/tmp/demo.png");

    let mut group = local_image_group_message(&["/tmp/one.png", "/tmp/two.png"]);
    attach_local_media_preview(
        &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
        &mut group,
    );
    let Elem::ImageGroup(group_content) = group.content.as_ref().expect("image group") else {
        panic!("expected image group")
    };
    assert_eq!(group_content.images[0].image_id, "/tmp/one.png");
    assert_eq!(group_content.images[0].url, "/tmp/one.png");
    assert_eq!(group_content.images[1].url, "/tmp/two.png");
}

/// 上传进度必须写回 message store（进而经总线下发给各端渲染），
/// 并且同时透传给调用方传入的外部回调。
///
/// 这条链路此前没有任何测试：`upload_progress_callback` 在后台任务里更新消息，
/// 一旦它断了，UI 只会看到一个不动的「上传中」，而没有任何报错。
#[tokio::test]
async fn upload_progress_is_written_back_to_the_stored_message() {
    let uploaded = UploadedMedia {
        file_id: "remote-file-2".to_string(),
        file_name: "remote-demo.png".to_string(),
        mime_type: "image/png".to_string(),
        size: 100,
        url: Some("https://origin.example/demo.png".to_string()),
        cdn_url: Some("https://cdn.example/demo.png".to_string()),
    };
    let harness = TestHarness::new(MediaResult::Uploaded(uploaded));
    let message = local_file_message(MediaSource::Path("/tmp/demo.png".into()));
    let client_msg_id = message.client_msg_id.clone();

    // 外部回调：验证调用方也能拿到进度（原生端据此做自定义 UI）
    let seen: Arc<std::sync::Mutex<Vec<u64>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_for_cb = seen.clone();
    let external: crate::domain::UploadProgressCallback =
        Arc::new(move |progress: crate::domain::UploadProgress| {
            seen_for_cb
                .lock()
                .expect("lock")
                .push(progress.uploaded_bytes);
        });

    harness
        .usecase
        .submit(message.into(), SendMedia::UploadIfNeeded(Some(external)))
        .await
        .expect("a media send returns before its upload");
    harness.media.wait_until_upload_started().await;

    // 进度写回发生在后台任务里，轮询等待而不是硬 sleep
    let mut mid_progress = 0;
    for _ in 0..200 {
        if let Ok(Some(stored)) = harness.messages.get_by_client_msg_id(&client_msg_id).await
            && stored.local_state.upload_progress > 0
        {
            mid_progress = stored.local_state.upload_progress;
            assert!(
                stored.local_state.uploading,
                "上传中期间 uploading 必须为真"
            );
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(
        (1..=99).contains(&mid_progress),
        "上传中期的进度应落在 1..=99（实际 {mid_progress}）：未完成前不能显示 100%"
    );

    harness.media.finish_upload().await;
    harness.tasks.settle().await;

    let stored = harness
        .messages
        .get_by_client_msg_id(&client_msg_id)
        .await
        .expect("store read")
        .expect("message");
    assert!(
        !stored.local_state.uploading,
        "上传结束后 uploading 必须归假"
    );
    assert_eq!(stored.local_state.upload_progress, 100);
    assert!(
        stored.local_state.sending,
        "上传完成后进入发送中，直到 ack 才落定"
    );

    let observed = seen.lock().expect("lock").clone();
    assert!(
        observed.contains(&50),
        "外部进度回调没有收到中间进度（实际 {observed:?}）"
    );
}

#[tokio::test]
async fn send_with_media_persists_uploading_message_before_upload_finishes() {
    let uploaded = UploadedMedia {
        file_id: "remote-file-1".to_string(),
        file_name: "remote-demo.png".to_string(),
        mime_type: "image/png".to_string(),
        size: 100,
        url: Some("https://origin.example/demo.png".to_string()),
        cdn_url: Some("https://cdn.example/demo.png".to_string()),
    };
    let harness = TestHarness::new(MediaResult::Uploaded(uploaded));
    let message = local_file_message(MediaSource::Path("/tmp/demo.png".into()));
    let client_msg_id = message.client_msg_id.clone();
    let mut events = harness.usecase.bus.subscribe();

    let ack = harness
        .usecase
        .submit(message.into(), SendMedia::UploadIfNeeded(None))
        .await
        .expect("a media send returns before its upload");
    harness.media.wait_until_upload_started().await;

    let stored = harness
        .messages
        .get_by_client_msg_id(&client_msg_id)
        .await
        .expect("store read")
        .expect("optimistic uploading message");
    assert_eq!(stored.client_msg_id, client_msg_id);
    assert_eq!(stored.status, MessageStatus::Created);
    assert!(stored.local_state.is_local);
    assert!(stored.local_state.sending);
    assert!(stored.local_state.uploading);
    assert!(stored.local_state.upload_progress <= 99);
    let Elem::File(file) = stored.content.as_ref().expect("file content") else {
        panic!("expected file content")
    };
    assert_eq!(file.file_id, "/tmp/demo.png");
    assert_eq!(file.url, "/tmp/demo.png");

    harness.media.finish_upload().await;
    harness.tasks.settle().await;
    assert_eq!(ack.key.client_msg_id, client_msg_id);
    assert_eq!(ack.durability, SendDurability::Volatile);

    let queued = harness.queue.enqueued().await;
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].client_msg_id, client_msg_id);
    let Elem::File(file) = queued[0].content.as_ref().expect("file content") else {
        panic!("expected queued file content")
    };
    assert_eq!(file.file_id, "remote-file-1");
    assert_eq!(file.file_name, "remote-demo.png");
    assert!(
        file.url.is_empty(),
        "an uploaded file goes out as its id alone, readers resolve it (got {:?})",
        file.url
    );

    let final_local = harness
        .messages
        .get_by_client_msg_id(&client_msg_id)
        .await
        .expect("store read")
        .expect("final local message");
    assert!(!final_local.local_state.failed);
    assert!(!final_local.local_state.uploading);
    assert_eq!(final_local.local_state.upload_progress, 100);

    let mut received_updates = 0;
    while let Ok(event) = events.try_recv() {
        if let SdkEvent::Message(MessageEvent::ReceivedBatch { messages }) = event
            && messages
                .iter()
                .any(|message| message.client_msg_id == client_msg_id)
        {
            received_updates += 1;
        }
    }
    assert!(
        received_updates >= 2,
        "uploading and uploaded states should be emitted as timeline deltas"
    );
}

#[tokio::test]
async fn send_with_media_retries_the_same_message_after_upload_fails() {
    let harness = TestHarness::new(MediaResult::Failed);
    let message = local_file_message(MediaSource::Path("/tmp/fail.png".into()));
    let client_msg_id = message.client_msg_id.clone();
    let mut events = harness.usecase.bus.subscribe();

    harness
        .usecase
        .submit(message.into(), SendMedia::UploadIfNeeded(None))
        .await
        .expect("a media send returns before its upload");
    harness.media.wait_until_upload_started().await;
    harness.media.finish_upload().await;
    harness.tasks.settle().await;

    let mut failure = None;
    while let Ok(event) = events.try_recv() {
        if let SdkEvent::Message(MessageEvent::SendFailed {
            client_msg_id: failed,
            reason,
            ..
        }) = event
            && failed == client_msg_id
        {
            failure = Some(reason);
        }
    }
    assert!(
        failure.is_some_and(|reason| reason.contains("controlled upload failed")),
        "the failed upload reaches hosts as SendFailed"
    );
    assert!(harness.queue.enqueued().await.is_empty());

    let stored = harness
        .messages
        .get_by_client_msg_id(&client_msg_id)
        .await
        .expect("store read")
        .expect("failed optimistic message");
    assert_eq!(stored.client_msg_id, client_msg_id);
    assert_eq!(stored.status, MessageStatus::Failed);
    assert!(stored.local_state.failed);
    assert!(!stored.local_state.sending);
    assert!(!stored.local_state.uploading);
    let Elem::File(file) = stored.content.as_ref().expect("file content") else {
        panic!("expected file content")
    };
    assert_eq!(file.file_id, "/tmp/fail.png");
    assert_eq!(file.url, "/tmp/fail.png");

    let sort_ts = stored.local_state.sort_ts;
    *harness.media.result.lock().await = MediaResult::Uploaded(UploadedMedia {
        file_id: "retry-upload".into(),
        file_name: "fail.png".into(),
        mime_type: "image/png".into(),
        size: 100,
        url: None,
        cdn_url: None,
    });
    let ack = harness
        .usecase
        .submit(stored.into(), SendMedia::UploadIfNeeded(None))
        .await
        .unwrap();
    assert_eq!(ack.key.client_msg_id, client_msg_id);
    harness.tasks.settle().await;
    let [sent] = harness
        .queue
        .enqueued()
        .await
        .try_into()
        .expect("exactly one queued send");
    let sent: IMMessage = sent;
    assert_eq!(sent.client_msg_id, client_msg_id);
    assert_eq!(sent.local_state.sort_ts, sort_ts);
    assert_eq!(sent.local_state.upload_progress, 100);
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn failed_uploads_survive_sqlite_reopen_and_retry_the_original_row() {
    use super::upload_progress_percent;
    use crate::domain::MessageReader;
    use crate::infrastructure::persistence::sqlite::{
        SqliteConversationRepo, SqliteMessageRepo, init_schema,
    };
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::sync::atomic::{AtomicU32, Ordering};

    let path = std::env::temp_dir().join(format!("flare-file-retry-{}.db", uuid::Uuid::new_v4()));
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .connect_with(options.clone())
        .await
        .unwrap();
    init_schema(&pool).await.unwrap();
    let harness = TestHarness::with_stores(
        MediaResult::Failed,
        Arc::new(SqliteMessageRepo::new(pool.clone())),
        Arc::new(SqliteConversationRepo::new(pool.clone())),
    );
    let first = local_file_message(MediaSource::Path("/tmp/first-file.txt".into()));
    let second = local_file_message(MediaSource::Path("/tmp/second-file.txt".into()));
    let first_key = format!("client:{}", first.client_msg_id);
    let second_key = format!("client:{}", second.client_msg_id);
    harness.media.finish_upload().await;
    for message in [first.clone(), second] {
        harness
            .usecase
            .submit(message.into(), SendMedia::UploadIfNeeded(None))
            .await
            .expect("a media send returns before its upload");
        harness.tasks.settle().await;
    }
    let failed_ids: Vec<String> =
        sqlx::query_scalar("SELECT client_msg_id FROM messages WHERE is_local = 1 AND failed = 1")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        failed_ids.len(),
        2,
        "both failures must be written to SQLite"
    );

    // Exercise an upgrade with one surviving failure from the old SQLite writer.
    sqlx::query("UPDATE messages SET server_id = '' WHERE client_msg_id = ?")
        .bind(&first.client_msg_id)
        .execute(&pool)
        .await
        .unwrap();
    drop(harness);
    pool.close().await;

    let pool = SqlitePoolOptions::new()
        .connect_with(options)
        .await
        .unwrap();
    let messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    let recovered = messages
        .get_by_client_msg_id(&first.client_msg_id)
        .await
        .unwrap()
        .expect("the second failed upload must not overwrite the first");
    assert_eq!(recovered.timeline_key(), first_key);
    assert!(recovered.local_state.failed);
    let Elem::File(file) = recovered.content.as_ref().unwrap() else {
        panic!("expected the original file");
    };
    assert_eq!(file.file_id, "/tmp/first-file.txt");
    let conversation_id = recovered.conversation_id.clone();
    let sort_ts = recovered.local_state.sort_ts;
    let harness = TestHarness::with_stores(
        MediaResult::Uploaded(UploadedMedia {
            file_id: "uploaded-file".into(),
            file_name: "first-file.txt".into(),
            mime_type: "text/plain".into(),
            size: 100,
            url: None,
            cdn_url: None,
        }),
        messages.clone(),
        Arc::new(SqliteConversationRepo::new(pool.clone())),
    );
    let progress = Arc::new(AtomicU32::new(0));
    let callback = progress.clone();
    let ack = harness
        .usecase
        .submit(
            recovered.into(),
            SendMedia::UploadIfNeeded(Some(Arc::new(move |update| {
                callback.store(upload_progress_percent(&update), Ordering::Relaxed);
            }))),
        )
        .await
        .expect("a media send returns before its upload");
    harness.media.wait_until_upload_started().await;
    let uploading = messages
        .get_by_client_msg_id(&first.client_msg_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(uploading.timeline_key(), first_key);
    assert!(uploading.local_state.uploading);
    assert!(!uploading.local_state.failed);
    assert_eq!(progress.load(Ordering::Relaxed), 50);
    harness.media.finish_upload().await;
    harness.tasks.settle().await;
    assert_eq!(ack.key.client_msg_id, first.client_msg_id);
    let rows = messages
        .get_by_conversation(&conversation_id, 0, 10)
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    let sent = rows
        .iter()
        .find(|row| row.timeline_key() == first_key)
        .unwrap();
    assert_eq!(sent.local_state.upload_progress, 100);
    assert_eq!(sent.local_state.sort_ts, sort_ts);
    assert!(
        rows.iter()
            .any(|row| row.timeline_key() == second_key && row.local_state.failed)
    );
    let queued = harness.queue.enqueued().await;
    assert_eq!(queued.len(), 1);
    assert!(queued[0].server_id.is_empty());
    pool.close().await;
    std::fs::remove_file(path).unwrap();
}

/// A host gets the message as JSON and hands it back to `send`: the declared sources go both ways.
#[test]
fn pending_uploads_survive_the_message_json() {
    let message = local_file_message(MediaSource::Path("/tmp/a.png".into()));
    let json = serde_json::to_value(&message).expect("message json");
    assert_eq!(
        json["localState"]["pendingUploads"],
        serde_json::json!([{ "kind": "path", "value": "/tmp/a.png" }])
    );
    let back = IMMessage::from_json_value(json).expect("message from json");
    assert_eq!(
        back.local_state.pending_uploads,
        message.local_state.pending_uploads
    );
}
