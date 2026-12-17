use super::*;

impl MessageSendUseCase {
    /// Commit the local preview and the upload intent together before returning to the host.
    pub(super) async fn stage_upload(
        &self,
        mut message: IMMessage,
        on_progress: Option<UploadProgressCallback>,
        queue: &dyn ReliableSendQueuePort,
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
            send_original: message.local_state.send_original,
        };
        let mut message = (self.prepare_media_preview)(message).await?;
        message.encoded_content.clear();
        message.materialize_encoded_content_from_elem();
        queue
            .enqueue(message, SendStage::Upload(on_progress))
            .await?;
        Ok(SendReceipt { key, durability })
    }

    pub(crate) async fn resume_upload(
        &self,
        message: IMMessage,
        enqueued_at_ms: u64,
        on_progress: Option<UploadProgressCallback>,
        commit: UploadProgressCommit,
    ) -> Result<()> {
        let (queue, durability) = self.outbox.as_ref().ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::ConfigurationError, "missing account outbox")
        })?;
        let work = self.progress_worker.start(commit);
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
            .normalize_message_media_with_progress(message, Some(progress))
            .await;
        // No progress write can race the terminal row or the next upload attempt.
        work.finish.await;
        let mut normalized = result?;
        normalized.local_state.uploading = false;
        normalized.local_state.upload_progress = 100;
        normalized.local_state.pending_uploads.clear();
        self.enqueue(
            normalized,
            queue.as_ref(),
            *durability,
            SendStage::Uploaded { enqueued_at_ms },
        )
        .await?;
        Ok(())
    }

    pub(crate) fn upload_progress_commit(&self, key: MessageKey) -> UploadProgressCommit {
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
                    || current.status != MessageStatus::Created
                    || current.is_recalled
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
        let send_original = message.local_state.send_original;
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
                        let host_thumbnail =
                            thumb_media.filter(|thumb| !same_media_source(thumb, &source));
                        let progress = on_progress.clone();
                        self.upload_picture(image, source, host_thumbnail, send_original, progress)
                            .await?;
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
        if !touched && !pending.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "missing local media source",
            ));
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
        self.upload_processed(processed_media_from_source(source)?, on_progress)
            .await
    }

    pub(super) async fn upload_processed(
        &self,
        media: ProcessedMedia,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        let progress: Option<UploadProgressSink> =
            on_progress.map(|callback| Box::new(move |progress| callback(progress)) as _);
        self.media_service.upload(media, None, progress).await
    }
}
