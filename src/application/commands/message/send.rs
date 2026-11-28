use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::application::commands::SendMessageCommand;
use crate::domain::content::model::message_elem::{
    AudioInfoElem, Elem, ImageInfoElem, VideoInfoElem,
};
use crate::domain::link::port::{Clock, timeout as with_timeout};
use crate::domain::media::port::MediaProbe;
use crate::domain::media::port::{
    MediaMetadata, MediaServicePort, MediaSourceDescriptor, MediaSourceKind, ProcessedMedia,
    UploadProgressSink,
};
use crate::domain::message::model::{IMMessage, MessageLocalState, MessageStatus, SendAck};
use crate::domain::session::port::CurrentUser;
use crate::domain::session::port::TaskSpawner;
use crate::domain::{
    ConversationIdentityService, ConversationStore, MessageActor, MessageDraftService, MessageStore,
};
use crate::domain::{MessageKey, ReliableSendQueuePort, UploadedMedia};
use crate::domain::{UploadPhase, UploadProgress, UploadProgressCallback};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::port::EventPublisher;
use crate::events::{EventBus, MessageEvent, SdkEvent};
use crate::extension::middleware::MiddlewareChain;
use base64::Engine as _;
use flare_proto::common::ImageFormat;

pub(crate) enum SendMedia {
    Ready,
    UploadIfNeeded(Option<UploadProgressCallback>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SendDurability {
    Durable,
    Volatile,
}

#[derive(Debug)]
pub(crate) struct SendReceipt {
    pub(crate) key: MessageKey,
    pub(crate) durability: SendDurability,
}

impl From<SendReceipt> for SendAck {
    fn from(receipt: SendReceipt) -> Self {
        tracing::trace!(durability = ?receipt.durability, "outgoing message accepted locally");
        Self {
            client_msg_id: receipt.key.client_msg_id,
            conversation_id: receipt.key.conversation_id,
            ack_id: None,
            result: None,
        }
    }
}

pub struct MessageSendUseCase {
    clock: &'static dyn Clock,
    new_client_id: fn() -> String,
    tasks: &'static dyn TaskSpawner,
    media_probe: &'static dyn MediaProbe,
    store: Arc<dyn MessageStore>,
    conversation_store: Arc<dyn ConversationStore>,
    chain: Arc<MiddlewareChain>,
    current_user_id: Arc<dyn CurrentUser>,
    outbox: Option<(Arc<dyn ReliableSendQueuePort>, SendDurability)>,
    media_service: Arc<dyn MediaServicePort>,
    bus: EventBus,
    draft_service: MessageDraftService,
}

impl MessageSendUseCase {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        clock: &'static dyn Clock,
        new_client_id: fn() -> String,
        tasks: &'static dyn TaskSpawner,
        media_probe: &'static dyn MediaProbe,
        store: Arc<dyn MessageStore>,
        conversation_store: Arc<dyn ConversationStore>,
        chain: Arc<MiddlewareChain>,
        current_user_id: Arc<dyn CurrentUser>,
        outbox: Option<(Arc<dyn ReliableSendQueuePort>, SendDurability)>,
        media_service: Arc<dyn MediaServicePort>,
        bus: EventBus,
    ) -> Self {
        Self {
            clock,
            new_client_id,
            tasks,
            media_probe,
            store,
            conversation_store,
            chain,
            current_user_id,
            outbox,
            media_service,
            bus,
            draft_service: MessageDraftService::default(),
        }
    }

    pub async fn current_user_id(&self) -> Result<String> {
        let uid = self.current_user_id.current_user_id().await;
        if uid.is_empty() {
            return Err(CoreSdkError::localized(ErrorCode::NotConnected, "未连接"));
        }
        Ok(uid)
    }

    async fn actor(&self) -> Result<MessageActor> {
        MessageActor::require(self.current_user_id().await?)
    }

    pub(crate) async fn submit(&self, message: IMMessage, media: SendMedia) -> Result<SendReceipt> {
        let (queue, durability) = self.outbox.as_ref().ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::ConfigurationError, "missing account outbox")
        })?;
        let mut message = self.prepare_outbound_identity(message).await?;
        if message.local_state.is_local && message.server_id == message.client_msg_id {
            message.server_id.clear();
        }
        if let SendMedia::UploadIfNeeded(on_progress) = media {
            message.status = MessageStatus::Created as i32;
            if requires_media_upload(message.content.as_ref()) {
                return self
                    .upload_and_enqueue(message, on_progress, queue.as_ref(), *durability)
                    .await;
            }
        }
        self.enqueue(message, queue.as_ref(), *durability).await
    }

    /// Waits until the server confirms a message that `send` queued, or the send fails
    /// terminally. Times out with `OperationTimeout`; the message stays queued and keeps
    /// retrying either way.
    pub async fn await_confirmation(
        &self,
        key: &crate::domain::MessageKey,
        timeout: std::time::Duration,
    ) -> Result<crate::domain::SendConfirmation> {
        use crate::domain::SendConfirmation;
        use crate::events::{SdkEventKind, SyncNotify};
        if self.current_user_id().await? != key.sender_id {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.message.not_found",
            ));
        }
        // Subscribe before the first read so a confirmation landing in between is seen.
        let mut events = self.bus.subscribe_kind(SdkEventKind::Message);
        let wait = async {
            if let Some(done) = self.confirmation_state(key).await? {
                return Ok(done);
            }
            loop {
                let event = events.recv().await.map_err(|_| {
                    CoreSdkError::localized(ErrorCode::NotConnected, "sdk.message.session_changed")
                })?;
                match event {
                    SdkEvent::Message(MessageEvent::SendFailed { client_msg_id, .. })
                        if client_msg_id == key.client_msg_id => {}
                    SdkEvent::Message(MessageEvent::SendAck { ack })
                        if ack.client_msg_id == key.client_msg_id
                            && ack.conversation_id == key.conversation_id => {}
                    // Missed events after a lag: the committed row is still authoritative.
                    SdkEvent::Sync(SyncNotify::ResyncNeeded { .. }) => {}
                    _ => continue,
                }
                if let Some(done) = self.confirmation_state(key).await? {
                    return Ok(done);
                }
            }
        };
        with_timeout(self.clock, timeout, wait).await.map_err(|_| {
            CoreSdkError::localized(ErrorCode::OperationTimeout, "sdk.message.confirm_timeout")
        })?
    }

    async fn confirmation_state(
        &self,
        key: &crate::domain::MessageKey,
    ) -> Result<Option<crate::domain::SendConfirmation>> {
        use crate::domain::SendConfirmation;
        let Some(message) = self.store.get_by_message_key(key).await? else {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.message.not_found",
            ));
        };
        let state = &message.local_state;
        Ok(if state.failed {
            Some(SendConfirmation::Failed {
                reason: "send failed".to_owned(),
            })
        } else if !state.sending && !state.is_local && !message.server_id.is_empty() {
            Some(SendConfirmation::Persisted {
                server_id: message.server_id,
                conversation_seq: message.conversation_seq,
            })
        } else {
            None
        })
    }

    async fn prepare_outbound_identity(&self, mut message: IMMessage) -> Result<IMMessage> {
        let actor = self.actor().await?;
        if let Some(rewrite) = ConversationIdentityService::canonicalize_single_chat_message(
            &mut message,
            &actor.user_id,
        ) {
            self.store
                .rewrite_conversation_id(&rewrite.from, &rewrite.to)
                .await?;
            self.conversation_store
                .merge_conversation_identity(&rewrite.from, &rewrite.to)
                .await?;
        }
        self.draft_service.prepare_outbound_identity(
            &actor,
            self.clock,
            self.new_client_id,
            message,
        )
    }

    async fn enqueue(
        &self,
        mut message: IMMessage,
        queue: &dyn ReliableSendQueuePort,
        durability: SendDurability,
    ) -> Result<SendReceipt> {
        message.materialize_encoded_content_from_elem();
        self.draft_service.validate_outbound_message(&message)?;
        let key = SendMessageCommand::new(message)
            .execute(self.clock, queue, &self.chain)
            .await?;
        Ok(SendReceipt { key, durability })
    }

    async fn ensure_optimistic_conversation(&self, message: &IMMessage) -> Result<()> {
        let conversation_id = message.conversation_id.trim();
        if conversation_id.is_empty() {
            return Ok(());
        }
        if self
            .conversation_store
            .get(conversation_id)
            .await?
            .is_some()
        {
            return Ok(());
        }

        let Some(conversation) = ConversationIdentityService::outgoing_conversation(message) else {
            return Ok(());
        };
        self.conversation_store.save_batch(&[conversation]).await
    }

    async fn upload_and_enqueue(
        &self,
        mut message: IMMessage,
        on_progress: Option<UploadProgressCallback>,
        queue: &dyn ReliableSendQueuePort,
        durability: SendDurability,
    ) -> Result<SendReceipt> {
        let sort_ts = message.timeline_sort_ts();
        message.status = MessageStatus::Created as i32;
        message.local_state = MessageLocalState {
            sending: true,
            failed: false,
            is_local: true,
            uploading: true,
            upload_progress: 0,
            sort_ts,
        };
        attach_local_media_preview(self.media_probe, &mut message);
        message.materialize_encoded_content_from_elem();
        self.ensure_optimistic_conversation(&message).await?;
        persist_local_message_update(&self.store, &self.conversation_store, &self.bus, &message)
            .await?;

        let key = message.message_key().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "incomplete outgoing message key",
            )
        })?;
        let uploading = Arc::new(tokio::sync::Mutex::new(true));
        let progress = self.upload_progress_callback(key.clone(), on_progress, uploading.clone());
        let result = self
            .normalize_message_media_with_progress(message.clone(), Some(progress))
            .await;
        // Drain an in-flight progress write before publishing the result. A later retry resets the
        // same row to zero, so no task from this attempt may update it after this point.
        *uploading.lock().await = false;
        let normalized = match result {
            Ok(mut normalized) => {
                normalized.status = MessageStatus::Created as i32;
                normalized.local_state = MessageLocalState {
                    sending: true,
                    failed: false,
                    is_local: true,
                    uploading: false,
                    upload_progress: 100,
                    sort_ts,
                };
                normalized.materialize_encoded_content_from_elem();
                if !queue.projects_outgoing_conversation() {
                    persist_local_message_update(
                        &self.store,
                        &self.conversation_store,
                        &self.bus,
                        &normalized,
                    )
                    .await?;
                }
                normalized
            }
            Err(error) => {
                let mut failed = self
                    .store
                    .get_by_message_key(&key)
                    .await?
                    .unwrap_or(message);
                failed.status = MessageStatus::Failed as i32;
                failed.local_state = MessageLocalState {
                    sending: false,
                    failed: true,
                    is_local: true,
                    uploading: false,
                    upload_progress: failed.local_state.upload_progress,
                    sort_ts,
                };
                persist_local_message_update(
                    &self.store,
                    &self.conversation_store,
                    &self.bus,
                    &failed,
                )
                .await?;
                self.bus.emit(SdkEvent::Message(MessageEvent::SendFailed {
                    client_msg_id: key.client_msg_id,
                    reason: error.to_string(),
                    error: crate::domain::SendFailure::from_error(&error),
                }));
                return Err(error);
            }
        };

        match self.enqueue(normalized.clone(), queue, durability).await {
            Ok(ack) => Ok(ack),
            Err(error) => {
                let mut failed = normalized;
                failed.status = MessageStatus::Failed as i32;
                failed.local_state = MessageLocalState {
                    sending: false,
                    failed: true,
                    is_local: true,
                    uploading: false,
                    upload_progress: 100,
                    sort_ts,
                };
                persist_local_message_update(
                    &self.store,
                    &self.conversation_store,
                    &self.bus,
                    &failed,
                )
                .await?;
                self.bus.emit(SdkEvent::Message(MessageEvent::SendFailed {
                    client_msg_id: failed.client_msg_id.clone(),
                    reason: error.to_string(),
                    error: crate::domain::SendFailure::from_error(&error),
                }));
                Err(error)
            }
        }
    }

    fn upload_progress_callback(
        &self,
        key: MessageKey,
        external: Option<UploadProgressCallback>,
        uploading: Arc<tokio::sync::Mutex<bool>>,
    ) -> UploadProgressCallback {
        let store = self.store.clone();
        let conversation_store = self.conversation_store.clone();
        let bus = self.bus.clone();
        let last_persisted = Arc::new(AtomicU32::new(0));
        let tasks = self.tasks;
        Arc::new(move |progress: UploadProgress| {
            if bus.lifetime().retired() {
                return;
            }
            if let Some(callback) = external.as_ref() {
                callback(progress.clone());
            }
            let next_progress = if matches!(progress.phase, UploadPhase::Finished) {
                100
            } else {
                upload_progress_percent(&progress).min(99)
            };
            if !progress_worth_persisting(last_persisted.load(Ordering::Relaxed), next_progress) {
                return;
            }
            last_persisted.store(next_progress, Ordering::Relaxed);
            let key = key.clone();
            let store = store.clone();
            let conversation_store = conversation_store.clone();
            let bus = bus.clone();
            let uploading = uploading.clone();
            tasks.detach(Box::pin(async move {
                bus.lifetime()
                    .until_retired(async {
                        let active = uploading.lock().await;
                        if !*active {
                            return;
                        }
                        let Ok(Some(mut current)) = store.get_by_message_key(&key).await else {
                            return;
                        };
                        if current.local_state.failed
                            || current.status == MessageStatus::Failed as i32
                        {
                            return;
                        }
                        if !current.local_state.uploading
                            && current.local_state.upload_progress >= 100
                        {
                            return;
                        }
                        if next_progress < current.local_state.upload_progress {
                            return;
                        }
                        current.local_state.sending = true;
                        current.local_state.failed = false;
                        current.local_state.is_local = true;
                        current.local_state.uploading = true;
                        current.local_state.upload_progress = next_progress;
                        let _ = persist_local_message_update(
                            &store,
                            &conversation_store,
                            &bus,
                            &current,
                        )
                        .await;
                    })
                    .await;
            }));
        })
    }

    async fn normalize_message_media_with_progress(
        &self,
        mut message: IMMessage,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<IMMessage> {
        let mut touched = false;
        if let Some(ref mut content) = message.content {
            match content {
                Elem::File(file) => {
                    if let Some(source) = upload_source(&file.file_id, Some(&file.url)) {
                        #[cfg(target_arch = "wasm32")]
                        let source = if matches!(source.kind, MediaSourceKind::Blob) {
                            source.with_metadata(MediaMetadata {
                                file_name: file.file_name.clone(),
                                mime_type: file.mime_type.clone(),
                                size: u64::try_from(file.file_size).unwrap_or_default(),
                                ..Default::default()
                            })
                        } else {
                            source
                        };
                        let uploaded = self
                            .upload_media_source(source, on_progress.clone())
                            .await?;
                        let display_url = uploaded_media_display_url(&uploaded);
                        file.file_id = uploaded.file_id;
                        if !uploaded.file_name.is_empty() {
                            file.file_name = uploaded.file_name;
                        }
                        if !uploaded.mime_type.is_empty() {
                            file.mime_type = uploaded.mime_type;
                        }
                        if uploaded.size > 0 {
                            file.file_size = uploaded.size;
                        }
                        file.url = display_url;
                        touched = true;
                    }
                }
                Elem::Image(image) => {
                    let source_media: Option<MediaSourceDescriptor> =
                        image.source.as_ref().and_then(image_info_media_source);
                    let thumb_media: Option<MediaSourceDescriptor> =
                        image.thumbnail.as_ref().and_then(image_info_media_source);
                    if let Some(source) = source_media {
                        let uploaded = self
                            .upload_media_source(source.clone(), on_progress.clone())
                            .await?;
                        let desc = uploaded_media_to_image_descriptor(&uploaded);
                        image.source = desc.clone();
                        match thumb_media {
                            Some(thumb) if !same_media_source(&thumb, &source) => {
                                let uploaded_thumb =
                                    self.upload_media_source(thumb, on_progress.clone()).await?;
                                image.thumbnail =
                                    uploaded_media_to_image_descriptor(&uploaded_thumb);
                            }
                            _ => {
                                image.thumbnail = image.source.clone();
                            }
                        }
                        touched = true;
                    } else if let Some(thumb) = thumb_media {
                        let uploaded = self.upload_media_source(thumb, on_progress.clone()).await?;
                        let desc = uploaded_media_to_image_descriptor(&uploaded);
                        image.source = desc.clone();
                        image.thumbnail = desc;
                        touched = true;
                    }
                }
                Elem::Video(video) => {
                    if let Some(source) = upload_source(
                        &video.video_id,
                        video.source.as_ref().map(|s| s.url.as_str()),
                    ) {
                        let uploaded = self
                            .upload_media_source(source, on_progress.clone())
                            .await?;
                        video.video_id = uploaded.file_id.clone();
                        video.source =
                            uploaded_media_to_video_descriptor(&uploaded, video.source.as_ref());
                        touched = true;
                    }
                }
                Elem::Audio(audio) => {
                    if let Some(source) = upload_source(
                        &audio.audio_id,
                        audio.source.as_ref().map(|s| s.url.as_str()),
                    ) {
                        let uploaded = self
                            .upload_media_source(source, on_progress.clone())
                            .await?;
                        audio.audio_id = uploaded.file_id.clone();
                        audio.source =
                            uploaded_media_to_audio_descriptor(&uploaded, audio.source.as_ref());
                        touched = true;
                    }
                }
                Elem::ImageGroup(group) => {
                    let count = group.images.len();
                    for (index, image) in group.images.iter_mut().enumerate() {
                        if let Some(source) = image_info_media_source(image) {
                            let progress = on_progress
                                .clone()
                                .map(|callback| image_group_progress(callback, index, count));
                            let uploaded = self.upload_media_source(source, progress).await?;
                            if let Some(desc) = uploaded_media_to_image_descriptor(&uploaded) {
                                *image = desc;
                                touched = true;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if touched {
            message.encoded_content.clear();
        }
        Ok(message)
    }

    async fn upload_media_source(
        &self,
        source: MediaSourceDescriptor,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        let media = processed_media_from_source(source)?;
        let progress: Option<UploadProgressSink> =
            on_progress.map(|callback| Box::new(move |progress| callback(progress)) as _);
        self.media_service.upload(media, None, progress).await
    }
}

async fn persist_local_message_update(
    store: &Arc<dyn MessageStore>,
    conversation_store: &Arc<dyn ConversationStore>,
    bus: &EventBus,
    message: &IMMessage,
) -> Result<()> {
    store.save_one(message).await?;
    update_local_conversation_projection(conversation_store, message).await?;
    bus.emit(SdkEvent::Message(MessageEvent::ReceivedBatch {
        messages: vec![message.clone()],
    }));
    Ok(())
}

async fn update_local_conversation_projection(
    conversation_store: &Arc<dyn ConversationStore>,
    message: &IMMessage,
) -> Result<()> {
    let conversation_id = message.conversation_id.trim();
    if conversation_id.is_empty() {
        return Ok(());
    }
    let message_id = if message.server_id.trim().is_empty() {
        message.client_msg_id.trim()
    } else {
        message.server_id.trim()
    };
    if message_id.is_empty() {
        return Ok(());
    }
    let preview = message.text_for_storage();
    conversation_store
        .update_last_message(
            conversation_id,
            message_id,
            message.sender_id(),
            message.timeline_sort_ts(),
            preview.as_deref(),
            message.conversation_seq,
        )
        .await
}

/// 多图消息逐张上传，每张各自从 0 报到 100；换算成整组进度，否则第二张起
/// 全被「进度不回退」挡掉，进度条停在第一张传完的位置。
fn image_group_progress(
    callback: UploadProgressCallback,
    index: usize,
    count: usize,
) -> UploadProgressCallback {
    let count = count.max(1) as u64;
    let index = index as u64;
    Arc::new(move |mut progress: UploadProgress| {
        let percent = u64::from(upload_progress_percent(&progress));
        progress.uploaded_bytes = index * 100 + percent;
        progress.total_bytes = count * 100;
        if matches!(progress.phase, UploadPhase::Finished) && index + 1 < count {
            progress.phase = UploadPhase::Uploading;
        }
        callback(progress);
    })
}

/// 进度落库的最小步长（百分点）。每次落库都整条重写消息再经总线推给界面，
/// 而传输层按 64KB 块 / XHR 事件上报 —— 不节流，几 MB 的文件就是上百次整条重写。
const UPLOAD_PROGRESS_PERSIST_STEP: u32 = 5;

fn progress_worth_persisting(last_persisted: u32, next: u32) -> bool {
    next > last_persisted
        && (next >= 99 || next >= last_persisted.saturating_add(UPLOAD_PROGRESS_PERSIST_STEP))
}

fn upload_progress_percent(progress: &UploadProgress) -> u32 {
    if matches!(progress.phase, UploadPhase::Finished) {
        return 100;
    }
    if let Some(percent) = progress
        .uploaded_bytes
        .saturating_mul(100)
        .checked_div(progress.total_bytes)
    {
        return percent.min(100) as u32;
    }
    match progress.phase {
        UploadPhase::Preparing => 0,
        UploadPhase::Uploading => 1,
        UploadPhase::Completing => 99,
        UploadPhase::Finished => 100,
    }
}

fn attach_local_media_preview(probe: &dyn MediaProbe, message: &mut IMMessage) {
    let Some(ref mut content) = message.content else {
        return;
    };
    match content {
        Elem::File(file) => {
            if file.url.trim().is_empty()
                && let Some(locator) = local_preview_locator(&file.file_id)
            {
                file.url = locator;
            }
            // 上传完成前气泡就要有文件名、大小、类型：以前要等上传结果回填，
            // 上传期间文件气泡只有一个没名字的图标。
            if let Some(facts) = local_media_facts(probe, &file.file_id) {
                if file.file_name.trim().is_empty() {
                    file.file_name = facts.file_name;
                }
                if file.file_size <= 0 {
                    file.file_size = facts.size;
                }
                if file.mime_type.trim().is_empty() {
                    file.mime_type = facts.mime_type;
                }
            }
        }
        Elem::Image(image) => {
            if let Some(source) = image.source.as_mut() {
                attach_image_preview(source);
                fill_local_facts(
                    probe,
                    &source.image_id.clone(),
                    &mut source.mime_type,
                    &mut source.size,
                );
            }
            if let Some(thumbnail) = image.thumbnail.as_mut() {
                attach_image_preview(thumbnail);
            }
            if image.thumbnail.is_none() {
                image.thumbnail = image.source.clone();
            }
        }
        Elem::ImageGroup(group) => {
            for image in &mut group.images {
                attach_image_preview(image);
                let locator = image.image_id.clone();
                fill_local_facts(probe, &locator, &mut image.mime_type, &mut image.size);
            }
        }
        Elem::Video(video) => {
            if video.source.is_none()
                && let Some(locator) = local_preview_locator(&video.video_id)
            {
                video.source = Some(VideoInfoElem {
                    uuid: video.video_id.clone(),
                    url: locator,
                    mime_type: String::new(),
                    size: 0,
                    duration_ms: 0,
                    width: 0,
                    height: 0,
                });
            }
            if let Some(source) = video.source.as_mut() {
                attach_video_preview(source, &video.video_id);
                fill_local_facts(
                    probe,
                    &video.video_id,
                    &mut source.mime_type,
                    &mut source.size,
                );
                fill_local_duration(probe, &video.video_id, &source.url, &mut source.duration_ms);
            }
        }
        Elem::Audio(audio) => {
            if audio.source.is_none()
                && let Some(locator) = local_preview_locator(&audio.audio_id)
            {
                audio.source = Some(AudioInfoElem {
                    uuid: audio.audio_id.clone(),
                    url: locator,
                    mime_type: String::new(),
                    size: 0,
                    duration_ms: 0,
                });
            }
            if let Some(source) = audio.source.as_mut() {
                attach_audio_preview(source, &audio.audio_id);
                fill_local_facts(
                    probe,
                    &audio.audio_id,
                    &mut source.mime_type,
                    &mut source.size,
                );
                fill_local_duration(probe, &audio.audio_id, &source.url, &mut source.duration_ms);
            }
        }
        _ => {}
    }
    message.encoded_content.clear();
}

fn attach_image_preview(info: &mut ImageInfoElem) {
    if !info.url.trim().is_empty() {
        return;
    }
    let locator =
        local_preview_locator(&info.image_id).or_else(|| local_preview_locator(&info.uuid));
    if let Some(locator) = locator {
        info.url = locator;
    }
}

fn attach_video_preview(info: &mut VideoInfoElem, fallback: &str) {
    if !info.url.trim().is_empty() {
        return;
    }
    let locator = local_preview_locator(&info.uuid).or_else(|| local_preview_locator(fallback));
    if let Some(locator) = locator {
        info.url = locator;
    }
}

fn attach_audio_preview(info: &mut AudioInfoElem, fallback: &str) {
    if !info.url.trim().is_empty() {
        return;
    }
    let locator = local_preview_locator(&info.uuid).or_else(|| local_preview_locator(fallback));
    if let Some(locator) = locator {
        info.url = locator;
    }
}

/// 从本地媒体来源读出的文件名、大小、类型（上传前就能显示）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct LocalMediaFacts {
    file_name: String,
    size: i64,
    mime_type: String,
}

fn fill_local_facts(probe: &dyn MediaProbe, locator: &str, mime_type: &mut String, size: &mut i64) {
    if let Some(facts) = local_media_facts(probe, locator) {
        if mime_type.trim().is_empty() {
            *mime_type = facts.mime_type;
        }
        if *size <= 0 {
            *size = facts.size;
        }
    }
}

/// 音视频没带时长（0）时，从本地文件头读出来：MP4/MOV/M4A 读 `mvhd`，WAV 读 `fmt `/`data`。
///
/// 宿主按本地路径发音视频通常不传时长（Flutter `createMedia(path, 'video')`、kit 录的
/// pcm16 `.wav` 语音都没有），以前气泡在各端都显示 00:00。只读容器头；webm、截断文件、
/// 非本地路径（`data:`、`content://`、`blob:`）读不出就维持 0，绝不因此让发送失败。
fn fill_local_duration(
    probe: &dyn MediaProbe,
    media_id: &str,
    preview_url: &str,
    duration_ms: &mut i64,
) {
    if *duration_ms > 0 {
        return;
    }
    if let Some(ms) = local_container_duration_ms(probe, media_id)
        .or_else(|| local_container_duration_ms(probe, preview_url))
    {
        *duration_ms = ms;
    }
}

fn local_container_duration_ms(probe: &dyn MediaProbe, locator: &str) -> Option<i64> {
    let source = extract_media_source(locator)?;
    if !matches!(source.kind, MediaSourceKind::Path) {
        return None;
    }
    let duration = probe.duration_ms(std::path::Path::new(&source.locator));
    duration.and_then(|ms| i64::try_from(ms).ok())
}

/// `data:<mime>;name=<编码后的文件名>;size=<字节数>;base64,…` 读头部；本地路径读文件名，
/// 原生端再读文件大小。认不出的来源（blob:、content:// 等）返回 `None`，交给上传结果回填。
fn local_media_facts(probe: &dyn MediaProbe, locator: &str) -> Option<LocalMediaFacts> {
    let source = extract_media_source(locator)?;
    match source.kind {
        MediaSourceKind::Bytes if source.locator.starts_with("data:") => {
            let (header, body) = source.locator.split_once(',')?;
            let header = header.strip_prefix("data:").unwrap_or(header);
            let mut facts = LocalMediaFacts {
                file_name: String::new(),
                size: 0,
                mime_type: String::new(),
            };
            let mut base64_encoded = false;
            for part in header.split(';').map(str::trim).filter(|p| !p.is_empty()) {
                if part.eq_ignore_ascii_case("base64") {
                    base64_encoded = true;
                } else if let Some((key, value)) = part.split_once('=') {
                    match key {
                        "name" => facts.file_name = percent_decode(value),
                        "size" => facts.size = value.parse::<i64>().unwrap_or(0),
                        _ => {}
                    }
                } else if part.contains('/') {
                    facts.mime_type = part.to_string();
                }
            }
            if facts.size <= 0 && base64_encoded {
                let body = body.trim_end();
                let padding = body.chars().rev().take_while(|c| *c == '=').count();
                facts.size = ((body.len() / 4) * 3).saturating_sub(padding) as i64;
            }
            if facts.mime_type.is_empty() {
                facts.mime_type = mime_type_for_name(&facts.file_name);
            }
            Some(facts)
        }
        MediaSourceKind::Path => {
            let path = std::path::Path::new(&source.locator);
            let file_name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let size = probe.file_size(path);
            let mime_type = mime_type_for_name(&file_name);
            Some(LocalMediaFacts {
                file_name,
                size,
                mime_type,
            })
        }
        _ => None,
    }
}

/// 按扩展名给出 MIME；认不出返回空串（不硬塞 octet-stream，让上传结果来定）。
fn mime_type_for_name(file_name: &str) -> String {
    let ext = file_name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "",
    }
    .to_string()
}

fn local_preview_locator(value: &str) -> Option<String> {
    extract_media_source(value).map(|source| match source.kind {
        MediaSourceKind::Path => source.locator,
        MediaSourceKind::Uri
        | MediaSourceKind::Asset
        | MediaSourceKind::Blob
        | MediaSourceKind::Bytes
        | MediaSourceKind::Custom(_) => source.locator,
    })
}

/// 识别「可上传媒体源」：Unix/Windows path、`file://`、Android `content://`、
/// iOS `ph://`/`assets-library://`、RN/uni-app 临时 URI、Web `blob:`/`data:`。
fn extract_media_source(input: &str) -> Option<MediaSourceDescriptor> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if input.starts_with('/') || input.starts_with("./") || input.starts_with("../") {
        return Some(MediaSourceDescriptor::path(input));
    }
    // Windows: C:\path 或 C:/path
    let b = input.as_bytes();
    if input.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        return Some(MediaSourceDescriptor::path(input));
    }
    // UNC \\server\share
    if input.starts_with("\\\\") {
        return Some(MediaSourceDescriptor::path(input));
    }
    if let Some(rest) = input.strip_prefix("file://") {
        let path_str = file_url_to_path_string(rest)?;
        return Some(MediaSourceDescriptor::path(path_str));
    }
    if input.starts_with("content://")
        || input.starts_with("rnfs://")
        || input.starts_with("wxfile://")
        || input.starts_with("uni://")
    {
        return Some(MediaSourceDescriptor::uri(input));
    }
    if input.starts_with("ph://")
        || input.starts_with("assets-library://")
        || input.starts_with("asset://")
        || input.starts_with("assets://")
    {
        return Some(MediaSourceDescriptor::asset(input));
    }
    if input.starts_with("blob:") {
        return Some(MediaSourceDescriptor::blob(input));
    }
    if input.starts_with("data:") {
        return Some(MediaSourceDescriptor::bytes(input, Default::default()));
    }
    None
}

/// `file://` 之后的路径段：`/Users/...` 保留；`/C:/...` 去掉前导 `/` 得到 `C:/...`。
fn file_url_to_path_string(after_scheme: &str) -> Option<String> {
    if after_scheme.is_empty() {
        return None;
    }
    if after_scheme.starts_with('/')
        && after_scheme.len() >= 3
        && after_scheme.as_bytes()[2] == b':'
        && after_scheme.as_bytes()[1].is_ascii_alphabetic()
    {
        return Some(after_scheme[1..].to_string());
    }
    Some(after_scheme.to_string())
}

fn requires_media_upload(content: Option<&Elem>) -> bool {
    match content {
        Some(Elem::File(file)) => upload_source(&file.file_id, Some(&file.url)).is_some(),
        Some(Elem::Image(image)) => image
            .source
            .iter()
            .chain(image.thumbnail.iter())
            .any(|info| image_info_media_source(info).is_some()),
        Some(Elem::Video(video)) => upload_source(
            &video.video_id,
            video.source.as_ref().map(|s| s.url.as_str()),
        )
        .is_some(),
        Some(Elem::Audio(audio)) => upload_source(
            &audio.audio_id,
            audio.source.as_ref().map(|s| s.url.as_str()),
        )
        .is_some(),
        Some(Elem::ImageGroup(group)) => group
            .images
            .iter()
            .any(|info| image_info_media_source(info).is_some()),
        _ => false,
    }
}

fn upload_source(id: &str, url: Option<&str>) -> Option<MediaSourceDescriptor> {
    extract_media_source(id).or_else(|| url.and_then(extract_media_source))
}

fn image_info_media_source(info: &ImageInfoElem) -> Option<MediaSourceDescriptor> {
    let id = info.image_id.trim();
    if !id.is_empty()
        && let Some(source) = extract_media_source(id)
    {
        return Some(source);
    }
    let u = info.uuid.trim();
    if !u.is_empty()
        && let Some(source) = extract_media_source(u)
    {
        return Some(source);
    }
    extract_media_source(&info.url)
}

fn same_media_source(a: &MediaSourceDescriptor, b: &MediaSourceDescriptor) -> bool {
    std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind) && a.locator == b.locator
}

fn uploaded_media_to_image_descriptor(uploaded: &UploadedMedia) -> Option<ImageInfoElem> {
    if uploaded.file_id.trim().is_empty() {
        return None;
    }
    let mime_lower = uploaded.mime_type.to_lowercase();
    let (format, animated) = if mime_lower.contains("gif") {
        (ImageFormat::Gif as i32, true)
    } else if mime_lower.contains("png") && mime_lower.contains("apng") {
        (ImageFormat::Apng as i32, true)
    } else if mime_lower.contains("png") {
        (ImageFormat::Png as i32, false)
    } else if mime_lower.contains("jpeg") || mime_lower.contains("jpg") {
        (ImageFormat::Jpeg as i32, false)
    } else if mime_lower.contains("webp") {
        (ImageFormat::Webp as i32, false)
    } else if mime_lower.contains("bmp") {
        (ImageFormat::Bmp as i32, false)
    } else if mime_lower.contains("heic") || mime_lower.contains("heif") {
        (ImageFormat::Heic as i32, false)
    } else if mime_lower.contains("svg") {
        (ImageFormat::Svg as i32, false)
    } else {
        (ImageFormat::Unspecified as i32, false)
    };
    Some(ImageInfoElem {
        uuid: uploaded.file_id.clone(),
        image_id: uploaded.file_id.clone(),
        url: uploaded_media_display_url(uploaded),
        mime_type: uploaded.mime_type.clone(),
        size: uploaded.size,
        width: 0,
        height: 0,
        format,
        animated,
        blurhash: String::new(),
    })
}

/// 上传结果只有 id/名字/类型/大小；时长和宽高是上传前从本地文件读出（或宿主给）的，
/// 换成上传后的描述时要从 `local` 带过来，否则发出去的视频时长又回到 0。
fn uploaded_media_to_video_descriptor(
    uploaded: &UploadedMedia,
    local: Option<&VideoInfoElem>,
) -> Option<VideoInfoElem> {
    if uploaded.file_id.trim().is_empty() {
        return None;
    }
    Some(VideoInfoElem {
        uuid: uploaded.file_id.clone(),
        url: uploaded_media_display_url(uploaded),
        mime_type: uploaded.mime_type.clone(),
        size: uploaded.size,
        duration_ms: local.map_or(0, |local| local.duration_ms),
        width: local.map_or(0, |local| local.width),
        height: local.map_or(0, |local| local.height),
    })
}

fn uploaded_media_to_audio_descriptor(
    uploaded: &UploadedMedia,
    local: Option<&AudioInfoElem>,
) -> Option<AudioInfoElem> {
    if uploaded.file_id.trim().is_empty() {
        return None;
    }
    Some(AudioInfoElem {
        uuid: uploaded.file_id.clone(),
        url: uploaded_media_display_url(uploaded),
        mime_type: uploaded.mime_type.clone(),
        size: uploaded.size,
        duration_ms: local.map_or(0, |local| local.duration_ms),
    })
}

/// The address an uploaded file goes out with: none. The message carries the file id and every reader resolves it
/// through `media.get_url`, which answers with whatever this deployment can serve — a public address, or a presigned
/// one for a private bucket.
///
/// The upload response's own addresses cannot stand in for that. For a private object `url` is a presigned link that
/// expires, and `cdn_url` is `cdn_base + object path` with no signature, which the bucket refuses (403): a message
/// stamped with either showed "image failed to load" to its sender and to everyone who received it.
fn uploaded_media_display_url(_uploaded: &UploadedMedia) -> String {
    String::new()
}

fn processed_media_from_source(mut source: MediaSourceDescriptor) -> Result<ProcessedMedia> {
    if matches!(source.kind, MediaSourceKind::Bytes) && source.locator.starts_with("data:") {
        let (payload, metadata) =
            decode_data_media_source(&source.locator, source.metadata.clone().unwrap_or_default())?;
        source.metadata = Some(metadata.clone());
        return Ok(ProcessedMedia {
            source,
            metadata,
            payload: Some(payload),
        });
    }

    let metadata = source.metadata.clone().unwrap_or_default();
    Ok(ProcessedMedia {
        source,
        metadata,
        payload: None,
    })
}

fn decode_data_media_source(
    locator: &str,
    fallback: MediaMetadata,
) -> Result<(Vec<u8>, MediaMetadata)> {
    let Some((header, body)) = locator.split_once(',') else {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "invalid data media source",
        ));
    };
    let header = header.strip_prefix("data:").unwrap_or(header);
    let mut mime_type = fallback.mime_type;
    let mut file_name = fallback.file_name;
    let mut declared_size = fallback.size;
    let mut base64_encoded = false;

    for part in header.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if part.eq_ignore_ascii_case("base64") {
            base64_encoded = true;
            continue;
        }
        if let Some((key, value)) = part.split_once('=') {
            match key {
                "name" => file_name = percent_decode(value),
                "size" => declared_size = value.parse::<u64>().unwrap_or(declared_size),
                _ => {}
            }
            continue;
        }
        if part.contains('/') {
            mime_type = part.to_string();
        }
    }

    if !base64_encoded {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "data media source must be base64 encoded",
        ));
    }
    let payload = base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|error| {
            CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                format!("invalid data media payload: {error}"),
            )
        })?;
    if mime_type.trim().is_empty() {
        mime_type = "application/octet-stream".to_string();
    }
    if file_name.trim().is_empty() {
        file_name = default_file_name_for_mime(&mime_type).to_string();
    }
    if declared_size == 0 {
        declared_size = payload.len() as u64;
    }

    Ok((
        payload,
        MediaMetadata {
            file_name,
            mime_type,
            size: declared_size,
            width: fallback.width,
            height: fallback.height,
            duration_ms: fallback.duration_ms,
            extra: fallback.extra,
        },
    ))
}

fn percent_decode(value: &str) -> String {
    let mut out = Vec::with_capacity(value.len());
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_value(bytes[i + 1]);
            let lo = hex_value(bytes[i + 2]);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| value.to_string())
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn default_file_name_for_mime(mime_type: &str) -> &'static str {
    if mime_type.starts_with("image/") {
        "image-upload"
    } else if mime_type.starts_with("video/") {
        "video-upload"
    } else if mime_type.starts_with("audio/") {
        "audio-upload"
    } else {
        "file-upload"
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/commands/message/send/tests.rs"]
mod tests;
