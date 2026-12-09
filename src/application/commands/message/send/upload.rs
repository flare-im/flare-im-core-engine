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

    /// Stores the uploading message and returns: the upload and the hand-off to the outbox run in
    /// a session task. A browser runs one call at a time, so an upload held by the call blocked every
    /// other operation and was cancelled by the call's deadline. Progress, the uploaded message and a
    /// failure (`SendFailed` plus the failed row) reach hosts as events.
    pub(super) async fn upload_and_enqueue(
        self: &Arc<Self>,
        mut message: IMMessage,
        on_progress: Option<UploadProgressCallback>,
        queue: Arc<dyn ReliableSendQueuePort>,
        durability: SendDurability,
    ) -> Result<SendReceipt> {
        let key = message.message_key().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "incomplete outgoing message key",
            )
        })?;
        let sort_ts = self
            .store
            .get_by_message_key(&key)
            .await?
            .filter(|stored| stored.local_state.is_local && stored.conversation_seq == 0)
            .map_or_else(
                || message.timeline_sort_ts(),
                |stored| stored.timeline_sort_ts(),
            );
        message.status = MessageStatus::Created;
        message.local_state = MessageLocalState {
            sending: true,
            failed: false,
            is_local: true,
            uploading: true,
            upload_progress: 0,
            sort_ts,
            pending_uploads: std::mem::take(&mut message.local_state.pending_uploads),
        };
        let mut message = (self.prepare_media_preview)(message).await?;
        message.materialize_encoded_content_from_elem();
        self.ensure_optimistic_conversation(&message).await?;
        persist_local_message_update(&self.store, &self.conversation_store, &self.bus, &message)
            .await?;

        let this = Arc::clone(self);
        let lifetime = self.bus.lifetime().clone();
        let upload_key = key.clone();
        self.tasks.detach(Box::pin(async move {
            let upload = this.upload_then_enqueue(
                message,
                upload_key,
                sort_ts,
                on_progress,
                queue.as_ref(),
                durability,
            );
            if let Some(Err(error)) = lifetime.until_retired(upload).await {
                tracing::warn!(%error, "media send failed");
            }
        }));
        Ok(SendReceipt { key, durability })
    }

    async fn upload_then_enqueue(
        &self,
        message: IMMessage,
        key: MessageKey,
        sort_ts: u64,
        on_progress: Option<UploadProgressCallback>,
        queue: &dyn ReliableSendQueuePort,
        durability: SendDurability,
    ) -> Result<()> {
        let work = self
            .progress_worker
            .start(self.upload_progress_commit(key.clone()));
        let report = work.report.clone();
        let lifetime = self.bus.lifetime().clone();
        let progress = Arc::new(move |progress: UploadProgress| {
            if lifetime.retired() {
                return;
            }
            if let Some(callback) = &on_progress {
                callback(progress.clone());
            }
            let percent = upload_progress_percent(&progress);
            report(if matches!(progress.phase, UploadPhase::Finished) {
                percent
            } else {
                percent.min(99)
            });
        });
        let result = self
            .normalize_message_media_with_progress(message.clone(), Some(progress))
            .await;
        // No progress write can race the terminal row or the next upload attempt.
        work.finish.await;
        let normalized = match result {
            Ok(mut normalized) => {
                normalized.status = MessageStatus::Created;
                normalized.local_state = MessageLocalState {
                    sending: true,
                    failed: false,
                    is_local: true,
                    uploading: false,
                    upload_progress: 100,
                    sort_ts,
                    pending_uploads: Vec::new(),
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
                let failed = self
                    .store
                    .get_by_message_key(&key)
                    .await?
                    .unwrap_or(message);
                self.publish_upload_failure(failed, sort_ts, &error).await?;
                return Err(error);
            }
        };

        if let Err(error) = self.enqueue(normalized.clone(), queue, durability).await {
            self.publish_upload_failure(normalized, sort_ts, &error)
                .await?;
            return Err(error);
        }
        Ok(())
    }

    async fn publish_upload_failure(
        &self,
        mut failed: IMMessage,
        sort_ts: u64,
        error: &CoreSdkError,
    ) -> Result<()> {
        failed.status = MessageStatus::Failed;
        failed.local_state = MessageLocalState {
            sending: false,
            failed: true,
            is_local: true,
            uploading: false,
            upload_progress: failed.local_state.upload_progress,
            sort_ts,
            pending_uploads: std::mem::take(&mut failed.local_state.pending_uploads),
        };
        persist_local_message_update(&self.store, &self.conversation_store, &self.bus, &failed)
            .await?;
        self.bus.emit(SdkEvent::Message(MessageEvent::SendFailed {
            client_msg_id: failed.client_msg_id,
            reason: error.to_string(),
            error: crate::domain::SendFailure::from_error(error),
        }));
        Ok(())
    }

    fn upload_progress_commit(&self, key: MessageKey) -> UploadProgressCommit {
        let store = self.store.clone();
        let conversations = self.conversation_store.clone();
        let bus = self.bus.clone();
        Arc::new(move |percent| {
            let key = key.clone();
            let store = store.clone();
            let conversations = conversations.clone();
            let bus = bus.clone();
            Box::pin(async move {
                let Some(mut current) = store.get_by_message_key(&key).await? else {
                    return Ok(());
                };
                if !current.local_state.uploading
                    || current.local_state.failed
                    || current.status == MessageStatus::Failed
                    || percent <= current.local_state.upload_progress
                {
                    return Ok(());
                }
                current.local_state.upload_progress = percent;
                persist_local_message_update(&store, &conversations, &bus, &current).await
            })
        })
    }

    pub(super) async fn normalize_message_media_with_progress(
        &self,
        mut message: IMMessage,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<IMMessage> {
        let mut touched = false;
        let pending = &message.local_state.pending_uploads;
        if let Some(ref mut content) = message.content {
            match content {
                Elem::File(file) => {
                    if let Some(source) = upload_input(pending, &file.file_id, Some(&file.url)) {
                        #[cfg(target_arch = "wasm32")]
                        let source = if matches!(source.kind, UploadInputKind::Blob) {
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
                    let source_media: Option<UploadInput> = image
                        .source
                        .as_ref()
                        .and_then(|info| image_info_upload_input(pending, info));
                    let thumb_media: Option<UploadInput> = image
                        .thumbnail
                        .as_ref()
                        .and_then(|info| image_info_upload_input(pending, info));
                    if let Some(source) = source_media {
                        let uploaded = self
                            .upload_media_source(source.clone(), on_progress.clone())
                            .await?;
                        let desc = uploaded_image(&uploaded, image.source.as_ref());
                        image.source = desc.clone();
                        match thumb_media {
                            Some(thumb) if !same_media_source(&thumb, &source) => {
                                let uploaded_thumb =
                                    self.upload_media_source(thumb, on_progress.clone()).await?;
                                image.thumbnail =
                                    uploaded_image(&uploaded_thumb, image.thumbnail.as_ref());
                            }
                            _ => {
                                image.thumbnail = image.source.clone();
                            }
                        }
                        touched = true;
                    } else if let Some(thumb) = thumb_media {
                        let uploaded = self.upload_media_source(thumb, on_progress.clone()).await?;
                        let desc = uploaded_image(&uploaded, image.thumbnail.as_ref());
                        image.source = desc.clone();
                        image.thumbnail = desc;
                        touched = true;
                    }
                }
                Elem::Video(video) => {
                    if let Some(source) = upload_input(
                        pending,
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
                    if let Some(source) = upload_input(
                        pending,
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
                    touched = self
                        .upload_image_group(pending, &mut group.images, on_progress.clone())
                        .await?;
                }
                _ => {}
            }
        }
        if touched {
            message.encoded_content.clear();
        }
        Ok(message)
    }

    async fn upload_image_group(
        &self,
        pending: &[MediaSource],
        images: &mut [ImageInfoElem],
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<bool> {
        let mut touched = false;
        let count = images.len();
        for (index, image) in images.iter_mut().enumerate() {
            if let Some(source) = image_info_upload_input(pending, image) {
                let progress = on_progress
                    .clone()
                    .map(|callback| image_group_progress(callback, index, count));
                let uploaded = self.upload_media_source(source, progress).await?;
                if let Some(desc) = uploaded_image(&uploaded, Some(&*image)) {
                    *image = desc;
                    touched = true;
                }
            }
        }
        Ok(touched)
    }

    pub(super) async fn upload_media_source(
        &self,
        source: UploadInput,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        let media = processed_media_from_source(source)?;
        let progress: Option<UploadProgressSink> =
            on_progress.map(|callback| Box::new(move |progress| callback(progress)) as _);
        self.media_service.upload(media, None, progress).await
    }
}
