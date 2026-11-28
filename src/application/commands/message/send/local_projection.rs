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

/// 多图消息逐张上传，每张各自从 0 报到 100；换算成整组进度，否则第二张起
/// 全被「进度不回退」挡掉，进度条停在第一张传完的位置。
pub(super) fn image_group_progress(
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

pub(super) fn progress_worth_persisting(last_persisted: u32, next: u32) -> bool {
    next > last_persisted
        && (next >= 99 || next >= last_persisted.saturating_add(UPLOAD_PROGRESS_PERSIST_STEP))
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
