use super::*;
use crate::application::commands::MessageSendUseCase;
use crate::domain::UploadProgressCallback;
use crate::domain::media::port::UploadProgressCommit;
use crate::runtime::executor::BackgroundTask;
use std::sync::{OnceLock, Weak};

pub(super) type UploadHandler = Arc<OnceLock<Weak<MessageSendUseCase>>>;

#[derive(Default)]
pub(super) struct Uploads {
    handler: UploadHandler,
    active: Option<Active>,
    observers: HashMap<String, UploadProgressCallback>,
    retry: Option<Retry>,
    // An upload can finish while the socket is paused. Only local sends that have never
    // reached the writer can still be cancelled without a server-side recall.
    pub(super) awaiting_dispatch: std::collections::HashSet<String>,
    pub(super) replay_through: u64,
}

struct Retry {
    id: String,
    count: u32,
    due: u64,
}

struct Active {
    id: String,
    at: u64,
    task: BackgroundTask,
    progress: UploadProgressCommit,
}

impl ReliableSendQueue {
    pub(crate) fn bind_uploads(&self, send: &Arc<MessageSendUseCase>) -> Result<()> {
        self.uploads
            .set(Arc::downgrade(send))
            .map_err(|_| CoreSdkError::system("upload handler already installed"))
    }
}

impl Uploads {
    pub(super) fn new(handler: UploadHandler) -> Self {
        Self {
            handler,
            ..Self::default()
        }
    }

    fn matches(&self, id: &str, at: u64) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.id == id && active.at == at)
    }

    pub(super) fn busy(&self) -> bool {
        self.active.is_some() || self.retry.is_some()
    }

    pub(super) fn forget(&mut self, id: &str) {
        if let Some(active) = self.active.take_if(|active| active.id == id) {
            active.task.abort();
        }
        self.retry.take_if(|retry| retry.id == id);
        self.observers.remove(id);
        self.awaiting_dispatch.remove(id);
    }
}

pub(super) async fn enqueue_message(
    st: &mut QueueState,
    msg: IMMessage,
    stage: SendStage,
    resp: oneshot::Sender<Result<()>>,
) -> Result<()> {
    if !matches!(stage, SendStage::Uploaded { .. }) {
        st.metrics.counter("reliable_queue.enqueue_total", 1);
    }
    let result = commit(st, msg, stage).await;
    let committed = result.is_ok();
    // The caller can be gone by the time the transaction completes.
    let _ = resp.send(result);
    if !committed {
        return Ok(());
    }
    if st.paused_since_ms.is_some()
        && let Some(link) = &st.link_probe
    {
        link.outbox_waiting();
    }
    try_send_next(st).await?;
    record_queue_health(st);
    Ok(())
}

async fn commit(st: &mut QueueState, msg: IMMessage, stage: SendStage) -> Result<()> {
    let id = &msg.client_msg_id;
    let enqueued_at_ms = match stage {
        SendStage::Uploaded { enqueued_at_ms } => {
            if !st.uploads.matches(id, enqueued_at_ms) || !still_uploading(st, &msg).await? {
                return Err(CoreSdkError::localized(
                    ErrorCode::OperationFailed,
                    "upload retired",
                ));
            }
            enqueued_at_ms
        }
        SendStage::Upload(_) => {
            if let Some(pending) = st.pending_reader.get(id).await? {
                return pending.validate_message(&msg);
            }
            next_enqueue_ms(st, now_millis())
        }
        SendStage::Ready => next_enqueue_ms(st, now_millis()),
    };
    let mut optimistic = msg.clone();
    crate::domain::enforce_retention_visibility(&mut optimistic);
    optimistic.server_id = id.clone();
    if !matches!(stage, SendStage::Upload(_)) {
        optimistic.local_state = MessageLocalState {
            sending: true,
            is_local: true,
            upload_progress: msg.local_state.upload_progress,
            sort_ts: match msg.local_state.sort_ts {
                0 => enqueued_at_ms,
                sort_ts => sort_ts,
            },
            ..Default::default()
        };
    }
    let entry = PendingSendVo {
        client_msg_id: id.clone(),
        conversation_id: msg.conversation_id.clone(),
        message: msg,
        enqueued_at_ms,
    };
    st.outgoing.enqueue_send(&optimistic, &entry).await?;
    match stage {
        SendStage::Upload(Some(callback)) => {
            st.uploads.observers.insert(entry.client_msg_id, callback);
        }
        SendStage::Uploaded { .. } => {
            st.uploads.active = None;
            st.uploads.forget(&entry.client_msg_id);
            st.uploads.awaiting_dispatch.insert(entry.client_msg_id);
        }
        _ => {}
    }
    st.bus
        .publish(SdkEvent::Message(MessageEvent::ReceivedBatch {
            messages: vec![optimistic],
        }));
    Ok(())
}

async fn still_uploading(st: &QueueState, message: &IMMessage) -> Result<bool> {
    let Some(key) = message.message_key() else {
        return Ok(false);
    };
    Ok(st
        .message_store
        .get_by_message_key(&key)
        .await?
        .is_some_and(|row| {
            row.local_state.uploading
                && row.is_local_pending_for_timeline()
                && !row.is_recalled
                && row.status == MessageStatus::Created
        }))
}

/// Keep one upload in flight. HTTP never holds the actor or a socket send slot.
pub(super) async fn start(st: &mut QueueState, entry: PendingSendVo) -> Result<()> {
    if st.uploads.active.is_some()
        || st
            .uploads
            .retry
            .as_ref()
            .is_some_and(|retry| retry.due > now_millis())
    {
        return Ok(());
    }
    if !still_uploading(st, &entry.message).await? {
        st.pending_writer.pop(&entry.client_msg_id).await?;
        st.uploads.forget(&entry.client_msg_id);
        return Ok(());
    }
    let Some(send) = st.uploads.handler.get().and_then(Weak::upgrade) else {
        return Err(CoreSdkError::system("upload handler unavailable"));
    };
    let id = entry.client_msg_id;
    let at = entry.enqueued_at_ms;
    let callback = st.uploads.observers.get(&id).cloned();
    let tx = st.command_tx.clone();
    let key = entry
        .message
        .message_key()
        .ok_or_else(|| CoreSdkError::system("missing upload key"))?;
    let progress = send.upload_progress_commit(key);
    let lifetime = st.bus.lifetime().clone();
    let progress_id = id.clone();
    let progress_tx = tx.clone();
    let commit: UploadProgressCommit = Arc::new(move |percent| {
        let tx = progress_tx.clone();
        let id = progress_id.clone();
        Box::pin(async move {
            tx.send(QueueCommand::UploadProgress { id, at, percent })
                .await
                .map_err(|_| CoreSdkError::system("reliable queue closed"))
        })
    });
    let task_id = id.clone();
    let task = spawn_background_task(async move {
        let work = send.resume_upload(entry.message, at, callback, commit);
        if let Some(Err(error)) = lifetime.until_retired(work).await {
            // Session shutdown closes the channel and leaves the durable intent for the next login.
            let _ = tx.send(QueueCommand::UploadFailed { id, at, error }).await;
        }
    });
    st.uploads.active = Some(Active {
        id: task_id,
        at,
        task,
        progress,
    });
    Ok(())
}

pub(super) async fn progress(st: &QueueState, id: &str, at: u64, percent: u32) -> Result<()> {
    if st.uploads.matches(id, at)
        && let Some(active) = &st.uploads.active
    {
        (active.progress)(percent).await?;
    }
    Ok(())
}

pub(super) async fn cancel(st: &mut QueueState, id: &str) -> Result<bool> {
    let Some(entry) = st.pending_reader.get(id).await? else {
        return Ok(false);
    };
    if entry.message.sender_id != *st.current_user_id.read().await
        || !(st.uploads.awaiting_dispatch.contains(id)
            || entry.message.local_state.uploading && still_uploading(st, &entry.message).await?)
    {
        return Ok(false);
    }
    mark_send_failed_and_publish(st, &entry, "upload cancelled").await?;
    Ok(true)
}

pub(super) async fn failed(
    st: &mut QueueState,
    id: &str,
    at: u64,
    error: CoreSdkError,
) -> Result<()> {
    if !st.uploads.matches(id, at) {
        return Ok(());
    }
    st.uploads.active = None;
    let Some(entry) = st.pending_reader.get(id).await? else {
        return Ok(());
    };
    if entry.enqueued_at_ms != at || !entry.message.local_state.uploading {
        st.uploads.forget(id);
        return Ok(());
    }
    if !still_uploading(st, &entry.message).await? {
        st.pending_writer.pop(id).await?;
        st.uploads.forget(id);
        return Ok(());
    }
    if retryable(&error) {
        if st.paused_since_ms.is_some() {
            return Ok(());
        }
        let retries = st.uploads.retry.as_ref().map_or(0, |retry| retry.count);
        if let RetryDecision::Retry { next_retry_count } =
            MessageDeliveryService::decide_send_attempt_failure(retries, st.max_retries)
        {
            let (min, max) =
                MessageDeliveryService::retryable_ack_backoff_bounds_ms(next_retry_count);
            st.uploads.retry = Some(Retry {
                id: id.to_owned(),
                count: next_retry_count,
                due: now_millis().saturating_add(rand::thread_rng().gen_range(min..=max)),
            });
            return Ok(());
        }
    }
    st.uploads.forget(id);
    let message = MessageDeliveryService::mark_failed(&entry.message);
    let event = SdkEvent::Message(MessageEvent::SendFailed {
        client_msg_id: id.to_owned(),
        reason: error.to_string(),
        error: crate::domain::SendFailure::from_error(&error),
    });
    persist_terminal(st, message, vec![event]).await?;
    try_send_next(st).await
}

fn retryable(error: &CoreSdkError) -> bool {
    if let CoreSdkError::Localized {
        params: Some(params),
        ..
    } = error
        && let Some(status) = params.get("httpStatus")
    {
        return matches!(status.as_str(), "408" | "429") || status.starts_with('5');
    }
    error.is_link_failure()
        || matches!(error, CoreSdkError::System(_))
        || matches!(
            error.code(),
            Some(ErrorCode::OperationTimeout | ErrorCode::ServiceUnavailable)
        )
}
