use super::*;

impl MessageSendUseCase {
    pub(super) async fn ensure_optimistic_conversation(&self, message: &IMMessage) -> Result<()> {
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

    pub(super) async fn upload_and_enqueue(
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

    pub(super) fn upload_progress_callback(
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

    pub(super) async fn normalize_message_media_with_progress(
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

    pub(super) async fn upload_media_source(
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
