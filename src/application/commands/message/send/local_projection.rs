use super::*;

pub(super) async fn persist_local_message_update(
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

pub(super) async fn update_local_conversation_projection(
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

/// One upload of several reported as the whole: the part spans `part` of `total` units after
/// `offset`, and only the last part's finish finishes the whole.
pub(super) fn part_progress(
    callback: UploadProgressCallback,
    offset: u64,
    part: u64,
    total: u64,
) -> UploadProgressCallback {
    let total = total.max(1);
    Arc::new(move |mut progress: UploadProgress| {
        let completed = if matches!(progress.phase, UploadPhase::Finished) {
            part
        } else if progress.total_bytes == part {
            progress.uploaded_bytes.min(part)
        } else {
            let fraction = u128::from(progress.uploaded_bytes) * u128::from(part);
            fraction
                .checked_div(u128::from(progress.total_bytes))
                .map_or(0, |bytes| u64::try_from(bytes).unwrap_or(part).min(part))
        };
        progress.uploaded_bytes = offset.saturating_add(completed);
        progress.total_bytes = total;
        if matches!(progress.phase, UploadPhase::Finished) && offset.saturating_add(part) < total {
            progress.phase = UploadPhase::Uploading;
        }
        callback(progress);
    })
}

pub(super) fn upload_progress_percent(progress: &UploadProgress) -> u32 {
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
